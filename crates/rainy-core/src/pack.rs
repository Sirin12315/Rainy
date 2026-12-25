use std::collections::{HashMap, HashSet};
use std::io::{Cursor, Read, Write};
use std::path::Path;

use serde::Serialize;
use serde_json::Value;
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

pub const APP_TITLE: &str = "Rainy";
pub const APP_VER: &str = "0.1";
pub const APP_AUTHOR: &str = "Sirinᝰ";

pub const CFG_FILE: &str = "mw_voice_mod.cfg";
pub const REPS_FILE: &str = "mw_voice_reps.json";
pub const REPS_BAK: &str = "mw_voice_reps.bak.json";
pub const BACKUP_DIR: &str = "_mw_voice_backup";
pub const SFX_BACKUP_DIR: &str = "_mw_sfx_backup";
pub const SFX_OUT_DIR: &str = "MW_SFX_MOD";
pub const SFX_MANIFEST: &str = "_manifest.json";
pub const EDIT_OUT_DIR: &str = "_mw_edit_out";
pub const EDIT_LOUD_SUB: &str = "loud";
pub const EDIT_UNDO_MAX: usize = 20;

pub const VPK_EXT: &str = ".mwvpk";
pub const VPK_SUB: &str = "_mw_voicepacks";
pub const VPK_FILES_SUB: &str = "entries";
pub const VPK_FORMAT: &str = "MW-VOICE-PACK/1";
pub const VPK_README: &str = "这是「Rainy」导出的语音包，可直接分享给其他玩家。\n用法：打开工具 →「语音包」页签 →「导入语音包…」选择本文件。\n导入只写入本机工具的替换表，不会改动游戏文件；\n你还需要在工具里点「① 生成 Mod 包」→「② 安装到游戏」才会生效。\n";

pub const SPK_EXT: &str = ".mwspk";
pub const SPK_SUB: &str = "_mw_sfxpacks";
pub const SPK_FORMAT: &str = "MW-SFX-PACK/1";
pub const SPK_README: &str = "这是「Rainy」导出的音效包，可直接分享给其他玩家。\n用法：打开工具 →「音效 / 特效」页签 →「导入音效包…」选择本文件。\n导入只写入本机工具的替换表，不会改动游戏文件；\n你还需要在工具里点「① 生成 Mod 包」→「② 安装到游戏」才会生效。\n";

// --------------------------------------------------------------------------
// 本地时间
// --------------------------------------------------------------------------

#[cfg(windows)]
fn local_parts() -> (i32, u32, u32, u32, u32, u32) {
    #[repr(C)]
    struct SystemTime {
        year: u16,
        month: u16,
        day_of_week: u16,
        day: u16,
        hour: u16,
        minute: u16,
        second: u16,
        milliseconds: u16,
    }
    unsafe extern "system" {
        fn GetLocalTime(lp_system_time: *mut SystemTime);
    }
    let mut st = SystemTime {
        year: 0,
        month: 0,
        day_of_week: 0,
        day: 0,
        hour: 0,
        minute: 0,
        second: 0,
        milliseconds: 0,
    };
    unsafe {
        GetLocalTime(&mut st);
    }
    (
        st.year as i32,
        st.month as u32,
        st.day as u32,
        st.hour as u32,
        st.minute as u32,
        st.second as u32,
    )
}

#[cfg(not(windows))]
fn local_parts() -> (i32, u32, u32, u32, u32, u32) {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    let days = secs.div_euclid(86400);
    let rem = secs.rem_euclid(86400);
    let z = days + 719468;
    let era = if z >= 0 { z } else { z - 146096 } / 146097;
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = if m <= 2 { y + 1 } else { y };
    (
        year as i32,
        m as u32,
        d as u32,
        (rem / 3600) as u32,
        ((rem % 3600) / 60) as u32,
        (rem % 60) as u32,
    )
}

/// 等同 `time.strftime('%Y-%m-%d %H:%M:%S')`。
pub fn local_time_string() -> String {
    let (y, mo, d, h, mi, s) = local_parts();
    format!("{y:04}-{mo:02}-{d:02} {h:02}:{mi:02}:{s:02}")
}

/// 等同 `time.strftime('%Y%m%d')`。
pub fn local_date_compact() -> String {
    let (y, mo, d, _, _, _) = local_parts();
    format!("{y:04}{mo:02}{d:02}")
}

// --------------------------------------------------------------------------
// 路径 / 名字工具
// --------------------------------------------------------------------------

fn win_str(p: &Path) -> String {
    let s = p.to_string_lossy().into_owned();
    if cfg!(windows) { s.replace('/', "\\") } else { s }
}

/// Python `os.path.basename`。
pub fn basename(path: &str) -> String {
    let trimmed = path.trim_end_matches(['/', '\\']);
    if trimmed.is_empty() {
        return String::new();
    }
    match trimmed.rsplit(['/', '\\']).next() {
        Some(s) => s.to_string(),
        None => trimmed.to_string(),
    }
}

/// Python `os.path.splitext(os.path.basename(path))[0]`。
pub fn path_stem(path: &str) -> String {
    let base = basename(path);
    match base.rfind('.') {
        Some(i) if i > 0 => base[..i].to_string(),
        _ => base,
    }
}

/// 把用户/文件里的名字变成安全的文件名（去掉路径分隔与非法字符）。
pub fn vpk_safe(name: &str) -> String {
    let s = name.trim();
    let mut out = String::new();
    for ch in s.chars() {
        if matches!(ch, '\\' | '/' | ':' | '*' | '?' | '"' | '<' | '>' | '|' | '\r' | '\n' | '\t') {
            out.push('_');
        } else {
            out.push(ch);
        }
    }
    let out = out.trim_matches(|c| c == ' ' || c == '.');
    let cut: String = out.chars().take(80).collect();
    if cut.is_empty() {
        "voicepack".to_string()
    } else {
        cut
    }
}

/// Python `repr()` 的简化版（用于报错文案）。
pub fn py_repr(v: &Value) -> String {
    match v {
        Value::Null => "None".to_string(),
        Value::Bool(true) => "True".to_string(),
        Value::Bool(false) => "False".to_string(),
        Value::Number(n) => n.to_string(),
        Value::String(s) => {
            let has_single = s.contains('\'');
            let has_double = s.contains('"');
            let q = if has_single && !has_double { '"' } else { '\'' };
            let mut out = String::new();
            out.push(q);
            for ch in s.chars() {
                match ch {
                    '\\' => out.push_str("\\\\"),
                    '\n' => out.push_str("\\n"),
                    '\r' => out.push_str("\\r"),
                    '\t' => out.push_str("\\t"),
                    c if c == q => {
                        out.push('\\');
                        out.push(c);
                    }
                    c if (c as u32) < 0x20 || c as u32 == 0x7f => {
                        out.push_str(&format!("\\x{:02x}", c as u32));
                    }
                    c => out.push(c),
                }
            }
            out.push(q);
            out
        }
        other => other.to_string(),
    }
}

fn value_truthy(v: Option<&Value>) -> bool {
    match v {
        None | Some(Value::Null) => false,
        Some(Value::Bool(b)) => *b,
        Some(Value::String(s)) => !s.is_empty(),
        Some(Value::Number(n)) => n.as_f64().map(|x| x != 0.0).unwrap_or(true),
        Some(Value::Array(a)) => !a.is_empty(),
        Some(Value::Object(o)) => !o.is_empty(),
    }
}

fn value_str(v: Option<&Value>) -> String {
    match v {
        Some(Value::String(s)) => s.clone(),
        _ => String::new(),
    }
}

// --------------------------------------------------------------------------
// 代理设置 / 替换表
// --------------------------------------------------------------------------

/// 读 `mw_voice_mod.cfg`，保留键的书写顺序。
pub fn load_cfg(base_dir: &str) -> Vec<(String, String)> {
    let p = Path::new(base_dir).join(CFG_FILE);
    let mut out: Vec<(String, String)> = Vec::new();
    if let Ok(txt) = std::fs::read_to_string(&p) {
        for line in txt.lines() {
            if let Some((k, v)) = line.split_once('=') {
                let k = k.trim().to_string();
                let v = v.trim().to_string();
                if let Some(slot) = out.iter_mut().find(|(ek, _)| *ek == k) {
                    slot.1 = v;
                } else {
                    out.push((k, v));
                }
            }
        }
    }
    out
}

pub fn cfg_get<'a>(cfg: &'a [(String, String)], key: &str) -> Option<&'a str> {
    cfg.iter().find(|(k, _)| k == key).map(|(_, v)| v.as_str())
}

pub fn cfg_set(cfg: &mut Vec<(String, String)>, key: &str, val: &str) {
    if let Some(slot) = cfg.iter_mut().find(|(k, _)| k == key) {
        slot.1 = val.to_string();
    } else {
        cfg.push((key.to_string(), val.to_string()));
    }
}

pub fn save_cfg(base_dir: &str, cfg: &[(String, String)]) {
    let p = Path::new(base_dir).join(CFG_FILE);
    let mut buf = String::new();
    for (k, v) in cfg {
        buf.push_str(&format!("{k}={v}\r\n"));
    }
    let _ = std::fs::write(&p, buf);
}

/// 两张替换表：语音 `{槽位名: wav路径}`、音效 `{(所属包, 音频名): wav路径}`。
#[derive(Clone, Debug, Default)]
pub struct RepTable {
    pub voice: Vec<(String, String)>,
    pub sfx: Vec<(String, String, String)>,
}

impl RepTable {
    pub fn get_voice(&self, name: &str) -> Option<&str> {
        self.voice.iter().find(|(k, _)| k == name).map(|(_, v)| v.as_str())
    }
    pub fn set_voice(&mut self, name: &str, wav: &str) {
        if let Some(slot) = self.voice.iter_mut().find(|(k, _)| k == name) {
            slot.1 = wav.to_string();
        } else {
            self.voice.push((name.to_string(), wav.to_string()));
        }
    }
    pub fn has_voice(&self, name: &str) -> bool {
        self.voice.iter().any(|(k, _)| k == name)
    }
    pub fn remove_voice(&mut self, name: &str) {
        self.voice.retain(|(k, _)| k != name);
    }
    pub fn get_sfx(&self, bundle: &str, name: &str) -> Option<&str> {
        self.sfx
            .iter()
            .find(|(b, n, _)| b == bundle && n == name)
            .map(|(_, _, v)| v.as_str())
    }
    pub fn set_sfx(&mut self, bundle: &str, name: &str, wav: &str) {
        if let Some(slot) = self.sfx.iter_mut().find(|(b, n, _)| b == bundle && n == name) {
            slot.2 = wav.to_string();
        } else {
            self.sfx.push((bundle.to_string(), name.to_string(), wav.to_string()));
        }
    }
    pub fn has_sfx(&self, bundle: &str, name: &str) -> bool {
        self.sfx.iter().any(|(b, n, _)| b == bundle && n == name)
    }
    pub fn remove_sfx(&mut self, bundle: &str, name: &str) {
        self.sfx.retain(|(b, n, _)| !(b == bundle && n == name));
    }
    pub fn clear(&mut self) {
        self.voice.clear();
        self.sfx.clear();
    }
    pub fn voice_keys(&self) -> HashSet<String> {
        self.voice.iter().map(|(k, _)| k.clone()).collect()
    }
    pub fn sfx_keys(&self) -> HashSet<(String, String)> {
        self.sfx.iter().map(|(b, n, _)| (b.clone(), n.clone())).collect()
    }
}

/// 等同于 Python `json.dump(d, f, ensure_ascii=False, indent=1)` 对固定结构的输出。
fn reps_json(t: &RepTable) -> String {
    let mut s = String::new();
    s.push_str("{\n \"version\": 1,\n \"voice\": {");
    if t.voice.is_empty() {
        s.push('}');
    } else {
        for (i, (n, p)) in t.voice.iter().filter(|(n, p)| !n.is_empty() && !p.is_empty()).enumerate() {
            if i > 0 {
                s.push(',');
            }
            s.push_str("\n  ");
            s.push_str(&serde_json::to_string(n).unwrap_or_default());
            s.push_str(": ");
            s.push_str(&serde_json::to_string(p).unwrap_or_default());
        }
        s.push_str("\n }");
    }
    s.push_str(",\n \"sfx\": [");
    let sfx: Vec<&(String, String, String)> = t
        .sfx
        .iter()
        .filter(|(b, n, p)| !b.is_empty() && !n.is_empty() && !p.is_empty())
        .collect();
    if !sfx.is_empty() {
        for (i, (b, n, p)) in sfx.iter().enumerate() {
            if i > 0 {
                s.push(',');
            }
            s.push_str("\n  [\n   ");
            s.push_str(&serde_json::to_string(b).unwrap_or_default());
            s.push_str(",\n   ");
            s.push_str(&serde_json::to_string(n).unwrap_or_default());
            s.push_str(",\n   ");
            s.push_str(&serde_json::to_string(p).unwrap_or_default());
            s.push_str("\n  ]");
        }
        s.push_str("\n ");
    }
    s.push_str("]\n}");
    s
}

pub fn reps_path(base_dir: &str) -> String {
    win_str(&Path::new(base_dir).join(REPS_FILE))
}

pub fn reps_bak_path(base_dir: &str) -> String {
    win_str(&Path::new(base_dir).join(REPS_BAK))
}

/// 写 `mw_voice_reps.json`（原子替换；失败静默，与旧版一致）。
pub fn save_reps(base_dir: &str, t: &RepTable) {
    let target = Path::new(base_dir).join(REPS_FILE);
    let tmp = Path::new(base_dir).join(format!("{REPS_FILE}.tmp"));
    let txt = reps_json(t).replace('\n', "\r\n");
    if std::fs::write(&tmp, txt).is_ok() {
        let _ = std::fs::rename(&tmp, &target);
    }
}

pub struct RepsLoad {
    pub table: RepTable,
    pub logs: Vec<String>,
    pub used_backup: bool,
}

/// 启动时读回替换表；主文件缺失用备份快照兜底，读回非空时刷新备份。
pub fn load_reps(base_dir: &str) -> RepsLoad {
    let mut logs = Vec::new();
    let mut p = Path::new(base_dir).join(REPS_FILE);
    let bak = Path::new(base_dir).join(REPS_BAK);
    let mut used_backup = false;
    if !p.is_file() && bak.is_file() {
        p = bak.clone();
        used_backup = true;
        logs.push(format!("替换表主文件缺失，已改用备份快照: {REPS_BAK}"));
    }
    let mut out = RepsLoad {
        table: RepTable::default(),
        logs: Vec::new(),
        used_backup,
    };
    if !p.is_file() {
        out.logs = logs;
        return out;
    }
    let txt = match std::fs::read_to_string(&p) {
        Ok(t) => t,
        Err(e) => {
            logs.push(format!("替换表读取失败（已忽略）: {e}"));
            out.logs = logs;
            return out;
        }
    };
    let d: Value = match serde_json::from_str(&txt) {
        Ok(v) => v,
        Err(e) => {
            logs.push(format!("替换表读取失败（已忽略）: {e}"));
            out.logs = logs;
            return out;
        }
    };
    if let Some(Value::Object(voice)) = d.get("voice") {
        for (n, w) in voice {
            if let (true, Some(Value::String(w))) = (!n.is_empty(), w.as_str().map(|_| w)) {
                out.table.set_voice(n, w);
            }
        }
    }
    if let Some(Value::Array(rows)) = d.get("sfx") {
        for row in rows {
            if let Value::Array(a) = row {
                if a.len() == 3 {
                    let all_ok = a.iter().all(|x| matches!(x, Value::String(s) if !s.is_empty()));
                    if all_ok {
                        let b = value_str(a.first());
                        let n = value_str(a.get(1));
                        let w = value_str(a.get(2));
                        out.table.set_sfx(&b, &n, &w);
                    }
                }
            }
        }
    }
    let nv = out.table.voice.len();
    let ns = out.table.sfx.len();
    if (nv > 0 || ns > 0) && p != bak {
        let _ = std::fs::copy(&p, &bak);
    }
    out.logs = logs;
    out
}

// --------------------------------------------------------------------------
// 分享包（.mwvpk / .mwspk）
// --------------------------------------------------------------------------

/// 要写进分享包的一条音频。
#[derive(Clone, Debug, Default)]
pub struct PackItem {
    pub name: String,
    pub bundle: String,
    pub blob: Vec<u8>,
    pub freq: u32,
    pub channels: usize,
    pub seconds: f64,
    pub source: String,
}

impl PackItem {
    /// 用编辑引擎的 Buffer 组装条目（统一导出成标准 WAV 字节）。
    pub fn from_buffer(name: &str, bundle: &str, buf: &crate::dsp::Buffer, source: &str) -> PackItem {
        PackItem {
            name: name.to_string(),
            bundle: bundle.to_string(),
            blob: crate::dsp::encode(buf, None, None),
            freq: buf.sr,
            channels: buf.channels(),
            seconds: crate::voice::round3(buf.duration()),
            source: source.to_string(),
        }
    }
}

#[derive(Serialize)]
struct VoiceEntryOut {
    name: String,
    file: String,
    size: usize,
    freq: u32,
    channels: usize,
    seconds: f64,
    source: String,
}

#[derive(Serialize)]
struct SfxEntryOut {
    bundle: String,
    name: String,
    file: String,
    size: usize,
    freq: u32,
    channels: usize,
    seconds: f64,
    source: String,
}

#[derive(Serialize)]
struct VoiceManifestOut {
    format: &'static str,
    name: String,
    author: String,
    created: String,
    app: String,
    lang: String,
    bundle: String,
    count: usize,
    entries: Vec<VoiceEntryOut>,
}

#[derive(Serialize)]
struct SfxManifestOut {
    format: &'static str,
    name: String,
    author: String,
    created: String,
    app: String,
    count: usize,
    entries: Vec<SfxEntryOut>,
}

fn write_zip(entries: Vec<(String, Vec<u8>)>) -> Result<Vec<u8>, String> {
    let mut zw = ZipWriter::new(Cursor::new(Vec::new()));
    let opt = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
    for (fname, data) in entries {
        zw.start_file(fname, opt).map_err(|e| e.to_string())?;
        zw.write_all(&data).map_err(|e| e.to_string())?;
    }
    let cur = zw.finish().map_err(|e| e.to_string())?;
    Ok(cur.into_inner())
}

fn finish_pack(path: &str, entries: Vec<(String, Vec<u8>)>) -> Result<(), String> {
    let tmp = format!("{path}.tmp");
    let res = (|| -> Result<(), String> {
        let bytes = write_zip(entries)?;
        std::fs::write(&tmp, &bytes).map_err(|e| e.to_string())?;
        std::fs::rename(&tmp, path).map_err(|e| e.to_string())?;
        Ok(())
    })();
    if res.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    res
}

fn reserve_entry_name(used: &mut HashSet<String>, base: &str) -> String {
    let mut fname = format!("{}/{}.wav", VPK_FILES_SUB, base);
    let mut i = 2;
    while used.contains(&fname.to_lowercase()) {
        fname = format!("{}/{} ({}).wav", VPK_FILES_SUB, base, i);
        i += 1;
    }
    used.insert(fname.to_lowercase());
    fname
}

/// 导出 `.mwvpk`：返回实际写入条数（0 表示没内容可导）。
pub fn voice_pack_export(
    path: &str,
    name: &str,
    author: &str,
    lang: &str,
    bundle: &str,
    items: &[PackItem],
    log: &mut dyn FnMut(&str),
) -> Result<usize, String> {
    if items.is_empty() {
        return Ok(0);
    }
    let pkg_name = if name.is_empty() {
        path_stem(path)
    } else {
        name.to_string()
    };
    let mut content: Vec<(String, Vec<u8>)> = Vec::new();
    let mut used: HashSet<String> = HashSet::new();
    let mut out_entries: Vec<VoiceEntryOut> = Vec::new();
    for it in items {
        let fname = reserve_entry_name(&mut used, &vpk_safe(&it.name));
        if it.blob.is_empty() {
            log(&format!("  导出跳过 {}：包内音频为空", it.name));
            continue;
        }
        content.push((fname.clone(), it.blob.clone()));
        out_entries.push(VoiceEntryOut {
            name: it.name.clone(),
            file: fname,
            size: it.blob.len(),
            freq: it.freq,
            channels: it.channels,
            seconds: it.seconds,
            source: it.source.clone(),
        });
    }
    if out_entries.is_empty() {
        return Err("所有素材都无法读取".to_string());
    }
    let man = VoiceManifestOut {
        format: VPK_FORMAT,
        name: pkg_name,
        author: author.to_string(),
        created: local_time_string(),
        app: format!("{APP_TITLE} v{APP_VER}"),
        lang: lang.to_string(),
        bundle: bundle.to_string(),
        count: out_entries.len(),
        entries: out_entries,
    };
    let mut zip_items: Vec<(String, Vec<u8>)> = Vec::new();
    zip_items.push(("README.txt".to_string(), VPK_README.as_bytes().to_vec()));
    zip_items.extend(content);
    let man_txt = serde_json::to_string_pretty(&man).map_err(|e| e.to_string())?;
    zip_items.push(("manifest.json".to_string(), man_txt.into_bytes()));
    let n = man.count;
    finish_pack(path, zip_items)?;
    Ok(n)
}

/// 导出 `.mwspk`：返回实际写入条数（0 表示没内容可导）。
pub fn sfx_pack_export(
    path: &str,
    name: &str,
    author: &str,
    items: &[PackItem],
    log: &mut dyn FnMut(&str),
) -> Result<usize, String> {
    if items.is_empty() {
        return Ok(0);
    }
    let pkg_name = if name.is_empty() {
        path_stem(path)
    } else {
        name.to_string()
    };
    let mut content: Vec<(String, Vec<u8>)> = Vec::new();
    let mut used: HashSet<String> = HashSet::new();
    let mut out_entries: Vec<SfxEntryOut> = Vec::new();
    for it in items {
        let fname = reserve_entry_name(&mut used, &vpk_safe(&it.name));
        if it.blob.is_empty() {
            log(&format!("  导出跳过 {}", it.name));
            continue;
        }
        content.push((fname.clone(), it.blob.clone()));
        out_entries.push(SfxEntryOut {
            bundle: it.bundle.clone(),
            name: it.name.clone(),
            file: fname,
            size: it.blob.len(),
            freq: it.freq,
            channels: it.channels,
            seconds: it.seconds,
            source: it.source.clone(),
        });
    }
    if out_entries.is_empty() {
        return Err("所有素材都无法读取".to_string());
    }
    let man = SfxManifestOut {
        format: SPK_FORMAT,
        name: pkg_name,
        author: author.to_string(),
        created: local_time_string(),
        app: format!("{APP_TITLE} v{APP_VER}"),
        count: out_entries.len(),
        entries: out_entries,
    };
    let mut zip_items: Vec<(String, Vec<u8>)> = Vec::new();
    zip_items.push(("README.txt".to_string(), SPK_README.as_bytes().to_vec()));
    zip_items.extend(content);
    let man_txt = serde_json::to_string_pretty(&man).map_err(|e| e.to_string())?;
    zip_items.push(("manifest.json".to_string(), man_txt.into_bytes()));
    let n = man.count;
    finish_pack(path, zip_items)?;
    Ok(n)
}

fn zip_manifest(path: &str) -> Result<(ZipArchive<Cursor<Vec<u8>>>, Value), String> {
    let bytes = std::fs::read(path).map_err(|e| e.to_string())?;
    let mut z = ZipArchive::new(Cursor::new(bytes)).map_err(|e| e.to_string())?;
    if z.by_name("manifest.json").is_err() {
        return Err("缺少 manifest.json（不是本工具的语音包）".to_string());
    }
    let buf = {
        let mut f = z.by_name("manifest.json").map_err(|e| e.to_string())?;
        let mut raw = Vec::new();
        f.read_to_end(&mut raw).map_err(|e| e.to_string())?;
        String::from_utf8(raw).map_err(|e| e.to_string())?
    };
    let man: Value = serde_json::from_str(&buf).map_err(|e| e.to_string())?;
    Ok((z, man))
}

/// 读包内 manifest.json（给界面做「是否覆盖已有」的预检）。
pub fn read_manifest(path: &str) -> Result<Value, String> {
    let (_z, man) = zip_manifest(path)?;
    Ok(man)
}

fn format_ok(man: &Value, prefix: &str) -> Result<(), String> {
    match man.get("format") {
        Some(Value::String(s)) if s.starts_with(prefix) => Ok(()),
        _ => Err(format!(
            "格式标识不认识：{}",
            py_repr(man.get("format").unwrap_or(&Value::Null))
        )),
    }
}

fn manifest_display_name(man: &Value, path: &str) -> String {
    if value_truthy(man.get("name")) {
        value_str(man.get("name"))
    } else {
        basename(path)
    }
}

fn import_entries(man: &Value) -> Vec<Value> {
    match man.get("entries") {
        Some(Value::Array(a)) => a.clone(),
        _ => Vec::new(),
    }
}

#[derive(Clone, Debug, Default)]
pub struct VoiceImport {
    pub written: usize,
    pub info: String,
    pub out_dir: String,
    pub updates: Vec<(String, String)>,
    pub skipped_dup: usize,
    pub bad: Vec<String>,
}

/// 读取 `.mwvpk` 并解包到 `_mw_voicepacks/<包名>/`；返回写回替换表的更新列表。
pub fn voice_pack_import(
    path: &str,
    base_dir: &str,
    existing: &HashSet<String>,
    overwrite: bool,
) -> Result<VoiceImport, String> {
    let (mut z, man) = zip_manifest(path)?;
    format_ok(&man, "MW-VOICE-PACK/")?;
    let raw_name = if value_truthy(man.get("name")) {
        value_str(man.get("name"))
    } else {
        path_stem(path)
    };
    let pname = vpk_safe(&raw_name);
    let outd_p = Path::new(base_dir).join(VPK_SUB).join(&pname);
    std::fs::create_dir_all(&outd_p).map_err(|e| e.to_string())?;
    let outd = win_str(&outd_p);
    let mut res = VoiceImport {
        out_dir: outd.clone(),
        ..Default::default()
    };
    for e in import_entries(&man) {
        let nm = value_str(e.get("name"));
        let fn_ = value_str(e.get("file"));
        if nm.is_empty() || fn_.is_empty() {
            continue;
        }
        let dst_p = outd_p.join(format!("{}.wav", vpk_safe(&nm)));
        let dst = win_str(&dst_p);
        if !overwrite && existing.contains(&nm) {
            res.skipped_dup += 1;
            continue;
        }
        let r = (|| -> Result<(), String> {
            let mut f = z.by_name(&fn_).map_err(|e| e.to_string())?;
            let mut data = Vec::new();
            f.read_to_end(&mut data).map_err(|e| e.to_string())?;
            drop(f);
            if data.is_empty() {
                return Err("包内音频为空".to_string());
            }
            std::fs::write(&dst_p, &data).map_err(|e| e.to_string())?;
            Ok(())
        })();
        match r {
            Ok(()) => {
                res.updates.push((nm, dst));
                res.written += 1;
            }
            Err(ex) => res.bad.push(format!("{nm}({ex})")),
        }
    }
    let mut parts: Vec<String> = Vec::new();
    parts.push(format!(
        "已从「{}」导入 {} 条语音",
        manifest_display_name(&man, path),
        res.written
    ));
    if value_truthy(man.get("author")) {
        parts.push(format!("作者：{}", value_str(man.get("author"))));
    }
    if res.skipped_dup > 0 {
        parts.push(format!("跳过已有 {} 条（保留本地）", res.skipped_dup));
    }
    if !res.bad.is_empty() {
        let head: Vec<&str> = res.bad.iter().take(3).map(|s| s.as_str()).collect();
        parts.push(format!("失败 {} 条：{}", res.bad.len(), head.join("、")));
    }
    parts.push(format!("解包目录：{outd}"));
    res.info = parts.join("\n");
    Ok(res)
}

#[derive(Clone, Debug, Default)]
pub struct SfxImport {
    pub written: usize,
    pub info: String,
    pub out_dir: String,
    pub updates: Vec<(String, String, String)>,
    pub skipped_dup: usize,
    pub unknown: Vec<String>,
    pub bad: Vec<String>,
}

/// 读取 `.mwspk` 并解包到 `_mw_sfxpacks/<包名>/`。
/// `known` 为空视为「本地音效库未扫描」，不做槽位校验。
pub fn sfx_pack_import(
    path: &str,
    base_dir: &str,
    existing: &HashSet<(String, String)>,
    overwrite: bool,
    known: &HashSet<(String, String)>,
    by_name: &HashMap<String, Vec<(String, String)>>,
) -> Result<SfxImport, String> {
    let (mut z, man) = zip_manifest(path)?;
    format_ok(&man, "MW-SFX-PACK/")?;
    let raw_name = if value_truthy(man.get("name")) {
        value_str(man.get("name"))
    } else {
        path_stem(path)
    };
    let pname = vpk_safe(&raw_name);
    let outd_p = Path::new(base_dir).join(SPK_SUB).join(&pname);
    std::fs::create_dir_all(&outd_p).map_err(|e| e.to_string())?;
    let outd = win_str(&outd_p);
    let mut res = SfxImport {
        out_dir: outd.clone(),
        ..Default::default()
    };
    let mut used_dst: HashSet<String> = HashSet::new();
    for e in import_entries(&man) {
        let nm = value_str(e.get("name"));
        let bf = value_str(e.get("bundle"));
        let fn_ = value_str(e.get("file"));
        if nm.is_empty() || fn_.is_empty() {
            continue;
        }
        let key: Option<(String, String)> = if !bf.is_empty() {
            Some((bf.clone(), nm.clone()))
        } else {
            match by_name.get(&nm) {
                Some(c) if c.len() == 1 => Some(c[0].clone()),
                _ => None,
            }
        };
        let key = match key {
            Some(k) if !known.is_empty() && !known.contains(&k) => {
                res.unknown.push(format!("{nm}@{bf}"));
                continue;
            }
            Some(k) => k,
            None => {
                res.unknown.push(nm.clone());
                continue;
            }
        };
        let base = vpk_safe(&nm);
        let mut dst_p = outd_p.join(format!("{base}.wav"));
        let mut i = 2;
        while used_dst.contains(&win_str(&dst_p).to_lowercase()) {
            dst_p = outd_p.join(format!("{base} ({i}).wav"));
            i += 1;
        }
        used_dst.insert(win_str(&dst_p).to_lowercase());
        if !overwrite && existing.contains(&key) {
            res.skipped_dup += 1;
            continue;
        }
        let r = (|| -> Result<(), String> {
            let mut f = z.by_name(&fn_).map_err(|e| e.to_string())?;
            let mut data = Vec::new();
            f.read_to_end(&mut data).map_err(|e| e.to_string())?;
            drop(f);
            if data.is_empty() {
                return Err("包内音频为空".to_string());
            }
            std::fs::write(&dst_p, &data).map_err(|e| e.to_string())?;
            Ok(())
        })();
        match r {
            Ok(()) => {
                res.updates.push((key.0, key.1, win_str(&dst_p)));
                res.written += 1;
            }
            Err(ex) => res.bad.push(format!("{nm}({ex})")),
        }
    }
    let mut parts: Vec<String> = Vec::new();
    parts.push(format!(
        "已从「{}」导入 {} 条音效",
        manifest_display_name(&man, path),
        res.written
    ));
    if value_truthy(man.get("author")) {
        parts.push(format!("作者：{}", value_str(man.get("author"))));
    }
    if res.skipped_dup > 0 {
        parts.push(format!("跳过已有 {} 条（保留本地）", res.skipped_dup));
    }
    if !res.unknown.is_empty() {
        let head: Vec<&str> = res.unknown.iter().take(3).map(|s| s.as_str()).collect();
        let dots = if res.unknown.len() > 3 { " …" } else { "" };
        parts.push(format!(
            "跳过 {} 条（本地音效库里找不到对应槽位，可能游戏版本不同）：{}{}",
            res.unknown.len(),
            head.join("、"),
            dots
        ));
    }
    if !res.bad.is_empty() {
        let head: Vec<&str> = res.bad.iter().take(3).map(|s| s.as_str()).collect();
        parts.push(format!("失败 {} 条：{}", res.bad.len(), head.join("、")));
    }
    parts.push(format!("解包目录：{outd}"));
    res.info = parts.join("\n");
    Ok(res)
}
