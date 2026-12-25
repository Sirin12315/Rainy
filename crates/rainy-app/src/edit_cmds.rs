use std::path::Path;
use std::sync::Arc;

use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine as _;
use serde_json::{json, Value};

use rainy_core::audio::FREQ_TABLE;
use rainy_core::dsp::{self, Buffer, PlaceClip};
use rainy_core::pack;
use rainy_core::paths;
use rainy_core::voice::VoicePack;

use super::audio_cmds::{self, game_dir_of, lock_state, safe_name, wp, AudioState, EdTarget};
use super::base_dir;

const NO_TARGET_MSG: &str = "还没有指定目标槽位。\n\n请到「语音包」或「音效 / 特效」页签选中一条，点「编辑此语音…」/「编辑此音效…」。";

fn rep_of(st: &AudioState, t: &EdTarget) -> String {
    if t.src == "voice" {
        st.reps.get_voice(&t.name).unwrap_or("").to_string()
    } else {
        st.reps.get_sfx(&t.bundle, &t.name).unwrap_or("").to_string()
    }
}

fn orig_wav(base: &Path, t: &EdTarget) -> Result<Vec<u8>, String> {
    let gd = game_dir_of(base);
    if gd.is_empty() {
        return Err("请先设置正确的游戏目录。".to_string());
    }
    if t.src == "voice" {
        let w64 = paths::ready(&gd).map_err(|e| e)?;
        let path = wp(&w64.join(&t.bundle));
        let pk: Arc<VoicePack> = audio_cmds::get_aa_pack(&path)?;
        let e = pk
            .entry_by_name(&t.name)
            .ok_or_else(|| format!("包内找不到音频条目「{}」", t.name))?;
        pk.decode_entry_wav(e)
    } else {
        audio_cmds::decode_sfx_wav(&gd, &t.bundle, &t.name)
    }
}

fn buf_line(b: &Buffer) -> String {
    let name = if b.name.is_empty() { "未命名" } else { b.name.as_str() };
    format!("{}   {}   峰值 {:.1} dB   有效值 {:.1} dB", name, b.info(), b.peak_db(), b.rms_db())
}

fn target_payload(st: &AudioState) -> Value {
    let Some(t) = &st.ed.target else {
        return Value::Null;
    };
    let label = if !t.cat.is_empty() {
        t.cat.clone()
    } else if t.src == "voice" {
        "语音".to_string()
    } else {
        "音效".to_string()
    };
    let rep = rep_of(st, t);
    let mark = if rep.is_empty() {
        String::new()
    } else {
        let bn = pack::basename(&rep);
        format!("  ·  已换（{}）", if bn.is_empty() { "替换音频".to_string() } else { bn })
    };
    let text = format!(
        "{}   ·   {}   ·   原 {:.2}s / {} Hz / {} 声道{}",
        t.name, label, t.length, t.freq, t.channels, mark
    );
    json!({
        "src": t.src, "bundle": t.bundle, "name": t.name, "freq": t.freq,
        "channels": t.channels, "length": t.length, "cat": t.cat, "label": label,
        "text": text, "rep": rep
    })
}

fn ed_payload(base: &Path, st: &AudioState) -> Value {
    let _ = base;
    let ed = &st.ed;
    let target = target_payload(st);
    let undo = ed.undo.len();
    let redo = ed.redo.len();
    let stat = format!("撤销 {} / 重做 {}", undo, redo);
    match &ed.buf {
        None => json!({
            "has": false, "name": "", "info": "", "src_line": "（未载入）", "stat": stat,
            "undo": undo, "redo": redo, "frames": 0, "sr": 0, "channels": 0, "duration": 0.0,
            "peak_db": -999.0, "rms_db": -999.0, "size_text": "", "target": target
        }),
        Some(b) => {
            let size_text = audio_cmds::human(b.size_bytes() as f64);
            json!({
                "has": true, "name": b.name, "info": b.info(), "src_line": buf_line(b),
                "stat": stat, "undo": undo, "redo": redo, "frames": b.frames(), "sr": b.sr,
                "channels": b.ch, "duration": b.duration(),
                "peak_db": (b.peak_db() * 10.0).round() / 10.0,
                "rms_db": (b.rms_db() * 10.0).round() / 10.0,
                "size_text": size_text, "target": target
            })
        }
    }
}

fn log_only(base: &Path, st: &AudioState, msg: &str) -> Value {
    json!({ "ok": true, "logs": [msg], "payload": ed_payload(base, st) })
}

fn info_only(base: &Path, st: &AudioState, msg: &str) -> Value {
    json!({ "ok": false, "info": msg, "payload": ed_payload(base, st) })
}

fn set_buf(ed: &mut audio_cmds::EdSt, buf: Buffer, logs: &mut Vec<String>) {
    let name = if buf.name.is_empty() { "未命名".to_string() } else { buf.name.clone() };
    logs.push(format!("载入音频：{}（{}）", name, buf.info()));
    ed.buf = Some(buf);
    ed.undo.clear();
    ed.redo.clear();
}

fn report_note(b: &mut Buffer, logs: &mut Vec<String>) -> (Option<String>, Option<String>) {
    let Some(note) = b.take_note() else {
        return (None, None);
    };
    let k = note.get("kind").and_then(|v| v.as_str()).unwrap_or("");
    let f = |key: &str| note.get(key).and_then(|v| v.as_f64()).unwrap_or(0.0);
    match k {
        "clip_guard" => {
            let cut = f("cut_db").abs();
            let pct = f("peak") * 100.0;
            let n = note
                .get("layers")
                .and_then(|v| v.as_u64())
                .or_else(|| note.get("clips").and_then(|v| v.as_u64()))
                .unwrap_or(0);
            let what = if note.get("op").and_then(|v| v.as_str()) == Some("mix") {
                format!("混音叠加 {} 层", n)
            } else {
                format!("分轨拼接 {} 段", n)
            };
            logs.push(format!(
                "⚠ {}：各层总和峰值达 {:.0}%，已整体压低 {:.1} dB —— 这是避免爆音的必要处理，不是素材本身变小",
                what, pct, cut
            ));
            logs.push(format!(
                "    想回到原来的响度：点「对齐原音效响度」（有目标槽位时按原音效有效值补回）；或减少叠放层数；或先把每层各降 {:.1} dB 再叠",
                cut
            ));
            let warn = format!(
                "叠加后总和超出 0 dBFS，已自动整体压低 {:.1} dB。\n\n这与素材本身无关 —— 多段满刻度音频直接相加必然超。\n\n想让结果回到原响度：\n  · 点「对齐原音效响度」自动补回（推荐）\n  · 或减少叠放层数（每多一层大约多 3~6 dB）\n  · 或先把每层各降 {:.1} dB 再叠\n\n详细数字见下方日志。",
                cut, cut
            );
            (Some(format!("叠加超出 0 dBFS，已压低 {:.1} dB", cut)), Some(warn))
        }
        "loudness" => {
            let g = f("gain_db");
            let src = f("src_db");
            let rf = f("ref_db");
            if note.get("limited").and_then(|v| v.as_bool()).unwrap_or(false) {
                let ceil = f("ceil_db");
                logs.push(format!(
                    "✔ 响度对齐：素材有效值 {:.1} dB → 目标 {:.1} dB，但素材动态范围太大，只能加 {:+.2} dB（峰值已顶到 {:.1} dB 上限）",
                    src, rf, g, ceil
                ));
                logs.push("    要真的对齐就得先压缩动态：削掉最响的尖峰再对齐，或改用「归一化」走峰值路线。".to_string());
                let warn = format!(
                    "素材的动态范围太大：按响度补齐会把峰值顶过 0 dBFS。\n\n已改为「只加到峰值刚好到 {:.1} dB」，所以听起来仍会比原音效轻一些。\n\n想真的对齐：先削掉最响的尖峰（选区「置静音」或先降增益）再点一次；\n或者用「归一化」走峰值路线（素材没有大尖峰时两者差别很小）。",
                    ceil
                );
                (Some("响度对齐受限（峰值已到顶）".to_string()), Some(warn))
            } else {
                logs.push(format!(
                    "✔ 响度对齐：素材有效值 {:.1} dB → {:.1} dB（{:+.2} dB），峰值 {:.1} dB",
                    src, rf, g, f("src_peak_db") + g
                ));
                (Some(format!("已对齐响度 {:+.2} dB", g)), None)
            }
        }
        _ => (None, None),
    }
}

fn finish_apply(
    base: &Path,
    st: &mut AudioState,
    label: &str,
    cur: Buffer,
    res: Result<Buffer, String>,
    pre_logs: Vec<String>,
    post_logs: Vec<String>,
) -> Result<Value, String> {
    let mut logs = pre_logs;
    match res {
        Ok(out) => {
            st.ed.undo.push(cur);
            if st.ed.undo.len() > pack::EDIT_UNDO_MAX {
                st.ed.undo.remove(0);
            }
            st.ed.redo.clear();
            st.ed.buf = Some(out);
            let info = st.ed.buf.as_ref().map(|b| b.info()).unwrap_or_default();
            logs.push(format!("✎ {} → {}", label, info));
            let (stat, warn) = report_note(st.ed.buf.as_mut().unwrap(), &mut logs);
            logs.extend(post_logs);
            let payload = ed_payload(base, st);
            Ok(json!({ "ok": true, "logs": logs, "payload": payload, "stat": stat, "warn": warn }))
        }
        Err(e) => {
            st.ed.buf = Some(cur);
            logs.push(format!("✘ {} 失败：{}", label, e));
            let payload = ed_payload(base, st);
            Ok(json!({
                "ok": false, "logs": logs, "info": format!("{} 失败:\n{}", label, e), "payload": payload
            }))
        }
    }
}

#[tauri::command]
pub fn ed_state() -> Value {
    let base = base_dir();
    let mut g = match lock_state(&base) {
        Ok(g) => g,
        Err(e) => return json!({"has": false, "stat": "", "src_line": "（未载入）", "msg": e}),
    };
    match g.as_mut() {
        Some(st) => ed_payload(&base, st),
        None => json!({"has": false, "stat": "", "src_line": "（未载入）"}),
    }
}

#[tauri::command]
pub fn ed_env(a: i64, b: i64, cols: i64) -> Value {
    let base = base_dir();
    let g = match lock_state(&base) {
        Ok(g) => g,
        Err(_) => return json!({"ok": false}),
    };
    let Some(st) = g.as_ref() else {
        return json!({"ok": false});
    };
    let Some(buf) = st.ed.buf.as_ref() else {
        return json!({"ok": false});
    };
    let (mins, maxs) = dsp::envelope(buf, a, b, cols);
    let r = |v: &[f32]| -> Vec<f32> { v.iter().map(|x| (*x * 1000.0).round() / 1000.0).collect() };
    json!({"ok": true, "min": r(&mins), "max": r(&maxs)})
}

#[tauri::command]
pub fn ed_open_clip(
    src: String,
    file: String,
    name: String,
    cat: String,
    freq: i32,
    channels: i32,
    length: f64,
) -> Result<Value, String> {
    let base = base_dir();
    let mut g = lock_state(&base)?;
    let st = g.as_mut().ok_or("状态初始化失败")?;
    let mut logs: Vec<String> = Vec::new();
    let mut t = EdTarget { src, bundle: file, name, freq, channels, length, cat };
    if t.src == "voice" {
        if let Some(pk) = &st.pack {
            t.bundle = pack::basename(&pk.path);
        }
    }
    let rep = rep_of(st, &t);
    let mut buf: Option<Buffer> = None;
    let mut loaded_rep = false;
    if !rep.is_empty() {
        if Path::new(&rep).is_file() {
            match dsp::load(&rep, Some(&t.name)) {
                Ok(b) => {
                    buf = Some(b);
                    loaded_rep = true;
                }
                Err(e) => logs.push(format!("    （替换音频读取失败，改用原音：{e}）")),
            }
        } else {
            logs.push(format!("    （替换音频已不存在，改用原音：{rep}）"));
        }
    }
    if buf.is_none() {
        let r = orig_wav(&base, &t).and_then(|wav| dsp::load_bytes(&wav, &t.name));
        match r {
            Ok(b) => buf = Some(b),
            Err(e) => {
                logs.push(format!("✘ 载入原音失败：{e}"));
                let payload = ed_payload(&base, st);
                return Ok(json!({
                    "ok": false, "logs": logs, "info": format!("载入原音失败:\n{e}"), "payload": payload
                }));
            }
        }
    }
    let b = buf.unwrap();
    set_buf(&mut st.ed, b, &mut logs);
    st.ed.target = Some(t);
    if loaded_rep {
        logs.push(format!(
            "    ↑ 载入的是**已替换的音频**（{}）；想改回看游戏原声，点「载入原音」。",
            pack::basename(&rep)
        ));
    } else if !rep.is_empty() {
        logs.push("    ↑ 载入的是**游戏原声**。".to_string());
    }
    let payload = ed_payload(&base, st);
    Ok(json!({"ok": true, "logs": logs, "payload": payload}))
}

#[tauri::command]
pub fn ed_load_orig() -> Result<Value, String> {
    let base = base_dir();
    let mut g = lock_state(&base)?;
    let st = g.as_mut().ok_or("状态初始化失败")?;
    let Some(t) = st.ed.target.clone() else {
        return Ok(info_only(&base, st, NO_TARGET_MSG));
    };
    let mut logs: Vec<String> = Vec::new();
    let rep = rep_of(st, &t);
    match orig_wav(&base, &t).and_then(|wav| dsp::load_bytes(&wav, &t.name)) {
        Ok(b) => {
            set_buf(&mut st.ed, b, &mut logs);
            st.ed.target = Some(t);
            if !rep.is_empty() {
                logs.push("    ↑ 载入的是**游戏原声**。".to_string());
            }
            let payload = ed_payload(&base, st);
            Ok(json!({"ok": true, "logs": logs, "payload": payload}))
        }
        Err(e) => {
            logs.push(format!("✘ 载入原音失败：{e}"));
            let payload = ed_payload(&base, st);
            Ok(json!({
                "ok": false, "logs": logs, "info": format!("载入原音失败:\n{e}"), "payload": payload
            }))
        }
    }
}

#[tauri::command]
pub fn ed_load_rep() -> Result<Value, String> {
    let base = base_dir();
    let mut g = lock_state(&base)?;
    let st = g.as_mut().ok_or("状态初始化失败")?;
    let Some(t) = st.ed.target.clone() else {
        return Ok(info_only(&base, st, NO_TARGET_MSG));
    };
    let rep = rep_of(st, &t);
    if rep.is_empty() {
        return Ok(info_only(
            &base,
            st,
            "这条槽位还没有指定替换音频。\n\n请先在列表里用「指定替换音频…」选好素材。",
        ));
    }
    if !Path::new(&rep).is_file() {
        return Err(format!(
            "替换音频文件已不存在：\n{rep}\n\n请重新用「指定替换音频…」选一遍。"
        ));
    }
    let mut logs: Vec<String> = Vec::new();
    let mut buf: Option<Buffer> = None;
    let mut loaded_rep = false;
    match dsp::load(&rep, Some(&t.name)) {
        Ok(b) => {
            buf = Some(b);
            loaded_rep = true;
        }
        Err(e) => logs.push(format!("    （替换音频读取失败，改用原音：{e}）")),
    }
    if buf.is_none() {
        match orig_wav(&base, &t).and_then(|wav| dsp::load_bytes(&wav, &t.name)) {
            Ok(b) => buf = Some(b),
            Err(e) => {
                logs.push(format!("✘ 载入原音失败：{e}"));
                let payload = ed_payload(&base, st);
                return Ok(json!({
                    "ok": false, "logs": logs, "info": format!("载入原音失败:\n{e}"), "payload": payload
                }));
            }
        }
    }
    set_buf(&mut st.ed, buf.unwrap(), &mut logs);
    st.ed.target = Some(t);
    if loaded_rep {
        logs.push(format!(
            "    ↑ 载入的是**已替换的音频**（{}）；想改回看游戏原声，点「载入原音」。",
            pack::basename(&rep)
        ));
    } else {
        logs.push("    ↑ 载入的是**游戏原声**。".to_string());
    }
    let payload = ed_payload(&base, st);
    Ok(json!({"ok": true, "logs": logs, "payload": payload}))
}

#[tauri::command]
pub fn ed_clear_target() -> Value {
    let base = base_dir();
    let mut g = match lock_state(&base) {
        Ok(g) => g,
        Err(e) => return json!({"ok": false, "msg": e}),
    };
    let Some(st) = g.as_mut() else {
        return json!({"ok": false, "msg": "状态初始化失败"});
    };
    st.ed.target = None;
    log_only(&base, st, "已清除目标槽位。")
}

#[tauri::command]
pub fn ed_open_wav(paths: Vec<String>, gap_ms: f64) -> Result<Value, String> {
    let base = base_dir();
    let paths: Vec<String> = if paths.is_empty() {
        rfd::FileDialog::new()
            .set_title("打开音频（可多选，多选时自动按顺序拼接）")
            .add_filter("WAV 音频", &["wav"])
            .add_filter("所有文件", &["*"])
            .pick_files()
            .map(|v| v.into_iter().map(|p| wp(&p)).collect())
            .unwrap_or_default()
    } else {
        paths
    };
    let mut g = lock_state(&base)?;
    let st = g.as_mut().ok_or("状态初始化失败")?;
    if paths.is_empty() {
        let payload = ed_payload(&base, st);
        return Ok(json!({"ok": false, "cancelled": true, "payload": payload}));
    }
    let mut logs: Vec<String> = Vec::new();
    let first = match dsp::load(&paths[0], None) {
        Ok(b) => b,
        Err(e) => {
            let payload = ed_payload(&base, st);
            return Ok(json!({
                "ok": false, "logs": logs, "info": format!("载入失败:\n{e}"), "payload": payload
            }));
        }
    };
    let mut extra: Vec<Buffer> = Vec::new();
    for p in &paths[1..] {
        match dsp::load(p, None) {
            Ok(b) => extra.push(b),
            Err(e) => logs.push(format!("  跳过 {p}：{e}")),
        }
    }
    let mut buf = first;
    if !extra.is_empty() {
        let n_extra = extra.len();
        let mut all = vec![buf.copy()];
        all.extend(extra);
        match dsp::concat(&all, None, None, gap_ms) {
            Ok(out) => {
                buf = out;
                logs.push(format!("已按顺序拼接另外 {} 段", n_extra));
            }
            Err(e) => logs.push(format!("拼接失败，只载入第一段：{e}")),
        }
    }
    set_buf(&mut st.ed, buf, &mut logs);
    let payload = ed_payload(&base, st);
    Ok(json!({"ok": true, "logs": logs, "payload": payload}))
}

#[tauri::command]
pub fn ed_probe(paths: Vec<String>) -> Vec<Value> {
    let mut out = Vec::new();
    for p in paths {
        match dsp::load(&p, None) {
            Ok(b) => out.push(json!({
                "ok": true, "path": p, "name": b.name, "duration": b.duration(),
                "sr": b.sr, "channels": b.ch, "err": ""
            })),
            Err(e) => out.push(json!({
                "ok": false, "path": p, "name": pack::basename(&p), "duration": 0.0,
                "sr": 0, "channels": 0, "err": e
            })),
        }
    }
    out
}

#[tauri::command]
pub fn ed_save_as(path: Option<String>) -> Result<Value, String> {
    let base = base_dir();
    let mut g = lock_state(&base)?;
    let st = g.as_mut().ok_or("状态初始化失败")?;
    let Some(b) = st.ed.buf.as_ref() else {
        return Ok(info_only(&base, st, "没有可保存的音频。"));
    };
    let name_raw = if b.name.is_empty() { "edited".to_string() } else { b.name.clone() };
    let p = match path {
        Some(p) if !p.trim().is_empty() => p,
        _ => {
            let safe = safe_name(&name_raw);
            let picked = rfd::FileDialog::new()
                .set_title("保存为 WAV")
                .set_file_name(format!("{}.wav", safe))
                .add_filter("WAV 音频", &["wav"])
                .save_file();
            match picked {
                Some(p) => {
                    let mut pb = p;
                    if pb.extension().is_none() {
                        let mut s = pb.into_os_string();
                        s.push(".wav");
                        pb = std::path::PathBuf::from(s);
                    }
                    wp(&pb)
                }
                None => {
                    let payload = ed_payload(&base, st);
                    return Ok(json!({"ok": false, "cancelled": true, "payload": payload}));
                }
            }
        }
    };
    let info = b.info();
    match dsp::save(b, &p, None, None) {
        Ok(_) => {
            let logs = vec![format!("已保存 {}（{}）", p, info)];
            let payload = ed_payload(&base, st);
            Ok(json!({"ok": true, "logs": logs, "payload": payload, "path": p}))
        }
        Err(e) => {
            let payload = ed_payload(&base, st);
            Ok(json!({"ok": false, "info": format!("保存失败:\n{e}"), "payload": payload}))
        }
    }
}

#[tauri::command]
pub fn ed_play(sel_only: bool, sel: Option<Vec<i64>>) -> Result<Value, String> {
    let base = base_dir();
    let g = lock_state(&base)?;
    let Some(st) = g.as_ref() else {
        return Ok(json!({"ok": false, "info": "没有可播放的音频。"}));
    };
    let Some(b) = st.ed.buf.as_ref() else {
        return Ok(json!({"ok": false, "info": "没有可播放的音频。"}));
    };
    if b.frames() == 0 {
        return Ok(json!({"ok": false, "info": "没有可播放的音频。"}));
    }
    let mut logs: Vec<String> = Vec::new();
    let mut out: Buffer;
    if sel_only {
        let Some(s) = sel.filter(|s| s.len() >= 2) else {
            return Ok(json!({"ok": false, "info": "请先在波形上拖拽选出一段区间。"}));
        };
        let n = b.frames() as i64;
        let a = s[0].clamp(0, n);
        let c = s[1].clamp(a, n);
        out = dsp::trim(b, a, c)?;
    } else {
        out = b.copy();
    }
    if out.duration() > 60.0 {
        logs.push("（音频超过 60 秒，仅试听前 60 秒；可先选区再「播放选区」）".to_string());
        out = dsp::trim(&out, 0, (60.0 * out.sr as f64) as i64)?;
    }
    let bytes = out.to_wav_bytes();
    Ok(json!({"ok": true, "wav_b64": B64.encode(&bytes), "logs": logs}))
}

#[tauri::command]
pub fn ed_assign() -> Result<Value, String> {
    let base = base_dir();
    let mut g = lock_state(&base)?;
    let st = g.as_mut().ok_or("状态初始化失败")?;
    let Some(t) = st.ed.target.clone() else {
        return Ok(info_only(&base, st, NO_TARGET_MSG));
    };
    let Some(b) = st.ed.buf.as_ref() else {
        return Ok(info_only(&base, st, "当前没有可指定的音频。"));
    };
    if b.frames() == 0 {
        return Ok(info_only(&base, st, "当前没有可指定的音频。"));
    }
    let d = base.join(pack::EDIT_OUT_DIR);
    std::fs::create_dir_all(&d).map_err(|e| format!("写出替换音频失败:\n{e}"))?;
    let safe = safe_name(&t.name);
    let out = wp(&d.join(format!("{}.wav", safe)));
    let b_dur = b.duration();
    if let Err(e) = dsp::save(b, &out, None, None) {
        return Ok(info_only(&base, st, &format!("写出替换音频失败:\n{e}")));
    }
    let is_voice = t.src == "voice";
    if is_voice {
        st.reps.set_voice(&t.name, &out);
    } else {
        st.reps.set_sfx(&t.bundle, &t.name, &out);
    }
    pack::save_reps(&wp(&base), &st.reps);
    let mut logs: Vec<String> = Vec::new();
    logs.push(format!(
        "✔ 已指定替换{}：{} → {}",
        if is_voice { "语音" } else { "音频" },
        t.name,
        out
    ));
    if (b_dur - t.length).abs() > (0.25f64).max(t.length * 0.5) {
        logs.push(format!(
            "    ⚠ 时长 {:.2}s 与原本 {:.2}s 相差较大；若这是循环音（名称含 LOOP）可能影响循环衔接。",
            b_dur, t.length
        ));
    }
    logs.push(format!(
        "    下一步：切到「{}」页签 → 「① 生成 Mod 包」→「② 安装到游戏」。",
        if is_voice { "语音包" } else { "音效 / 特效" }
    ));
    let payload = ed_payload(&base, st);
    let vp = audio_cmds::voice_payload(&base, st);
    let sp = audio_cmds::sfx_payload(&base, st);
    Ok(json!({
        "ok": true, "logs": logs, "payload": payload, "voice": vp, "sfx": sp
    }))
}

fn special_op(base: &Path, st: &mut AudioState, op: &str, args: &Value) -> Result<Value, String> {
    match op {
        "format" => {
            let sr_t = args.get("sr").and_then(|v| v.as_str()).unwrap_or("原始").to_string();
            let ch_t = args.get("ch").and_then(|v| v.as_str()).unwrap_or("原始").to_string();
            let tgt_sr: Option<u32> = if sr_t == "原始" { None } else { sr_t.parse::<u32>().ok() };
            let tgt_ch: Option<usize> = match ch_t.as_str() {
                "单声道" => Some(1),
                "立体声" => Some(2),
                _ => None,
            };
            let Some(b) = st.ed.buf.as_ref() else {
                return Ok(info_only(base, st, "请先载入或编辑一段音频。"));
            };
            if tgt_sr.is_none() && tgt_ch.is_none() {
                return Ok(log_only(base, st, "格式未改变（两项都是「原始」）。"));
            }
            if tgt_sr.map(|s| s == b.sr).unwrap_or(true) && tgt_ch.map(|c| c == b.ch).unwrap_or(true) {
                return Ok(log_only(base, st, "当前格式已经是目标格式，无需转换。"));
            }
            let cur = st.ed.buf.take().unwrap();
            let res = (|| -> Result<Buffer, String> {
                let mut out = cur.copy();
                if let Some(sr) = tgt_sr {
                    if sr != out.sr {
                        out = dsp::resample(&out, sr);
                    }
                }
                if let Some(ch) = tgt_ch {
                    if ch != out.ch {
                        out = dsp::to_channels(&out, ch as i64);
                    }
                }
                Ok(out)
            })();
            let label = format!("格式转换 → {} / {}", sr_t, ch_t);
            finish_apply(base, st, &label, cur, res, Vec::new(), Vec::new())
        }
        "match_target" => {
            let Some(t) = st.ed.target.clone() else {
                return Ok(info_only(base, st, "还没有指定目标槽位。"));
            };
            if st.ed.buf.is_none() {
                return Ok(info_only(base, st, "请先载入音频。"));
            }
            let sr = t.freq;
            let ch = t.channels as i64;
            let sr_u = if sr > 0 { sr as u32 } else { 0 };
            let table_ok = FREQ_TABLE.contains(&sr_u);
            let table_str = format!(
                "[{}]",
                FREQ_TABLE.iter().map(|x| x.to_string()).collect::<Vec<_>>().join(", ")
            );
            let note = if table_ok {
                String::new()
            } else {
                format!(
                    "原采样率 {} 不在游戏支持的采样率表 {} 内，打包时会自动落到 44100，这里也按 44100 处理。",
                    sr, table_str
                )
            };
            let cur = st.ed.buf.take().unwrap();
            let target_sr = if table_ok { sr_u } else { 44100 };
            let res = (|| -> Result<Buffer, String> {
                let mut out = dsp::resample(&cur, target_sr);
                if out.ch as i64 != ch {
                    out = dsp::to_channels(&out, ch);
                }
                Ok(out)
            })();
            let label = format!("匹配目标格式 {} Hz / {} 声道", sr, ch);
            let post = if note.is_empty() { Vec::new() } else { vec![format!("    {}", note)] };
            finish_apply(base, st, &label, cur, res, Vec::new(), post)
        }
        "align_loudness" => {
            let Some(b) = st.ed.buf.as_ref() else {
                return Ok(info_only(base, st, "请先载入音频。"));
            };
            if b.frames() == 0 {
                return Ok(info_only(base, st, "请先载入音频。"));
            }
            if dsp::gated_rms_db(b) <= -900.0 {
                return Ok(info_only(base, st, "当前音频是静音，无法对齐响度。"));
            }
            let mut pre: Vec<String> = Vec::new();
            let mut ref_buf: Option<Buffer> = None;
            let mut ref_name = String::new();
            if let Some(t) = st.ed.target.clone() {
                match orig_wav(base, &t).and_then(|wav| dsp::load_bytes(&wav, &t.name)) {
                    Ok(rb) => {
                        ref_buf = Some(rb);
                        ref_name = t.name.clone();
                    }
                    Err(e) => pre.push(format!(
                        "    （读原音失败：{}，本次改用默认有效值对齐）",
                        e
                    )),
                }
            }
            if let Some(rb) = &ref_buf {
                if dsp::gated_rms_db(rb) <= -900.0 {
                    ref_buf = None;
                    ref_name.clear();
                }
            }
            let label = if ref_buf.is_some() {
                format!("对齐原音效响度（{}）", ref_name)
            } else {
                format!("对齐原音效响度（无目标，按 {:.1} dBFS）", dsp::REF_RMS_DB)
            };
            let cur = st.ed.buf.take().unwrap();
            let res = dsp::match_loudness(
                &cur,
                ref_buf.as_ref(),
                if ref_buf.is_some() { None } else { Some(dsp::REF_RMS_DB) },
                dsp::PEAK_CEIL_DB,
                36.0,
            )
            .map(|(out, _note)| out);
            finish_apply(base, st, &label, cur, res, pre, Vec::new())
        }
        _ => Err(format!("未知操作: {op}")),
    }
}

fn g4(x: f64) -> String {
    let s = format!("{:.4}", x);
    let s = s.trim_end_matches('0').trim_end_matches('.');
    if s.is_empty() || s == "-0" {
        "0".to_string()
    } else {
        s.to_string()
    }
}

#[tauri::command]
pub fn ed_op(op: String, args: Value) -> Result<Value, String> {
    let base = base_dir();
    let mut g = lock_state(&base)?;
    let st = g.as_mut().ok_or("状态初始化失败")?;

    if op == "undo" {
        if st.ed.undo.is_empty() {
            return Ok(log_only(&base, st, "没有可撤销的操作。"));
        }
        if let Some(c) = st.ed.buf.take() {
            st.ed.redo.push(c);
        }
        st.ed.buf = st.ed.undo.pop();
        let info = st.ed.buf.as_ref().map(|b| b.info()).unwrap_or_default();
        let payload = ed_payload(&base, st);
        return Ok(json!({"ok": true, "logs": [format!("↶ 撤销 → {}", info)], "payload": payload}));
    }
    if op == "redo" {
        if st.ed.redo.is_empty() {
            return Ok(log_only(&base, st, "没有可重做的操作。"));
        }
        if let Some(c) = st.ed.buf.take() {
            st.ed.undo.push(c);
            if st.ed.undo.len() > pack::EDIT_UNDO_MAX {
                st.ed.undo.remove(0);
            }
        }
        st.ed.buf = st.ed.redo.pop();
        let info = st.ed.buf.as_ref().map(|b| b.info()).unwrap_or_default();
        let payload = ed_payload(&base, st);
        return Ok(json!({"ok": true, "logs": [format!("↷ 重做 → {}", info)], "payload": payload}));
    }
    if op == "format" || op == "match_target" || op == "align_loudness" {
        return special_op(&base, st, &op, &args);
    }

    if st.ed.buf.is_none() {
        return Ok(info_only(&base, st, "请先载入或编辑一段音频。"));
    }
    let sel: Option<(i64, i64)> = args.get("sel").and_then(|v| v.as_array()).and_then(|a| {
        if a.len() >= 2 {
            Some((a[0].as_i64()?, a[1].as_i64()?))
        } else {
            None
        }
    });
    if matches!(op.as_str(), "trim_sel" | "del_sel" | "silence_sel") && sel.is_none() {
        return Ok(info_only(&base, st, "请先在波形上拖拽选出一段区间。"));
    }
    let fnum = |k: &str, d: f64| args.get(k).and_then(|v| v.as_f64()).unwrap_or(d);

    let cur = st.ed.buf.take().unwrap();
    let n = cur.frames() as i64;
    let selc = sel.map(|(a, c)| (a.clamp(0, n), c.clamp(a, n)));

    let (label, res): (String, Result<Buffer, String>) = match op.as_str() {
        "trim_sel" => {
            let (a, c) = selc.unwrap();
            ("裁剪到选区".to_string(), dsp::trim(&cur, a, c))
        }
        "del_sel" => {
            let (a, c) = selc.unwrap();
            ("删除选区".to_string(), dsp::delete_range(&cur, a, c))
        }
        "silence_sel" => {
            let (a, c) = selc.unwrap();
            ("选区置静音".to_string(), dsp::silence_range(&cur, a, c))
        }
        "fade_in" => {
            let ms = fnum("ms", 10.0);
            (format!("淡入 {:.0}ms", ms), Ok(dsp::fade_in(&cur, ms)))
        }
        "fade_out" => {
            let ms = fnum("ms", 10.0);
            (format!("淡出 {:.0}ms", ms), Ok(dsp::fade_out(&cur, ms)))
        }
        "declick" => {
            let ms = fnum("ms", 3.0);
            (format!("两端去咔哒 {:.0}ms", ms), Ok(dsp::declick(&cur, ms)))
        }
        "norm" => {
            let db = fnum("db", -1.0);
            (format!("归一化到 {:.1} dBFS", db), dsp::normalize(&cur, db))
        }
        "gain" => {
            let db = fnum("db", 3.0);
            (format!("增益 {:+.1} dB", db), Ok(dsp::gain(&cur, db)))
        }
        "rmdc" => ("去直流".to_string(), Ok(dsp::remove_dc(&cur))),
        "tsil" => {
            let th = fnum("db", -50.0);
            (format!("掐首尾静音({:.0} dB)", th), dsp::trim_silence(&cur, th, 5.0, 10.0))
        }
        "reverse" => ("反转".to_string(), Ok(dsp::reverse(&cur))),
        "speed" => {
            let f = fnum("factor", 1.0);
            (format!("变速 {}×", g4(f)), dsp::change_speed(&cur, f))
        }
        "pitch" => {
            let s = fnum("semi", 0.0);
            (format!("变调 {:+.1} 半音", s), dsp::change_pitch(&cur, s))
        }
        "stretch" => {
            let f = fnum("factor", 1.0);
            (format!("时间伸缩 {}×", g4(f)), dsp::time_stretch(&cur, f))
        }
        "loop" => {
            let ms = fnum("ms", 30.0);
            (format!("无缝循环(交叉 {:.0}ms)", ms), dsp::make_loop(&cur, ms))
        }
        other => return Err(format!("未知操作: {other}")),
    };
    finish_apply(&base, st, &label, cur, res, Vec::new(), Vec::new())
}

#[tauri::command]
pub fn ed_mix(paths: Vec<String>) -> Result<Value, String> {
    let base = base_dir();
    let mut g = lock_state(&base)?;
    let st = g.as_mut().ok_or("状态初始化失败")?;
    if st.ed.buf.is_none() {
        return Ok(info_only(&base, st, "请先载入一段音频。"));
    }
    let paths: Vec<String> = if paths.is_empty() {
        rfd::FileDialog::new()
            .set_title("选择要叠加进来的素材（可多选，各层同时发声）")
            .add_filter("WAV 音频", &["wav"])
            .add_filter("所有文件", &["*"])
            .pick_files()
            .map(|v| v.into_iter().map(|p| wp(&p)).collect())
            .unwrap_or_default()
    } else {
        paths
    };
    if paths.is_empty() {
        let payload = ed_payload(&base, st);
        return Ok(json!({"ok": false, "cancelled": true, "payload": payload}));
    }
    let mut extra: Vec<Buffer> = Vec::new();
    for p in &paths {
        match dsp::load(p, None) {
            Ok(b) => extra.push(b),
            Err(e) => {
                let payload = ed_payload(&base, st);
                return Ok(json!({
                    "ok": false, "info": format!("载入素材失败:\n{e}"), "payload": payload
                }));
            }
        }
    }
    let layers = extra.len() + 1;
    let cur = st.ed.buf.take().unwrap();
    let mut bufs = vec![cur.copy()];
    bufs.extend(extra);
    let res = dsp::mix(&bufs, None, None, None, true);
    let label = format!("混音叠加 {} 层", layers);
    finish_apply(&base, st, &label, cur, res, Vec::new(), Vec::new())
}

fn build_place(st: &AudioState, clips: &[Value], mode: &str) -> Result<Buffer, String> {
    if clips.is_empty() {
        return Err("时间轴上还没有素材。".to_string());
    }
    let mut cs: Vec<PlaceClip> = Vec::new();
    for v in clips {
        let path = v.get("path").and_then(|x| x.as_str()).unwrap_or("");
        let buf = if path.is_empty() || path == "__buf__" {
            st.ed.buf.as_ref().ok_or("当前音频已不存在")?.copy()
        } else {
            dsp::load(path, None)?
        };
        cs.push(PlaceClip {
            buf,
            start_ms: v.get("start_ms").and_then(|x| x.as_f64()).unwrap_or(0.0),
            track: v.get("track").and_then(|x| x.as_i64()).unwrap_or(0),
        });
    }
    let m = if mode.is_empty() { "crossfade" } else { mode };
    dsp::place(&cs, None, None, m, true)
}

#[tauri::command]
pub fn ed_place_audition(clips: Vec<Value>, mode: String) -> Result<Value, String> {
    let base = base_dir();
    let g = lock_state(&base)?;
    let Some(st) = g.as_ref() else {
        return Ok(json!({"ok": false, "info": "状态初始化失败"}));
    };
    if clips.is_empty() {
        return Ok(json!({"ok": false, "info": "时间轴上还没有素材。"}));
    }
    let mut logs: Vec<String> = Vec::new();
    let mut out = match build_place(st, &clips, &mode) {
        Ok(b) => b,
        Err(e) => return Ok(json!({"ok": false, "info": format!("生成失败:\n{e}")})),
    };
    if out.duration() > 60.0 {
        logs.push("（超过 60 秒，仅试听前 60 秒）".to_string());
        out = dsp::trim(&out, 0, (60.0 * out.sr as f64) as i64)?;
    }
    Ok(json!({"ok": true, "wav_b64": B64.encode(out.to_wav_bytes()), "logs": logs}))
}

#[tauri::command]
pub fn ed_place_apply(clips: Vec<Value>, mode: String) -> Result<Value, String> {
    let base = base_dir();
    let mut g = lock_state(&base)?;
    let st = g.as_mut().ok_or("状态初始化失败")?;
    if clips.is_empty() {
        return Ok(info_only(&base, st, "时间轴上还没有素材。"));
    }
    let n = clips.len();
    let out = match build_place(st, &clips, &mode) {
        Ok(b) => b,
        Err(e) => {
            let payload = ed_payload(&base, st);
            return Ok(json!({
                "ok": false, "logs": [format!("✘ 分轨拼接失败：{}", e)],
                "info": format!("拼接失败:\n{e}"), "payload": payload
            }));
        }
    };
    let out_name = out.name.clone();
    let out_info = out.info();
    if st.ed.buf.is_none() {
        let mut logs: Vec<String> = Vec::new();
        let mut ed_buf = out;
        let nm = if ed_buf.name.is_empty() { "未命名".to_string() } else { ed_buf.name.clone() };
        logs.push(format!("载入音频：{}（{}）", nm, ed_buf.info()));
        st.ed.undo.clear();
        st.ed.redo.clear();
        let (stat, warn) = report_note(&mut ed_buf, &mut logs);
        st.ed.buf = Some(ed_buf);
        logs.push(format!("✔ 分轨拼接：{} 段 → {}（{}）", n, out_name, out_info));
        let payload = ed_payload(&base, st);
        return Ok(json!({
            "ok": true, "logs": logs, "payload": payload, "stat": stat, "warn": warn
        }));
    }
    let cur = st.ed.buf.take().unwrap();
    let post = vec![format!("✔ 分轨拼接：{} 段 → {}（{}）", n, out_name, out_info)];
    let label = format!("分轨拼接 {} 段", n);
    finish_apply(&base, st, &label, cur, Ok(out), Vec::new(), post)
}
