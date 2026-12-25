use crate::meta::unit_names;
use crate::paths;
use crate::unity::type_value_to_json;
use blake2::Blake2bVar;
use blake2::digest::{Update, VariableOutput};
use rayon::prelude::*;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::cell::RefCell;
use std::cmp::Ordering;
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering as AtomicOrdering};
use std::time::{Instant, SystemTime, UNIX_EPOCH};
use unity_rs_core::material::MaterialReadLimits;
use unity_rs_core::serialized::ContainerMetadataReadLimits;
use unity_rs_core::studio::{Studio, StudioObject};
use unity_rs_core::type_tree::TypeTreeReadLimits;

pub const INDEX_VER: i32 = 6;
pub const CAB_VER: i32 = 1;
pub const INDEX_FILE: &str = "_mw_tex_index.json";
pub const CAB_FILE: &str = "_mw_unit_cabs.json";
pub const BACKUP_DIR: &str = "_mw_tex_backup";
pub const THUMB_DIR: &str = "_mw_tex_thumb";

pub fn type_name(cat: &str) -> &'static str {
    match cat {
        "ship" => "舰船",
        "aircraft" => "飞机",
        "helicopter" => "直升机",
        _ => "",
    }
}

pub fn fmt_name(code: i32) -> String {
    crate::texcodec::TexFormat::name(code)
}

pub fn is_writable_fmt(code: i32) -> bool {
    matches!(code, 4 | 10 | 12 | 25 | 28 | 29)
}

pub fn ucat_to_cat(ucat: &str) -> &'static str {
    match ucat {
        "fighters" => "aircraft",
        "helicopters" => "helicopter",
        _ => "ship",
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PData {
    #[serde(default)]
    pub go: String,
    #[serde(default)]
    pub rtype: String,
    #[serde(default)]
    pub mesh: Option<(String, i64)>,
    #[serde(default)]
    pub m: Vec<f64>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct UnitItem {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub src: String,
    #[serde(default)]
    pub ucat: String,
    #[serde(default)]
    pub key: String,
    #[serde(default)]
    pub meta_id: String,
    #[serde(default)]
    pub label: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub root: String,
    #[serde(default)]
    pub prefab: String,
    #[serde(default)]
    pub bundle: String,
    #[serde(default)]
    pub cat: String,
    #[serde(default)]
    pub catcn: String,
    #[serde(default)]
    pub subcat: String,
    #[serde(default)]
    pub subcn: String,
    #[serde(default)]
    pub tex: String,
    #[serde(default)]
    pub tex_cab: String,
    #[serde(default)]
    pub tex_pid: i64,
    #[serde(default)]
    pub tex_uid: String,
    #[serde(default)]
    pub tex_bundle: String,
    #[serde(default)]
    pub w: u32,
    #[serde(default)]
    pub h: u32,
    #[serde(default)]
    pub fmt: i32,
    #[serde(default)]
    pub fmtn: String,
    #[serde(default)]
    pub mips: u32,
    #[serde(default)]
    pub off: u64,
    #[serde(default)]
    pub size: u64,
    #[serde(rename = "resS", default)]
    pub ress: String,
    #[serde(default)]
    pub parts: usize,
    #[serde(default)]
    pub all_parts: usize,
    #[serde(default)]
    pub pdata: Vec<PData>,
    #[serde(default)]
    pub hull: bool,
    #[serde(default)]
    pub skin: bool,
    #[serde(default)]
    pub nlods: u32,
    #[serde(default)]
    pub writable: bool,
    #[serde(default)]
    pub shared: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct IndexData {
    pub ver: i32,
    pub sig: String,
    pub game_dir: String,
    pub w64: String,
    pub built: i64,
    #[serde(default)]
    pub failed: Vec<String>,
    pub items: Vec<UnitItem>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CabsCache {
    pub ver: i32,
    pub sig: String,
    pub cabs: BTreeMap<String, String>,
}

fn now_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// Same signature the legacy engine wrote: blake2b-128 over sorted bundle
/// `name|size|mtime;` entries, prefixed with the bundle count.
pub fn w64_sig(w64: &Path) -> String {
    let mut entries: Vec<(String, u64, i64)> = Vec::new();
    let Ok(rd) = std::fs::read_dir(w64) else {
        return String::new();
    };
    for ent in rd.flatten() {
        let name = ent.file_name().to_string_lossy().into_owned();
        if !name.to_ascii_lowercase().ends_with(".bundle") {
            continue;
        }
        let Ok(md) = ent.metadata() else { continue };
        let mt = md
            .modified()
            .ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0);
        entries.push((name, md.len(), mt));
    }
    entries.sort();
    let Ok(mut hasher) = Blake2bVar::new(16) else {
        return String::new();
    };
    for (name, sz, mt) in &entries {
        hasher.update(name.replace('\u{fffd}', "?").as_bytes());
        hasher.update(format!("|{sz}|{mt};").as_bytes());
    }
    let mut out = [0u8; 16];
    if hasher.finalize_variable(&mut out).is_err() {
        return String::new();
    }
    let hex: String = out.iter().map(|b| format!("{b:02x}")).collect();
    format!("{}:{}", entries.len(), hex)
}

fn read_cstr(f: &mut impl std::io::Read) -> Option<String> {
    let mut out = Vec::new();
    let mut b = [0u8; 1];
    loop {
        let n = f.read(&mut b).ok()?;
        if n == 0 || b[0] == 0 {
            break;
        }
        out.push(b[0]);
    }
    Some(String::from_utf8_lossy(&out).into_owned())
}

fn read_exact_n(f: &mut impl std::io::Read, n: usize) -> Option<Vec<u8>> {
    let mut buf = vec![0u8; n];
    f.read_exact(&mut buf).ok()?;
    Some(buf)
}

fn be_u32(b: &[u8], at: usize) -> u32 {
    u32::from_be_bytes([b[at], b[at + 1], b[at + 2], b[at + 3]])
}

/// Header-only UnityFS directory read (mirrors legacy `_fast_nodes`): never
/// touches block data, only the compressed blocks-info table.
pub fn fast_nodes(path: &Path) -> Option<Vec<String>> {
    use std::io::{Seek, SeekFrom};
    let mut f = std::fs::File::open(path).ok()?;
    let sig = read_exact_n(&mut f, 8)?;
    if sig != b"UnityFS\0" {
        return None;
    }
    let ver = u32::from_be_bytes(read_exact_n(&mut f, 4)?.try_into().ok()?);
    read_cstr(&mut f)?;
    read_cstr(&mut f)?;
    let size = i64::from_be_bytes(read_exact_n(&mut f, 8)?.try_into().ok()?);
    let tail = read_exact_n(&mut f, 12)?;
    let cs = be_u32(&tail, 0) as usize;
    let us = be_u32(&tail, 4) as usize;
    let fl = be_u32(&tail, 8);
    if ver >= 7 {
        let pos = f.stream_position().ok()?;
        let pad = (16 - (pos % 16)) % 16;
        f.seek(SeekFrom::Current(pad as i64)).ok()?;
    }
    let comp = fl & 0x3f;
    if fl & 0x80 != 0 {
        f.seek(SeekFrom::Start((size - cs as i64).max(0) as u64)).ok()?;
    }
    let raw_comp = read_exact_n(&mut f, cs)?;
    let raw: Vec<u8> = match comp {
        0 => raw_comp,
        2 | 3 => {
            let mut out = vec![0u8; us];
            lz4_flex::block::decompress_into(&raw_comp, &mut out).ok()?;
            out
        }
        _ => return None,
    };
    if raw.len() < 20 {
        return None;
    }
    let mut p = 16usize;
    let bc = be_u32(&raw, p) as usize;
    p = p.checked_add(4 + bc.checked_mul(10)?)?;
    if p + 4 > raw.len() {
        return None;
    }
    let nc = be_u32(&raw, p) as usize;
    p += 4;
    let mut out = Vec::with_capacity(nc.min(4096));
    for _ in 0..nc {
        p = p.checked_add(20)?;
        if p > raw.len() {
            return None;
        }
        let end = raw[p..].iter().position(|b| *b == 0)? + p;
        out.push(String::from_utf8_lossy(&raw[p..end]).into_owned());
        p = end + 1;
    }
    Some(out)
}

fn norm_slashes(s: &str) -> String {
    s.replace('\\', "/").to_ascii_lowercase()
}

fn basename_lower(s: &str) -> String {
    let n = norm_slashes(s);
    let t = n.trim_end_matches('/');
    t.rsplit('/').next().unwrap_or("").to_string()
}

fn content_cabs(nodes: &[String]) -> Vec<String> {
    let mut out = Vec::new();
    for n in nodes {
        let base = basename_lower(n);
        if base.ends_with(".ress") || base.ends_with(".resource") {
            continue;
        }
        if base.starts_with("cab-") {
            out.push(base);
        }
    }
    out
}

fn list_bundles(w64: &Path) -> Vec<String> {
    let mut names = Vec::new();
    if let Ok(rd) = std::fs::read_dir(w64) {
        for ent in rd.flatten() {
            let n = ent.file_name().to_string_lossy().into_owned();
            if n.to_ascii_lowercase().ends_with(".bundle") {
                names.push(n);
            }
        }
    }
    names.sort();
    names
}

pub fn cab_cache_path(base: &Path) -> PathBuf {
    base.join(CAB_FILE)
}

/// Loads `_mw_unit_cabs.json` when it matches the current w64 signature.
pub fn load_cabs_cache(path: &Path, sig: &str) -> Option<BTreeMap<String, String>> {
    let txt = std::fs::read_to_string(path).ok()?;
    let d: CabsCache = serde_json::from_str(&txt).ok()?;
    if d.ver == CAB_VER && d.sig == sig && !d.cabs.is_empty() {
        Some(d.cabs)
    } else {
        None
    }
}

pub fn ensure_cabs(
    game_dir: &str,
    base: Option<&Path>,
    force: bool,
    log: &(dyn Fn(&str) + Sync),
) -> Result<Arc<CabsCache>, String> {
    let w64 = paths::w64_path(game_dir).filter(|p| p.is_dir()).ok_or_else(|| {
        "找不到单位资源包目录（StreamingAssets\\aa\\w64）".to_string()
    })?;
    let sig = w64_sig(&w64);
    let cachep = base.map(cab_cache_path);
    if !force {
        if let Some(cp) = &cachep {
            if cp.is_file() {
                if let Some(cabs) = load_cabs_cache(cp, &sig) {
                    log(&format!("资源索引就绪：{} 个 CAB", cabs.len()));
                    return Ok(Arc::new(CabsCache { ver: CAB_VER, sig, cabs }));
                }
            }
        }
    }
    log("正在建立游戏资源索引（扫描全部资源包头，首次约 15 秒）…");
    let names = list_bundles(&w64);
    let done = AtomicUsize::new(0);
    let per: Vec<Vec<String>> = names
        .par_iter()
        .map(|bn| {
            let r = fast_nodes(&w64.join(bn)).map(|n| content_cabs(&n)).unwrap_or_default();
            let i = done.fetch_add(1, AtomicOrdering::Relaxed) + 1;
            if i % 3000 == 0 {
                log(&format!("资源索引 {i} / {} …", names.len()));
            }
            r
        })
        .collect();
    let mut cabs = BTreeMap::new();
    for (bn, list) in names.iter().zip(per.into_iter()) {
        for cab in list {
            cabs.entry(cab).or_insert_with(|| bn.clone());
        }
    }
    if cabs.is_empty() {
        return Err("资源包里没有找到可用的 CAB 条目".into());
    }
    if let Some(cp) = &cachep {
        let data = CabsCache { ver: CAB_VER, sig: sig.clone(), cabs: cabs.clone() };
        if let Ok(txt) = serde_json::to_string(&data) {
            let _ = paths::atomic_write(cp, txt.as_bytes());
        }
    }
    log(&format!("资源索引就绪：{} 个 CAB", cabs.len()));
    Ok(Arc::new(CabsCache { ver: CAB_VER, sig, cabs }))
}

/// Runtime helper: returns the CAB -> bundle map, using the on-disk cache when fresh.
pub fn cabs_for(game_dir: &str, base: Option<&Path>) -> Result<Arc<CabsCache>, String> {
    ensure_cabs(game_dir, base, false, &|_| {})
}

pub fn unit_bundles(w64: &Path) -> Vec<(String, String, String)> {
    let names = list_bundles(w64);
    let mut out = Vec::new();
    for ucat in ["ships", "fighters", "helicopters"] {
        let mut items: Vec<(String, String)> = Vec::new();
        for n in &names {
            let prefix = if ucat == "ships" {
                ["contentseparated_assets_ships_", "contentseparated2_assets_ships_"]
            } else if ucat == "fighters" {
                ["contentseparated_assets_fighters_", "contentseparated2_assets_fighters_"]
            } else {
                ["contentseparated_assets_helicopters_", "contentseparated2_assets_helicopters_"]
            };
            if !n.to_ascii_lowercase().ends_with(".bundle") {
                continue;
            }
            let stem = &n[..n.len() - 7];
            for p in prefix {
                if let Some(rest) = stem.strip_prefix(p) {
                    if rest.is_empty() {
                        break;
                    }
                    let ok = if ucat == "ships" {
                        rest.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
                    } else {
                        true
                    };
                    if ok {
                        items.push((rest.to_string(), n.clone()));
                    }
                    break;
                }
            }
        }
        items.sort();
        for (key, bn) in items {
            out.push((ucat.to_string(), key, bn));
        }
    }
    out
}

// ---------------------------------------------------------------------------
// Bundle handles and cross-CAB resolution
// ---------------------------------------------------------------------------

fn resolve_cab_path(p: &str) -> String {
    let mut base = norm_slashes(p);
    let t = base.trim_end_matches('/').to_string();
    base = t.rsplit('/').next().unwrap_or("").to_string();
    if base.ends_with(".ress") || base.ends_with(".resource") {
        if let Some((head, _)) = base.rsplit_once('.') {
            base = head.to_string();
        }
    }
    base
}

pub struct CabHandle {
    pub cab: String,
    pub studio: Studio,
    pub by_pid: HashMap<i64, (usize, usize, i32)>,
    pub externals: Vec<Vec<String>>,
    tr_index: RefCell<Option<Rc<HashMap<i64, (i64, usize)>>>>,
}

impl CabHandle {
    pub fn open_path(path: &Path, fallback_cab: Option<String>) -> Option<Self> {
        let studio = crate::unity::open_studio(path).ok()?;
        let cab = studio
            .files()
            .next()
            .map(|f| {
                let p = f.path();
                let seg = p.rsplit("::").next().unwrap_or(p);
                seg.rsplit(['/', '\\']).next().unwrap_or(seg).to_ascii_lowercase()
            })
            .filter(|s| !s.is_empty())
            .or(fallback_cab)
            .unwrap_or_default();
        let mut by_pid = HashMap::new();
        let files = studio.collection().serialized_files();
        if let Some(lf) = files.first() {
            for (oi, o) in lf.file.objects.iter().enumerate() {
                by_pid.insert(o.path_id, (0usize, oi, o.class_id));
            }
        }
        let mut externals = Vec::new();
        for lf in studio.collection().serialized_files() {
            externals.push(lf.file.externals.iter().map(|e| resolve_cab_path(&e.path)).collect());
        }
        Some(Self {
            cab,
            studio,
            by_pid,
            externals,
            tr_index: RefCell::new(None),
        })
    }

    pub fn object(&self, pid: i64) -> Option<StudioObject<'_>> {
        let &(fi, oi, _) = self.by_pid.get(&pid)?;
        self.studio.object_by_index(fi, oi)
    }

    pub fn class_of(&self, pid: i64) -> Option<i32> {
        self.by_pid.get(&pid).map(|x| x.2)
    }

    pub fn tt_of(&self, fi: usize, oi: usize) -> Option<Value> {
        let lf = self.studio.collection().serialized_files().get(fi)?;
        let tv = lf
            .file
            .read_type_tree_value_with_limits(oi, TypeTreeReadLimits::default())
            .ok()?;
        Some(type_value_to_json(&tv))
    }

    pub fn tt_pid(&self, pid: i64) -> Option<Value> {
        let &(fi, oi, _) = self.by_pid.get(&pid)?;
        self.tt_of(fi, oi)
    }

    pub fn name_of(&self, pid: i64) -> String {
        if self.class_of(pid) != Some(1) {
            return "?".to_string();
        }
        if let Some(t) = self.tt_pid(pid) {
            if let Some(s) = t.get("m_Name").and_then(|v| v.as_str()) {
                if !s.is_empty() {
                    return s.to_string();
                }
            }
        }
        "?".to_string()
    }
}

pub struct BundleSet {
    pub w64: PathBuf,
    pub cabs: Arc<BTreeMap<String, String>>,
    pub handles: HashMap<String, Option<Rc<CabHandle>>>,
}

impl BundleSet {
    pub fn new(w64: &Path, cabs: Arc<BTreeMap<String, String>>) -> Self {
        Self { w64: w64.to_path_buf(), cabs, handles: HashMap::new() }
    }

    pub fn cab(&mut self, name: &str) -> Option<Rc<CabHandle>> {
        let n = name.to_ascii_lowercase();
        if n.is_empty() {
            return None;
        }
        if let Some(entry) = self.handles.get(&n) {
            return entry.clone();
        }
        let opened = match self.cabs.get(&n) {
            Some(bn) => {
                let p = self.w64.join(bn);
                if p.is_file() {
                    CabHandle::open_path(&p, Some(n.clone())).map(Rc::new)
                } else {
                    None
                }
            }
            None => None,
        };
        self.handles.insert(n, opened.clone());
        opened
    }
}

fn resolve(h: &CabHandle, fi: usize, fid: i32, pid: i64) -> Option<(String, i64)> {
    if pid == 0 {
        return None;
    }
    if fid == 0 {
        return Some((h.cab.clone(), pid));
    }
    if fid < 1 {
        return None;
    }
    let idx = (fid - 1) as usize;
    let _ = fi;
    let names = h.externals.first()?;
    let cab = names.get(idx)?;
    if cab.is_empty() {
        return None;
    }
    Some((cab.clone(), pid))
}

fn jpptr(v: Option<&Value>) -> (i32, i64) {
    let Some(v) = v else { return (0, 0) };
    let fid = v.get("m_FileID").map(j_i64).unwrap_or(0) as i32;
    let pid = v.get("m_PathID").map(j_i64).unwrap_or(0);
    (fid, pid)
}

fn j_i64(v: &Value) -> i64 {
    v.as_i64()
        .or_else(|| v.as_u64().map(|u| u as i64))
        .or_else(|| v.as_f64().map(|f| f as i64))
        .unwrap_or(0)
}

fn j_u64(v: &Value) -> u64 {
    v.as_u64()
        .or_else(|| v.as_i64().map(|i| i as u64))
        .or_else(|| v.as_f64().map(|f| f as u64))
        .unwrap_or(0)
}

fn j_f64(v: Option<&Value>) -> f64 {
    v.and_then(|x| x.as_f64()).unwrap_or(0.0)
}

fn ident() -> [f64; 16] {
    [1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0]
}

fn mat_mul(a: &[f64; 16], b: &[f64; 16]) -> [f64; 16] {
    let mut c = [0.0f64; 16];
    for i in 0..4 {
        for j in 0..4 {
            let mut s = 0.0;
            for k in 0..4 {
                s += a[i * 4 + k] * b[k * 4 + j];
            }
            c[i * 4 + j] = s;
        }
    }
    c
}

fn round5(x: f64) -> f64 {
    if !x.is_finite() {
        return x;
    }
    format!("{x:.5}").parse::<f64>().unwrap_or(x)
}

// ---------------------------------------------------------------------------
// Scan context
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
pub struct TexInfo {
    pub name: String,
    pub w: u32,
    pub h: u32,
    pub fmt: i32,
    pub mips: u32,
    pub ress: String,
    pub off: u64,
    pub size: u64,
    pub cab: String,
    pub pid: i64,
}

#[derive(Debug, Clone)]
struct MatInfo {
    #[allow(dead_code)]
    name: String,
    main_tex: Option<(String, i64)>,
}

#[derive(Debug, Clone)]
pub struct Part {
    go: String,
    rtype: String,
    tex: Option<String>,
    tref: Option<(String, i64)>,
    mesh: Option<(String, i64)>,
    m: [f64; 16],
    #[allow(dead_code)]
    mats: i32,
    #[allow(dead_code)]
    skin: bool,
}

struct Ctx {
    set: BundleSet,
    tex_cache: HashMap<(String, i64), Option<TexInfo>>,
    mat_cache: HashMap<(String, i64), Option<MatInfo>>,
}

impl Ctx {
    fn tex_info(&mut self, cab: &str, pid: i64) -> Option<TexInfo> {
        let key = (cab.to_string(), pid);
        if let Some(v) = self.tex_cache.get(&key) {
            return v.clone();
        }
        let info = self.read_tex_info(cab, pid);
        self.tex_cache.insert(key, info.clone());
        info
    }

    fn read_tex_info(&mut self, cab: &str, pid: i64) -> Option<TexInfo> {
        let h = self.set.cab(cab)?;
        let &(fi, oi, cls) = h.by_pid.get(&pid)?;
        if cls != 28 {
            return None;
        }
        let tt = h.tt_of(fi, oi)?;
        let name = tt.get("m_Name").and_then(|v| v.as_str()).unwrap_or("").to_string();
        let w = j_u64(tt.get("m_Width").unwrap_or(&Value::Null)) as u32;
        let hgt = j_u64(tt.get("m_Height").unwrap_or(&Value::Null)) as u32;
        let fmt = j_i64(tt.get("m_TextureFormat").unwrap_or(&Value::Null)) as i32;
        let mips_raw = tt.get("m_MipCount").map(j_u64).unwrap_or(1);
        let mips = if mips_raw == 0 { 1 } else { mips_raw as u32 };
        let mut sp = String::new();
        let mut so = 0u64;
        let mut ss = 0u64;
        if let Some(sd) = tt.get("m_StreamData") {
            if let Some(p) = sd.get("path").and_then(|v| v.as_str()) {
                if !p.is_empty() {
                    sp = basename_lower(p);
                    so = sd.get("offset").map(j_u64).unwrap_or(0);
                    ss = sd.get("size").map(j_u64).unwrap_or(0);
                }
            }
        }
        Some(TexInfo {
            name,
            w,
            h: hgt,
            fmt,
            mips,
            ress: sp,
            off: so,
            size: ss,
            cab: cab.to_ascii_lowercase(),
            pid,
        })
    }

    fn mat_info(&mut self, cab: &str, pid: i64) -> Option<MatInfo> {
        let key = (cab.to_string(), pid);
        if let Some(v) = self.mat_cache.get(&key) {
            return v.clone();
        }
        let info = self.read_mat_info(cab, pid);
        self.mat_cache.insert(key, info.clone());
        info
    }

    fn read_mat_info(&mut self, cab: &str, pid: i64) -> Option<MatInfo> {
        let h = self.set.cab(cab)?;
        let &(fi, oi, cls) = h.by_pid.get(&pid)?;
        if cls != 21 {
            return None;
        }
        let lf = h.studio.collection().serialized_files().get(fi)?;
        let mat = unity_rs_core::material::read_material(&lf.file, oi, MaterialReadLimits::default()).ok()?;
        let mut main_tex = None;
        for te in &mat.saved_properties.texture_environments {
            if te.name != "_MainTex" {
                continue;
            }
            let t = &te.value.texture;
            if t.path_id == 0 {
                continue;
            }
            if let Some((tcab, tpid)) = resolve(&h, fi, t.file_id, t.path_id) {
                main_tex = Some((tcab, tpid));
            }
        }
        Some(MatInfo { name: mat.name, main_tex })
    }

    fn tr_index(&mut self, h: &CabHandle) -> Rc<HashMap<i64, (i64, usize)>> {
        if let Some(ix) = h.tr_index.borrow().as_ref() {
            return ix.clone();
        }
        let mut map: HashMap<i64, (i64, usize)> = HashMap::new();
        {
            let lf = h.studio.collection().serialized_files().first();
            if let Some(lf) = lf {
                for (oi, o) in lf.file.objects.iter().enumerate() {
                    if o.class_id != 4 {
                        continue;
                    }
                    if let Some(t) = h.tt_of(0, oi) {
                        let (_, go_pid) = jpptr(t.get("m_GameObject"));
                        if go_pid != 0 {
                            map.insert(go_pid, (o.path_id, 0));
                        }
                    }
                }
            }
        }
        let rc = Rc::new(map);
        *h.tr_index.borrow_mut() = Some(rc.clone());
        rc
    }

    fn go_matrix(&mut self, cab: &str, go_pid: i64, depth: u32) -> [f64; 16] {
        if depth >= 64 {
            return ident();
        }
        let Some(h) = self.set.cab(cab) else { return ident() };
        let ix = self.tr_index(&h);
        let Some(&(tpid, fi)) = ix.get(&go_pid) else { return ident() };
        let Some(t) = h.tt_pid(tpid) else { return ident() };
        let p = t.get("m_LocalPosition");
        let q = t.get("m_LocalRotation");
        let s = t.get("m_LocalScale");
        let x = j_f64(q.and_then(|v| v.get("x")));
        let y = j_f64(q.and_then(|v| v.get("y")));
        let z = j_f64(q.and_then(|v| v.get("z")));
        let w = q.and_then(|v| v.get("w")).and_then(|v| v.as_f64()).unwrap_or(1.0);
        let sx = s.and_then(|v| v.get("x")).and_then(|v| v.as_f64()).unwrap_or(1.0);
        let sy = s.and_then(|v| v.get("y")).and_then(|v| v.as_f64()).unwrap_or(1.0);
        let sz = s.and_then(|v| v.get("z")).and_then(|v| v.as_f64()).unwrap_or(1.0);
        let r = [
            [1.0 - 2.0 * (y * y + z * z), 2.0 * (x * y - z * w), 2.0 * (x * z + y * w)],
            [2.0 * (x * y + z * w), 1.0 - 2.0 * (x * x + z * z), 2.0 * (y * z - x * w)],
            [2.0 * (x * z - y * w), 2.0 * (y * z + x * w), 1.0 - 2.0 * (x * x + y * y)],
        ];
        let mut m = ident();
        let px = j_f64(p.and_then(|v| v.get("x")));
        let py = j_f64(p.and_then(|v| v.get("y")));
        let pz = j_f64(p.and_then(|v| v.get("z")));
        m[0] = r[0][0] * sx;
        m[1] = r[0][1] * sy;
        m[2] = r[0][2] * sz;
        m[3] = px;
        m[4] = r[1][0] * sx;
        m[5] = r[1][1] * sy;
        m[6] = r[1][2] * sz;
        m[7] = py;
        m[8] = r[2][0] * sx;
        m[9] = r[2][1] * sy;
        m[10] = r[2][2] * sz;
        m[11] = pz;
        let (ff, fp) = jpptr(t.get("m_Father"));
        if fp != 0 && depth < 64 {
            if let Some((fcab, fpid)) = resolve(&h, fi, ff, fp) {
                if let Some(fh) = self.set.cab(&fcab) {
                    if fh.class_of(fpid) == Some(4) {
                        if let Some(ftp) = fh.tt_pid(fpid) {
                            let (_, fgo) = jpptr(ftp.get("m_GameObject"));
                            if fgo != 0 && !(fcab == cab && fgo == go_pid) {
                                let pm = self.go_matrix(&fcab, fgo, depth + 1);
                                m = mat_mul(&pm, &m);
                            }
                        }
                    }
                }
            }
        }
        m
    }

    fn mesh_for_renderer(
        &mut self,
        rcab: &str,
        rfi: usize,
        rtt: &Value,
        rtype: &str,
        rh: &CabHandle,
        gocab: &str,
        gopid: i64,
    ) -> Option<(String, i64)> {
        if rtype == "SkinnedMeshRenderer" {
            let (mff, mfp) = jpptr(rtt.get("m_Mesh"));
            if mfp == 0 {
                return None;
            }
            return resolve(rh, rfi, mff, mfp);
        }
        let gh = self.set.cab(gocab)?;
        if gh.class_of(gopid) != Some(1) {
            return None;
        }
        let gd = gh.tt_pid(gopid)?;
        let comps = gd.get("m_Component").and_then(|v| v.as_array())?;
        let gfi = gh.by_pid.get(&gopid).map(|x| x.0).unwrap_or(0);
        for c in comps {
            let p = c
                .get("component")
                .filter(|v| v.is_object())
                .or_else(|| c.get("m_Component").filter(|v| v.is_object()))
                .unwrap_or(c);
            let (pf, pp) = jpptr(Some(p));
            if pp == 0 {
                continue;
            }
            let Some((ccab, cpid)) = resolve(&gh, gfi, pf, pp) else { continue };
            let Some(ch) = self.set.cab(&ccab) else { continue };
            if ch.class_of(cpid) != Some(33) {
                continue;
            }
            let cfi = ch.by_pid.get(&cpid).map(|x| x.0).unwrap_or(0);
            let Some(md) = ch.tt_pid(cpid) else { continue };
            let (mf, mp) = jpptr(md.get("m_Mesh"));
            if mp == 0 {
                continue;
            }
            if let Some(r) = resolve(&ch, cfi, mf, mp) {
                return Some(r);
            }
        }
        let _ = rcab;
        None
    }

}

fn norm(s: &str) -> String {
    s.to_ascii_lowercase().chars().filter(|c| c.is_ascii_alphanumeric()).collect()
}

fn strip_suffixes<'a>(s: &'a str, suffixes: &[&str]) -> &'a str {
    for suf in suffixes {
        if let Some(head) = s.strip_suffix(suf) {
            return head;
        }
    }
    s
}

pub fn pick_main(key: &str, root: &str, parts: &[Part]) -> Option<(String, bool)> {
    let base = strip_suffixes(key, &["_fighter", "_helicopter"]);
    let rb = strip_suffixes(root, &["_fighter", "_helicopter", "_visual"]);
    let roots = [norm(base), norm(rb)];
    let sim = |tname: &str| -> i32 {
        let lower = tname.to_ascii_lowercase();
        let stripped = if lower.ends_with("_a") && tname.len() >= 2 {
            &tname[..tname.len() - 2]
        } else {
            tname
        };
        let n = norm(stripped);
        for r in &roots {
            if n.is_empty() || r.is_empty() {
                continue;
            }
            if n == *r {
                return 1;
            }
            if n.len() >= 4 && r.len() >= 4 && (r.contains(&n) || n.contains(r)) {
                return 1;
            }
        }
        0
    };
    #[derive(Clone, Copy, Default)]
    struct Score {
        hull: i32,
        ns: i32,
        tot: i32,
    }
    let choose = |allow_skin: bool| -> Option<(String, bool)> {
        let mut cands: BTreeMap<String, Score> = BTreeMap::new();
        for p in parts {
            let Some(t) = p.tex.as_ref() else { continue };
            let go_l = p.go.to_ascii_lowercase();
            let is_mr = p.rtype == "MeshRenderer";
            let is_skin_go = go_l.starts_with("skin_");
            if !allow_skin && (!is_mr || is_skin_go) {
                continue;
            }
            let tl = t.to_ascii_lowercase();
            if tl.contains("alpha") || tl.contains("glass") {
                continue;
            }
            let e = cands.entry(t.clone()).or_default();
            e.tot += 1;
            if is_mr && !is_skin_go {
                e.ns += 1;
            }
            if go_l.contains("hull") {
                e.hull = 1;
            }
        }
        if cands.is_empty() {
            return None;
        }
        let mut best: Option<(&String, Score)> = None;
        for (name, sc) in &cands {
            let k_new = (sim(name), sc.hull, sc.ns, sc.tot, -(name.len() as i64), name.as_str());
            match &best {
                None => best = Some((name, *sc)),
                Some((bn, bs)) => {
                    let k_old = (sim(bn), bs.hull, bs.ns, bs.tot, -(bn.len() as i64), bn.as_str());
                    if k_new.cmp(&k_old) == Ordering::Greater {
                        best = Some((name, *sc));
                    }
                }
            }
        }
        let (t, sc) = best?;
        Some((t.clone(), allow_skin && sc.ns == 0))
    };
    choose(false).or_else(|| choose(true))
}

// ---------------------------------------------------------------------------
// Unit scan
// ---------------------------------------------------------------------------

pub struct ScanUnitResult {
    pub prefab: String,
    pub root: String,
    pub parts: Vec<Part>,
    pub nlods: u32,
}

pub fn pick_container_root(
    cont: &[(String, i64)],
    class_of: impl Fn(i64) -> Option<i32>,
) -> Option<(String, i64)> {
    if let Some((p, pid)) = cont.iter().find(|(p, _)| p.to_ascii_lowercase().ends_with(".prefab")) {
        return Some((p.clone(), *pid));
    }
    cont.iter().find(|(_, pid)| class_of(*pid) == Some(1)).cloned()
}

pub fn scan_unit(
    w64: &Path,
    cabs: &Arc<BTreeMap<String, String>>,
    bn: &str,
) -> Result<ScanUnitResult, String> {
    let path = w64.join(bn);
    let h0 = Rc::new(
        CabHandle::open_path(&path, None).ok_or_else(|| "bundle open failed".to_string())?,
    );
    let cur_cab = h0.cab.clone();
    let mut ctx = Ctx {
        set: BundleSet::new(w64, cabs.clone()),
        tex_cache: HashMap::new(),
        mat_cache: HashMap::new(),
    };
    ctx.set.handles.insert(cur_cab.clone(), Some(h0.clone()));

    let mut cont: Vec<(String, i64)> = Vec::new();
    {
        let mut list = Vec::new();
        for o in h0.studio.objects() {
            if o.class_id() == 142 {
                list.push((o.file_index(), o.object_index()));
            }
        }
        for (fi, oi) in list {
            let Some(obj) = h0.studio.object_by_index(fi, oi) else { continue };
            if let Ok(meta) = obj.read_asset_bundle(ContainerMetadataReadLimits::default()) {
                cont = meta.container.iter().map(|c| (c.key.clone(), c.asset.path_id)).collect();
                break;
            }
        }
    }
    let Some((prefab_path, root_pid)) = pick_container_root(&cont, |pid| h0.class_of(pid)) else {
        return Err("no prefab in container".into());
    };
    if h0.class_of(root_pid) != Some(1) {
        return Err("root not GameObject".into());
    }
    let root = match h0.tt_pid(root_pid) {
        Some(t) => t.get("m_Name").and_then(|v| v.as_str()).unwrap_or("").to_string(),
        None => h0.name_of(root_pid),
    };
    let (parts, nlods) = ctx.scan_parts_full(&h0, &cur_cab, root_pid)?;
    Ok(ScanUnitResult { prefab: prefab_path, root, parts, nlods })
}

impl Ctx {
    fn scan_parts_full(
        &mut self,
        h0: &CabHandle,
        cur_cab: &str,
        root_pid: i64,
    ) -> Result<(Vec<Part>, u32), String> {
        let mut lgs: Vec<(i64, Value)> = Vec::new();
        let ordered: Vec<(usize, i32)> = h0
            .studio
            .collection()
            .serialized_files()
            .first()
            .map(|lf| lf.file.objects.iter().map(|o| (o.class_id, 0)).enumerate().map(|(oi, (cls, _))| (oi, cls)).collect())
            .unwrap_or_default();
        for (oi, cls) in ordered {
            if cls != 205 {
                continue;
            }
            if let Some(t) = h0.tt_of(0, oi) {
                let (_, go) = jpptr(t.get("m_GameObject"));
                lgs.push((go, t));
            }
        }
        let root_name = h0.name_of(root_pid).to_ascii_lowercase();
        let valid = |t: &Value| -> usize {
            let Some(arr) = t
                .get("m_LODs")
                .and_then(|v| v.get(0))
                .and_then(|v| v.get("renderers"))
                .and_then(|v| v.as_array())
            else {
                return 0;
            };
            arr.iter()
                .filter(|r| {
                    let (_, pid) = jpptr(r.get("renderer"));
                    pid != 0
                })
                .count()
        };
        let pri = |h0: &CabHandle, g: i64| -> i32 {
            let nm = h0.name_of(g).to_ascii_lowercase();
            if nm == root_name || nm == format!("{root_name}_visual") {
                return 4;
            }
            if nm.contains("visual") {
                return 3;
            }
            if ["trail", "foam", "water", "smoke", "splash", "wake", "fx", "effect"]
                .iter()
                .any(|wd| nm.contains(wd))
            {
                return 0;
            }
            2
        };
        let mut cand: Vec<(bool, i32, usize, String, Value)> = Vec::new();
        for (g, t) in lgs.iter() {
            let v = valid(t);
            cand.push((v > 0, pri(h0, *g), v, h0.name_of(*g), t.clone()));
        }
        let nlods = lgs.len() as u32;
        if cand.is_empty() {
            return Err("no LODGroup".into());
        }
        let has_pri = cand.iter().any(|c| c.1 > 0);
        if has_pri {
            cand.retain(|c| c.1 > 0);
        }
        cand.sort_by(|a, b| (b.2, b.1, b.0).cmp(&(a.2, a.1, a.0)));
        let lg = &cand[0].4;
        let mut parts = Vec::new();
        let Some(rends) = lg
            .get("m_LODs")
            .and_then(|v| v.get(0))
            .and_then(|v| v.get("renderers"))
            .and_then(|v| v.as_array())
        else {
            return Ok((parts, nlods));
        };
        for r in rends {
            let (rpf, rpp) = jpptr(r.get("renderer"));
            let Some((rcab, rpid)) = resolve(h0, 0, rpf, rpp) else { continue };
            if rcab.is_empty() || rpid == 0 {
                continue;
            }
            let Some(rh) = self.set.cab(&rcab) else { continue };
            let Some(&(rfi, roi, rcls)) = rh.by_pid.get(&rpid) else { continue };
            let rtype = match rcls {
                23 => "MeshRenderer",
                137 => "SkinnedMeshRenderer",
                _ => continue,
            };
            let Some(rtt) = rh.tt_of(rfi, roi) else { continue };
            let (gpf, gpp) = jpptr(rtt.get("m_GameObject"));
            let (gocab, gopid) = match resolve(&rh, rfi, gpf, gpp) {
                Some((c, p)) => (c, p),
                None => (String::new(), 0),
            };
            let gname = if !gocab.is_empty() {
                self.set.cab(&gocab).map(|gh| gh.name_of(gopid)).unwrap_or_else(|| "?".into())
            } else {
                "?".to_string()
            };
            let mref = self.mesh_for_renderer(&rcab, rfi, &rtt, rtype, &rh, &gocab, gopid);
            let mref = mref.filter(|(c, p)| !c.is_empty() && *p != 0);
            let mut mats = 0i32;
            let mut first_tex: Option<(String, String, i64)> = None;
            if let Some(matarr) = rtt.get("m_Materials").and_then(|v| v.as_array()) {
                for mat in matarr {
                    let (mf, mp) = jpptr(Some(mat));
                    let Some((mcab, mpid)) = resolve(&rh, rfi, mf, mp) else { continue };
                    let Some(mi) = self.mat_info(&mcab, mpid) else { continue };
                    mats += 1;
                    if let Some((tcab, tpid)) = mi.main_tex {
                        if let Some(ti) = self.tex_info(&tcab, tpid) {
                            if first_tex.is_none() {
                                first_tex = Some((ti.name, ti.cab, ti.pid));
                            }
                        }
                    }
                }
            }
            let m = if !gocab.is_empty() && gopid != 0 {
                self.go_matrix(&gocab, gopid, 0)
            } else {
                ident()
            };
            parts.push(Part {
                go: gname,
                rtype: rtype.to_string(),
                tex: first_tex.as_ref().map(|x| x.0.clone()),
                tref: first_tex.as_ref().map(|x| (x.1.clone(), x.2)),
                mesh: mref,
                m,
                mats,
                skin: rtype == "SkinnedMeshRenderer",
            });
        }
        let _ = cur_cab;
        Ok((parts, nlods))
    }
}

fn text_or(a: &str, b: &str) -> String {
    if !a.is_empty() { a.to_string() } else { b.to_string() }
}

fn first_nonempty(cands: &[&str]) -> String {
    for c in cands {
        if !c.is_empty() {
            return c.to_string();
        }
    }
    String::new()
}

pub fn scan_unit_item(
    w64: &Path,
    cabs: &Arc<BTreeMap<String, String>>,
    ucat: &str,
    key: &str,
    bn: &str,
) -> Result<UnitItem, String> {
    let res = scan_unit(w64, cabs, bn)?;
    let pick = pick_main(key, &res.root, &res.parts).ok_or_else(|| "no main texture".to_string())?;
    let (main_tex, allow_skin) = pick;
    let mut sel: Vec<PData> = Vec::new();
    for p in &res.parts {
        if p.tex.as_deref() != Some(main_tex.as_str()) || p.mesh.is_none() {
            continue;
        }
        if !allow_skin {
            if p.rtype != "MeshRenderer" || p.go.to_ascii_lowercase().starts_with("skin_") {
                continue;
            }
        }
        sel.push(PData {
            go: p.go.clone(),
            rtype: p.rtype.clone(),
            mesh: p.mesh.clone(),
            m: p.m.iter().map(|x| round5(*x)).collect(),
        });
    }
    if sel.is_empty() {
        return Err("no mesh for main texture".into());
    }
    let tref = res
        .parts
        .iter()
        .find(|p| p.tex.as_deref() == Some(main_tex.as_str()) && p.tref.is_some())
        .and_then(|p| p.tref.clone())
        .ok_or_else(|| "no texture ref".to_string())?;
    // tex_info lookup through a fresh context would reopen bundles; fetch via scan already cached names.
    let mut ctx = Ctx {
        set: BundleSet::new(w64, cabs.clone()),
        tex_cache: HashMap::new(),
        mat_cache: HashMap::new(),
    };
    let ti = ctx.tex_info(&tref.0, tref.1).ok_or_else(|| "texture object missing".to_string())?;
    let tex_bundle = cabs.get(&ti.cab).cloned().unwrap_or_default();
    let cat = ucat_to_cat(ucat);
    let uid = format!("{}_{}", ti.cab, ti.pid);
    let nk = if ucat == "ships" {
        format!("ships/{key}")
    } else {
        let rn = key
            .strip_suffix("_fighter")
            .or_else(|| key.strip_suffix("_helicopter"))
            .unwrap_or(key);
        format!("air/{rn}")
    };
    let (label, name, subcat, subcn, mid) = if let Some((zh, en)) = unit_names(&nk) {
        (
            first_nonempty(&[&zh, &en, &res.root, key]),
            first_nonempty(&[&en, &zh, &res.root, key]),
            String::new(),
            String::new(),
            String::new(),
        )
    } else {
        let base = first_nonempty(&[&res.root, key]);
        (base.clone(), base, String::new(), String::new(), String::new())
    };
    let writable = is_writable_fmt(ti.fmt) && ti.size > 0 && !tex_bundle.is_empty();
    let item = UnitItem {
        id: format!("{ucat}__{key}"),
        src: "bundle".to_string(),
        ucat: ucat.to_string(),
        key: key.to_string(),
        meta_id: mid,
        label,
        name,
        root: res.root.clone(),
        prefab: res.prefab,
        bundle: bn.to_string(),
        cat: cat.to_string(),
        catcn: type_name(cat).to_string(),
        subcat,
        subcn,
        tex: main_tex,
        tex_cab: ti.cab,
        tex_pid: ti.pid,
        tex_uid: uid,
        tex_bundle,
        w: ti.w,
        h: ti.h,
        fmt: ti.fmt,
        fmtn: fmt_name(ti.fmt),
        mips: ti.mips,
        off: ti.off,
        size: ti.size,
        ress: ti.ress,
        parts: sel.len(),
        all_parts: res.parts.len(),
        pdata: sel,
        hull: res.parts.iter().any(|x| x.go.to_ascii_lowercase().contains("hull")),
        skin: allow_skin,
        nlods: res.nlods,
        writable,
        shared: 1,
    };
    Ok(item)
}

pub fn index_path(base: &Path) -> PathBuf {
    base.join(INDEX_FILE)
}

pub fn load_index(base: &Path) -> Option<IndexData> {
    let txt = std::fs::read_to_string(index_path(base)).ok()?;
    let d: IndexData = serde_json::from_str(&txt).ok()?;
    if d.ver != INDEX_VER || d.items.is_empty() {
        return None;
    }
    Some(d)
}

pub fn save_index(base: &Path, data: &IndexData) {
    if let Ok(txt) = serde_json::to_string(data) {
        let _ = paths::atomic_write(&index_path(base), txt.as_bytes());
    }
}

const NOOP_LOG: fn(&str) = |_| {};

pub fn build_index(
    game_dir: &str,
    base: Option<&Path>,
    force: bool,
) -> Result<IndexData, String> {
    build_index_with_log(game_dir, base, force, &NOOP_LOG)
}

pub fn build_index_with_log(
    game_dir: &str,
    base: Option<&Path>,
    force: bool,
    log: &(dyn Fn(&str) + Sync),
) -> Result<IndexData, String> {
    let w64 = paths::ready(game_dir)?;
    let sig = w64_sig(&w64);
    if !force {
        if let Some(b) = base {
            if let Some(d) = load_index(b) {
                if d.sig == sig && !d.items.is_empty() && d.failed.is_empty() {
                    let _ = ensure_cabs(game_dir, Some(b), false, &|_| {});
                    log(&format!("贴图索引命中缓存：{} 个游戏内单位", d.items.len()));
                    return Ok(d);
                }
            }
        }
    }
    let t0 = Instant::now();
    let cabs = ensure_cabs(game_dir, base, false, log)?;
    let ub = unit_bundles(&w64);
    log(&format!("开始扫描游戏内单位包：{} 个（舰船/战机/直升机）…", ub.len()));
    let cabs_map = cabs.cabs.clone();
    let cabs_arc = Arc::new(cabs_map);
    let threads = std::thread::available_parallelism().map(|n| n.get().min(10)).unwrap_or(4);
    let done = AtomicUsize::new(0);
    let total = ub.len();
    let results: Vec<Result<UnitItem, String>> = {
        let pool = rayon::ThreadPoolBuilder::new()
            .num_threads(threads)
            .build()
            .map_err(|e| format!("线程池: {e}"))?;
        pool.install(|| {
            ub.par_iter()
                .map(|(ucat, key, bn)| {
                    let r = scan_unit_item(&w64, &cabs_arc, ucat, key, bn).map_err(|e| format!("{ucat}/{key}: {e}"));
                    let i = done.fetch_add(1, AtomicOrdering::Relaxed) + 1;
                    if i % 30 == 0 || i == total {
                        log(&format!(
                            "扫描单位 {} / {}（{:.0} 秒）…",
                            i,
                            total,
                            t0.elapsed().as_secs_f64()
                        ));
                    }
                    r
                })
                .collect()
        })
    };
    let mut items: Vec<UnitItem> = Vec::new();
    let mut failed: Vec<String> = Vec::new();
    for r in results {
        match r {
            Ok(it) => items.push(it),
            Err(e) => failed.push(e),
        }
    }
    let mut counts: HashMap<String, u32> = HashMap::new();
    for it in &items {
        *counts.entry(it.tex_uid.clone()).or_insert(0) += 1;
    }
    for it in items.iter_mut() {
        it.shared = *counts.get(&it.tex_uid).unwrap_or(&1);
    }
    let rank = |c: &str| -> usize {
        match c {
            "ship" => 0,
            "aircraft" => 1,
            "helicopter" => 2,
            _ => 3,
        }
    };
    items.sort_by(|a, b| {
        let ka = (rank(&a.cat), text_or(&a.name, &a.label).to_lowercase());
        let kb = (rank(&b.cat), text_or(&b.name, &b.label).to_lowercase());
        ka.cmp(&kb)
    });
    let mut cnt: BTreeMap<String, usize> = BTreeMap::new();
    for it in &items {
        *cnt.entry(it.cat.clone()).or_insert(0) += 1;
    }
    let data = IndexData {
        ver: INDEX_VER,
        sig,
        game_dir: game_dir.to_string(),
        w64: w64.display().to_string(),
        built: now_secs(),
        failed: failed.clone(),
        items,
    };
    if let Some(b) = base {
        save_index(b, &data);
    }
    let parts: Vec<String> = ["ship", "aircraft", "helicopter"]
        .iter()
        .filter_map(|k| cnt.get(*k).map(|n| format!("{} {}", type_name(k), n)))
        .collect();
    log(&format!(
        "索引完成：{} 个游戏内单位（{}）｜用时 {:.1} 秒{}",
        data.items.len(),
        parts.join(" ｜ "),
        t0.elapsed().as_secs_f64(),
        if failed.is_empty() { String::new() } else { format!(" ｜ 失败 {}", failed.len()) }
    ));
    Ok(data)
}
