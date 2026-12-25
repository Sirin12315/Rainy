use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::audio;
use crate::audiopack::{parse_clip, patch_clip, py_bytes_repr, ClipFields};
use crate::voice::round3;

pub const DATA_SUBDIR: &str = "Modern Warships_Data";
pub const CACHE_NAME: &str = "_mw_builtin_catalog.json";
pub const CACHE_VERSION: i32 = 1;

pub const BUILTIN_CATEGORIES: [(&str, &str); 12] = [
    ("雷达告警", "锁定 / 被锁定 / 发现目标告警"),
    ("武器音效", "舰炮 / 火箭炮 / 电磁炮 / 激光 / 装填"),
    ("爆炸撞击", "爆炸、外星 Boss 大招"),
    ("弹药飞掠", "炮弹与导弹掠过"),
    ("道具技能", "补给、声呐、增益"),
    ("开箱抽奖", "补给箱开启 / 摇晃 / 掉落"),
    ("单位载具", "档位、倒车、直升机回收、推力"),
    ("环境音", "海面 / 水下 / 风雨雷暴循环"),
    ("战场播报", "开局、结算、阵亡、占点"),
    ("界面音", "按钮 / 升级 / 奖励 / 开关"),
    ("音乐OST", "主菜单与地图 BGM"),
    ("其他", "未归类"),
];

const RULES: [(&str, &[&str]); 11] = [
    ("雷达告警", &["radar_locking", "radar_locked", "locked_near_loop", "locked_far_loop", "spot_alarm", "bonus_alarm"]),
    ("音乐OST", &["_ost"]),
    ("环境音", &["_amb_loop", "lightning_far", "reb_loop"]),
    ("弹药飞掠", &["_flyby_", "flyby_"]),
    ("开箱抽奖", &["lootbox_"]),
    ("道具技能", &["consumable_", "buff_", "sonar_", "service"]),
    ("单位载具", &["gear_", "gaer_", "pushback", "return_helicopter"]),
    ("战场播报", &["round_start", "round_end", "battlestart", "flagpoint", "playerdie"]),
    ("武器音效", &["mrl", "railgun", "broomstickrocket", "small_missile", "pulselaser", "rocket_", "deck_reload", "m197", "alienbossult_sfx_prepare", "fireworks_launch", "fireworks_01"]),
    ("爆炸撞击", &["explosion", "damage", "fireworks_expl"]),
    ("界面音", &["_ui", "ui_", "blop", "timer-ticks"]),
];

pub fn classify(name: &str) -> String {
    let n = name.to_lowercase();
    for (cat, keys) in RULES {
        for k in keys {
            if n.contains(k) {
                return cat.to_string();
            }
        }
    }
    "其他".to_string()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BuiltinClip {
    pub name: String,
    pub length: f64,
    pub channels: i32,
    pub freq: i32,
    #[serde(default)]
    pub codec: String,
    pub offset: i64,
    pub size: i64,
    #[serde(default)]
    pub source: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BuiltinFile {
    pub file: String,
    pub category: String,
    pub size: u64,
    #[serde(default)]
    pub source: String,
    pub clips: Vec<BuiltinClip>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct BuiltinCache {
    version: i32,
    game_dir: String,
    time: f64,
    fingerprint: BTreeMap<String, [i64; 2]>,
    files: Vec<BuiltinFile>,
}

pub fn data_dir_of(game_dir: &str) -> String {
    Path::new(game_dir).join(DATA_SUBDIR).to_string_lossy().into_owned()
}

pub fn list_assets(data_dir: &str) -> Vec<String> {
    let p = Path::new(data_dir);
    if !p.is_dir() {
        return Vec::new();
    }
    let mut out = Vec::new();
    if let Ok(rd) = std::fs::read_dir(p) {
        for e in rd.flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            if name.ends_with(".assets") && name != "globalgamemanagers.assets" {
                out.push(name);
            }
        }
    }
    out.sort();
    out
}

struct ProbeClip {
    fields: ClipFields,
    obj_start: u64,
}

/// Reads every AudioClip's raw fields from a serialized .assets file.
fn probe_clips(path: &str) -> Result<Vec<ProbeClip>, String> {
    let studio = crate::unity::open_studio(Path::new(path)).map_err(|e| format!("{e}"))?;
    let col = studio.collection();
    let mut out = Vec::new();
    for loaded in col.serialized_files() {
        let sf = &loaded.file;
        let fmt = sf.header.version.0;
        for (oi, obj) in sf.objects.iter().enumerate() {
            if obj.class_id != 83 {
                continue;
            }
            let Ok(raw) = sf.read_object_bytes(oi, 1 << 20) else {
                continue;
            };
            if let Ok(fields) = parse_clip(&raw, obj.byte_start, fmt, sf.target_platform) {
                out.push(ProbeClip {
                    fields,
                    obj_start: obj.byte_start,
                });
            }
        }
    }
    Ok(out)
}

fn read_codec(data_dir: &str, source: &str, offset: i64) -> String {
    if offset < 0 {
        return String::new();
    }
    let p = Path::new(data_dir).join(source);
    let Ok(mut f) = std::fs::File::open(p) else {
        return String::new();
    };
    if f.seek(SeekFrom::Start(offset as u64)).is_err() {
        return String::new();
    }
    let mut head = [0u8; 28];
    match f.read_exact(&mut head) {
        Ok(()) => audio::fsb5_info(&head).map(|i| i.codec).unwrap_or_default(),
        Err(_) => String::new(),
    }
}

fn probe_one(path: &str, data_dir: &str) -> Result<(Vec<BuiltinClip>, Vec<String>), String> {
    let clips_raw = probe_clips(path)?;
    let mut clips = Vec::new();
    let mut sources: BTreeSet<String> = BTreeSet::new();
    for pc in clips_raw {
        let f = &pc.fields;
        if f.size <= 0 || f.source.is_empty() {
            continue;
        }
        let codec = read_codec(data_dir, &f.source, f.offset);
        sources.insert(f.source.clone());
        clips.push(BuiltinClip {
            name: f.name.clone(),
            length: round3(f.length as f64),
            channels: f.channels,
            freq: f.freq,
            codec,
            offset: f.offset,
            size: f.size,
            source: f.source.clone(),
        });
    }
    Ok((clips, sources.into_iter().collect()))
}

fn split_files(clips: Vec<BuiltinClip>, file_name: &str, size: u64, source: &str) -> Vec<BuiltinFile> {
    let mut by: HashMap<String, Vec<BuiltinClip>> = HashMap::new();
    for c in clips {
        by.entry(classify(&c.name)).or_default().push(c);
    }
    let mut out = Vec::new();
    for (cat, _) in BUILTIN_CATEGORIES {
        if let Some(mut list) = by.remove(cat) {
            list.sort_by(|a, b| a.name.cmp(&b.name));
            out.push(BuiltinFile {
                file: file_name.to_string(),
                category: cat.to_string(),
                size,
                source: source.to_string(),
                clips: list,
            });
        }
    }
    out
}

pub fn scan(
    game_dir: &str,
    mut progress: Option<&mut dyn FnMut(usize, usize, &str)>,
) -> Result<Vec<BuiltinFile>, String> {
    let dd = data_dir_of(game_dir);
    if !Path::new(&dd).is_dir() {
        return Err(format!("找不到游戏数据目录：{dd}"));
    }
    let files = list_assets(&dd);
    let total = files.len();
    let mut out = Vec::new();
    for (i, fn_) in files.iter().enumerate() {
        let p = Path::new(&dd).join(fn_);
        let (clips, sources) = probe_one(&p.to_string_lossy(), &dd).unwrap_or_default();
        if !clips.is_empty() {
            let size = std::fs::metadata(&p).map(|m| m.len()).unwrap_or(0);
            let src0 = sources.first().cloned().unwrap_or_default();
            out.extend(split_files(clips, fn_, size, &src0));
        }
        if let Some(pr) = progress.as_deref_mut() {
            pr(i + 1, total, fn_);
        }
    }
    Ok(out)
}

pub fn catalog_stats(files: &[BuiltinFile]) -> Value {
    let mut clips = 0usize;
    let mut seen: BTreeSet<String> = BTreeSet::new();
    let mut size = 0u64;
    let mut by_cat: BTreeMap<String, (usize, usize)> = BTreeMap::new();
    for b in files {
        clips += b.clips.len();
        let ent = by_cat.entry(b.category.clone()).or_insert((0, 0));
        ent.0 += b.clips.len();
        ent.1 += 1;
        if seen.insert(b.file.clone()) {
            size += b.size;
        }
    }
    let mut cat_json = serde_json::Map::new();
    for (k, (c, n)) in by_cat {
        cat_json.insert(k, json!({"clips": c, "files": n}));
    }
    json!({
        "files": seen.len(),
        "clips": clips,
        "by_cat": Value::Object(cat_json),
        "size": size
    })
}

fn fingerprint(game_dir: &str) -> BTreeMap<String, [i64; 2]> {
    let dd = data_dir_of(game_dir);
    let mut fp = BTreeMap::new();
    for f in list_assets(&dd) {
        if let Ok(md) = std::fs::metadata(Path::new(&dd).join(&f)) {
            let mtime = md
                .modified()
                .ok()
                .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                .map(|d| d.as_secs() as i64)
                .unwrap_or(0);
            fp.insert(f, [mtime, md.len() as i64]);
        }
    }
    fp
}

fn normcase(s: &str) -> String {
    s.replace('/', "\\").to_lowercase()
}

pub fn load_cache(base: &str, game_dir: &str) -> Option<Vec<BuiltinFile>> {
    let p = Path::new(base).join(CACHE_NAME);
    let bytes = std::fs::read(&p).ok()?;
    let d: BuiltinCache = serde_json::from_slice(&bytes).ok()?;
    if d.version != CACHE_VERSION
        || normcase(&d.game_dir) != normcase(game_dir)
        || d.fingerprint != fingerprint(game_dir)
    {
        return None;
    }
    Some(d.files)
}

fn save_cache(base: &str, game_dir: &str, files: &[BuiltinFile]) {
    let d = BuiltinCache {
        version: CACHE_VERSION,
        game_dir: game_dir.to_string(),
        time: SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs_f64())
            .unwrap_or(0.0),
        fingerprint: fingerprint(game_dir),
        files: files.to_vec(),
    };
    if let Ok(s) = serde_json::to_string(&d) {
        let _ = std::fs::write(Path::new(base).join(CACHE_NAME), s.as_bytes());
    }
}

pub fn get_catalog(
    base: &str,
    game_dir: &str,
    force: bool,
    progress: Option<&mut dyn FnMut(usize, usize, &str)>,
) -> Result<Vec<BuiltinFile>, String> {
    if !force {
        if let Some(c) = load_cache(base, game_dir) {
            return Ok(c);
        }
    }
    let files = scan(game_dir, progress)?;
    save_cache(base, game_dir, &files);
    Ok(files)
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BuiltinEntry {
    pub index: usize,
    pub name: String,
    pub offset: i64,
    pub size: i64,
    pub length: f64,
    pub channels: i32,
    pub freq: i32,
    #[serde(default)]
    pub codec: String,
    #[serde(default)]
    pub source: String,
}

#[derive(Debug, Clone)]
pub struct BuiltinPack {
    pub path: String,
    pub data_dir: String,
    pub file: String,
    pub entries: Vec<BuiltinEntry>,
}

impl BuiltinPack {
    pub fn resource_size(&self) -> i64 {
        self.entries.iter().map(|e| e.offset + e.size).max().unwrap_or(0)
    }

    pub fn blob_of(&self, e: &BuiltinEntry) -> Result<Vec<u8>, String> {
        let rp = Path::new(&self.data_dir).join(&e.source);
        let mut f = std::fs::File::open(&rp).map_err(|err| format!("{err}"))?;
        f.seek(SeekFrom::Start(e.offset.max(0) as u64))
            .map_err(|err| format!("{err}"))?;
        let mut buf = vec![0u8; e.size.max(0) as usize];
        let mut got = 0usize;
        while got < buf.len() {
            match f.read(&mut buf[got..]) {
                Ok(0) => break,
                Ok(n) => got += n,
                Err(err) => return Err(format!("{err}")),
            }
        }
        buf.truncate(got);
        Ok(buf)
    }

    pub fn decode_entry_wav(&self, e: &BuiltinEntry) -> Result<Vec<u8>, String> {
        let blob = self.blob_of(e)?;
        if blob.len() < 4 || &blob[..4] != b"FSB5" {
            return Err(format!(
                "「{}」的数据不是 FSB5 块（前 4 字节 {}）",
                e.name,
                py_bytes_repr(&blob)
            ));
        }
        audio::decode_fsb5_wav(&blob, Some(16)).map_err(|err| {
            if err.contains("FMOD") {
                format!("FMOD 未返回音频数据: {}", e.name)
            } else {
                err
            }
        })
    }
}

pub fn load_builtin_pack(assets_path: &str, data_dir: &str) -> Result<BuiltinPack, String> {
    let p = Path::new(assets_path);
    if !p.is_file() {
        return Err(format!("文件不存在: {assets_path}"));
    }
    let dd = if data_dir.is_empty() {
        p.parent()
            .map(|x| x.to_string_lossy().into_owned())
            .unwrap_or_default()
    } else {
        data_dir.to_string()
    };
    let clips_raw = probe_clips(assets_path).map_err(|e| format!("{e}"))?;
    let mut entries: Vec<BuiltinEntry> = clips_raw
        .into_iter()
        .filter_map(|pc| {
            let f = &pc.fields;
            if f.size <= 0 || f.source.is_empty() {
                return None;
            }
            Some(BuiltinEntry {
                index: 0,
                name: f.name.clone(),
                offset: f.offset,
                size: f.size,
                length: f.length as f64,
                channels: f.channels,
                freq: f.freq,
                codec: String::new(),
                source: f.source.clone(),
            })
        })
        .collect();
    entries.sort_by_key(|e| e.offset);
    for (i, e) in entries.iter_mut().enumerate() {
        e.index = i;
    }
    Ok(BuiltinPack {
        path: assets_path.to_string(),
        data_dir: dd,
        file: p
            .file_name()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default(),
        entries,
    })
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BuiltinReplaced {
    pub name: String,
    pub wav: String,
    pub old: f64,
    pub new: f64,
    pub freq: i32,
    pub channels: i32,
    pub mode: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BuiltinSkipped {
    pub name: String,
    pub reason: String,
    pub wav: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct BuiltinStats {
    pub replaced: Vec<BuiltinReplaced>,
    pub skipped: Vec<BuiltinSkipped>,
    pub unchanged: i64,
    pub files: Vec<String>,
    pub grew: usize,
    pub inplace: usize,
    pub out_dir: String,
    pub out_size: u64,
}

fn read_blob_file(rp: &Path, off: i64, size: i64) -> Result<Vec<u8>, String> {
    if off < 0 || size < 0 {
        return Err("偏移或大小无效".into());
    }
    let mut f = std::fs::File::open(rp).map_err(|e| format!("{e}"))?;
    f.seek(SeekFrom::Start(off as u64)).map_err(|e| format!("{e}"))?;
    let mut buf = vec![0u8; size as usize];
    let mut got = 0usize;
    while got < buf.len() {
        match f.read(&mut buf[got..]) {
            Ok(0) => break,
            Ok(n) => got += n,
            Err(e) => return Err(format!("{e}")),
        }
    }
    buf.truncate(got);
    Ok(buf)
}

pub fn build_one(
    game_dir: &str,
    file_name: &str,
    replacements: &[(String, String)],
    out_dir: &str,
    keep_format: bool,
    mut progress: Option<&mut dyn FnMut(usize, usize, &str)>,
) -> Result<BuiltinStats, String> {
    let dd = data_dir_of(game_dir);
    let src_assets = Path::new(&dd).join(file_name);
    if !src_assets.is_file() {
        return Err(format!("游戏里找不到 {file_name}"));
    }
    std::fs::create_dir_all(out_dir).map_err(|e| format!("{e}"))?;
    let dst_assets = Path::new(out_dir).join(file_name);
    std::fs::copy(&src_assets, &dst_assets).map_err(|e| format!("{e}"))?;

    let clips_raw = probe_clips(&src_assets.to_string_lossy())?;
    let mut res_files: BTreeSet<String> = BTreeSet::new();
    for pc in &clips_raw {
        if !pc.fields.source.is_empty() {
            res_files.insert(pc.fields.source.clone());
        }
    }
    for rn in &res_files {
        let sp = Path::new(&dd).join(rn);
        if sp.is_file() {
            std::fs::copy(&sp, Path::new(out_dir).join(rn)).map_err(|e| format!("{e}"))?;
        }
    }
    let mut dst_bytes = std::fs::read(&dst_assets).map_err(|e| format!("{e}"))?;
    let mut stats = BuiltinStats {
        out_dir: out_dir.to_string(),
        ..Default::default()
    };
    let total = replacements.len().max(1);
    let mut done = 0usize;
    let mut hit: BTreeSet<String> = BTreeSet::new();

    for pc in &clips_raw {
        let nm = pc.fields.name.clone();
        let Some((_, wav)) = replacements
            .iter()
            .rev()
            .find(|(k, v)| *k == nm && !v.is_empty())
        else {
            continue;
        };
        hit.insert(nm.clone());
        done += 1;
        if let Some(p) = progress.as_deref_mut() {
            p(done, total, &nm);
        }
        let attempt: Result<BuiltinReplaced, String> = (|| {
            let f = &pc.fields;
            if f.source.is_empty() {
                return Err("该音频没有外部 .resource 引用".into());
            }
            let rp = Path::new(out_dir).join(&f.source);
            let off = f.offset;
            let size = f.size;
            let blob = read_blob_file(&rp, off, size)?;
            if blob.len() < 4 || &blob[..4] != b"FSB5" {
                return Err(format!(
                    "原数据不是 FSB5 块（前 4 字节 {}）",
                    py_bytes_repr(&blob)
                ));
            }
            let (samples, mut sr, src_ch) = audio::load_wav(Path::new(wav))?;
            let old_len = f.length as f64;
            let old_freq = f.freq;
            let target_sr = if keep_format && audio::FREQ_TABLE.contains(&(old_freq.max(0) as u32)) {
                old_freq as u32
            } else {
                44100
            };
            let mut a = samples;
            let mut ch = src_ch as usize;
            if sr != target_sr {
                a = audio::resample_to(&a, ch, sr, target_sr);
                sr = target_sr;
            }
            let (aa, cch) = audio::adapt_channels(&a, ch, f.channels);
            a = aa;
            ch = cch;
            if ch == 0 {
                return Err("声道数为 0".into());
            }
            let frames = a.len() / ch;
            let mut pcm = Vec::with_capacity(a.len() * 2);
            for s in &a {
                pcm.extend_from_slice(&s.to_le_bytes());
            }
            let new_blob = audio::build_fsb5_pcm16(&pcm, frames, ch as u32, sr);
            let (new_off, mode);
            if new_blob.len() <= size as usize {
                let mut file = std::fs::OpenOptions::new()
                    .read(true)
                    .write(true)
                    .open(&rp)
                    .map_err(|e| format!("{e}"))?;
                file.seek(SeekFrom::Start(off as u64)).map_err(|e| format!("{e}"))?;
                file.write_all(&new_blob).map_err(|e| format!("{e}"))?;
                stats.inplace += 1;
                new_off = off;
                mode = "inplace";
            } else {
                new_off = std::fs::metadata(&rp).map(|m| m.len()).unwrap_or(0) as i64;
                let mut file = std::fs::OpenOptions::new()
                    .append(true)
                    .open(&rp)
                    .map_err(|e| format!("{e}"))?;
                file.write_all(&new_blob).map_err(|e| format!("{e}"))?;
                stats.grew += 1;
                mode = "append";
            }
            let new_len = frames as f64 / sr as f64;
            let abs = pc.obj_start as usize;
            if abs >= dst_bytes.len() {
                return Err("AudioClip 对象偏移超出文件".into());
            }
            patch_clip(
                &mut dst_bytes[abs..],
                f,
                new_off,
                new_blob.len() as i64,
                new_len as f32,
                ch as i32,
                sr as i32,
            );
            Ok(BuiltinReplaced {
                name: nm.clone(),
                wav: Path::new(wav)
                    .file_name()
                    .map(|s| s.to_string_lossy().into_owned())
                    .unwrap_or_else(|| wav.clone()),
                old: old_len,
                new: new_len,
                freq: sr as i32,
                channels: ch as i32,
                mode: mode.to_string(),
            })
        })();
        match attempt {
            Ok(r) => stats.replaced.push(r),
            Err(err) => stats.skipped.push(BuiltinSkipped {
                name: nm.clone(),
                reason: err,
                wav: wav.clone(),
            }),
        }
    }

    for (nm, wav) in replacements {
        if !hit.contains(nm) {
            stats.skipped.push(BuiltinSkipped {
                name: nm.clone(),
                wav: wav.clone(),
                reason: "该文件里没有这个音频名".into(),
            });
        }
    }

    std::fs::write(&dst_assets, &dst_bytes).map_err(|e| format!("{e}"))?;

    let mut files: BTreeSet<String> = res_files.clone();
    files.insert(file_name.to_string());
    stats.unchanged = res_files.len() as i64
        - stats.replaced.len() as i64
        - stats.skipped.len() as i64;
    if stats.unchanged < 0 {
        stats.unchanged = 0;
    }
    stats.files = files.into_iter().collect();
    let mut out_size = 0u64;
    for f in &stats.files {
        let p = Path::new(out_dir).join(f);
        if let Ok(md) = std::fs::metadata(p) {
            out_size += md.len();
        }
    }
    stats.out_size = out_size;
    Ok(stats)
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BuiltinBuildResult {
    pub bundle: String,
    pub out: String,
    pub ok: bool,
    pub stats: Option<BuiltinStats>,
    pub error: String,
}

pub fn build_many(
    game_dir: &str,
    plan: &BTreeMap<String, BTreeMap<String, String>>,
    out_dir: &str,
    keep_format: bool,
    mut progress: Option<&mut dyn FnMut(usize, usize, &str)>,
) -> Vec<BuiltinBuildResult> {
    let _ = std::fs::create_dir_all(out_dir);
    let total = plan.len();
    let mut res = Vec::new();
    for (i, (fn_, reps)) in plan.iter().enumerate() {
        if let Some(p) = progress.as_deref_mut() {
            p(i, total, fn_);
        }
        let out = Path::new(out_dir).join(fn_).to_string_lossy().into_owned();
        let vec: Vec<(String, String)> = reps.iter().map(|(k, v)| (k.clone(), v.clone())).collect();
        match build_one(game_dir, fn_, &vec, out_dir, keep_format, None) {
            Ok(st) => res.push(BuiltinBuildResult {
                bundle: fn_.clone(),
                out,
                ok: true,
                stats: Some(st),
                error: String::new(),
            }),
            Err(e) => res.push(BuiltinBuildResult {
                bundle: fn_.clone(),
                out,
                ok: false,
                stats: None,
                error: e,
            }),
        }
    }
    if let Some(p) = progress.as_deref_mut() {
        p(total, total, "完成");
    }
    res
}

pub fn verify(out_dir: &str, file_name: &str) -> Result<Value, String> {
    let p = Path::new(out_dir).join(file_name);
    let clips_raw = probe_clips(&p.to_string_lossy())?;
    let mut entries: Vec<(String, String, i64, i64)> = Vec::new();
    let mut res_max: BTreeMap<String, i64> = BTreeMap::new();
    for pc in &clips_raw {
        let f = &pc.fields;
        if f.source.is_empty() || f.size <= 0 {
            continue;
        }
        entries.push((f.name.clone(), f.source.clone(), f.offset, f.size));
        let cur = res_max.entry(f.source.clone()).or_insert(0);
        *cur = (*cur).max(f.offset + f.size);
    }
    let mut ok_range = true;
    let mut head_ok: BTreeMap<String, bool> = BTreeMap::new();
    for (nm, src, off, size) in &entries {
        let rp = Path::new(out_dir).join(src);
        let len = std::fs::metadata(&rp).map(|m| m.len() as i64).unwrap_or(-1);
        if len < 0 || *off < 0 || off + size > len {
            ok_range = false;
            continue;
        }
        if !head_ok.contains_key(nm) {
            let ok = read_blob_file(&rp, *off, 4)
                .map(|b| b == b"FSB5")
                .unwrap_or(false);
            head_ok.insert(nm.clone(), ok);
        }
    }
    let fsb5_ok = if head_ok.is_empty() {
        false
    } else {
        head_ok.values().all(|v| *v)
    };
    let need: serde_json::Map<String, Value> =
        res_max.into_iter().map(|(k, v)| (k, json!(v))).collect();
    Ok(json!({
        "entries": entries.len(),
        "names": entries.iter().map(|e| e.0.clone()).collect::<Vec<_>>(),
        "range_ok": ok_range,
        "fsb5_ok": fsb5_ok,
        "resource_need": Value::Object(need),
    }))
}
