use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};

use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine as _;
use serde_json::{json, Value};
use tauri::{AppHandle, Emitter};

use rainy_core::dsp::{self, Buffer};
use rainy_core::pack::{self, PackItem, RepTable};
use rainy_core::paths;
use rainy_core::voice::{self, VoicePack};
use rainy_core::{automatch, builtin, sfx};

use super::base_dir;

pub(crate) const LANG_FILES: [(&str, &str); 5] = [
    ("中文", "contentseparated_assets_voices_chinese.bundle"),
    ("英文", "contentseparated_assets_voices_english.bundle"),
    ("日文", "contentseparated_assets_voices_japanese.bundle"),
    ("俄文", "contentseparated_assets_voices_russian.bundle"),
    (
        "韩文",
        "contentseparated_assets_assets_addressables_content_voices_korean.asset.bundle",
    ),
];

#[derive(Clone)]
pub(crate) struct SfxSt {
    pub bundles: Vec<sfx::BundleInfo>,
    pub builtin: Vec<builtin::BuiltinFile>,
    pub scanned: bool,
    pub cache_aa: bool,
    pub cache_bi: bool,
    pub generated: Vec<String>,
    pub manifest: Option<Value>,
}

impl Default for SfxSt {
    fn default() -> Self {
        Self {
            bundles: Vec::new(),
            builtin: Vec::new(),
            scanned: false,
            cache_aa: false,
            cache_bi: false,
            generated: Vec::new(),
            manifest: None,
        }
    }
}

#[derive(Clone, Debug)]
pub(crate) struct EdTarget {
    pub src: String,
    pub bundle: String,
    pub name: String,
    pub freq: i32,
    pub channels: i32,
    pub length: f64,
    pub cat: String,
}

pub(crate) struct EdSt {
    pub buf: Option<Buffer>,
    pub undo: Vec<Buffer>,
    pub redo: Vec<Buffer>,
    pub target: Option<EdTarget>,
}

impl Default for EdSt {
    fn default() -> Self {
        Self { buf: None, undo: Vec::new(), redo: Vec::new(), target: None }
    }
}

pub(crate) struct AudioState {
    pub reps: RepTable,
    pub lang_idx: usize,
    pub pack: Option<Arc<VoicePack>>,
    pub voice_generated: Option<String>,
    pub sfx: SfxSt,
    pub ed: EdSt,
}

impl AudioState {
    fn new(base: &Path) -> Self {
        let lr = pack::load_reps(&wp(base));
        let cfg = pack::load_cfg(&wp(base));
        let lang = pack::cfg_get(&cfg, "lang")
            .and_then(|s| s.parse::<usize>().ok())
            .filter(|i| *i < LANG_FILES.len())
            .unwrap_or(0);
        Self {
            reps: lr.table,
            lang_idx: lang,
            pack: None,
            voice_generated: None,
            sfx: SfxSt::default(),
            ed: EdSt::default(),
        }
    }
}

static AUDIO: Mutex<Option<AudioState>> = Mutex::new(None);
static PACK_LRU: Mutex<Option<(String, Arc<VoicePack>)>> = Mutex::new(None);
static BIN_LRU: Mutex<Option<(String, Arc<builtin::BuiltinPack>)>> = Mutex::new(None);

pub(crate) fn wp(p: &Path) -> String {
    let s = p.to_string_lossy().into_owned();
    if cfg!(windows) {
        s.replace('/', "\\")
    } else {
        s
    }
}

pub(crate) fn human(mut n: f64) -> String {
    for u in ["B", "KB", "MB", "GB"] {
        if n < 1024.0 || u == "GB" {
            return if u == "B" {
                format!("{:.0} B", n)
            } else {
                format!("{:.1} {}", n, u)
            };
        }
        n /= 1024.0;
    }
    format!("{:.1} GB", n)
}

pub(crate) fn safe_name(s: &str) -> String {
    s.chars().map(|c| if "\\/:*?\"<>|".contains(c) { '_' } else { c }).collect()
}

pub(crate) fn short_bundle(fn_: &str) -> String {
    let mut s = fn_.strip_suffix(".bundle").unwrap_or(fn_).to_string();
    for p in [
        "contentseparated_assets_assets_addressables_content_",
        "contentseparated_assets_assets_content_",
        "contentseparated_assets_scriptableobjects_",
        "contentseparated_assets_assets_",
        "contentseparated_content_",
        "contentseparated_",
    ] {
        if let Some(rest) = s.strip_prefix(p) {
            s = rest.to_string();
            break;
        }
    }
    s
}

pub(crate) fn lock_state(base: &Path) -> Result<MutexGuard<'static, Option<AudioState>>, String> {
    let mut g = AUDIO.lock().map_err(|_| "状态锁异常".to_string())?;
    if g.is_none() {
        *g = Some(AudioState::new(base));
    }
    Ok(g)
}

pub(crate) fn game_dir_of(base: &Path) -> String {
    pack::cfg_get(&pack::load_cfg(&wp(base)), "game_dir")
        .unwrap_or("")
        .trim()
        .trim_matches('"')
        .to_string()
}

pub(crate) fn out_dir_cfg(base: &Path) -> String {
    let cfg = pack::load_cfg(&wp(base));
    let d = pack::cfg_get(&cfg, "out_dir")
        .unwrap_or("")
        .trim()
        .trim_matches('"')
        .to_string();
    if !d.is_empty() && Path::new(&d).is_dir() {
        d
    } else {
        wp(base)
    }
}

pub(crate) fn voice_out_dir(base: &Path) -> PathBuf {
    PathBuf::from(out_dir_cfg(base))
}

pub(crate) fn sfx_out_root(base: &Path) -> PathBuf {
    PathBuf::from(out_dir_cfg(base)).join(pack::SFX_OUT_DIR)
}

fn cfg_map(base: &Path) -> serde_json::Map<String, Value> {
    let mut m = serde_json::Map::new();
    for (k, v) in pack::load_cfg(&wp(base)) {
        m.insert(k, Value::String(v));
    }
    m
}

#[tauri::command]
pub fn app_meta() -> Value {
    let base = base_dir();
    let gd = game_dir_of(&base);
    let w64 = paths::ready(&gd).ok();
    json!({
        "title": pack::APP_TITLE,
        "ver": pack::APP_VER,
        "author": pack::APP_AUTHOR,
        "today": pack::local_date_compact(),
        "base": wp(&base),
        "w64": w64.as_ref().map(|w| wp(w)).unwrap_or_default(),
        "langs": LANG_FILES.iter().map(|(l, f)| json!({"label": l, "file": f})).collect::<Vec<_>>(),
        "cfg": cfg_map(&base),
        "out_dir": out_dir_cfg(&base),
        "sfx_out_root": wp(&sfx_out_root(&base)),
        "vpk_ext": pack::VPK_EXT,
        "spk_ext": pack::SPK_EXT,
    })
}

#[tauri::command]
pub fn cfg_get() -> Value {
    let base = base_dir();
    json!({ "game_dir": game_dir_of(&base), "out_dir": out_dir_cfg(&base), "cfg": cfg_map(&base), "sfx_out_root": wp(&sfx_out_root(&base)) })
}

#[tauri::command]
pub fn cfg_set(key: String, value: String) -> Value {
    let base = base_dir();
    let mut cfg = pack::load_cfg(&wp(&base));
    pack::cfg_set(&mut cfg, &key, &value);
    pack::save_cfg(&wp(&base), &cfg);
    json!({ "ok": true, "game_dir": game_dir_of(&base), "out_dir": out_dir_cfg(&base), "cfg": cfg_map(&base) })
}

#[tauri::command]
pub fn pick_folder(title: String) -> Option<String> {
    rfd::FileDialog::new().set_title(&title).pick_folder().map(|p| wp(&p))
}

fn with_filter(d: rfd::FileDialog, title: &str, exts: &[String]) -> rfd::FileDialog {
    let mut d = d.set_title(title);
    if !exts.is_empty() {
        let refs: Vec<&str> = exts.iter().map(|s| s.as_str()).collect();
        let label = if exts.len() == 1 && exts[0].eq_ignore_ascii_case("wav") {
            "WAV 音频"
        } else {
            "支持的文件"
        };
        d = d.add_filter(label, &refs);
    }
    d.add_filter("所有文件", &["*"])
}

#[tauri::command]
pub fn pick_file(title: String, exts: Vec<String>) -> Option<String> {
    with_filter(rfd::FileDialog::new(), &title, &exts).pick_file().map(|p| wp(&p))
}

#[tauri::command]
pub fn pick_files(title: String, exts: Vec<String>) -> Vec<String> {
    with_filter(rfd::FileDialog::new(), &title, &exts)
        .pick_files()
        .map(|v| v.into_iter().map(|p| wp(&p)).collect())
        .unwrap_or_default()
}

#[tauri::command]
pub fn save_file(title: String, name: String, ext: String) -> Option<String> {
    let mut d = rfd::FileDialog::new().set_title(&title).set_file_name(&name);
    if !ext.is_empty() {
        let e = ext.trim_start_matches('.');
        d = d.add_filter(format!("*.{e}"), &[e]).add_filter("所有文件", &["*"]);
    }
    let p = d.save_file()?;
    let mut p = p;
    if !ext.is_empty() && p.extension().is_none() {
        let mut s = p.into_os_string();
        s.push(".");
        s.push(ext.trim_start_matches('.'));
        p = PathBuf::from(s);
    }
    Some(wp(&p))
}

// --------------------------------------------------------------------------
// 语音包
// --------------------------------------------------------------------------

pub(crate) fn voice_payload(base: &Path, st: &AudioState) -> Value {
    let (label, file) = LANG_FILES[st.lang_idx];
    let gd = game_dir_of(base);
    let w64 = paths::ready(&gd).ok();
    let target = w64.as_ref().map(|w| wp(&w.join(file))).unwrap_or_default();
    let out = wp(&voice_out_dir(base));
    match &st.pack {
        None => json!({
            "loaded": false, "lang": st.lang_idx, "label": label, "file": file,
            "w64_ok": w64.is_some(), "target": target, "out_dir": out,
            "generated": st.voice_generated, "entries": [], "count": 0,
            "reps_total": st.reps.voice.len(), "pack_path": ""
        }),
        Some(pk) => {
            let entries: Vec<Value> = pk
                .entries
                .iter()
                .map(|e| {
                    let rep = st.reps.get_voice(&e.name).unwrap_or("");
                    json!({
                        "index": e.index,
                        "name": e.name,
                        "length": e.length,
                        "duration_text": format!("{:.2}s", e.length),
                        "channels": e.channels,
                        "freq": e.freq,
                        "codec": e.codec,
                        "rep": rep,
                        "rep_name": if rep.is_empty() { String::new() } else { pack::basename(rep) },
                    })
                })
                .collect();
            json!({
                "loaded": true, "lang": st.lang_idx, "label": label, "file": file,
                "pack_path": pk.path, "count": pk.entries.len(),
                "resource_size": pk.resource_size(),
                "resource_text": human(pk.resource_size() as f64),
                "entries": entries, "reps_total": st.reps.voice.len(),
                "w64_ok": w64.is_some(), "target": target, "out_dir": out,
                "generated": st.voice_generated
            })
        }
    }
}

#[tauri::command]
pub async fn voice_load(app: AppHandle, lang: Option<usize>) -> Result<Value, String> {
    let base = base_dir();
    let gd = game_dir_of(&base);
    let w64 = paths::ready(&gd).map_err(|_| "请先设置正确的游戏目录。".to_string())?;
    let idx = lang.filter(|i| *i < LANG_FILES.len()).unwrap_or_else(|| {
        let g = lock_state(&base).ok();
        g.and_then(|g| g.as_ref().map(|s| s.lang_idx)).unwrap_or(0)
    });
    let (label, file) = LANG_FILES[idx];
    let path = w64.join(file);
    if !path.is_file() {
        return Err(format!("找不到语音包文件:\n{}", wp(&path)));
    }
    let pstr = wp(&path);
    let app2 = app.clone();
    let t0 = std::time::Instant::now();
    let res = tauri::async_runtime::spawn_blocking(move || voice::load_voice_pack(&pstr))
        .await
        .map_err(|e| format!("任务失败: {e}"))?;
    let pk = res.map_err(|e| format!("{e}"))?;
    let mut g = lock_state(&base)?;
    let st = g.as_mut().ok_or("状态初始化失败")?;
    let mut logs = vec![format!("加载 {label} 语音包: {file}")];
    st.pack = Some(Arc::new(pk));
    st.lang_idx = idx;
    st.voice_generated = None;
    let mut cfg = pack::load_cfg(&wp(&base));
    pack::cfg_set(&mut cfg, "lang", &idx.to_string());
    pack::save_cfg(&wp(&base), &cfg);
    if !st.reps.voice.is_empty() {
        logs.push(format!(
            "　已保留 {} 条替换指定（按槽位名匹配，加载语音包不会清空）",
            st.reps.voice.len()
        ));
    }
    let pk = st.pack.as_ref().unwrap();
    logs.push(format!(
        "✔ {label} 语音包加载完成: {} 条语音, 资源 {}",
        pk.entries.len(),
        human(pk.resource_size() as f64)
    ));
    let _ = app2.emit("voice-progress", json!({"stage": "done", "pct": 100}));
    let payload = voice_payload(&base, st);
    Ok(json!({
        "ok": true, "logs": logs, "payload": payload,
        "stat": format!("{label} 语音包已加载"),
        "elapsed_ms": t0.elapsed().as_millis() as f64
    }))
}

#[tauri::command]
pub fn voice_preview(name: String) -> Result<Value, String> {
    let base = base_dir();
    let mut g = lock_state(&base)?;
    let st = g.as_mut().unwrap();
    let Some(pk) = st.pack.clone() else {
        return Ok(json!({"ok": false, "msg": "请先加载语音包。"}));
    };
    if let Some(rep) = st.reps.get_voice(&name).filter(|p| !p.is_empty()) {
        let bytes = std::fs::read(rep).map_err(|e| format!("导出试听失败:\n{e}"))?;
        return Ok(json!({
            "ok": true, "wav_b64": B64.encode(&bytes), "source": "rep",
            "log": format!("试听替换音频: {}", pack::basename(rep))
        }));
    }
    let Some(ent) = pk.entry_by_name(&name) else {
        return Ok(json!({"ok": false, "msg": format!("找不到语音条目：{name}")}));
    };
    match pk.decode_entry_wav(ent) {
        Ok(wav) => Ok(json!({
            "ok": true, "wav_b64": B64.encode(&wav), "source": "orig",
            "log": format!("试听原语音: {name}")
        })),
        Err(e) => Err(format!("导出试听失败:\n{e}")),
    }
}

#[tauri::command]
pub fn voice_pick_rep(names: Vec<String>) -> Result<Value, String> {
    if names.is_empty() {
        return Ok(json!({"ok": false, "msg": "请先在列表中选择要替换的语音（可多选）。"}));
    }
    let picked = with_filter(rfd::FileDialog::new(), "选择替换音频（16bit WAV）", &["wav".to_string()]).pick_file();
    let Some(p) = picked else {
        return Ok(json!({"ok": false, "cancelled": true}));
    };
    let pstr = wp(&p);
    let base = base_dir();
    let mut g = lock_state(&base)?;
    let st = g.as_mut().unwrap();
    for n in &names {
        st.reps.set_voice(n, &pstr);
    }
    pack::save_reps(&wp(&base), &st.reps);
    let logs = vec![format!(
        "为 {} 条语音指定替换音频: {}",
        names.len(),
        pack::basename(&pstr)
    )];
    let payload = voice_payload(&base, st);
    Ok(json!({"ok": true, "logs": logs, "payload": payload}))
}

fn walk_wavs(dir: &Path, out: &mut Vec<(String, String)>) {
    if let Ok(rd) = std::fs::read_dir(dir) {
        for e in rd.flatten() {
            let p = e.path();
            if p.is_dir() {
                walk_wavs(&p, out);
            } else if let Some(name) = p.file_name().map(|s| s.to_string_lossy().into_owned()) {
                if name.to_lowercase().ends_with(".wav") {
                    let stem = name[..name.len() - 4].to_string();
                    out.push((stem, wp(&p)));
                }
            }
        }
    }
}

#[tauri::command]
pub fn voice_batch() -> Result<Value, String> {
    let base = base_dir();
    let mut g = lock_state(&base)?;
    let st = g.as_mut().unwrap();
    if st.pack.is_none() {
        return Ok(json!({"ok": false, "msg": "请先加载语音包。"}));
    }
    let Some(d) = rfd::FileDialog::new()
        .set_title("选择存放替换音频的文件夹（按文件名匹配语音名）")
        .pick_folder()
    else {
        return Ok(json!({"ok": false, "cancelled": true}));
    };
    let pk = st.pack.clone().unwrap();
    let lower: Vec<(String, String)> = pk
        .entries
        .iter()
        .map(|e| (e.name.to_lowercase(), e.name.clone()))
        .collect();
    let mut found = Vec::new();
    walk_wavs(&d, &mut found);
    let mut hits: Vec<(String, String)> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    for (stem, path) in &found {
        let key = stem.to_lowercase();
        for (lk, name) in &lower {
            if *lk == key && seen.insert(name.clone()) {
                hits.push((name.clone(), path.clone()));
            }
        }
    }
    let keep = st.reps.voice.len();
    for (n, p) in &hits {
        st.reps.set_voice(n, p);
    }
    if !hits.is_empty() {
        pack::save_reps(&wp(&base), &st.reps);
    }
    let total = st.reps.voice.len();
    let mut logs = vec![format!(
        "批量匹配: 命中 {} 条（原有 {} 条，现共 {} 条）。",
        hits.len(),
        keep,
        total
    )];
    if !hits.is_empty() {
        let names: Vec<String> = hits.iter().take(6).map(|(n, _)| n.clone()).collect();
        logs.push(format!(
            "  例: {}{}",
            names.join(", "),
            if hits.len() > 6 { " …" } else { "" }
        ));
    } else {
        logs.push(
            "  未命中。请确认 wav 文件名与「语音名称」列完全一致（不含扩展名）。".to_string(),
        );
    }
    let payload = voice_payload(&base, st);
    Ok(json!({"ok": true, "logs": logs, "payload": payload}))
}

#[tauri::command]
pub fn voice_clear(names: Vec<String>, all: bool) -> Result<Value, String> {
    let base = base_dir();
    let mut g = lock_state(&base)?;
    let st = g.as_mut().unwrap();
    let mut logs = Vec::new();
    if all {
        let n = st.reps.voice.len();
        if n > 0 {
            st.reps.voice.clear();
            pack::save_reps(&wp(&base), &st.reps);
            logs.push(format!("已把全部 {} 条语音还原为游戏原声", n));
        }
    } else {
        let have: Vec<String> = names
            .iter()
            .filter(|n| st.reps.has_voice(n))
            .cloned()
            .collect();
        if have.is_empty() {
            return Ok(json!({
                "ok": false,
                "msg": format!("选中的 {} 条语音都还没有指定替换音频。", names.len())
            }));
        }
        for n in &have {
            st.reps.remove_voice(n);
        }
        pack::save_reps(&wp(&base), &st.reps);
        logs.push(format!(
            "已还原 {} 条语音为游戏原声（另有 {} 条本来就是原声）",
            have.len(),
            names.len() - have.len()
        ));
    }
    let payload = voice_payload(&base, st);
    Ok(json!({"ok": true, "logs": logs, "payload": payload}))
}

#[tauri::command]
pub async fn voice_generate(app: AppHandle) -> Result<Value, String> {
    let base = base_dir();
    let (pk, map, out, names) = {
        let mut g = lock_state(&base)?;
        let st = g.as_mut().unwrap();
        let Some(pk) = st.pack.clone() else {
            return Ok(json!({"ok": false, "msg": "请先加载语音包。"}));
        };
        if st.reps.voice.is_empty() {
            return Ok(json!({
                "ok": false,
                "msg": "还没有指定任何替换音频。\n\n请先选择语音条目并指定 WAV 文件。"
            }));
        }
        let mut map = HashMap::new();
        for (k, v) in &st.reps.voice {
            if !k.is_empty() && !v.is_empty() {
                map.insert(k.clone(), v.clone());
            }
        }
        let out = wp(&voice_out_dir(&base).join(pack::basename(&pk.path)));
        let mut names: Vec<String> = map.keys().cloned().collect();
        names.sort();
        (pk, map, out, names)
    };
    let n_rep = map.len();
    let out2 = out.clone();
    let app2 = app.clone();
    let t0 = std::time::Instant::now();
    let res = tauri::async_runtime::spawn_blocking(move || -> Result<(voice::BuildStats, voice::VerifyResult, Vec<String>), String> {
        let mut logs = vec![format!("开始生成：{} 条替换 → {}", n_rep, out2)];
        let app3 = app2.clone();
        let mut prog = |i: usize, n: usize, name: &str| {
            let _ = app3.emit(
                "voice-progress",
                json!({"stage": "generate", "i": i, "n": n, "name": name, "pct": (i * 100 / n.max(1)) as i64}),
            );
        };
        let stats = voice::build_voice_bundle(&pk, &map, &out2, true, Some(&mut prog))?;
        let ev = voice::verify_bundle(&out2, &names)?;
        logs.push(format!("✔ 生成完成: {}", out2));
        for r in &stats.replaced {
            logs.push(format!(
                "    {:<34} {:.2}s → {:.2}s  ({} Hz, {}ch)",
                r.name, r.old, r.new, r.freq, r.channels
            ));
        }
        for s in &stats.skipped {
            logs.push(format!("    ✘ 跳过 {} : {}", s.name, s.reason));
        }
        logs.push(format!(
            "    校验: 条目 {}, 偏移连续 {}, 末尾对齐 {}",
            ev.entries, ev.contiguous, ev.end_ok
        ));
        logs.push(format!(
            "新包大小 {}。下一步点「② 安装到游戏」。",
            human(stats.out_size as f64)
        ));
        let _ = app2.emit("voice-progress", json!({"stage": "done", "pct": 100}));
        Ok((stats, ev, logs))
    })
    .await
    .map_err(|e| format!("任务失败: {e}"))?;
    let (stats, _ev, logs) = res.map_err(|e| format!("生成失败:\n{e}"))?;
    let mut g = lock_state(&base)?;
    let st = g.as_mut().unwrap();
    st.voice_generated = Some(out.clone());
    let payload = voice_payload(&base, st);
    Ok(json!({
        "ok": true, "logs": logs, "payload": payload, "out": out,
        "stat": "生成完成", "out_size": stats.out_size, "replaced": stats.replaced.len(),
        "elapsed_ms": t0.elapsed().as_millis() as f64
    }))
}

#[tauri::command]
pub fn voice_install_do() -> Result<Value, String> {
    let base = base_dir();
    let mut g = lock_state(&base)?;
    let st = g.as_mut().unwrap();
    let gd = game_dir_of(&base);
    let w64 = paths::ready(&gd).map_err(|_| "请先设置游戏目录并加载语音包。".to_string())?;
    let Some(pk) = st.pack.clone() else {
        return Ok(json!({"ok": false, "msg": "请先设置游戏目录并加载语音包。"}));
    };
    let src = match &st.voice_generated {
        Some(s) if Path::new(s).is_file() => s.clone(),
        _ => {
            let o = wp(&voice_out_dir(&base).join(pack::basename(&pk.path)));
            if Path::new(&o).is_file() {
                o
            } else {
                return Ok(json!({"ok": false, "msg": "还没生成 Mod 包，请先点「① 生成 Mod 包」。"}));
            }
        }
    };
    let (label, fn_) = LANG_FILES[st.lang_idx];
    let target = w64.join(fn_);
    if !target.is_file() {
        return Err(format!(
            "游戏目录里找不到该语音包:\n{}\n\n请确认游戏目录与所选语言。",
            wp(&target)
        ));
    }
    let mut logs = Vec::new();
    let base_pack = pack::basename(&pk.path);
    if base_pack != fn_ {
        logs.push(format!(
            "注意: 当前加载的包名为 {}，安装时将按标准文件名 {} 写入。",
            base_pack, fn_
        ));
    }
    let bak_dir = w64.join(pack::BACKUP_DIR);
    std::fs::create_dir_all(&bak_dir).map_err(|e| format!("安装失败:\n{e}"))?;
    let bak = bak_dir.join(fn_);
    if !bak.is_file() {
        std::fs::copy(&target, &bak).map_err(|e| format!("安装失败:\n{e}"))?;
        logs.push(format!("已备份原文件 → {}", wp(&bak)));
    } else {
        logs.push(format!("备份已存在，保留最初版本: {}", wp(&bak)));
    }
    match std::fs::copy(&src, &target) {
        Ok(_) => {
            logs.push(format!("✔ 安装完成: {}", wp(&target)));
            logs.push("   启动游戏即可听到新语音。".to_string());
            logs.push("   想还原请点「还原备份」。".to_string());
            let payload = voice_payload(&base, st);
            Ok(json!({
                "ok": true, "logs": logs, "payload": payload, "label": label,
                "msg": "安装完成！\n\n启动游戏即可生效。\n如需还原，点击「还原备份」。"
            }))
        }
        Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => {
            Err("写入被拒绝。请确认游戏已完全退出（含启动器）。".to_string())
        }
        Err(e) => Err(format!("安装失败:\n{e}")),
    }
}

#[tauri::command]
pub fn voice_restore_plan() -> Result<Value, String> {
    let base = base_dir();
    let gd = game_dir_of(&base);
    let w64 = paths::ready(&gd).map_err(|_| "请先设置游戏目录。".to_string())?;
    let bak_dir = w64.join(pack::BACKUP_DIR);
    if !bak_dir.is_dir() {
        return Ok(json!({"ok": false, "info": "没有找到备份目录，无需还原。"}));
    }
    let mut files: Vec<String> = std::fs::read_dir(&bak_dir)
        .map_err(|e| e.to_string())?
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|f| f.ends_with(".bundle"))
        .collect();
    files.sort();
    if files.is_empty() {
        return Ok(json!({"ok": false, "info": "备份目录为空。"}));
    }
    let info = format!("从备份还原以下 {} 个文件？\n\n{}", files.len(), files.join("\n"));
    Ok(json!({"ok": true, "info": info, "files": files}))
}

#[tauri::command]
pub fn voice_restore_do() -> Result<Value, String> {
    let base = base_dir();
    let gd = game_dir_of(&base);
    let w64 = paths::ready(&gd).map_err(|_| "请先设置游戏目录。".to_string())?;
    let bak_dir = w64.join(pack::BACKUP_DIR);
    if !bak_dir.is_dir() {
        return Ok(json!({"ok": false, "msg": "没有找到备份目录，无需还原。"}));
    }
    let mut files: Vec<String> = std::fs::read_dir(&bak_dir)
        .map_err(|e| e.to_string())?
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|f| f.ends_with(".bundle"))
        .collect();
    files.sort();
    if files.is_empty() {
        return Ok(json!({"ok": false, "msg": "备份目录为空。"}));
    }
    let mut ok = 0usize;
    let mut logs = Vec::new();
    for f in &files {
        match std::fs::copy(bak_dir.join(f), w64.join(f)) {
            Ok(_) => {
                ok += 1;
                logs.push(format!("已还原: {f}"));
            }
            Err(e) => logs.push(format!("还原失败 {f}: {e}")),
        }
    }
    let mut g = lock_state(&base)?;
    let st = g.as_mut().unwrap();
    let payload = voice_payload(&base, st);
    Ok(json!({"ok": true, "logs": logs, "payload": payload, "msg": format!("已还原 {ok} 个文件。")}))
}

#[tauri::command]
pub fn voice_export(names: Vec<String>) -> Result<Value, String> {
    if names.is_empty() {
        return Ok(json!({"ok": false, "msg": "请先选择要导出的语音。"}));
    }
    let base = base_dir();
    let mut g = lock_state(&base)?;
    let st = g.as_mut().unwrap();
    let Some(pk) = st.pack.clone() else {
        return Ok(json!({"ok": false, "msg": "请先加载语音包。"}));
    };
    let Some(d) = rfd::FileDialog::new().set_title("选择导出目录").pick_folder() else {
        return Ok(json!({"ok": false, "cancelled": true}));
    };
    let mut ok = 0usize;
    for n in &names {
        let Some(e) = pk.entry_by_name(n) else { continue };
        match pk.decode_entry_wav(e) {
            Ok(wav) => {
                if std::fs::write(d.join(format!("{n}.wav")), wav).is_ok() {
                    ok += 1;
                }
            }
            Err(_) => {}
        }
    }
    let logs = vec![format!("已导出 {} 条语音到 {}", ok, wp(&d))];
    Ok(json!({"ok": true, "logs": logs, "n": ok}))
}

struct LoudJob {
    label: String,
    orig: Option<Buffer>,
    rep: String,
    out: String,
}

fn align_loud_batch(jobs: &[LoudJob], title: &str) -> (Vec<bool>, Vec<String>) {
    let mut flags = Vec::new();
    let mut logs = Vec::new();
    let mut good = 0usize;
    for j in jobs {
        let r: Result<(f64, f64, f64, bool), String> = (|| {
            let cur = dsp::load(&j.rep, Some(&j.label)).map_err(|e| format!("读不出替换音频：{e}"))?;
            let (out, note) = match &j.orig {
                Some(orig) => dsp::match_loudness(&cur, Some(orig), None, dsp::PEAK_CEIL_DB, 36.0)
                    .map_err(|e| format!("对齐失败：{e}"))?,
                None => dsp::match_loudness(&cur, None, Some(dsp::REF_RMS_DB), dsp::PEAK_CEIL_DB, 36.0)
                    .map_err(|e| format!("对齐失败：{e}"))?,
            };
            dsp::save(&out, &j.out, None, None).map_err(|e| format!("写出失败：{e}"))?;
            let f = |k: &str| note.get(k).and_then(|v| v.as_f64()).unwrap_or(0.0);
            Ok((
                f("gain_db"),
                f("src_db"),
                f("ref_db"),
                note.get("limited").and_then(|v| v.as_bool()).unwrap_or(false),
            ))
        })();
        match r {
            Ok((g, s, t, lim)) => {
                good += 1;
                flags.push(true);
                logs.push(format!(
                    "  ✔ {:<40} {:+.2} dB   有效值 {:.1} → {:.1} dBFS{}",
                    j.label,
                    g,
                    s,
                    t,
                    if lim { "（受限：峰值已到顶，没能完全对齐）" } else { "" }
                ));
            }
            Err(e) => {
                flags.push(false);
                logs.push(format!("  ✘ {} —— {}", j.label, e));
            }
        }
    }
    logs.insert(0, format!("── {}：成功 {} / {} 条 ──", title, good, jobs.len()));
    if good < jobs.len() {
        logs.push("    失败项多为素材本身读不出或整段静音；修好文件后可再点一次。".to_string());
    }
    (flags, logs)
}

fn loud_out_path(base: &Path, tag: &str, name: &str, rep: &str, i: usize) -> String {
    let d = base.join(pack::EDIT_OUT_DIR).join(pack::EDIT_LOUD_SUB);
    let _ = std::fs::create_dir_all(&d);
    if !rep.is_empty() {
        if let Some(parent) = Path::new(rep).parent() {
            let a = parent.to_string_lossy().replace('/', "\\").to_lowercase();
            let b = d.to_string_lossy().replace('/', "\\").to_lowercase();
            if a == b {
                return rep.to_string();
            }
        }
    }
    let safe: String = safe_name(name).chars().take(80).collect();
    wp(&d.join(format!("{:02}_{}_{}.wav", i + 1, tag, safe)))
}

#[tauri::command]
pub fn voice_align(names: Vec<String>) -> Result<Value, String> {
    if names.is_empty() {
        return Ok(json!({"ok": false, "msg": "请先在语音列表里选中要处理的语音（可多选）。"}));
    }
    let base = base_dir();
    let mut g = lock_state(&base)?;
    let st = g.as_mut().unwrap();
    let Some(pk) = st.pack.clone() else {
        return Ok(json!({"ok": false, "msg": "请先加载语音包。"}));
    };
    let have: Vec<String> = names
        .iter()
        .filter(|n| st.reps.get_voice(n).map(|p| !p.is_empty()).unwrap_or(false))
        .cloned()
        .collect();
    if have.is_empty() {
        return Ok(json!({
            "ok": false,
            "msg": format!(
                "选中的 {} 条语音都还没有指定替换音频。\n\n响度对齐是「把你要换进去的音频调成原声那么响」，所以请先用「指定替换音频…」或「按文件夹批量匹配…」选好素材，再来点这里。",
                names.len()
            )
        }));
    }
    let tag = LANG_FILES[st.lang_idx].0;
    let mut logs = vec![format!("语音响度对齐：{} 条", have.len())];
    let mut jobs = Vec::new();
    for (i, name) in have.iter().enumerate() {
        let rep = st.reps.get_voice(name).unwrap_or("").to_string();
        let orig = pk
            .entry_by_name(name)
            .and_then(|e| pk.decode_entry_wav(e).ok())
            .and_then(|wav| dsp::load_bytes(&wav, name).ok());
        if orig.is_none() {
            logs.push(format!(
                "    （{} 原声读不到，改用典型有效值 {:.1} dBFS 作目标）",
                name,
                dsp::REF_RMS_DB
            ));
        }
        jobs.push(LoudJob {
            label: name.clone(),
            orig,
            rep: rep.clone(),
            out: loud_out_path(&base, tag, name, &rep, i),
        });
    }
    let (flags, alogs) = align_loud_batch(&jobs, "语音响度对齐");
    logs.extend(alogs);
    for (ok, j) in flags.iter().zip(jobs.iter()) {
        if *ok {
            st.reps.set_voice(&j.label, &j.out);
        }
    }
    pack::save_reps(&wp(&base), &st.reps);
    logs.push("    下一步：切到「① 生成 Mod 包」→「② 安装到游戏」。".to_string());
    let payload = voice_payload(&base, st);
    Ok(json!({"ok": true, "logs": logs, "payload": payload}))
}

#[tauri::command]
pub fn voice_pack_export(path: String, sel: Option<Vec<String>>) -> Result<Value, String> {
    let base = base_dir();
    let mut g = lock_state(&base)?;
    let st = g.as_mut().unwrap();
    let Some(pk) = st.pack.clone() else {
        return Ok(json!({"ok": false, "cancelled": true, "msg": "请先加载语音包（左侧选语言 → 载入）。"}));
    };
    let mut logs: Vec<String> = Vec::new();
    let mut todo: Vec<(String, Option<String>)> = Vec::new();
    match &sel {
        Some(names) => {
            for n in names {
                let rep = st
                    .reps
                    .get_voice(n)
                    .filter(|p| !p.is_empty() && Path::new(p).is_file())
                    .map(|s| s.to_string());
                todo.push((n.clone(), rep));
            }
        }
        None => {
            let mut valid: Vec<(String, String)> = st
                .reps
                .voice
                .iter()
                .filter(|(n, p)| !n.is_empty() && !p.is_empty() && Path::new(p).is_file())
                .cloned()
                .collect();
            valid.sort_by(|a, b| a.0.cmp(&b.0));
            for (n, p) in valid {
                todo.push((n, Some(p)));
            }
        }
    }
    if todo.is_empty() {
        return Ok(json!({"ok": false, "cancelled": true, "n": 0, "msg": "没有内容可以导出。"}));
    }
    let mut items: Vec<PackItem> = Vec::new();
    for (name, rep) in &todo {
        let r: Result<PackItem, String> = (|| match rep {
            Some(p) => {
                let buf = dsp::load(p, Some(name))?;
                Ok(PackItem::from_buffer(name, "", &buf, "replace"))
            }
            None => {
                let ent = pk.entry_by_name(name).ok_or_else(|| "找不到该语音槽位".to_string())?;
                let wav = pk.decode_entry_wav(ent)?;
                let buf = dsp::load_bytes(&wav, name)?;
                Ok(PackItem::from_buffer(name, "", &buf, "original"))
            }
        })();
        match r {
            Ok(it) => items.push(it),
            Err(e) => logs.push(format!("  导出跳过 {name}：{e}")),
        }
    }
    if items.is_empty() {
        return Ok(json!({"ok": false, "cancelled": true, "n": 0, "logs": logs, "msg": "导出语音包失败:\n所有素材都无法读取"}));
    }
    let tag = LANG_FILES[st.lang_idx].0;
    let bname = pack::basename(&pk.path);
    let stem = pack::path_stem(&path);
    let mut log2 = |m: &str| logs.push(m.to_string());
    let n = match pack::voice_pack_export(&path, &stem, pack::APP_AUTHOR, tag, &bname, &items, &mut log2) {
        Ok(n) => n,
        Err(e) => return Ok(json!({"ok": false, "cancelled": true, "n": 0, "logs": logs, "msg": format!("导出语音包失败:\n{e}")})),
    };
    if n == 0 {
        return Ok(json!({"ok": false, "cancelled": true, "n": 0, "logs": logs, "msg": "导出语音包失败:\n所有素材都无法读取"}));
    }
    let mb = std::fs::metadata(&path).map(|m| m.len() as f64 / 1048576.0).unwrap_or(0.0);
    logs.push(format!("✔ 已导出语音包：{}（{} 条，{:.1} MB）", path, n, mb));
    let msg = format!("已导出 {n} 条语音到：\n{path}\n\n把这个文件发给其他玩家，让他们点「导入语音包…」即可使用。");
    let payload = voice_payload(&base, st);
    Ok(json!({"ok": true, "n": n, "logs": logs, "msg": msg, "stat": "语音包导出完成", "payload": payload}))
}

fn manifest_names(man: &Value) -> Vec<(String, String)> {
    let mut out = Vec::new();
    if let Some(arr) = man.get("entries").and_then(|v| v.as_array()) {
        for e in arr {
            let n = e.get("name").and_then(|v| v.as_str()).unwrap_or("").to_string();
            let b = e.get("bundle").and_then(|v| v.as_str()).unwrap_or("").to_string();
            if !n.is_empty() {
                out.push((b, n));
            }
        }
    }
    out
}

fn dup_text(dup: &[String], kind: &str) -> String {
    format!(
        "其中 {} 条你本地**已经指定过**替换音频：\n\n{}{}\n\n点「是」= 用{}里的覆盖；点「否」= 保留你本地已有的、只补新的。",
        dup.len(),
        dup.iter().take(8).cloned().collect::<Vec<_>>().join("、"),
        if dup.len() > 8 { " …" } else { "" },
        kind
    )
}

#[tauri::command]
pub fn voice_pack_import_plan(path: String) -> Value {
    let text = match pack::read_manifest(&path) {
        Ok(m) => m,
        Err(e) => {
            return json!({"ok": false, "err": format!("这不是有效的语音包文件：\n{e}\n\n{path}")});
        }
    };
    let fmt = text.get("format").and_then(|v| v.as_str()).unwrap_or("");
    if !fmt.starts_with("MW-VOICE-PACK/") {
        return json!({
            "ok": false,
            "err": format!(
                "导入语音包失败：\n格式标识不认识：{}\n\n{}",
                pack::py_repr(text.get("format").unwrap_or(&Value::Null)),
                path
            )
        });
    }
    let pname = text
        .get("name")
        .and_then(|v| v.as_str())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    let disp = pname.unwrap_or_else(|| pack::path_stem(&path));
    let author = text.get("author").and_then(|v| v.as_str()).unwrap_or("").to_string();
    let names = manifest_names(&text);
    let base = base_dir();
    let mut dup: Vec<String> = Vec::new();
    if let Ok(mut g) = lock_state(&base) {
        if let Some(st) = g.as_mut() {
            for (_, n) in &names {
                if st.reps.has_voice(n) {
                    dup.push(n.clone());
                }
            }
        }
    }
    let bn = pack::basename(&path);
    let confirm = format!(
        "导入语音包：\n{bn}\n\n· 音频会解到 {}\\\n· 若某个槽位你**已经指定过**素材，会问你是否覆盖\n· 不会改动游戏文件，之后仍需「① 生成 Mod 包」→「② 安装到游戏」\n\n继续？",
        pack::VPK_SUB
    );
    json!({
        "ok": true, "path": path, "display": disp, "author": author, "count": names.len(),
        "confirm": confirm, "dup": dup, "dup_text": if dup.is_empty() { String::new() } else { dup_text(&dup, "语音包") }
    })
}

#[tauri::command]
pub fn voice_pack_import_exec(path: String, overwrite: bool) -> Result<Value, String> {
    let base = base_dir();
    let mut g = lock_state(&base)?;
    let st = g.as_mut().unwrap();
    let existing = st.reps.voice_keys();
    match pack::voice_pack_import(&path, &wp(&base), &existing, overwrite) {
        Ok(res) => {
            for (k, v) in &res.updates {
                st.reps.set_voice(k, v);
            }
            pack::save_reps(&wp(&base), &st.reps);
            let logs = vec![format!("✔ {}", res.info)];
            let msg = format!("{}\n\n下一步：切到「① 生成 Mod 包」→「② 安装到游戏」。", res.info);
            let payload = voice_payload(&base, st);
            Ok(json!({"ok": true, "logs": logs, "msg": msg, "written": res.written, "payload": payload}))
        }
        Err(e) => {
            let logs = vec!["✘ 导入未写入任何条目。".to_string()];
            Ok(json!({"ok": false, "logs": logs, "msg": format!("导入语音包失败：\n{e}\n\n{path}")}))
        }
    }
}

// --------------------------------------------------------------------------
// 音效 / 特效
// --------------------------------------------------------------------------

pub(crate) fn get_aa_pack(path: &str) -> Result<Arc<VoicePack>, String> {
    let mut g = PACK_LRU.lock().map_err(|_| "缓存锁异常".to_string())?;
    if let Some((k, p)) = g.as_ref() {
        if k == path {
            return Ok(p.clone());
        }
    }
    let pk = Arc::new(voice::load_voice_pack(path)?);
    *g = Some((path.to_string(), pk.clone()));
    Ok(pk)
}

fn get_builtin_pack(assets_path: &str, data_dir: &str) -> Result<Arc<builtin::BuiltinPack>, String> {
    let mut g = BIN_LRU.lock().map_err(|_| "缓存锁异常".to_string())?;
    if let Some((k, p)) = g.as_ref() {
        if k == assets_path {
            return Ok(p.clone());
        }
    }
    let pk = Arc::new(builtin::load_builtin_pack(assets_path, data_dir)?);
    *g = Some((assets_path.to_string(), pk.clone()));
    Ok(pk)
}

pub(crate) fn decode_sfx_wav(gd: &str, file: &str, name: &str) -> Result<Vec<u8>, String> {
    if file.to_lowercase().ends_with(".assets") {
        let dd = builtin::data_dir_of(gd);
        let p = Path::new(&dd).join(file);
        let pk = get_builtin_pack(&wp(&p), &dd)?;
        let e = pk
            .entries
            .iter()
            .find(|e| e.name == name)
            .ok_or_else(|| format!("内置资源 {file} 里找不到条目：{name}"))?;
        pk.decode_entry_wav(e)
    } else {
        let w64 = sfx::w64_of(gd).ok_or_else(|| "找不到音频目录".to_string())?;
        let p = Path::new(&w64).join(file);
        let pk = get_aa_pack(&wp(&p))?;
        let e = pk
            .entry_by_name(name)
            .ok_or_else(|| format!("音频包 {file} 里找不到条目：{name}"))?;
        pk.decode_entry_wav(e)
    }
}

pub(crate) fn sfx_payload(base: &Path, st: &AudioState) -> Value {
    let mut by_cat: BTreeMap<String, [usize; 2]> = BTreeMap::new();
    let mut rows: Vec<Value> = Vec::new();
    let mut aa_clips = 0usize;
    let mut aa_size = 0u64;
    for b in &st.sfx.bundles {
        let type_text = if b.pack_type == "leaf" {
            "独立包".to_string()
        } else {
            format!("预设包({}条)", b.clips.len())
        };
        let e = by_cat.entry(b.category.clone()).or_insert([0, 0]);
        e[0] += b.clips.len();
        e[1] += 1;
        aa_clips += b.clips.len();
        aa_size += b.size;
        for c in &b.clips {
            let rep = st.reps.get_sfx(&b.file, &c.name).unwrap_or("");
            rows.push(json!({
                "i": rows.len(), "file": b.file, "short": short_bundle(&b.file),
                "name": c.name, "dur_text": format!("{:.2}s", c.length), "channels": c.channels,
                "freq_text": format!("{} Hz", c.freq), "codec": c.codec, "category": b.category,
                "type_text": type_text, "is_builtin": b.file.to_lowercase().ends_with(".assets"),
                "rep": rep, "rep_name": if rep.is_empty() { String::new() } else { pack::basename(rep) },
            }));
        }
    }
    let mut bi_clips = 0usize;
    let mut bi_seen: HashSet<String> = HashSet::new();
    let mut bi_size = 0u64;
    for b in &st.sfx.builtin {
        let e = by_cat.entry(b.category.clone()).or_insert([0, 0]);
        e[0] += b.clips.len();
        e[1] += 1;
        bi_clips += b.clips.len();
        if bi_seen.insert(b.file.clone()) {
            bi_size += b.size;
        }
        for c in &b.clips {
            let rep = st.reps.get_sfx(&b.file, &c.name).unwrap_or("");
            rows.push(json!({
                "i": rows.len(), "file": b.file, "short": short_bundle(&b.file),
                "name": c.name, "dur_text": format!("{:.2}s", c.length), "channels": c.channels,
                "freq_text": format!("{} Hz", c.freq), "codec": c.codec, "category": b.category,
                "type_text": "内置资源", "is_builtin": true,
                "rep": rep, "rep_name": if rep.is_empty() { String::new() } else { pack::basename(rep) },
            }));
        }
    }
    let known: Vec<&str> = sfx::CATEGORIES.iter().map(|c| c.0).collect();
    let mut cats = vec!["全部".to_string()];
    for c in &known {
        if by_cat.contains_key(*c) {
            cats.push(c.to_string());
        }
    }
    let mut extra: Vec<String> = by_cat
        .keys()
        .filter(|k| !known.contains(&k.as_str()))
        .cloned()
        .collect();
    extra.sort();
    cats.extend(extra);
    let n_files = st.sfx.bundles.len() + st.sfx.builtin.len();
    let n_clips = aa_clips + bi_clips;
    let n_size = aa_size + bi_size;
    let manifest_n = st
        .sfx
        .manifest
        .as_ref()
        .and_then(|m| m.get("items").and_then(|v| v.as_array()).map(|a| a.len()))
        .unwrap_or(0);
    json!({
        "scanned": st.sfx.scanned,
        "cats": cats,
        "rows": rows,
        "stats": {
            "files": n_files, "clips": n_clips, "size": n_size,
            "text": format!("{} 个来源 / {} 条音频 / {:.1} MB{}", n_files, n_clips, n_size as f64 / 1048576.0,
                if st.sfx.cache_aa && st.sfx.cache_bi { "（缓存）" } else { "（已重扫）" }),
            "aa_bundles": st.sfx.bundles.len(), "aa_clips": aa_clips,
            "bi_files": st.sfx.builtin.len(), "bi_clips": bi_clips,
            "by_cat": by_cat.iter().map(|(k, v)| json!({"cat": k, "clips": v[0], "files": v[1]})).collect::<Vec<_>>(),
        },
        "reps_count": st.reps.sfx.len(),
        "out_root": wp(&sfx_out_root(base)),
        "generated": st.sfx.generated,
        "manifest_items": manifest_n,
    })
}

#[tauri::command]
pub async fn sfx_scan(app: AppHandle, force: bool) -> Result<Value, String> {
    let base = base_dir();
    let gd = game_dir_of(&base);
    if gd.is_empty() {
        return Ok(json!({"ok": false, "msg": "请先设置正确的游戏目录。"}));
    }
    if sfx::w64_of(&gd).is_none() {
        return Ok(json!({
            "ok": false,
            "msg": format!("该目录下找不到 {}，请确认选择的是游戏根目录。", sfx::W64_REL)
        }));
    }
    let base_s = wp(&base);
    let gd2 = gd.clone();
    let app2 = app.clone();
    let t0 = std::time::Instant::now();
    let res = tauri::async_runtime::spawn_blocking(move || -> Result<(Vec<sfx::BundleInfo>, Vec<builtin::BuiltinFile>, bool, bool, Vec<String>), String> {
        let mut logs: Vec<String> = Vec::new();
        let cache_aa = !force && sfx::load_cache(&base_s, &gd2).is_some();
        let app3 = app2.clone();
        let mut prog = |i: usize, n: usize, name: &str| {
            let _ = app3.emit(
                "sfx-progress",
                json!({"stage": "scan", "i": i, "n": n, "name": pack::basename(name), "pct": (i * 100 / n.max(1)) as i64}),
            );
        };
        let aa = sfx::get_catalog(&base_s, &gd2, force, Some(&mut prog))?;
        let cache_bi = !force && builtin::load_cache(&base_s, &gd2).is_some();
        let app4 = app2.clone();
        let mut bprog = |i: usize, n: usize, name: &str| {
            let _ = app4.emit(
                "sfx-progress",
                json!({"stage": "builtin", "i": i, "n": n, "name": name, "pct": (i * 100 / n.max(1)) as i64}),
            );
        };
        let bi = match builtin::get_catalog(&base_s, &gd2, force, Some(&mut bprog)) {
            Ok(v) => v,
            Err(e) => {
                logs.push(format!("  内置资源扫描跳过：{e}"));
                Vec::new()
            }
        };
        let _ = app2.emit("sfx-progress", json!({"stage": "done", "pct": 100}));
        Ok((aa, bi, cache_aa, cache_bi, logs))
    })
    .await
    .map_err(|e| format!("任务失败: {e}"))?;
    let (aa, bi, cache_aa, cache_bi, mut logs) = res.map_err(|e| format!("{e}"))?;
    let mut g = lock_state(&base)?;
    let st = g.as_mut().unwrap();
    st.sfx.bundles = aa;
    st.sfx.builtin = bi;
    st.sfx.scanned = true;
    st.sfx.cache_aa = cache_aa;
    st.sfx.cache_bi = cache_bi;
    let payload = sfx_payload(&base, st);
    let stats = payload.get("stats").cloned().unwrap_or(Value::Null);
    let nf = stats.get("files").and_then(|v| v.as_u64()).unwrap_or(0);
    let nc = stats.get("clips").and_then(|v| v.as_u64()).unwrap_or(0);
    let aa_b = stats.get("aa_bundles").and_then(|v| v.as_u64()).unwrap_or(0);
    let bi_f = stats.get("bi_files").and_then(|v| v.as_u64()).unwrap_or(0);
    let bi_c = stats.get("bi_clips").and_then(|v| v.as_u64()).unwrap_or(0);
    logs.push(format!(
        "✔ 音效库: {} 个来源，{} 条音频（Addressables {} 包 / 内置资源 {} 文件）{}",
        nf,
        nc,
        aa_b,
        bi_f,
        if cache_aa && cache_bi { "，来自缓存" } else { "，已重新扫描" }
    ));
    if bi_c > 0 {
        let mut bic: Vec<(String, u64)> = Vec::new();
        for b in &st.sfx.builtin {
            if let Some(e) = bic.iter_mut().find(|x| x.0 == b.category) {
                e.1 += b.clips.len() as u64;
            } else {
                bic.push((b.category.clone(), b.clips.len() as u64));
            }
        }
        bic.sort_by(|a, b| b.1.cmp(&a.1));
        logs.push(format!(
            "   内置资源: {} 条（{}）",
            bi_c,
            bic.iter().map(|(c, n)| format!("{} {}", c, n)).collect::<Vec<_>>().join("、")
        ));
    }
    if let Some(arr) = stats.get("by_cat").and_then(|v| v.as_array()) {
        let mut v: Vec<(String, u64)> = arr
            .iter()
            .map(|x| {
                (
                    x.get("cat").and_then(|c| c.as_str()).unwrap_or("").to_string(),
                    x.get("clips").and_then(|c| c.as_u64()).unwrap_or(0),
                )
            })
            .collect();
        v.sort_by(|a, b| b.1.cmp(&a.1));
        logs.push(format!(
            "   类别: {}",
            v.iter().map(|(c, n)| format!("{} {}", c, n)).collect::<Vec<_>>().join("、")
        ));
    }
    Ok(json!({
        "ok": true, "logs": logs, "payload": payload, "stat": "音效库就绪",
        "elapsed_ms": t0.elapsed().as_millis() as f64
    }))
}

fn key_list(keys: &[Vec<String>]) -> Vec<(String, String)> {
    keys.iter()
        .filter(|k| k.len() >= 2)
        .map(|k| (k[0].clone(), k[1].clone()))
        .collect()
}

#[tauri::command]
pub fn sfx_preview(file: String, name: String) -> Result<Value, String> {
    let base = base_dir();
    let gd = game_dir_of(&base);
    let mut g = lock_state(&base)?;
    let st = g.as_mut().unwrap();
    if let Some(rep) = st.reps.get_sfx(&file, &name).filter(|p| !p.is_empty()) {
        let bytes = std::fs::read(rep).map_err(|e| format!("读取替换音频失败:\n{e}"))?;
        return Ok(json!({
            "ok": true, "wav_b64": B64.encode(&bytes), "source": "rep",
            "log": format!("试听替换音频: {}", pack::basename(rep))
        }));
    }
    match decode_sfx_wav(&gd, &file, &name) {
        Ok(wav) => Ok(json!({
            "ok": true, "wav_b64": B64.encode(&wav), "source": "orig",
            "log": format!("试听原音频: {name}")
        })),
        Err(e) => Err(format!("导出试听失败:\n{e}")),
    }
}

#[tauri::command]
pub fn sfx_pick_rep(keys: Vec<Vec<String>>) -> Result<Value, String> {
    let ks = key_list(&keys);
    if ks.is_empty() {
        return Ok(json!({"ok": false, "msg": "请先在列表中选择要替换的音频（可多选）。"}));
    }
    let Some(p) = with_filter(rfd::FileDialog::new(), "选择替换音频（16bit WAV）", &["wav".to_string()]).pick_file() else {
        return Ok(json!({"ok": false, "cancelled": true}));
    };
    let pstr = wp(&p);
    let base = base_dir();
    let mut g = lock_state(&base)?;
    let st = g.as_mut().unwrap();
    for (b, n) in &ks {
        st.reps.set_sfx(b, n, &pstr);
    }
    pack::save_reps(&wp(&base), &st.reps);
    let logs = vec![format!("为 {} 条音效指定替换音频: {}", ks.len(), pack::basename(&pstr))];
    let payload = sfx_payload(&base, st);
    Ok(json!({"ok": true, "logs": logs, "payload": payload}))
}

#[tauri::command]
pub fn sfx_batch() -> Result<Value, String> {
    let base = base_dir();
    let mut g = lock_state(&base)?;
    let st = g.as_mut().unwrap();
    if !st.sfx.scanned {
        return Ok(json!({"ok": false, "msg": "请先扫描音效库。"}));
    }
    let Some(d) = rfd::FileDialog::new()
        .set_title("选择存放替换音频的文件夹（按文件名匹配音频名）")
        .pick_folder()
    else {
        return Ok(json!({"ok": false, "cancelled": true}));
    };
    let mut idx: std::collections::HashMap<String, Vec<(String, String)>> = std::collections::HashMap::new();
    for b in &st.sfx.bundles {
        for c in &b.clips {
            idx.entry(c.name.to_lowercase()).or_default().push((b.file.clone(), c.name.clone()));
        }
    }
    for b in &st.sfx.builtin {
        for c in &b.clips {
            idx.entry(c.name.to_lowercase()).or_default().push((b.file.clone(), c.name.clone()));
        }
    }
    let mut found = Vec::new();
    walk_wavs(&d, &mut found);
    let mut hits: Vec<(String, String, String)> = Vec::new();
    let mut seen: HashSet<(String, String)> = HashSet::new();
    let mut ambig: HashSet<String> = HashSet::new();
    for (stem, path) in &found {
        let key = stem.to_lowercase();
        let Some(tgt) = idx.get(&key) else { continue };
        if tgt.len() > 1 {
            ambig.insert(key);
        }
        for (bf, nm) in tgt {
            if seen.insert((bf.clone(), nm.clone())) {
                hits.push((bf.clone(), nm.clone(), path.clone()));
            }
        }
    }
    let keep = st.reps.sfx.len();
    for (bf, nm, p) in &hits {
        st.reps.set_sfx(bf, nm, p);
    }
    if !hits.is_empty() {
        pack::save_reps(&wp(&base), &st.reps);
    }
    let total = st.reps.sfx.len();
    let mut logs = vec![format!("批量匹配: 命中 {} 条（原有 {} 条，现共 {} 条）。", hits.len(), keep, total)];
    if !hits.is_empty() {
        let names: Vec<String> = hits.iter().take(6).map(|(_, n, _)| n.clone()).collect();
        logs.push(format!("  例: {}{}", names.join(", "), if hits.len() > 6 { " …" } else { "" }));
    } else {
        logs.push("  未命中。请确认 wav 文件名与「音频名称」列完全一致（不含扩展名）。".to_string());
    }
    if !ambig.is_empty() {
        logs.push(format!("  注意: {} 个同名音频存在于多个包中，已全部指定。", ambig.len()));
    }
    let payload = sfx_payload(&base, st);
    Ok(json!({"ok": true, "logs": logs, "payload": payload}))
}

#[tauri::command]
pub fn sfx_clear(keys: Vec<Vec<String>>, all: bool) -> Result<Value, String> {
    let base = base_dir();
    let mut g = lock_state(&base)?;
    let st = g.as_mut().unwrap();
    let mut logs = Vec::new();
    if all {
        let n = st.reps.sfx.len();
        if n > 0 {
            st.reps.sfx.clear();
            pack::save_reps(&wp(&base), &st.reps);
            logs.push(format!("已把全部 {} 条音效还原为原声", n));
        }
    } else {
        let ks = key_list(&keys);
        let have: Vec<(String, String)> = ks
            .iter()
            .filter(|(b, n)| st.reps.has_sfx(b, n))
            .cloned()
            .collect();
        if have.is_empty() {
            return Ok(json!({
                "ok": false,
                "msg": format!("选中的 {} 条音效都还没有指定替换音频。", ks.len())
            }));
        }
        for (b, n) in &have {
            st.reps.remove_sfx(b, n);
        }
        pack::save_reps(&wp(&base), &st.reps);
        logs.push(format!(
            "已还原 {} 条音效为游戏原声（另有 {} 条本来就是原声）",
            have.len(),
            ks.len() - have.len()
        ));
    }
    let payload = sfx_payload(&base, st);
    Ok(json!({"ok": true, "logs": logs, "payload": payload}))
}

#[tauri::command]
pub fn sfx_export(sel: Vec<Vec<String>>, all: bool) -> Result<Value, String> {
    let base = base_dir();
    let mut g = lock_state(&base)?;
    let st = g.as_mut().unwrap();
    let gd = game_dir_of(&base);
    let mut ks: Vec<(String, String)> = if all {
        let mut v: Vec<(String, String)> = Vec::new();
        for b in &st.sfx.bundles {
            for c in &b.clips {
                v.push((b.file.clone(), c.name.clone()));
            }
        }
        for b in &st.sfx.builtin {
            for c in &b.clips {
                v.push((b.file.clone(), c.name.clone()));
            }
        }
        v
    } else {
        key_list(&sel)
    };
    if ks.is_empty() {
        return Ok(json!({"ok": false, "msg": "请先选择要导出的音频。"}));
    }
    let Some(d) = rfd::FileDialog::new().set_title("选择导出目录（音频会写成 音频名.wav）").pick_folder() else {
        return Ok(json!({"ok": false, "cancelled": true}));
    };
    let outd = wp(&d);
    let mut ok = 0usize;
    let mut fail = 0usize;
    let mut logs = Vec::new();
    ks.sort();
    let total = ks.len();
    for (i, (file, name)) in ks.iter().enumerate() {
        if total > 50 && i == 0 {
            let _ = &app_hint();
        }
        match decode_sfx_wav(&gd, file, name) {
            Ok(wav) => match std::fs::write(d.join(format!("{name}.wav")), wav) {
                Ok(_) => ok += 1,
                Err(e) => {
                    fail += 1;
                    logs.push(format!("  导出失败 {name}: {e}"));
                }
            },
            Err(e) => {
                fail += 1;
                logs.push(format!("  导出失败 {name}: {e}"));
            }
        }
    }
    logs.push(format!("已导出 {} 条音频到 {}（失败 {}）", ok, outd, fail));
    Ok(json!({"ok": true, "logs": logs, "n": ok, "fail": fail, "stat": "导出完成"}))
}

fn app_hint() -> () {}

#[tauri::command]
pub async fn sfx_match(folder: String, threshold: f64) -> Result<Value, String> {
    let base = base_dir();
    let (aa, bi) = {
        let mut g = lock_state(&base)?;
        let st = g.as_mut().unwrap();
        if !st.sfx.scanned {
            return Ok(json!({"ok": false, "msg": "请先扫描音效库。"}));
        }
        (st.sfx.bundles.clone(), st.sfx.builtin.clone())
    };
    let t0 = std::time::Instant::now();
    let res = tauri::async_runtime::spawn_blocking(move || -> Result<Value, String> {
        let files = automatch::iter_audio(&folder, true);
        if files.is_empty() {
            return Ok(json!({
                "ok": false,
                "msg": format!("该目录下没有音频文件（支持 {}）。", automatch::AUDIO_EXTS.iter().map(|e| e.trim_start_matches('.')).collect::<Vec<_>>().join("、"))
            }));
        }
        let entries = automatch::entries_from_catalog(&aa, &bi);
        let (matches, stats) = automatch::match_files(&files, &entries, threshold, true, None);
        let rows: Vec<Value> = matches
            .iter()
            .map(|m| {
                json!({
                    "src": m.src, "name": m.name, "score": m.score, "alt": m.alt,
                    "alt_score": m.alt_score, "conflict": m.conflict, "reason": m.reason,
                    "kind": m.kind, "cont": m.cont, "ok": m.ok() && m.score >= threshold,
                })
            })
            .collect();
        Ok(json!({"ok": true, "matches": rows, "stats": stats, "files": files.len(), "entries": entries.len()}))
    })
    .await
    .map_err(|e| format!("任务失败: {e}"))?;
    let mut v = res?;
    v["elapsed_ms"] = json!(t0.elapsed().as_millis() as f64);
    Ok(v)
}

#[tauri::command]
pub fn sfx_match_apply(rows: Vec<Value>) -> Result<Value, String> {
    let base = base_dir();
    let mut g = lock_state(&base)?;
    let st = g.as_mut().unwrap();
    let mut n = 0usize;
    let mut logs = Vec::new();
    for r in &rows {
        let src = r.get("src").and_then(|v| v.as_str()).unwrap_or("");
        let name = r.get("name").and_then(|v| v.as_str()).unwrap_or("");
        let cont = r.get("cont").and_then(|v| v.as_str()).unwrap_or("");
        if src.is_empty() || name.is_empty() || cont.is_empty() {
            continue;
        }
        let score = r.get("score").and_then(|v| v.as_f64()).unwrap_or(0.0);
        st.reps.set_sfx(cont, name, src);
        n += 1;
        logs.push(format!("  {} → {}@{}  ({:.2})", pack::basename(src), name, short_bundle(cont), score));
    }
    if n > 0 {
        pack::save_reps(&wp(&base), &st.reps);
    }
    let payload = sfx_payload(&base, st);
    Ok(json!({"ok": true, "n": n, "logs": logs, "payload": payload}))
}

fn sfx_tag(file: &str) -> String {
    let full = pack::basename(file);
    let full = if full.is_empty() { "sfx".to_string() } else { full };
    let kind = if full.to_lowercase().ends_with(".assets") { "bin" } else { "pkg" };
    let stem = pack::path_stem(&full);
    let chars: Vec<char> = stem.chars().collect();
    let tail: String = chars[chars.len().saturating_sub(28)..].iter().collect();
    format!("{kind}_{tail}")
}

#[tauri::command]
pub fn sfx_align(keys: Vec<Vec<String>>) -> Result<Value, String> {
    let ks = key_list(&keys);
    if ks.is_empty() {
        return Ok(json!({"ok": false, "msg": "请先在音效列表里选中要处理的音频（可多选）。"}));
    }
    let base = base_dir();
    let mut g = lock_state(&base)?;
    let st = g.as_mut().unwrap();
    let gd = game_dir_of(&base);
    let have: Vec<(String, String)> = ks
        .iter()
        .filter(|(b, n)| st.reps.get_sfx(b, n).map(|p| !p.is_empty()).unwrap_or(false))
        .cloned()
        .collect();
    if have.is_empty() {
        return Ok(json!({
            "ok": false,
            "msg": format!(
                "选中的 {} 条音效都还没有指定替换音频。\n\n响度对齐是「把你要换进去的音频调成原声那么响」，所以请先用「指定替换音频…」或「按文件夹批量匹配…」选好素材，再来点这里。",
                ks.len()
            )
        }));
    }
    let mut logs = vec![format!("音效响度对齐：{} 条", have.len())];
    let mut jobs = Vec::new();
    for (i, (bundle, name)) in have.iter().enumerate() {
        let rep = st.reps.get_sfx(bundle, name).unwrap_or("").to_string();
        let orig = decode_sfx_wav(&gd, bundle, name)
            .ok()
            .and_then(|wav| dsp::load_bytes(&wav, name).ok());
        if orig.is_none() {
            logs.push(format!(
                "    （{} 原声读不到，改用典型有效值 {:.1} dBFS 作目标）",
                name,
                dsp::REF_RMS_DB
            ));
        }
        jobs.push(LoudJob {
            label: name.clone(),
            orig,
            rep: rep.clone(),
            out: loud_out_path(&base, &sfx_tag(bundle), name, &rep, i),
        });
    }
    let (flags, alogs) = align_loud_batch(&jobs, "音效响度对齐");
    logs.extend(alogs);
    for (ok, j) in flags.iter().zip(jobs.iter()) {
        if *ok {
            if let Some((b, n)) = have.get(jobs.iter().position(|x| x.label == j.label).unwrap_or(0)) {
                st.reps.set_sfx(b, n, &j.out);
            }
        }
    }
    for (i, ok) in flags.iter().enumerate() {
        if *ok {
            let (b, n) = &have[i];
            st.reps.set_sfx(b, n, &jobs[i].out);
        }
    }
    pack::save_reps(&wp(&base), &st.reps);
    logs.push("    下一步：切到「① 生成 Mod 包」→「② 安装到游戏」。".to_string());
    let payload = sfx_payload(&base, st);
    Ok(json!({"ok": true, "logs": logs, "payload": payload}))
}

#[tauri::command]
pub fn sfx_pack_export(path: String, sel: Option<Vec<Vec<String>>>) -> Result<Value, String> {
    let base = base_dir();
    let mut g = lock_state(&base)?;
    let st = g.as_mut().unwrap();
    let gd = game_dir_of(&base);
    let mut logs: Vec<String> = Vec::new();
    let mut todo: Vec<(String, String, Option<String>)> = Vec::new(); // file, name, rep
    match &sel {
        Some(rows) => {
            for (file, name) in key_list(rows) {
                let rep = st
                    .reps
                    .get_sfx(&file, &name)
                    .filter(|p| !p.is_empty() && Path::new(p).is_file())
                    .map(|s| s.to_string());
                todo.push((file, name, rep));
            }
        }
        None => {
            let mut valid: Vec<(String, String, String)> = st
                .reps
                .sfx
                .iter()
                .filter(|(b, n, p)| !b.is_empty() && !n.is_empty() && !p.is_empty() && Path::new(p).is_file())
                .cloned()
                .collect();
            valid.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.cmp(&b.1)));
            for (b, n, p) in valid {
                todo.push((b, n, Some(p)));
            }
        }
    }
    if todo.is_empty() {
        return Ok(json!({"ok": false, "cancelled": true, "n": 0, "msg": "没有内容可以导出。"}));
    }
    let mut items: Vec<PackItem> = Vec::new();
    for (file, name, rep) in &todo {
        let r: Result<PackItem, String> = (|| match rep {
            Some(p) => {
                let buf = dsp::load(p, Some(name))?;
                Ok(PackItem::from_buffer(name, file, &buf, "replace"))
            }
            None => {
                let wav = decode_sfx_wav(&gd, file, name)?;
                let buf = dsp::load_bytes(&wav, name)?;
                Ok(PackItem::from_buffer(name, file, &buf, "original"))
            }
        })();
        match r {
            Ok(it) => items.push(it),
            Err(e) => logs.push(format!("  导出跳过 {}@{}：{}", name, short_bundle(file), e)),
        }
    }
    if items.is_empty() {
        return Ok(json!({"ok": false, "cancelled": true, "n": 0, "logs": logs, "msg": "导出音效包失败:\n所有素材都无法读取"}));
    }
    let stem = pack::path_stem(&path);
    let mut log2 = |m: &str| logs.push(m.to_string());
    let n = match pack::sfx_pack_export(&path, &stem, pack::APP_AUTHOR, &items, &mut log2) {
        Ok(n) => n,
        Err(e) => return Ok(json!({"ok": false, "cancelled": true, "n": 0, "logs": logs, "msg": format!("导出音效包失败:\n{e}")})),
    };
    if n == 0 {
        return Ok(json!({"ok": false, "cancelled": true, "n": 0, "logs": logs, "msg": "导出音效包失败:\n所有素材都无法读取"}));
    }
    let mb = std::fs::metadata(&path).map(|m| m.len() as f64 / 1048576.0).unwrap_or(0.0);
    logs.push(format!("✔ 已导出音效包：{}（{} 条，{:.1} MB）", path, n, mb));
    let msg = format!("已导出 {n} 条音效到：\n{path}\n\n把这个文件发给其他玩家，让他们点「导入音效包…」即可使用。");
    let payload = sfx_payload(&base, st);
    Ok(json!({"ok": true, "n": n, "logs": logs, "msg": msg, "stat": "音效包导出完成", "payload": payload}))
}

#[tauri::command]
pub fn sfx_pack_import_plan(path: String) -> Value {
    let man = match pack::read_manifest(&path) {
        Ok(m) => m,
        Err(e) => return json!({"ok": false, "err": format!("这不是有效的音效包文件：\n{e}\n\n{path}")}),
    };
    let fmt = man.get("format").and_then(|v| v.as_str()).unwrap_or("");
    if fmt.starts_with("MW-VOICE-PACK/") {
        return json!({
            "ok": false,
            "err": format!("这是**语音包**（{}），请到「语音包」页签点「导入语音包…」。", fmt)
        });
    }
    if !fmt.starts_with("MW-SFX-PACK/") {
        return json!({
            "ok": false,
            "err": format!("格式标识不认识：{}\n\n{}", pack::py_repr(man.get("format").unwrap_or(&Value::Null)), path)
        });
    }
    let pname = man
        .get("name")
        .and_then(|v| v.as_str())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    let disp = pname.unwrap_or_else(|| pack::path_stem(&path));
    let author = man.get("author").and_then(|v| v.as_str()).unwrap_or("").to_string();
    let names = manifest_names(&man);
    let base = base_dir();
    let mut dup: Vec<String> = Vec::new();
    if let Ok(mut g) = lock_state(&base) {
        if let Some(st) = g.as_mut() {
            for (b, n) in &names {
                if st.reps.has_sfx(b, n) {
                    dup.push(n.clone());
                }
            }
        }
    }
    let bn = pack::basename(&path);
    let confirm = format!(
        "导入音效包：\n{bn}\n\n· 音频会解到 {}\\\n· 若某个槽位你**已经指定过**素材，会问你是否覆盖\n· 不会改动游戏文件，之后仍需「① 生成 Mod 包」→「② 安装到游戏」\n\n继续？",
        pack::SPK_SUB
    );
    json!({
        "ok": true, "path": path, "display": disp, "author": author, "count": names.len(),
        "confirm": confirm, "dup": dup, "dup_text": if dup.is_empty() { String::new() } else { dup_text(&dup, "音效包") }
    })
}

#[tauri::command]
pub fn sfx_pack_import_exec(path: String, overwrite: bool) -> Result<Value, String> {
    let base = base_dir();
    let mut g = lock_state(&base)?;
    let st = g.as_mut().unwrap();
    let existing = st.reps.sfx_keys();
    let mut known: HashSet<(String, String)> = HashSet::new();
    let mut by_name: std::collections::HashMap<String, Vec<(String, String)>> = std::collections::HashMap::new();
    if st.sfx.scanned {
        for b in &st.sfx.bundles {
            for c in &b.clips {
                let k = (b.file.clone(), c.name.clone());
                known.insert(k.clone());
                by_name.entry(c.name.clone()).or_default().push(k);
            }
        }
        for b in &st.sfx.builtin {
            for c in &b.clips {
                let k = (b.file.clone(), c.name.clone());
                known.insert(k.clone());
                by_name.entry(c.name.clone()).or_default().push(k);
            }
        }
    }
    match pack::sfx_pack_import(&path, &wp(&base), &existing, overwrite, &known, &by_name) {
        Ok(res) => {
            for (b, n, p) in &res.updates {
                st.reps.set_sfx(b, n, p);
            }
            pack::save_reps(&wp(&base), &st.reps);
            let logs = vec![format!("✔ {}", res.info)];
            let msg = format!("{}\n\n下一步：切到「① 生成 Mod 包」→「② 安装到游戏」。", res.info);
            let payload = sfx_payload(&base, st);
            Ok(json!({
                "ok": true, "logs": logs, "msg": msg, "written": res.written,
                "skipped_dup": res.skipped_dup, "unknown": res.unknown, "payload": payload
            }))
        }
        Err(e) => {
            let logs = vec!["✘ 导入未写入任何条目。".to_string()];
            Ok(json!({"ok": false, "logs": logs, "msg": format!("导入音效包失败：\n{e}\n\n{path}")}))
        }
    }
}

fn build_manifest_path(root: &Path) -> PathBuf {
    root.join(pack::SFX_MANIFEST)
}

#[tauri::command]
pub async fn sfx_generate(app: AppHandle) -> Result<Value, String> {
    let base = base_dir();
    let out_root = sfx_out_root(&base);
    let out_root_s = wp(&out_root);
    let (plan_b, plan_i, gd) = {
        let mut g = lock_state(&base)?;
        let st = g.as_mut().unwrap();
        if !st.sfx.scanned {
            return Ok(json!({"ok": false, "msg": "请先扫描音效库。"}));
        }
        if st.reps.sfx.is_empty() {
            return Ok(json!({"ok": false, "msg": "还没有指定任何替换音频。\n\n请先选择音频条目并指定 WAV 文件。"}));
        }
        let mut plan_b: BTreeMap<String, BTreeMap<String, String>> = BTreeMap::new();
        let mut plan_i: BTreeMap<String, BTreeMap<String, String>> = BTreeMap::new();
        for (bf, nm, wav) in &st.reps.sfx {
            if bf.is_empty() || nm.is_empty() || wav.is_empty() {
                continue;
            }
            if bf.to_lowercase().ends_with(".assets") {
                plan_i.entry(bf.clone()).or_default().insert(nm.clone(), wav.clone());
            } else {
                plan_b.entry(bf.clone()).or_default().insert(nm.clone(), wav.clone());
            }
        }
        (plan_b, plan_i, game_dir_of(&base))
    };
    if gd.is_empty() || sfx::w64_of(&gd).is_none() {
        return Ok(json!({"ok": false, "msg": "请先设置正确的游戏目录。"}));
    }
    let nrep: usize = plan_b.values().map(|m| m.len()).sum::<usize>()
        + plan_i.values().map(|m| m.len()).sum::<usize>();
    let n_src = plan_b.len() + plan_i.len();
    let app2 = app.clone();
    let t0 = std::time::Instant::now();
    let out_root2 = out_root_s.clone();
    let gd2 = gd.clone();
    let pb2 = plan_b.clone();
    let pi2 = plan_i.clone();
    let res = tauri::async_runtime::spawn_blocking(move || -> Result<Value, String> {
        let mut logs = vec![format!(
            "开始生成：{} 条替换，涉及 {} 个来源（Addressables {} / 内置资源 {}）→ {}",
            nrep, n_src, pb2.len(), pi2.len(), out_root2
        )];
        #[derive(Clone)]
        struct G {
            bundle: String,
            out: String,
            ok: bool,
            error: String,
            replaced: Vec<(String, f64, f64, i32, i32)>,
            skipped: Vec<(String, String)>,
            files: Vec<String>,
            is_builtin: bool,
        }
        let mut all: Vec<G> = Vec::new();
        if !pb2.is_empty() {
            let w64 = sfx::w64_of(&gd2).unwrap_or_default();
            let a3 = app2.clone();
            let mut prog = |i: usize, n: usize, name: &str| {
                let _ = a3.emit("sfx-progress", json!({"stage": "gen", "i": i, "n": n, "name": short_bundle(name), "pct": (i * 100 / n.max(1)) as i64}));
            };
            let r = sfx::build_many(&w64, &pb2, &out_root2, true, Some(&mut prog));
            for it in r {
                let (replaced, skipped) = match &it.stats {
                    Some(st) => (
                        st.replaced.iter().map(|x| (x.name.clone(), x.old, x.new, x.freq, x.channels)).collect(),
                        st.skipped.iter().map(|x| (x.name.clone(), x.reason.clone())).collect(),
                    ),
                    None => (Vec::new(), Vec::new()),
                };
                all.push(G { bundle: it.bundle, out: it.out, ok: it.ok, error: it.error, replaced, skipped, files: Vec::new(), is_builtin: false });
            }
        }
        if !pi2.is_empty() {
            let a4 = app2.clone();
            let mut iprog = |i: usize, n: usize, name: &str| {
                let _ = a4.emit("sfx-progress", json!({"stage": "genbin", "i": i, "n": n, "name": name, "pct": (i * 100 / n.max(1)) as i64}));
            };
            let r = builtin::build_many(&gd2, &pi2, &out_root2, true, Some(&mut iprog));
            for it in r {
                let (replaced, skipped, files) = match &it.stats {
                    Some(st) => (
                        st.replaced.iter().map(|x| (x.name.clone(), x.old, x.new, x.freq, x.channels)).collect(),
                        st.skipped.iter().map(|x| (x.name.clone(), x.reason.clone())).collect(),
                        st.files.clone(),
                    ),
                    None => (Vec::new(), Vec::new(), Vec::new()),
                };
                all.push(G { bundle: it.bundle, out: it.out, ok: it.ok, error: it.error, replaced, skipped, files, is_builtin: true });
            }
        }
        let good: Vec<G> = all
            .iter()
            .filter(|r| r.ok && !r.replaced.is_empty() && r.skipped.is_empty())
            .cloned()
            .collect();
        let n_good = good.len();
        logs.push(format!(
            "✔ 生成完成: {}/{} 个 bundle 可用，共替换 {} 条 → {}",
            n_good, all.len(), nrep, out_root2
        ));
        for r in &all {
            if !r.ok {
                logs.push(format!("    ✘ {} : {}", short_bundle(&r.bundle), r.error));
                continue;
            }
            for (name, old, new, freq, ch) in &r.replaced {
                logs.push(format!("    {:<30} {:.2}s → {:.2}s  ({} Hz, {}ch)", name, old, new, freq, ch));
            }
            for (name, reason) in &r.skipped {
                logs.push(format!("    ✘ 跳过 {name} : {reason}"));
            }
            if r.replaced.is_empty() {
                logs.push(format!("    ⚠ {} 没有任何条目被替换，不会安装", short_bundle(&r.bundle)));
            }
        }
        let mut bad_verify: Vec<String> = Vec::new();
        for r in &good {
            if !r.files.is_empty() {
                match builtin::verify(&out_root2, &r.bundle) {
                    Ok(ev) => {
                        let ok = ev.get("range_ok").and_then(|v| v.as_bool()).unwrap_or(false)
                            && ev.get("fsb5_ok").and_then(|v| v.as_bool()).unwrap_or(false);
                        if !ok {
                            bad_verify.push(r.bundle.clone());
                        }
                    }
                    Err(e) => bad_verify.push(format!("{}({})", r.bundle, e)),
                }
            } else {
                match sfx::verify(&r.out) {
                    Ok(ev) => {
                        let ok = ev.get("contiguous").and_then(|v| v.as_bool()).unwrap_or(false)
                            && ev.get("end_ok").and_then(|v| v.as_bool()).unwrap_or(false);
                        if !ok {
                            bad_verify.push(r.bundle.clone());
                        }
                    }
                    Err(e) => bad_verify.push(format!("{}({})", r.bundle, e)),
                }
            }
        }
        if bad_verify.is_empty() {
            if !good.is_empty() {
                logs.push("    校验: 全部包偏移连续、数据落点对齐 ✔".to_string());
            }
        } else {
            let mut shown: Vec<String> = bad_verify.iter().take(5).cloned().collect();
            if bad_verify.len() > 5 {
                shown.push("…".to_string());
            }
            logs.push(format!("    ⚠ 以下包校验异常: {}", shown.join(", ")));
        }
        let mut plan_all: BTreeMap<String, BTreeMap<String, String>> = BTreeMap::new();
        for (k, v) in &pb2 {
            plan_all.insert(k.clone(), v.clone());
        }
        for (k, v) in &pi2 {
            plan_all.insert(k.clone(), v.clone());
        }
        let mut items: Vec<Value> = Vec::new();
        for r in &good {
            let mut clips: Vec<String> = plan_all.get(&r.bundle).map(|m| m.keys().cloned().collect()).unwrap_or_default();
            clips.sort();
            let mut it = serde_json::Map::new();
            it.insert("bundle".into(), json!(r.bundle));
            it.insert("out".into(), json!(r.out));
            it.insert("clips".into(), json!(clips));
            if !r.files.is_empty() {
                it.insert("kind".into(), json!("builtin"));
                it.insert("files".into(), json!(r.files));
            }
            items.push(Value::Object(it));
        }
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs_f64()).unwrap_or(0.0);
        let man = json!({
            "app": pack::APP_TITLE, "ver": pack::APP_VER, "game_dir": gd2,
            "time": now, "root": out_root2, "items": items,
        });
        let mp = build_manifest_path(Path::new(&out_root2));
        let mut man_ok = true;
        if let Err(e) = std::fs::write(&mp, serde_json::to_vec_pretty(&man).unwrap_or_default()) {
            man_ok = false;
            logs.push(format!("    ⚠ 清单写入失败: {e}"));
        }
        logs.push("下一步点「② 安装到游戏」。".to_string());
        let _ = app2.emit("sfx-progress", json!({"stage": "done", "pct": 100}));
        Ok(json!({
            "ok": true, "logs": logs, "out_root": out_root2,
            "good": good.iter().map(|r| r.bundle.clone()).collect::<Vec<_>>(),
            "manifest": if man_ok { man } else { Value::Null },
            "stat": "生成完成"
        }))
    })
    .await
    .map_err(|e| format!("任务失败: {e}"))?;
    let v = res.map_err(|e| format!("生成失败:\n{e}"))?;
    let mut g = lock_state(&base)?;
    let st = g.as_mut().unwrap();
    if let Some(man) = v.get("manifest") {
        if !man.is_null() {
            st.sfx.manifest = Some(man.clone());
        }
    }
    st.sfx.generated = v.get("good").and_then(|x| x.as_array()).map(|a| a.iter().filter_map(|x| x.as_str().map(|s| s.to_string())).collect()).unwrap_or_default();
    let payload = sfx_payload(&base, st);
    let mut out = v;
    out["payload"] = payload;
    out["elapsed_ms"] = json!(t0.elapsed().as_millis() as f64);
    Ok(out)
}

fn load_manifest(st: &mut AudioState, base: &Path) -> Option<Value> {
    if let Some(m) = &st.sfx.manifest {
        return Some(m.clone());
    }
    let p = build_manifest_path(&sfx_out_root(base));
    let txt = std::fs::read_to_string(&p).ok()?;
    let v: Value = serde_json::from_str(&txt).ok()?;
    st.sfx.manifest = Some(v.clone());
    Some(v)
}

#[tauri::command]
pub fn sfx_install_plan() -> Result<Value, String> {
    let base = base_dir();
    let mut g = lock_state(&base)?;
    let st = g.as_mut().unwrap();
    let Some(man) = load_manifest(st, &base) else {
        return Ok(json!({"ok": false, "msg": "还没生成 Mod 包（或清单缺失），请先点「① 生成 Mod 包」。"}));
    };
    let items = man.get("items").and_then(|v| v.as_array()).cloned().unwrap_or_default();
    if items.is_empty() {
        return Ok(json!({"ok": false, "msg": "还没生成 Mod 包（或清单缺失），请先点「① 生成 Mod 包」。"}));
    }
    let existing: Vec<Value> = items
        .iter()
        .filter(|it| it.get("out").and_then(|v| v.as_str()).map(|s| Path::new(s).is_file()).unwrap_or(false))
        .cloned()
        .collect();
    if existing.is_empty() {
        return Err("清单里的文件都不存在了，请重新生成。".to_string());
    }
    let mut n_files = 0usize;
    let mut lines: Vec<String> = Vec::new();
    for it in &existing {
        let fs: Vec<String> = match it.get("files").and_then(|v| v.as_array()) {
            Some(a) if !a.is_empty() => a.iter().filter_map(|x| x.as_str().map(|s| s.to_string())).collect(),
            _ => vec![it.get("bundle").and_then(|v| v.as_str()).unwrap_or("").to_string()],
        };
        n_files += fs.len();
    }
    for it in existing.iter().take(12) {
        let fs: Vec<String> = match it.get("files").and_then(|v| v.as_array()) {
            Some(a) if !a.is_empty() => a.iter().filter_map(|x| x.as_str().map(|s| s.to_string())).collect(),
            _ => vec![it.get("bundle").and_then(|v| v.as_str()).unwrap_or("").to_string()],
        };
        let clips: Vec<String> = it.get("clips").and_then(|v| v.as_array()).map(|a| a.iter().take(3).filter_map(|x| x.as_str().map(|s| s.to_string())).collect()).unwrap_or_default();
        lines.push(format!("{}  ({})", fs.join("、"), clips.join("、")));
    }
    if existing.len() > 12 {
        lines.push(format!("… 共 {} 个来源", existing.len()));
    }
    let info = format!(
        "即将覆盖游戏里的 {} 个文件（原文件会自动备份到 {}）：\n\n{}\n\n继续？",
        n_files,
        pack::SFX_BACKUP_DIR,
        lines.join("\n")
    );
    let mgd = man.get("game_dir").and_then(|v| v.as_str()).unwrap_or("").trim().trim_matches('"').to_string();
    let cur = game_dir_of(&base);
    let other = !mgd.is_empty() && mgd.replace('/', "\\").to_lowercase() != cur.replace('/', "\\").to_lowercase();
    Ok(json!({
        "ok": true, "info": info, "n_files": n_files, "other_dir": other,
        "other_msg": if other { format!("Mod 包是用另一个游戏目录生成的：\n{mgd}\n\n仍要安装吗？") } else { String::new() },
        "game_dir": mgd,
    }))
}

#[tauri::command]
pub fn sfx_install_do(accept: bool) -> Result<Value, String> {
    let base = base_dir();
    let mut g = lock_state(&base)?;
    let st = g.as_mut().unwrap();
    let gd = game_dir_of(&base);
    let w64 = paths::ready(&gd).map_err(|_| "请先设置正确的游戏目录。".to_string())?;
    let Some(man) = load_manifest(st, &base) else {
        return Ok(json!({"ok": false, "msg": "还没生成 Mod 包（或清单缺失），请先点「① 生成 Mod 包」。"}));
    };
    let mgd = man.get("game_dir").and_then(|v| v.as_str()).unwrap_or("").trim().trim_matches('"').to_string();
    let cur = game_dir_of(&base);
    if !mgd.is_empty()
        && mgd.replace('/', "\\").to_lowercase() != cur.replace('/', "\\").to_lowercase()
        && !accept
    {
        return Ok(json!({
            "ok": false, "need_other": true,
            "msg": format!("Mod 包是用另一个游戏目录生成的：\n{mgd}\n\n仍要安装吗？")
        }));
    }
    let items: Vec<Value> = man
        .get("items")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default()
        .into_iter()
        .filter(|it| it.get("out").and_then(|v| v.as_str()).map(|s| Path::new(s).is_file()).unwrap_or(false))
        .collect();
    if items.is_empty() {
        return Err("清单里的文件都不存在了，请重新生成。".to_string());
    }
    let bak_dir = w64.join(pack::SFX_BACKUP_DIR);
    std::fs::create_dir_all(&bak_dir).map_err(|e| e.to_string())?;
    let dd = builtin::data_dir_of(&cur);
    let mut ok = 0usize;
    let mut logs = Vec::new();
    for it in &items {
        let bundle = it.get("bundle").and_then(|v| v.as_str()).unwrap_or("").to_string();
        let out = it.get("out").and_then(|v| v.as_str()).unwrap_or("").to_string();
        let is_bin = it.get("kind").and_then(|v| v.as_str()) == Some("builtin") || bundle.to_lowercase().ends_with(".assets");
        let tdir = if is_bin { PathBuf::from(&dd) } else { w64.clone() };
        let src_dir = Path::new(&out).parent().map(|p| p.to_path_buf()).unwrap_or_else(|| out_root_or(&out));
        let files: Vec<String> = match it.get("files").and_then(|v| v.as_array()) {
            Some(a) if !a.is_empty() => a.iter().filter_map(|x| x.as_str().map(|s| s.to_string())).collect(),
            _ => vec![bundle.clone()],
        };
        let mut cnt = 0usize;
        for nmf in &files {
            let tgt = tdir.join(nmf);
            let src = src_dir.join(nmf);
            if !tgt.is_file() {
                logs.push(format!("  ✘ 游戏里找不到 {}，跳过", nmf));
                continue;
            }
            if !src.is_file() {
                logs.push(format!("  ✘ 产物缺失 {}，跳过", nmf));
                continue;
            }
            let bak = bak_dir.join(nmf);
            if !bak.is_file() {
                if let Err(e) = std::fs::copy(&tgt, &bak) {
                    logs.push(format!("  ✘ 备份失败 {}: {}", nmf, e));
                    continue;
                }
            }
            match std::fs::copy(&src, &tgt) {
                Ok(_) => {
                    ok += 1;
                    cnt += 1;
                }
                Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => {
                    return Err("写入被拒绝。请确认游戏已完全退出（含启动器）。".to_string());
                }
                Err(e) => logs.push(format!("  ✘ 安装失败 {}: {}", nmf, e)),
            }
        }
        if cnt > 0 {
            let clips = it.get("clips").and_then(|v| v.as_array()).map(|a| a.len()).unwrap_or(0);
            logs.push(format!("  ✔ 已安装 {}（{} 个文件 / {} 条音频）", short_bundle(&bundle), cnt, clips));
        }
    }
    logs.push(format!("✔ 音效安装完成: {} 个文件。启动游戏即可听到。", ok));
    logs.push("   想还原请点「还原备份」。".to_string());
    st.sfx.manifest = None;
    let payload = sfx_payload(&base, st);
    Ok(json!({
        "ok": true, "logs": logs, "payload": payload, "n": ok,
        "msg": format!("安装完成！共 {} 个文件。\n\n启动游戏即可生效；如需还原请点「还原备份」。", ok)
    }))
}

fn out_root_or(out: &str) -> PathBuf {
    Path::new(out).parent().map(|p| p.to_path_buf()).unwrap_or_else(|| PathBuf::from("."))
}

#[tauri::command]
pub fn sfx_restore_plan() -> Result<Value, String> {
    let base = base_dir();
    let gd = game_dir_of(&base);
    let w64 = paths::ready(&gd).map_err(|_| "请先设置游戏目录。".to_string())?;
    let bak_dir = w64.join(pack::SFX_BACKUP_DIR);
    if !bak_dir.is_dir() {
        return Ok(json!({"ok": false, "info": "没有找到音效备份目录，无需还原。"}));
    }
    let mut files: Vec<String> = std::fs::read_dir(&bak_dir)
        .map_err(|e| e.to_string())?
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|f| f.ends_with(".bundle") || f.ends_with(".assets") || f.ends_with(".resource"))
        .collect();
    files.sort();
    if files.is_empty() {
        return Ok(json!({"ok": false, "info": "备份目录为空。"}));
    }
    let shown: Vec<String> = files.iter().take(15).cloned().collect();
    let info = format!("从备份还原以下 {} 个文件？\n\n{}", files.len(), shown.join("\n"));
    Ok(json!({"ok": true, "info": info, "files": files}))
}

#[tauri::command]
pub fn sfx_restore_do() -> Result<Value, String> {
    let base = base_dir();
    let gd = game_dir_of(&base);
    let w64 = paths::ready(&gd).map_err(|_| "请先设置游戏目录。".to_string())?;
    let bak_dir = w64.join(pack::SFX_BACKUP_DIR);
    if !bak_dir.is_dir() {
        return Ok(json!({"ok": false, "msg": "没有找到音效备份目录，无需还原。"}));
    }
    let mut files: Vec<String> = std::fs::read_dir(&bak_dir)
        .map_err(|e| e.to_string())?
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|f| f.ends_with(".bundle") || f.ends_with(".assets") || f.ends_with(".resource"))
        .collect();
    files.sort();
    if files.is_empty() {
        return Ok(json!({"ok": false, "msg": "备份目录为空。"}));
    }
    let dd = builtin::data_dir_of(&gd);
    let mut ok = 0usize;
    let mut logs = Vec::new();
    for f in &files {
        let tdir = if f.ends_with(".assets") || f.ends_with(".resource") { PathBuf::from(&dd) } else { w64.clone() };
        match std::fs::copy(bak_dir.join(f), tdir.join(f)) {
            Ok(_) => {
                ok += 1;
                logs.push(format!("已还原: {f}"));
            }
            Err(e) => logs.push(format!("还原失败 {f}: {e}")),
        }
    }
    let mut g = lock_state(&base)?;
    let st = g.as_mut().unwrap();
    let payload = sfx_payload(&base, st);
    Ok(json!({"ok": true, "logs": logs, "payload": payload, "msg": format!("已还原 {} 个文件。", ok)}))
}

#[allow(dead_code)]
pub(crate) fn _doc_hint() {
    let _ = (dsp::REF_RMS_DB, RepTable::default());
}
