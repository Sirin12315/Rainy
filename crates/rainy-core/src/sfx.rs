use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::voice::{build_voice_bundle, load_voice_pack, round3, BuildStats, VerifyResult};

pub const CATEGORIES: [(&str, &str); 11] = [
    ("雷达告警", "锁定 / 被锁定 / 发现目标告警（内置资源）"),
    ("武器音效", "舰炮 / CIWS / 导弹 / 电磁炮 / 炸弹 / 装填"),
    ("爆炸撞击", "爆炸、核弹、场景破坏、命中撞击"),
    ("单位载具", "舰船引擎·号角·警报·倒车、战机与直升机旋翼"),
    ("弹药飞掠", "炮弹与导弹掠过时的 FlyBy 音"),
    ("道具技能", "补给技能：治疗 / 烟雾 / 声呐 / 加速"),
    ("开箱抽奖", "补给箱开启 / 摇晃 / 掉落"),
    ("环境音", "雷声等环境氛围"),
    ("战场播报", "英文占点 / 胜负播报"),
    ("音乐OST", "主菜单、地图 BGM、活动主题曲"),
    ("界面音", "UI 交互音"),
];

pub const RAW_KEYWORDS: [&str; 3] = ["sounds", "music", "voices"];
pub const W64_REL: &str = "Modern Warships_Data/StreamingAssets/aa/w64";
pub const CACHE_NAME: &str = "_mw_audio_catalog.json";
pub const CACHE_VERSION: i32 = 2;

fn leaf_key(key: &str) -> Option<&'static str> {
    Some(match key {
        "特效_weapons" => "武器音效",
        "特效_explosions" => "爆炸撞击",
        "特效_props" => "道具技能",
        "特效_lootboxes" => "开箱抽奖",
        "单位载具" => "单位载具",
        "环境" => "环境音",
        "战场播报" => "战场播报",
        "音乐OST" => "音乐OST",
        "语音包" => "语音包",
        "weapons" => "武器音效",
        "ships" => "单位载具",
        "fighters" => "单位载具",
        "ui" => "界面音",
        _ => return None,
    })
}

fn pre_key(key: &str) -> Option<&'static str> {
    Some(match key {
        "weapons" => "武器音效",
        "ships" => "单位载具",
        "fighters" => "单位载具",
        "helicopters" => "单位载具",
        "unmannedvehicles" => "单位载具",
        "projectiles" => "弹药飞掠",
        "ui" => "界面音",
        _ => return None,
    })
}

pub fn norm_name(fn_: &str) -> String {
    let mut n = if fn_.ends_with(".bundle") {
        fn_[..fn_.len() - 7].to_string()
    } else {
        fn_.to_string()
    };
    if let Some(rest) = n.strip_prefix("contentseparated_assets_") {
        n = rest.to_string();
    }
    for p in ["assets_", "addressables_", "content_"] {
        if let Some(rest) = n.strip_prefix(p) {
            n = rest.to_string();
        }
    }
    n
}

pub fn classify(fn_: &str) -> String {
    let n = norm_name(fn_);
    if let Some(rest) = n.strip_prefix("scriptableobjects_sounds_") {
        let key = rest.split('_').next().unwrap_or("");
        return pre_key(key).unwrap_or("其他").to_string();
    }
    let key: String = if let Some(rest) = n.strip_prefix("sounds_vfx_") {
        format!("特效_{}", rest.split('_').next().unwrap_or(""))
    } else if n.starts_with("music_") {
        "音乐OST".into()
    } else if n.starts_with("voices_") {
        "语音包".into()
    } else if n.starts_with("sounds_units_") || n.starts_with("sounds_fighters_") {
        "单位载具".into()
    } else if n.starts_with("sounds_ambient_") {
        "环境".into()
    } else if n.starts_with("sounds_voices_") {
        "战场播报".into()
    } else if let Some(rest) = n.strip_prefix("sounds_") {
        rest.split('_').next().unwrap_or("").to_string()
    } else {
        n.split('_').next().unwrap_or("").to_string()
    };
    leaf_key(&key).unwrap_or("其他").to_string()
}

pub fn is_voice_bundle(fn_: &str) -> bool {
    norm_name(fn_).starts_with("voices_")
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Clip {
    pub name: String,
    pub length: f64,
    pub channels: i32,
    pub freq: i32,
    pub codec: String,
    pub offset: u64,
    pub size: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BundleInfo {
    pub file: String,
    pub category: String,
    pub pack_type: String,
    pub size: u64,
    pub clips: Vec<Clip>,
}

impl BundleInfo {
    pub fn clip_count(&self) -> usize {
        self.clips.len()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AudioCache {
    pub version: i32,
    pub game_dir: String,
    pub time: f64,
    pub bundles: Vec<BundleInfo>,
}

pub fn w64_of(game_dir: &str) -> Option<String> {
    let p = Path::new(game_dir).join(W64_REL);
    if p.is_dir() {
        Some(p.to_string_lossy().into_owned())
    } else {
        None
    }
}

pub fn scan(
    game_dir: &str,
    with_codec: bool,
    mut progress: Option<&mut dyn FnMut(usize, usize, &str)>,
) -> Result<Vec<BundleInfo>, String> {
    let w64 = w64_of(game_dir)
        .ok_or_else(|| format!("找不到音频目录：{}", Path::new(game_dir).join(W64_REL).display()))?;
    let rd = std::fs::read_dir(&w64).map_err(|e| format!("{e}"))?;
    let mut files: Vec<String> = Vec::new();
    for ent in rd.flatten() {
        let name = ent.file_name().to_string_lossy().into_owned();
        if !name.ends_with(".bundle") {
            continue;
        }
        let lower = name.to_lowercase();
        if !RAW_KEYWORDS.iter().any(|k| lower.contains(k)) {
            continue;
        }
        if is_voice_bundle(&name) {
            continue;
        }
        files.push(name);
    }
    files.sort();
    let total = files.len();
    let mut out = Vec::new();
    for (i, fn_) in files.iter().enumerate() {
        let p = Path::new(&w64).join(fn_);
        if let Ok(pack) = load_voice_pack(&p.to_string_lossy()) {
            let mut clips: Vec<Clip> = pack
                .entries
                .iter()
                .map(|e| {
                    let mut codec = e.codec.clone();
                    if with_codec {
                        let off = e.offset as usize;
                        if off + 28 <= pack.resource.len() {
                            if let Some(info) = crate::audio::fsb5_info(&pack.resource[off..off + 28]) {
                                codec = info.codec;
                            }
                        }
                    }
                    Clip {
                        name: e.name.clone(),
                        length: round3(e.length),
                        channels: e.channels,
                        freq: e.freq,
                        codec,
                        offset: e.offset,
                        size: e.size,
                    }
                })
                .collect();
            clips.sort_by(|a, b| a.name.cmp(&b.name));
            if !clips.is_empty() {
                let size = std::fs::metadata(&p).map(|m| m.len()).unwrap_or(0);
                out.push(BundleInfo {
                    file: fn_.clone(),
                    category: classify(fn_),
                    pack_type: if clips.len() == 1 { "leaf".into() } else { "preset".into() },
                    size,
                    clips,
                });
            }
        }
        if let Some(pr) = progress.as_deref_mut() {
            if i % 10 == 0 || i == total - 1 {
                pr(i + 1, total, fn_);
            }
        }
    }
    Ok(out)
}

pub fn load_cache(base: &str, game_dir: &str) -> Option<Vec<BundleInfo>> {
    let p = Path::new(base).join(CACHE_NAME);
    if !p.is_file() {
        return None;
    }
    let bytes = std::fs::read(&p).ok()?;
    let d: AudioCache = serde_json::from_slice(&bytes).ok()?;
    if d.version != CACHE_VERSION || d.game_dir != game_dir {
        return None;
    }
    Some(d.bundles)
}

fn save_cache(base: &str, game_dir: &str, bundles: &[BundleInfo]) {
    let d = AudioCache {
        version: CACHE_VERSION,
        game_dir: game_dir.to_string(),
        time: SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs_f64())
            .unwrap_or(0.0),
        bundles: bundles.to_vec(),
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
) -> Result<Vec<BundleInfo>, String> {
    if !force {
        if let Some(c) = load_cache(base, game_dir) {
            if !c.is_empty() {
                return Ok(c);
            }
        }
    }
    let bundles = scan(game_dir, true, progress)?;
    save_cache(base, game_dir, &bundles);
    Ok(bundles)
}

pub fn catalog_stats(bundles: &[BundleInfo]) -> Value {
    let mut clips = 0usize;
    let mut leaf = 0usize;
    let mut preset = 0usize;
    let mut size = 0u64;
    let mut by_cat: BTreeMap<String, (usize, usize)> = BTreeMap::new();
    for b in bundles {
        clips += b.clip_count();
        size += b.size;
        if b.pack_type == "leaf" {
            leaf += 1;
        } else {
            preset += 1;
        }
        let ent = by_cat.entry(b.category.clone()).or_insert((0, 0));
        ent.0 += b.clip_count();
        ent.1 += 1;
    }
    let mut cat_json = serde_json::Map::new();
    for (k, (c, n)) in by_cat {
        cat_json.insert(k, json!({"clips": c, "bundles": n}));
    }
    json!({
        "bundles": bundles.len(),
        "clips": clips,
        "leaf": leaf,
        "preset": preset,
        "by_cat": Value::Object(cat_json),
        "size": size
    })
}

pub fn build_one(
    w64: &str,
    bundle_file: &str,
    replacements: &HashMap<String, String>,
    out_path: &str,
    keep_format: bool,
) -> Result<BuildStats, String> {
    let pack = load_voice_pack(&Path::new(w64).join(bundle_file).to_string_lossy())?;
    build_voice_bundle(&pack, replacements, out_path, keep_format, None)
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BuildResult {
    pub bundle: String,
    pub out: String,
    pub ok: bool,
    pub stats: Option<BuildStats>,
    pub error: String,
}

pub fn build_many(
    w64: &str,
    plan: &BTreeMap<String, BTreeMap<String, String>>,
    out_dir: &str,
    keep_format: bool,
    mut progress: Option<&mut dyn FnMut(usize, usize, &str)>,
) -> Vec<BuildResult> {
    let _ = std::fs::create_dir_all(out_dir);
    let total = plan.len();
    let mut res = Vec::new();
    for (i, (fn_, reps)) in plan.iter().enumerate() {
        let out = Path::new(out_dir).join(fn_).to_string_lossy().into_owned();
        if let Some(p) = progress.as_deref_mut() {
            p(i, total, fn_);
        }
        let map: HashMap<String, String> = reps.iter().map(|(k, v)| (k.clone(), v.clone())).collect();
        match build_one(w64, fn_, &map, &out, keep_format) {
            Ok(st) => res.push(BuildResult {
                bundle: fn_.clone(),
                out,
                ok: true,
                stats: Some(st),
                error: String::new(),
            }),
            Err(ex) => res.push(BuildResult {
                bundle: fn_.clone(),
                out,
                ok: false,
                stats: None,
                error: ex,
            }),
        }
    }
    if let Some(p) = progress.as_deref_mut() {
        p(total, total, "完成");
    }
    res
}

/// assignments: (bundle_file_or_empty, audio_name, wav_path).
/// Empty bundle means "resolve by unique audio name".
pub fn group_by_bundle(
    catalog: &[BundleInfo],
    assignments: &[(String, String, String)],
) -> (BTreeMap<String, BTreeMap<String, String>>, Vec<(String, String)>) {
    let mut name2file: HashMap<String, String> = HashMap::new();
    let mut dup: HashSet<String> = HashSet::new();
    for b in catalog {
        for c in &b.clips {
            if name2file.contains_key(&c.name) {
                dup.insert(c.name.clone());
            }
            name2file.insert(c.name.clone(), b.file.clone());
        }
    }
    let mut plan: BTreeMap<String, BTreeMap<String, String>> = BTreeMap::new();
    let mut missing: Vec<(String, String)> = Vec::new();
    for (bundle, nm, wav) in assignments {
        let fn_ = if !bundle.is_empty() {
            bundle.clone()
        } else {
            if dup.contains(nm) {
                missing.push((nm.clone(), "同名音频存在于多个包，请指明所属包".to_string()));
                continue;
            }
            match name2file.get(nm) {
                Some(f) => f.clone(),
                None => {
                    missing.push((nm.clone(), "目录中找不到该音频名".to_string()));
                    continue;
                }
            }
        };
        plan.entry(fn_).or_default().insert(nm.clone(), wav.clone());
    }
    (plan, missing)
}

pub fn verify(path: &str) -> Result<Value, String> {
    let pack = load_voice_pack(path)?;
    let ents = &pack.entries;
    let contiguous = ents
        .windows(2)
        .all(|w| w[1].offset == w[0].offset + w[0].size);
    let end_ok = ents
        .last()
        .map(|e| e.offset + e.size == pack.resource_size() as u64)
        .unwrap_or(false);
    let mut lengths = serde_json::Map::new();
    for e in ents {
        lengths.insert(e.name.clone(), json!(round3(e.length)));
    }
    Ok(json!({
        "entries": ents.len(),
        "resource_size": pack.resource_size(),
        "contiguous": contiguous,
        "end_ok": end_ok,
        "names": ents.iter().map(|e| e.name.clone()).collect::<Vec<_>>(),
        "lengths": Value::Object(lengths),
    }))
}

pub fn _unused(_: VerifyResult) {}
