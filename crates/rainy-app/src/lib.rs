use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine as _;
use image::{RgbImage, RgbaImage};
use rainy_core::paths;
use rainy_core::texture::{self, RestoreResult, WriteResult};
use rainy_core::texcodec::Quality;
use rainy_core::unit::{self, CabsCache, IndexData, UnitItem};
use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager, State};

mod audio_cmds;
mod avatar_cmds;
mod decal_cmds;
mod edit_cmds;
mod img_cmds;

struct Session {
    id: String,
    canvas: RgbImage,
    undo: Vec<RgbImage>,
    redo: Vec<RgbImage>,
    dirty: bool,
}

struct Inner {
    base: PathBuf,
    game_dir: String,
    cabs: Option<Arc<CabsCache>>,
}

#[derive(Clone)]
struct AppState {
    inner: Arc<Mutex<Inner>>,
}

impl AppState {
    fn new(base: PathBuf, game_dir: String) -> Self {
        Self {
            inner: Arc::new(Mutex::new(Inner { base, game_dir, cabs: None })),
        }
    }
}

static SESSION: Mutex<Option<Session>> = Mutex::new(None);
static BOOTED: AtomicBool = AtomicBool::new(false);

/// 单件装备贴图绘制会话（按 `item#tex` 区分）。`baseline` 记录游戏当前贴图（会话开始时解码，
/// 写入 / 还原游戏后同步更新），「还原原贴图」会回到它；`written` 表示游戏资源包里有本工具写入的修改（有备份）。
struct EquipSession {
    canvas: RgbaImage,
    baseline: RgbaImage,
    undo: Vec<RgbaImage>,
    redo: Vec<RgbaImage>,
    saved: bool,
    dirty: bool,
    written: bool,
}

static EQUIP_SESSIONS: Mutex<Option<HashMap<String, EquipSession>>> = Mutex::new(None);
/// 当前单位各装备贴图的游戏原始 PNG（`item#tex` → PNG 字节），作为装备涂装「还原原贴图」的基线。
static EQUIP_ORIG: Mutex<Option<HashMap<String, Vec<u8>>>> = Mutex::new(None);
/// 当前单位各装备贴图的写回信息（`item#tex` → 流式切片 / 尺寸 / 格式），供「写入游戏 / 还原为原版」使用。
static EQUIP_TEX_META: Mutex<Option<HashMap<String, rainy_core::scene::EquipTexOut>>> = Mutex::new(None);
/// 当前单位各装备贴图的 UV 拆分计划（`item#tex` → 网格包 m_UV 改写计划），拆分版写入时使用。
static EQUIP_SPLIT: Mutex<Option<HashMap<String, rainy_core::uvsplit::SplitPlan>>> = Mutex::new(None);

fn equip_session_key(item: &str, tex: usize) -> String {
    format!("{item}#{tex}")
}

const EQUIP_UNDO_MAX_STEPS: usize = 24;
const EQUIP_UNDO_MAX_BYTES: usize = 128 * 1024 * 1024;

// 撤销/重做栈按步数和总字节双重限制：2048 画布每张 16 MiB，自动降到 8 张左右，避免占满内存
fn trim_equip_history(v: &mut Vec<RgbaImage>) {
    while v.len() > EQUIP_UNDO_MAX_STEPS {
        v.remove(0);
    }
    while v.len() > 1 {
        let total: usize = v.iter().map(|i| i.as_raw().len()).sum();
        if total <= EQUIP_UNDO_MAX_BYTES {
            break;
        }
        v.remove(0);
    }
}

#[derive(Serialize)]
struct IndexSummary {
    count: usize,
    sig: String,
    built: i64,
    stale: bool,
    failed: usize,
}

#[derive(Serialize)]
struct Status {
    base_dir: String,
    game_dir: String,
    game_dir_ok: bool,
    game_error: String,
    index: Option<IndexSummary>,
    detected: Vec<String>,
}

#[derive(Serialize)]
struct CardItem {
    id: String,
    label: String,
    name: String,
    cat: String,
    catcn: String,
    subcat: String,
    subcn: String,
    tex: String,
    w: u32,
    h: u32,
    fmtn: String,
    mips: u32,
    writable: bool,
    skin: bool,
    shared: u32,
    parts: usize,
    modified: bool,
}

#[derive(Serialize)]
struct UnitList {
    items: Vec<CardItem>,
    modified_uids: Vec<String>,
    sig: String,
    count: usize,
}

#[derive(Serialize)]
struct LoadResult {
    id: String,
    w: u32,
    h: u32,
    vertex_count: usize,
    triangle_count: usize,
    png: String,
    mesh: String,
    model: Option<rainy_core::scene::SceneModel>,
    tex_pngs: Vec<String>,
    equips: Vec<EquipRes>,
    modified: bool,
    elapsed_ms: f64,
}

#[derive(Serialize)]
struct EquipRes {
    key: String,
    name: String,
    item: String,
    count: usize,
    mesh: String,
    model: rainy_core::scene::EquipModel,
    tex_pngs: Vec<String>,
    tex_meta: Vec<rainy_core::scene::EquipTexOut>,
    placements: Vec<rainy_core::scene::PlacementOut>,
    saved_tex: Vec<usize>,
}

#[derive(Serialize)]
struct CanvasResult {
    changed: bool,
    png: String,
    undo: usize,
    redo: usize,
    dirty: bool,
}

#[derive(Serialize)]
struct StrokeInfo {
    undo: usize,
    redo: usize,
    dirty: bool,
}

#[derive(Serialize)]
struct RestoreResponse {
    result: RestoreResult,
    png: String,
    undo: usize,
    redo: usize,
    dirty: bool,
}

#[derive(Serialize)]
struct ThumbResult {
    ok: bool,
    png: String,
}

fn cfg_path(base: &Path) -> PathBuf {
    base.join("mw_voice_mod.cfg")
}

fn read_cfg(base: &Path) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    if let Ok(txt) = std::fs::read_to_string(cfg_path(base)) {
        for line in txt.lines() {
            if let Some((k, v)) = line.split_once('=') {
                let k = k.trim();
                if !k.is_empty() {
                    out.insert(k.to_string(), v.trim().to_string());
                }
            }
        }
    }
    out
}

fn write_cfg(base: &Path, cfg: &BTreeMap<String, String>) -> Result<(), String> {
    let mut txt = String::new();
    for (k, v) in cfg {
        txt.push_str(k);
        txt.push('=');
        txt.push_str(v);
        txt.push('\n');
    }
    paths::atomic_write(&cfg_path(base), txt.as_bytes())
}

fn base_dir() -> PathBuf {
    if let Some(p) = std::env::var_os("RAINY_BASE") {
        let pb = PathBuf::from(p);
        if !pb.as_os_str().is_empty() {
            return pb;
        }
    }
    std::env::current_exe()
        .ok()
        .and_then(|e| e.parent().map(|p| p.to_path_buf()))
        .unwrap_or_else(|| PathBuf::from("."))
}

/// 内嵌的 PhotoCraft Web 资源（仓库 crates/rainy-app/photocraft/）：外部 photocraft/ 目录没有对应文件时兜底，
/// 让单独下载的 exe 也能直接用图片编辑。目录里的文件有增删时要同步这张表。
const PHOTOCRAFT_EMBED: &[(&str, &[u8])] = &[
    ("index.html", include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/photocraft/index.html"))),
    ("rainy-i18n.js", include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/photocraft/rainy-i18n.js"))),
    ("photocraft-web-boot-a84ceaca6ab37a7e.js", include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/photocraft/photocraft-web-boot-a84ceaca6ab37a7e.js"))),
    ("photocraft-web-boot-a84ceaca6ab37a7e_bg.wasm", include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/photocraft/photocraft-web-boot-a84ceaca6ab37a7e_bg.wasm"))),
    ("snippets/eframe-d31a8450ea12dfc1/inline0.js", include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/photocraft/snippets/eframe-d31a8450ea12dfc1/inline0.js"))),
    ("app/parts.txt", include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/photocraft/app/parts.txt"))),
    ("app/photocraft-web.js", include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/photocraft/app/photocraft-web.js"))),
    ("app/photocraft-web-546203b0e836c332.part-aa", include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/photocraft/app/photocraft-web-546203b0e836c332.part-aa"))),
    ("app/photocraft-web-546203b0e836c332.part-ab", include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/photocraft/app/photocraft-web-546203b0e836c332.part-ab"))),
    ("app/snippets/eframe-d31a8450ea12dfc1/inline0.js", include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/photocraft/app/snippets/eframe-d31a8450ea12dfc1/inline0.js"))),
    ("ATTRIBUTION.md", include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/photocraft/ATTRIBUTION.md"))),
    ("LICENSE-APACHE", include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/photocraft/LICENSE-APACHE"))),
    ("LICENSE-MIT", include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/photocraft/LICENSE-MIT"))),
    ("NOTICE", include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/photocraft/NOTICE"))),
];

/// PhotoCraft 运行时资源目录：优先 exe 同级的 photocraft/，否则退回数据目录下的 photocraft/；
/// 目录里没有的文件由 PHOTOCRAFT_EMBED 内嵌资源兜底。
fn photocraft_dir() -> PathBuf {
    if let Some(d) = std::env::current_exe()
        .ok()
        .and_then(|e| e.parent().map(|p| p.to_path_buf()))
    {
        let p = d.join("photocraft");
        if p.is_dir() {
            return p;
        }
    }
    base_dir().join("photocraft")
}

fn proto_reply(
    status: tauri::http::StatusCode,
    mime: &str,
    body: Vec<u8>,
) -> tauri::http::Response<Vec<u8>> {
    tauri::http::Response::builder()
        .status(status)
        .header(tauri::http::header::CONTENT_TYPE, mime)
        .header(tauri::http::header::CACHE_CONTROL, "no-store")
        .body(body)
        .unwrap_or_else(|_| tauri::http::Response::new(Vec::new()))
}

fn web_mime(path: &str) -> &'static str {
    let ext = path
        .rsplit('.')
        .next()
        .unwrap_or("")
        .to_ascii_lowercase();
    match ext.as_str() {
        "html" | "htm" => "text/html; charset=utf-8",
        "js" | "mjs" => "text/javascript; charset=utf-8",
        "wasm" => "application/wasm",
        "css" => "text/css; charset=utf-8",
        "json" | "txt" | "md" => "text/plain; charset=utf-8",
        _ => "application/octet-stream",
    }
}

fn missing_photocraft_html(dir: &Path) -> Vec<u8> {
    format!(
        "<!doctype html><html><head><meta charset=\"utf-8\"><title>未找到 PhotoCraft 资源</title></head><body style=\"margin:0;padding:28px;font:14px/1.8 system-ui,sans-serif;color:#c9d1db;background:#262626\"><p><b>未找到 PhotoCraft 资源</b></p><p>请确认交付目录下存在 <code>photocraft</code> 文件夹（{}），其中应有 index.html、app/、photocraft-web-boot-* 等文件。</p></body></html>",
        dir.display()
    )
    .into_bytes()
}

fn now_ms() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs_f64() * 1000.0)
        .unwrap_or(0.0)
}

fn b64(bytes: &[u8]) -> String {
    B64.encode(bytes)
}

fn unb64(s: &str) -> Result<Vec<u8>, String> {
    let body = s.split_once(',').map(|(_, r)| r).unwrap_or(s);
    B64.decode(body.trim()).map_err(|e| format!("数据解码失败: {e}"))
}

fn w64_of(game_dir: &str) -> Result<PathBuf, String> {
    paths::ready(game_dir)
}

fn build_status(inner: &Inner) -> Status {
    let game_dir = inner.game_dir.clone();
    let mut game_dir_ok = false;
    let mut game_error = String::new();
    let mut sig_now = String::new();
    match w64_of(&game_dir) {
        Ok(w64) => {
            game_dir_ok = true;
            sig_now = unit::w64_sig(&w64);
        }
        Err(e) => game_error = e,
    }
    let mut index = None;
    if let Some(d) = unit::load_index(&inner.base) {
        index = Some(IndexSummary {
            count: d.items.len(),
            sig: d.sig.clone(),
            built: d.built,
            stale: game_dir_ok && d.sig != sig_now,
            failed: d.failed.len(),
        });
    }
    let detected = paths::detect_game_dirs()
        .into_iter()
        .map(|p| p.display().to_string())
        .collect();
    Status {
        base_dir: inner.base.display().to_string(),
        game_dir,
        game_dir_ok,
        game_error,
        index,
        detected,
    }
}

#[tauri::command]
fn get_status(state: State<'_, AppState>) -> Result<Status, String> {
    let inner = state.inner.lock().map_err(|_| "状态锁异常".to_string())?;
    Ok(build_status(&inner))
}

#[tauri::command]
fn choose_game_dir(state: State<'_, AppState>) -> Result<Status, String> {
    let picked = rfd::FileDialog::new()
        .set_title("选择 Modern Warships 游戏根目录（含 Modern Warships.exe）")
        .pick_folder();
    let Some(dir) = picked else {
        let inner = state.inner.lock().map_err(|_| "状态锁异常".to_string())?;
        return Ok(build_status(&inner));
    };
    let s = dir.display().to_string();
    apply_game_dir(&state, &s)
}

#[tauri::command]
fn set_game_dir(state: State<'_, AppState>, path: String) -> Result<Status, String> {
    apply_game_dir(&state, &path)
}

fn apply_game_dir(state: &State<'_, AppState>, raw: &str) -> Result<Status, String> {
    let trimmed = raw.trim().trim_matches('"').to_string();
    w64_of(&trimmed)?;
    let clean = trimmed.trim_end_matches(['\\', '/']).to_string();
    let mut inner = state.inner.lock().map_err(|_| "状态锁异常".to_string())?;
    let mut cfg = read_cfg(&inner.base);
    cfg.insert("game_dir".to_string(), clean.clone());
    write_cfg(&inner.base, &cfg)?;
    inner.game_dir = clean;
    inner.cabs = None;
    Ok(build_status(&inner))
}

#[tauri::command]
async fn build_index(app: AppHandle, state: State<'_, AppState>, force: bool) -> Result<Status, String> {
    let inner_arc = state.inner.clone();
    let (base, game_dir) = {
        let inner = inner_arc.lock().map_err(|_| "状态锁异常".to_string())?;
        (inner.base.clone(), inner.game_dir.clone())
    };
    w64_of(&game_dir)?;
    let base2 = base.clone();
    let gd2 = game_dir.clone();
    let log_app = app.clone();
    let res = tauri::async_runtime::spawn_blocking(move || {
        let log = move |m: &str| {
            let _ = log_app.emit("index-progress", m.to_string());
        };
        unit::build_index_with_log(&gd2, Some(&base2), force, &log)
    })
    .await
    .map_err(|e| format!("任务失败: {e}"))?;
    let data = res?;
    let mut inner = inner_arc.lock().map_err(|_| "状态锁异常".to_string())?;
    inner.cabs = None;
    Ok(Status {
        base_dir: inner.base.display().to_string(),
        game_dir: inner.game_dir.clone(),
        game_dir_ok: true,
        game_error: String::new(),
        index: Some(IndexSummary {
            count: data.items.len(),
            sig: data.sig.clone(),
            built: data.built,
            stale: false,
            failed: data.failed.len(),
        }),
        detected: paths::detect_game_dirs()
            .into_iter()
            .map(|p| p.display().to_string())
            .collect(),
    })
}

fn load_index_for(inner: &Inner, refresh: bool) -> Option<IndexData> {
    let _ = refresh;
    unit::load_index(&inner.base)
}

fn cabs_for(inner: &mut Inner) -> Result<Arc<CabsCache>, String> {
    if let Some(c) = &inner.cabs {
        return Ok(c.clone());
    }
    let c = texture::cabs_for_dir(&inner.game_dir, &inner.base)?;
    inner.cabs = Some(c.clone());
    Ok(c)
}

fn find_item(inner: &Inner, id: &str) -> Result<UnitItem, String> {
    let idx = load_index_for(inner, false).ok_or_else(|| "尚未建立贴图索引，请先建立索引".to_string())?;
    idx.items
        .into_iter()
        .find(|i| i.id == id)
        .ok_or_else(|| format!("索引里找不到单位：{id}"))
}

#[tauri::command]
fn list_units(state: State<'_, AppState>) -> Result<UnitList, String> {
    let inner = state.inner.lock().map_err(|_| "状态锁异常".to_string())?;
    let idx = load_index_for(&inner, false)
        .ok_or_else(|| "尚未建立贴图索引，请先建立索引".to_string())?;
    let mods = texture::modified_set(&inner.base);
    let modset: std::collections::HashSet<&str> = mods.iter().map(|s| s.as_str()).collect();
    let items = idx
        .items
        .iter()
        .map(|i| CardItem {
            id: i.id.clone(),
            label: i.label.clone(),
            name: i.name.clone(),
            cat: i.cat.clone(),
            catcn: i.catcn.clone(),
            subcat: i.subcat.clone(),
            subcn: i.subcn.clone(),
            tex: i.tex.clone(),
            w: i.w,
            h: i.h,
            fmtn: i.fmtn.clone(),
            mips: i.mips,
            writable: i.writable,
            skin: i.skin,
            shared: i.shared,
            parts: i.parts,
            modified: modset.contains(i.tex_uid.as_str()),
        })
        .collect();
    Ok(UnitList {
        items,
        modified_uids: mods,
        sig: idx.sig,
        count: idx.items.len(),
    })
}

#[tauri::command]
async fn get_thumb(state: State<'_, AppState>, id: String) -> Result<ThumbResult, String> {
    let inner_arc = state.inner.clone();
    tauri::async_runtime::spawn_blocking(move || -> Result<ThumbResult, String> {
        let (base, game_dir) = {
            let inner = inner_arc.lock().map_err(|_| "状态锁异常".to_string())?;
            (inner.base.clone(), inner.game_dir.clone())
        };
        let item = {
            let inner = inner_arc.lock().map_err(|_| "状态锁异常".to_string())?;
            find_item(&inner, &id)?
        };
        let w64 = w64_of(&game_dir)?;
        let path = texture::make_thumb(&w64, &item, &base, 256);
        if path.is_empty() {
            return Ok(ThumbResult { ok: false, png: String::new() });
        }
        match std::fs::read(&path) {
            Ok(bytes) => Ok(ThumbResult { ok: true, png: b64(&bytes) }),
            Err(_) => Ok(ThumbResult { ok: false, png: String::new() }),
        }
    })
    .await
    .map_err(|e| format!("任务失败: {e}"))?
}

#[tauri::command]
async fn load_unit(state: State<'_, AppState>, id: String) -> Result<LoadResult, String> {
    let inner_arc = state.inner.clone();
    tauri::async_runtime::spawn_blocking(move || -> Result<LoadResult, String> {
        let t0 = now_ms();
        let (base, game_dir, item, cabs) = {
            let mut inner = inner_arc.lock().map_err(|_| "状态锁异常".to_string())?;
            let item = find_item(&inner, &id)?;
            let cabs = cabs_for(&mut inner)?;
            (inner.base.clone(), inner.game_dir.clone(), item, cabs)
        };
        let w64 = w64_of(&game_dir)?;
        let canvas = texture::read_canvas(&w64, &item)?;
        let png = b64(&texture::png_bytes(&canvas)?);
        let modified = texture::is_modified(&base, &item.tex_uid);
        let mut vertex_count = 0usize;
        let mut triangle_count = 0usize;
        let mut model = None;
        let mut tex_pngs: Vec<String> = Vec::new();
        let mut mesh_bin: Vec<u8>;
        match rainy_core::scene::build_scene(&w64, &Arc::new(cabs.cabs.clone()), &item) {
            Ok(sc) => {
                vertex_count = sc.vertex_count;
                triangle_count = sc.triangle_count;
                mesh_bin = sc.mesh_bin;
                tex_pngs = sc.extra_pngs.iter().map(|p| if p.is_empty() { String::new() } else { b64(p) }).collect();
                model = Some(sc.model);
            }
            Err(_) => {
                let mesh = rainy_core::mesh::build_unit_mesh(&w64, &cabs, &item)?;
                vertex_count = mesh.vertex_count;
                triangle_count = mesh.ntri;
                mesh_bin = mesh.mesh_bin();
            }
        }
        let mesh_b64 = b64(&mesh_bin);
        let mut equips: Vec<EquipRes> = Vec::new();
        let mut equip_orig: HashMap<String, Vec<u8>> = HashMap::new();
        let mut equip_meta: HashMap<String, rainy_core::scene::EquipTexOut> = HashMap::new();
        let mut equip_split: HashMap<String, rainy_core::uvsplit::SplitPlan> = HashMap::new();
        if let Some(m) = &model {
            let defs = rainy_core::scene::load_hp_defs(&base, &id);
            if !defs.is_empty() {
                let built = rainy_core::scene::build_equips(&w64, &Arc::new(cabs.cabs.clone()), &m.nodes, &defs);
                equips = built
                    .into_iter()
                    .map(|e| {
                        let mut tex_pngs = Vec::with_capacity(e.extra_pngs.len());
                        let mut saved_tex = Vec::new();
                        for (ti, mta) in e.tex_meta.iter().enumerate() {
                            equip_meta.insert(equip_session_key(&e.item, ti), mta.clone());
                        }
                        for (ti, sp) in e.split_plans.iter().enumerate() {
                            if let Some(p) = sp {
                                equip_split.insert(equip_session_key(&e.item, ti), p.clone());
                            }
                        }
                        for (ti, p) in e.extra_pngs.iter().enumerate() {
                            let mut ov = None;
                            if !p.is_empty() {
                                equip_orig.insert(equip_session_key(&e.item, ti), p.clone());
                                let op = texture::equip_paint_path(&base, &e.item, ti);
                                if op.is_file() {
                                    if let Ok(orig) = image::load_from_memory(p) {
                                        if let Ok(bytes) = std::fs::read(&op) {
                                            if let Ok(img) = image::load_from_memory(&bytes) {
                                                if (img.width(), img.height()) == (orig.width(), orig.height()) {
                                                    ov = Some(bytes);
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                            match ov {
                                Some(bytes) => {
                                    saved_tex.push(ti);
                                    tex_pngs.push(b64(&bytes));
                                }
                                None => tex_pngs.push(if p.is_empty() { String::new() } else { b64(p) }),
                            }
                        }
                        EquipRes {
                            key: e.key,
                            name: e.name,
                            item: e.item,
                            count: e.count,
                            mesh: if e.mesh_bin.is_empty() { String::new() } else { b64(&e.mesh_bin) },
                            model: e.model,
                            tex_pngs,
                            tex_meta: e.tex_meta,
                            placements: e.placements,
                            saved_tex,
                        }
                    })
                    .collect();
            }
        }
        if let Ok(mut orig) = EQUIP_ORIG.lock() {
            *orig = Some(equip_orig);
        }
        if let Ok(mut meta) = EQUIP_TEX_META.lock() {
            *meta = Some(equip_meta);
        }
        if let Ok(mut sp) = EQUIP_SPLIT.lock() {
            *sp = Some(equip_split);
        }
        if let Ok(mut eqs) = EQUIP_SESSIONS.lock() {
            *eqs = None;
        }
        let mut guard = SESSION.lock().map_err(|_| "会话锁异常".to_string())?;
        let undo = vec![canvas.clone()];
        let w = canvas.width();
        let h = canvas.height();
        *guard = Some(Session { id: id.clone(), canvas, undo, redo: Vec::new(), dirty: false });
        Ok(LoadResult {
            id: id.clone(),
            w,
            h,
            vertex_count,
            triangle_count,
            png,
            mesh: mesh_b64,
            model,
            tex_pngs,
            equips,
            modified,
            elapsed_ms: (now_ms() - t0).round(),
        })
    })
    .await
    .map_err(|e| format!("任务失败: {e}"))?
}

#[derive(Serialize)]
struct StrokeResult {
    undo: usize,
    redo: usize,
    dirty: bool,
}

#[tauri::command]
fn commit_stroke(png_b64: String) -> Result<StrokeResult, String> {
    let img = texture::decode_png_rgb(&unb64(&png_b64)?)?;
    let mut guard = SESSION.lock().map_err(|_| "会话锁异常".to_string())?;
    let s = guard.as_mut().ok_or_else(|| "当前没有打开的贴图".to_string())?;
    if img.dimensions() != s.canvas.dimensions() {
        return Err(format!(
            "三维笔迹尺寸不一致（{}×{} ≠ {}×{}），已忽略",
            img.width(),
            img.height(),
            s.canvas.width(),
            s.canvas.height()
        ));
    }
    s.undo.push(s.canvas.clone());
    if s.undo.len() > 24 {
        s.undo.remove(0);
    }
    s.redo.clear();
    s.canvas = img;
    s.dirty = true;
    Ok(StrokeResult { undo: s.undo.len(), redo: 0, dirty: true })
}

#[tauri::command]
fn undo_stroke() -> Result<CanvasResult, String> {
    let mut guard = SESSION.lock().map_err(|_| "会话锁异常".to_string())?;
    let s = guard.as_mut().ok_or_else(|| "当前没有打开的贴图".to_string())?;
    if s.undo.len() <= 1 {
        return Ok(CanvasResult {
            changed: false,
            png: String::new(),
            undo: s.undo.len(),
            redo: s.redo.len(),
            dirty: s.dirty,
        });
    }
    s.redo.push(s.canvas.clone());
    if let Some(prev) = s.undo.pop() {
        s.canvas = prev;
    }
    s.dirty = true;
    let png = b64(&texture::png_bytes(&s.canvas)?);
    Ok(CanvasResult {
        changed: true,
        png,
        undo: s.undo.len(),
        redo: s.redo.len(),
        dirty: true,
    })
}

#[tauri::command]
fn redo_stroke() -> Result<CanvasResult, String> {
    let mut guard = SESSION.lock().map_err(|_| "会话锁异常".to_string())?;
    let s = guard.as_mut().ok_or_else(|| "当前没有打开的贴图".to_string())?;
    if s.redo.is_empty() {
        return Ok(CanvasResult {
            changed: false,
            png: String::new(),
            undo: s.undo.len(),
            redo: s.redo.len(),
            dirty: s.dirty,
        });
    }
    s.undo.push(s.canvas.clone());
    if s.undo.len() > 24 {
        s.undo.remove(0);
    }
    if let Some(next) = s.redo.pop() {
        s.canvas = next;
    }
    s.dirty = true;
    let png = b64(&texture::png_bytes(&s.canvas)?);
    Ok(CanvasResult {
        changed: true,
        png,
        undo: s.undo.len(),
        redo: s.redo.len(),
        dirty: true,
    })
}

#[tauri::command]
async fn write_unit(state: State<'_, AppState>, id: String) -> Result<WriteResult, String> {
    let inner_arc = state.inner.clone();
    let id2 = id.clone();
    tauri::async_runtime::spawn_blocking(move || -> Result<WriteResult, String> {
        let (base, game_dir, item, canvas) = {
            let inner = inner_arc.lock().map_err(|_| "状态锁异常".to_string())?;
            let item = find_item(&inner, &id2)?;
            let guard = SESSION.lock().map_err(|_| "会话锁异常".to_string())?;
            let s = guard.as_ref().ok_or_else(|| "当前没有打开的贴图".to_string())?;
            if s.id != id2 {
                return Err("当前打开的贴图与要写入的单位不一致".to_string());
            }
            (inner.base.clone(), inner.game_dir.clone(), item, s.canvas.clone())
        };
        let w64 = w64_of(&game_dir)?;
        let r = texture::write_texture(&w64, &item, &canvas, &base, Quality::Balanced)?;
        let mut guard = SESSION.lock().map_err(|_| "会话锁异常".to_string())?;
        if let Some(s) = guard.as_mut() {
            if s.id == id2 {
                s.dirty = false;
            }
        }
        Ok(r)
    })
    .await
    .map_err(|e| format!("任务失败: {e}"))?
}

#[tauri::command]
async fn restore_unit(state: State<'_, AppState>, id: String) -> Result<RestoreResponse, String> {
    let inner_arc = state.inner.clone();
    let id2 = id.clone();
    tauri::async_runtime::spawn_blocking(move || -> Result<RestoreResponse, String> {
        let (base, game_dir, item) = {
            let inner = inner_arc.lock().map_err(|_| "状态锁异常".to_string())?;
            (inner.base.clone(), inner.game_dir.clone(), find_item(&inner, &id2)?)
        };
        let w64 = w64_of(&game_dir)?;
        let result = texture::restore_texture(&w64, &item, &base)?;
        let canvas = texture::read_canvas(&w64, &item)?;
        let png = b64(&texture::png_bytes(&canvas)?);
        let mut guard = SESSION.lock().map_err(|_| "会话锁异常".to_string())?;
        if let Some(s) = guard.as_mut() {
            if s.id == id2 {
                s.canvas = canvas.clone();
                s.undo = vec![canvas];
                s.redo.clear();
                s.dirty = false;
            }
        }
        Ok(RestoreResponse { result, png, undo: 1, redo: 0, dirty: false })
    })
    .await
    .map_err(|e| format!("任务失败: {e}"))?
}

#[derive(Serialize)]
struct EquipOpenResult {
    png: String,
    w: u32,
    h: u32,
    undo: usize,
    redo: usize,
    dirty: bool,
    saved: bool,
    written: bool,
}

#[derive(Serialize)]
struct EquipStateResult {
    changed: bool,
    png: String,
    undo: usize,
    redo: usize,
    dirty: bool,
    saved: bool,
    written: bool,
}

#[derive(Serialize)]
struct EquipRestoreResponse {
    result: RestoreResult,
    png: String,
    undo: usize,
    redo: usize,
    dirty: bool,
    saved: bool,
    written: bool,
}

fn equip_guard<'a>(
    guard: &'a mut Option<HashMap<String, EquipSession>>,
    item: &str,
    tex: usize,
) -> Result<&'a mut EquipSession, String> {
    guard
        .as_mut()
        .and_then(|m| m.get_mut(&equip_session_key(item, tex)))
        .ok_or_else(|| "该装备的绘制会话已失效，请返回整船后重新进入".to_string())
}

fn equip_state_result(s: &EquipSession, changed: bool, png: String) -> EquipStateResult {
    EquipStateResult {
        changed,
        png,
        undo: s.undo.len(),
        redo: s.redo.len(),
        dirty: s.dirty,
        saved: s.saved,
        written: s.written,
    }
}

// 单件装备贴图绘制：打开（优先读已另存的 PNG，否则用游戏原始缩图）/ 提交笔迹 / 撤销重做 / 另存 / 还原。
// 另存文件写在 base/_mw_equip_paint/<item>/<tex>.png，不改游戏包体。
#[tauri::command]
fn equip_open(state: State<'_, AppState>, item: String, tex: usize) -> Result<EquipOpenResult, String> {
    let base = {
        let inner = state.inner.lock().map_err(|_| "状态锁异常".to_string())?;
        inner.base.clone()
    };
    let key = equip_session_key(&item, tex);
    let mut guard = EQUIP_SESSIONS.lock().map_err(|_| "会话锁异常".to_string())?;
    let map = guard.get_or_insert_with(HashMap::new);
    if !map.contains_key(&key) {
        // 基线固定用游戏原始贴图（不受已另存贴图影响），这样「还原原贴图」总能回到原版
        let raw = {
            let orig = EQUIP_ORIG.lock().map_err(|_| "状态锁异常".to_string())?;
            orig.as_ref().and_then(|m| m.get(&key)).cloned()
        }
        .ok_or_else(|| "装备原始贴图数据不可用，请重新打开该单位".to_string())?;
        let baseline = texture::decode_png_rgba(&raw)?;
        let mut canvas = baseline.clone();
        let mut saved = false;
        let path = texture::equip_paint_path(&base, &item, tex);
        if path.is_file() {
            if let Ok(bytes) = std::fs::read(&path) {
                if let Ok(img) = texture::decode_png_rgba(&bytes) {
                    if img.dimensions() == baseline.dimensions() {
                        canvas = img;
                        saved = true;
                    }
                }
            }
        }
        let written = {
            let g = EQUIP_TEX_META.lock().map_err(|_| "状态锁异常".to_string())?;
            g.as_ref()
                .and_then(|m| m.get(&key))
                .map(|mta| texture::is_modified(&base, &mta.uid))
                .unwrap_or(false)
        };
        let undo = vec![canvas.clone()];
        map.insert(
            key.clone(),
            EquipSession { canvas, baseline, undo, redo: Vec::new(), saved, dirty: false, written },
        );
    }
    let s = map.get(&key).ok_or_else(|| "装备绘制会话创建失败".to_string())?;
    Ok(EquipOpenResult {
        png: b64(&texture::rgba_png_bytes(&s.canvas)?),
        w: s.canvas.width(),
        h: s.canvas.height(),
        undo: s.undo.len(),
        redo: s.redo.len(),
        dirty: s.dirty,
        saved: s.saved,
        written: s.written,
    })
}

#[tauri::command]
fn equip_commit_stroke(item: String, tex: usize, png_b64: String) -> Result<StrokeResult, String> {
    let img = texture::decode_png_rgba(&unb64(&png_b64)?)?;
    let mut guard = EQUIP_SESSIONS.lock().map_err(|_| "会话锁异常".to_string())?;
    let s = equip_guard(&mut guard, &item, tex)?;
    if img.dimensions() != s.canvas.dimensions() {
        return Err(format!(
            "装备笔迹尺寸不一致（{}×{} ≠ {}×{}），已忽略",
            img.width(),
            img.height(),
            s.canvas.width(),
            s.canvas.height()
        ));
    }
    s.undo.push(s.canvas.clone());
    trim_equip_history(&mut s.undo);
    s.redo.clear();
    s.canvas = img;
    s.dirty = true;
    Ok(StrokeResult { undo: s.undo.len(), redo: 0, dirty: true })
}

#[tauri::command]
fn equip_undo(item: String, tex: usize) -> Result<CanvasResult, String> {
    let mut guard = EQUIP_SESSIONS.lock().map_err(|_| "会话锁异常".to_string())?;
    let s = equip_guard(&mut guard, &item, tex)?;
    if s.undo.len() <= 1 {
        let (undo, redo, dirty) = (s.undo.len(), s.redo.len(), s.dirty);
        return Ok(CanvasResult { changed: false, png: String::new(), undo, redo, dirty });
    }
    s.redo.push(s.canvas.clone());
    trim_equip_history(&mut s.redo);
    if let Some(prev) = s.undo.pop() {
        s.canvas = prev;
    }
    s.dirty = true;
    let png = b64(&texture::rgba_png_bytes(&s.canvas)?);
    let (undo, redo) = (s.undo.len(), s.redo.len());
    Ok(CanvasResult { changed: true, png, undo, redo, dirty: true })
}

#[tauri::command]
fn equip_redo(item: String, tex: usize) -> Result<CanvasResult, String> {
    let mut guard = EQUIP_SESSIONS.lock().map_err(|_| "会话锁异常".to_string())?;
    let s = equip_guard(&mut guard, &item, tex)?;
    if s.redo.is_empty() {
        let (undo, redo, dirty) = (s.undo.len(), s.redo.len(), s.dirty);
        return Ok(CanvasResult { changed: false, png: String::new(), undo, redo, dirty });
    }
    s.undo.push(s.canvas.clone());
    trim_equip_history(&mut s.undo);
    if let Some(next) = s.redo.pop() {
        s.canvas = next;
    }
    s.dirty = true;
    let png = b64(&texture::rgba_png_bytes(&s.canvas)?);
    let (undo, redo) = (s.undo.len(), s.redo.len());
    Ok(CanvasResult { changed: true, png, undo, redo, dirty: true })
}

#[tauri::command]
fn equip_save(state: State<'_, AppState>, item: String, tex: usize) -> Result<EquipStateResult, String> {
    let base = {
        let inner = state.inner.lock().map_err(|_| "状态锁异常".to_string())?;
        inner.base.clone()
    };
    let mut guard = EQUIP_SESSIONS.lock().map_err(|_| "会话锁异常".to_string())?;
    let s = equip_guard(&mut guard, &item, tex)?;
    let bytes = texture::rgba_png_bytes(&s.canvas)?;
    let path = texture::equip_paint_path(&base, &item, tex);
    paths::atomic_write(&path, &bytes)?;
    s.saved = true;
    s.dirty = false;
    Ok(equip_state_result(s, false, String::new()))
}

#[tauri::command]
fn equip_restore(state: State<'_, AppState>, item: String, tex: usize) -> Result<EquipStateResult, String> {
    let base = {
        let inner = state.inner.lock().map_err(|_| "状态锁异常".to_string())?;
        inner.base.clone()
    };
    let path = texture::equip_paint_path(&base, &item, tex);
    let mut guard = EQUIP_SESSIONS.lock().map_err(|_| "会话锁异常".to_string())?;
    let s = equip_guard(&mut guard, &item, tex)?;
    if path.is_file() {
        std::fs::remove_file(&path).map_err(|e| format!("删除另存贴图失败: {e}"))?;
        if let Some(dir) = path.parent() {
            let _ = std::fs::remove_dir(dir);
        }
    }
    s.canvas = s.baseline.clone();
    s.undo = vec![s.canvas.clone()];
    s.redo.clear();
    s.saved = false;
    s.dirty = false;
    let png = b64(&texture::rgba_png_bytes(&s.canvas)?);
    Ok(equip_state_result(s, true, png))
}

// 把当前装备贴图画布写回游戏资源包里的流式切片（先自动备份原版到 base/_mw_tex_backup/<uid>.bin）。
// 写入成功后游戏里的这张贴图就是画布内容；另存的 PNG 副本随之清掉（游戏已是最新）。
#[tauri::command]
async fn equip_write(state: State<'_, AppState>, item: String, tex: usize) -> Result<WriteResult, String> {
    let inner_arc = state.inner.clone();
    let key = equip_session_key(&item, tex);
    tauri::async_runtime::spawn_blocking(move || -> Result<WriteResult, String> {
        let (base, game_dir, meta, plan, canvas) = {
            let inner = inner_arc.lock().map_err(|_| "状态锁异常".to_string())?;
            let meta = {
                let g = EQUIP_TEX_META.lock().map_err(|_| "状态锁异常".to_string())?;
                g.as_ref()
                    .and_then(|m| m.get(&key))
                    .cloned()
                    .ok_or_else(|| "装备贴图信息不可用，请重新打开该单位".to_string())?
            };
            let plan = {
                let g = EQUIP_SPLIT.lock().map_err(|_| "状态锁异常".to_string())?;
                g.as_ref().and_then(|m| m.get(&key)).cloned()
            };
            let guard = EQUIP_SESSIONS.lock().map_err(|_| "会话锁异常".to_string())?;
            let s = guard
                .as_ref()
                .and_then(|m| m.get(&key))
                .ok_or_else(|| "该装备的绘制会话已失效，请返回整船后重新进入".to_string())?;
            (inner.base.clone(), inner.game_dir.clone(), meta, plan, s.canvas.clone())
        };
        if !meta.writable {
            return Err(format!(
                "贴图 {}×{}（{}）暂不支持写入游戏：只支持原尺寸不超过 {}×{} 且为定长块格式的装备贴图",
                meta.w,
                meta.h,
                meta.fmtn,
                rainy_core::scene::MAX_EQUIP_WRITE_SIDE,
                rainy_core::scene::MAX_EQUIP_WRITE_SIDE
            ));
        }
        let w64 = w64_of(&game_dir)?;
        let r = texture::write_equip_texture(&w64, &meta, plan.as_ref(), &canvas, &base, Quality::Balanced)?;
        if r.ok {
            let path = texture::equip_paint_path(&base, &item, tex);
            if path.is_file() {
                let _ = std::fs::remove_file(&path);
                if let Some(dir) = path.parent() {
                    let _ = std::fs::remove_dir(dir);
                }
            }
            if let Ok(png) = texture::rgba_png_bytes(&canvas) {
                if let Ok(mut og) = EQUIP_ORIG.lock() {
                    if let Some(m) = og.as_mut() {
                        m.insert(key.clone(), png);
                    }
                }
            }
            let mut guard = EQUIP_SESSIONS.lock().map_err(|_| "会话锁异常".to_string())?;
            if let Some(s) = guard.as_mut().and_then(|m| m.get_mut(&key)) {
                s.baseline = s.canvas.clone();
                s.dirty = false;
                s.saved = false;
                s.written = true;
            }
        }
        Ok(r)
    })
    .await
    .map_err(|e| format!("任务失败: {e}"))?
}

// 把游戏资源包里的装备贴图从备份还原为最初的原版，并清掉另存 PNG、把会话画布/基线重新读成游戏原版。
#[tauri::command]
async fn equip_restore_game(state: State<'_, AppState>, item: String, tex: usize) -> Result<EquipRestoreResponse, String> {
    let inner_arc = state.inner.clone();
    let key = equip_session_key(&item, tex);
    tauri::async_runtime::spawn_blocking(move || -> Result<EquipRestoreResponse, String> {
        let (base, game_dir, meta) = {
            let inner = inner_arc.lock().map_err(|_| "状态锁异常".to_string())?;
            let meta = {
                let g = EQUIP_TEX_META.lock().map_err(|_| "状态锁异常".to_string())?;
                g.as_ref()
                    .and_then(|m| m.get(&key))
                    .cloned()
                    .ok_or_else(|| "装备贴图信息不可用，请重新打开该单位".to_string())?
            };
            (inner.base.clone(), inner.game_dir.clone(), meta)
        };
        let w64 = w64_of(&game_dir)?;
        let bm = texture::read_split_backup_meta(&base, &meta.uid);
        let result = texture::restore_equip_texture(&w64, &meta, &base)?;
        if !result.ok {
            let guard = EQUIP_SESSIONS.lock().map_err(|_| "会话锁异常".to_string())?;
            let s = guard
                .as_ref()
                .and_then(|m| m.get(&key))
                .ok_or_else(|| "该装备的绘制会话已失效，请返回整船后重新进入".to_string())?;
            return Ok(EquipRestoreResponse {
                result,
                png: String::new(),
                undo: s.undo.len(),
                redo: s.redo.len(),
                dirty: s.dirty,
                saved: s.saved,
                written: s.written,
            });
        }
        let mut orig = texture::decode_bundle_texture_rgba(&w64, &meta.bundle, meta.pid, meta.w.max(meta.h).max(512))?;
        let restore_mesh = if let Some(bm) = bm {
            Some(rainy_core::scene::SplitRestoreMesh {
                bundle: bm.mesh_bundle.clone(),
                cab: bm.mesh_cab.clone(),
                pids: bm.pids.clone(),
            })
        } else if meta.split {
            let g = EQUIP_SPLIT.lock().map_err(|_| "状态锁异常".to_string())?;
            g.as_ref().and_then(|m| m.get(&key)).map(|p| rainy_core::scene::SplitRestoreMesh {
                bundle: p.mesh_bundle.clone(),
                cab: p.mesh_cab.clone(),
                pids: p.meshes.iter().map(|m| m.pid).collect(),
            })
        } else {
            None
        };
        if let Some(rm) = restore_mesh {
            let cabs_map = {
                let mut inner = inner_arc.lock().map_err(|_| "状态锁异常".to_string())?;
                Arc::new(cabs_for(&mut inner)?.cabs.clone())
            };
            let meshes = [rm];
            if let Some((plan, atlas)) =
                rainy_core::scene::rebuild_split_after_restore(&w64, &cabs_map, &meta.cab, meta.pid, &meshes)
            {
                orig = atlas;
                if let Ok(mut sp) = EQUIP_SPLIT.lock() {
                    if let Some(m) = sp.as_mut() {
                        m.insert(key.clone(), plan);
                    }
                }
                if let Ok(mut tg) = EQUIP_TEX_META.lock() {
                    if let Some(m) = tg.as_mut() {
                        if let Some(sm) = rainy_core::scene::split_meta_for(&meta) {
                            m.insert(key.clone(), sm);
                        }
                    }
                }
            }
        }
        let png_bytes = texture::rgba_png_bytes(&orig)?;
        {
            let mut og = EQUIP_ORIG.lock().map_err(|_| "状态锁异常".to_string())?;
            if let Some(m) = og.as_mut() {
                m.insert(key.clone(), png_bytes);
            }
        }
        let path = texture::equip_paint_path(&base, &item, tex);
        if path.is_file() {
            let _ = std::fs::remove_file(&path);
            if let Some(dir) = path.parent() {
                let _ = std::fs::remove_dir(dir);
            }
        }
        let mut guard = EQUIP_SESSIONS.lock().map_err(|_| "会话锁异常".to_string())?;
        let s = equip_guard(&mut guard, &item, tex)?;
        s.canvas = orig.clone();
        s.baseline = orig;
        s.undo = vec![s.canvas.clone()];
        s.redo.clear();
        s.dirty = false;
        s.saved = false;
        s.written = false;
        let png = b64(&texture::rgba_png_bytes(&s.canvas)?);
        let (undo, redo) = (s.undo.len(), s.redo.len());
        Ok(EquipRestoreResponse { result, png, undo, redo, dirty: false, saved: false, written: false })
    })
    .await
    .map_err(|e| format!("任务失败: {e}"))?
}

#[tauri::command]
fn ui_log(state: State<'_, AppState>, msg: String) {
    BOOTED.store(true, Ordering::SeqCst);
    let base = {
        let inner = match state.inner.lock() {
            Ok(i) => i,
            Err(_) => return,
        };
        inner.base.clone()
    };
    if std::env::var("RAINY_SANDBOX_FALLBACK").map(|v| v == "1").unwrap_or(false) {
        let marker = base.join("_rainy_sandbox_fallback.flag");
        if !marker.exists() {
            let _ = std::fs::write(&marker, b"1\n");
        }
    }
    let path = base.join("_rainy_ui.log");
    let line = format!("[{:.0}] {}\n", now_ms(), msg.replace('\n', " | "));
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(&path) {
        use std::io::Write;
        let _ = f.write_all(line.as_bytes());
    }
}

fn startup_note(base: &Path, msg: &str) {
    let path = base.join("_rainy_startup.log");
    let line = format!("[{:.0}] {}\n", now_ms(), msg.replace('\n', " | "));
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(&path) {
        use std::io::Write;
        let _ = f.write_all(line.as_bytes());
    }
}

fn arm_boot_watchdog(base: &Path) {
    if BOOTED.load(Ordering::SeqCst) {
        return;
    }
    let fallback = std::env::var("RAINY_SANDBOX_FALLBACK").map(|v| v == "1").unwrap_or(false);
    let base = base.to_path_buf();
    std::thread::spawn(move || {
        let mut waited = 0u32;
        while waited < 10000 {
            std::thread::sleep(std::time::Duration::from_millis(250));
            waited += 250;
            if BOOTED.load(Ordering::SeqCst) {
                return;
            }
        }
        if BOOTED.load(Ordering::SeqCst) {
            return;
        }
        if !fallback {
            startup_note(&base, "10 秒内前端未启动，回退 --no-sandbox 重启");
            if let Ok(exe) = std::env::current_exe() {
                let mut cmd = std::process::Command::new(exe);
                cmd.env("RAINY_SANDBOX_FALLBACK", "1");
                cmd.env_remove("WEBVIEW2_USER_DATA_FOLDER");
                match cmd.spawn() {
                    Ok(_) => std::process::exit(0),
                    Err(e) => startup_note(&base, &format!("回退重启失败：{e}")),
                }
            }
        } else {
            startup_note(&base, "回退模式启动 10 秒后前端仍未完成");
        }
    });
}

// 任务栏图标：Tauri 默认只设置小图标（WM_SETICON ICON_SMALL），这里补设 32px 大图标并刷新外壳缓存。
#[cfg(windows)]
fn apply_taskbar_icon(win: &tauri::WebviewWindow) {
    #[link(name = "user32")]
    unsafe extern "system" {
        fn GetModuleHandleW(name: *const u16) -> *mut core::ffi::c_void;
        fn LoadImageW(
            hinst: *mut core::ffi::c_void,
            name: *const u16,
            typ: u32,
            cx: i32,
            cy: i32,
            flags: u32,
        ) -> *mut core::ffi::c_void;
        fn GetSystemMetrics(index: i32) -> i32;
        fn SendMessageW(
            hwnd: *mut core::ffi::c_void,
            msg: u32,
            wparam: usize,
            lparam: isize,
        ) -> isize;
    }
    #[link(name = "shell32")]
    unsafe extern "system" {
        fn SHChangeNotify(event: i32, flags: u32, item1: *const core::ffi::c_void, item2: *const core::ffi::c_void);
    }
    let Ok(hwnd) = win.hwnd() else { return };
    let raw = hwnd.0 as *mut core::ffi::c_void;
    unsafe {
        let hinst = GetModuleHandleW(std::ptr::null());
        if hinst.is_null() || raw.is_null() {
            return;
        }
        let icon_res = 32512usize as *const u16;
        // (度量索引 x, 度量索引 y, WM_SETICON 档位)：大图标 / 小图标 / 小图标2
        for (mx, my, slot) in [(11i32, 12i32, 1usize), (49, 50, 0), (49, 50, 2)] {
            let cx = GetSystemMetrics(mx).max(1);
            let cy = GetSystemMetrics(my).max(1);
            let hi = LoadImageW(hinst, icon_res, 1, cx, cy, 0);
            if !hi.is_null() {
                SendMessageW(raw, 0x0080, slot, hi as isize);
            }
        }
        SHChangeNotify(0x08000000, 0, std::ptr::null(), std::ptr::null());
    }
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let base = base_dir();
    let _ = std::fs::create_dir_all(&base);
    let cfg = read_cfg(&base);
    let game_dir = cfg.get("game_dir").cloned().unwrap_or_default();
    let state = AppState::new(base.clone(), game_dir);
    // 未存入素材库的导入图片只在本次运行期间保留：启动时先清掉上次异常退出残留的，正常退出时也会清空。
    img_cmds::clear_imports(&base);
    arm_boot_watchdog(&base);
    tauri::Builder::default()
        .manage(state)
        // 图片编辑窗口（PhotoCraft）专用协议：页面与内嵌 css/js 走内嵌资源，/web/* 走运行时 photocraft 目录，
        // 让 Rainy 外壳与 iframe 里的 PhotoCraft 同源（http://rainyedit.localhost）。
        .register_uri_scheme_protocol("rainyedit", |_ctx, req| {
            let path = req.uri().path().to_string();
            // 注意：处理器可能在窗口创建期间被同步调用，此时 Tauri 持有 webview 表锁，
            // 不能再调 asset_resolver()（会重入同一把锁导致主线程死锁），故直接内嵌三份小文件。
            const EDITOR_HTML: &str = include_str!("../ui/photocraft-editor.html");
            const EDITOR_CSS: &str = include_str!("../ui/css/img-editor.css");
            const EDITOR_JS: &str = include_str!("../ui/js/img-editor.js");
            let embedded: Option<(&str, &str)> = match path.as_str() {
                "/" | "/index.html" | "/photocraft-editor.html" => {
                    Some((EDITOR_HTML, "text/html; charset=utf-8"))
                }
                "/css/img-editor.css" => Some((EDITOR_CSS, "text/css; charset=utf-8")),
                "/js/img-editor.js" => Some((EDITOR_JS, "text/javascript; charset=utf-8")),
                _ => None,
            };
            if let Some((body, mime)) = embedded {
                return proto_reply(tauri::http::StatusCode::OK, mime, body.as_bytes().to_vec());
            }
            let Some(rest) = path.strip_prefix("/web/") else {
                return proto_reply(
                    tauri::http::StatusCode::NOT_FOUND,
                    "text/plain; charset=utf-8",
                    b"Not Found".to_vec(),
                );
            };
            if rest.is_empty()
                || rest.starts_with('/')
                || rest.contains("..")
                || rest.contains('\\')
                || rest.contains(':')
            {
                return proto_reply(
                    tauri::http::StatusCode::BAD_REQUEST,
                    "text/plain; charset=utf-8",
                    b"bad path".to_vec(),
                );
            }
            let mut segs: Vec<&str> = rest.split('/').filter(|s| !s.is_empty()).collect();
            if rest.ends_with('/') {
                segs.push("index.html");
            }
            let rel: PathBuf = segs.iter().collect();
            let dir = photocraft_dir();
            let full = dir.join(&rel);
            let key = segs.join("/");
            // 外部 photocraft/ 目录优先（便于自行更新 PhotoCraft），没有就用内嵌资源兜底。
            let bytes = match std::fs::read(&full) {
                Ok(b) => Some(b),
                Err(_) => PHOTOCRAFT_EMBED
                    .iter()
                    .find(|(p, _)| *p == key)
                    .map(|(_, b)| b.to_vec()),
            };
            if let Some(bytes) = bytes {
                return proto_reply(tauri::http::StatusCode::OK, web_mime(&key), bytes);
            }
            if key.ends_with(".html") {
                proto_reply(
                    tauri::http::StatusCode::NOT_FOUND,
                    "text/html; charset=utf-8",
                    missing_photocraft_html(&dir),
                )
            } else {
                proto_reply(
                    tauri::http::StatusCode::NOT_FOUND,
                    "text/plain; charset=utf-8",
                    b"Not Found".to_vec(),
                )
            }
        })
        .setup(|app| {
            #[cfg(windows)]
            if let Some(win) = app.get_webview_window("main") {
                apply_taskbar_icon(&win);
            }
            let _ = app;
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            get_status,
            choose_game_dir,
            set_game_dir,
            build_index,
            list_units,
            get_thumb,
            load_unit,
            commit_stroke,
            undo_stroke,
            redo_stroke,
            write_unit,
            restore_unit,
            equip_open,
            equip_commit_stroke,
            equip_undo,
            equip_redo,
            equip_save,
            equip_restore,
            equip_write,
            equip_restore_game,
            avatar_cmds::avatar_list,
            avatar_cmds::avatar_current,
            avatar_cmds::avatar_apply,
            avatar_cmds::avatar_restore,
            decal_cmds::decal_list,
            decal_cmds::decal_thumb,
            decal_cmds::decal_apply,
            decal_cmds::decal_restore,
            ui_log,
            img_cmds::img_list,
            img_cmds::img_get,
            img_cmds::img_add,
            img_cmds::img_update,
            img_cmds::img_set_rect,
            img_cmds::img_place,
            img_cmds::img_delete,
            img_cmds::img_to_library,
            img_cmds::read_image_file,
            img_cmds::open_img_editor,
            audio_cmds::app_meta,
            audio_cmds::cfg_get,
            audio_cmds::cfg_set,
            audio_cmds::pick_folder,
            audio_cmds::pick_file,
            audio_cmds::pick_files,
            audio_cmds::save_file,
            audio_cmds::voice_load,
            audio_cmds::voice_preview,
            audio_cmds::voice_pick_rep,
            audio_cmds::voice_batch,
            audio_cmds::voice_clear,
            audio_cmds::voice_generate,
            audio_cmds::voice_install_do,
            audio_cmds::voice_restore_plan,
            audio_cmds::voice_restore_do,
            audio_cmds::voice_export,
            audio_cmds::voice_align,
            audio_cmds::voice_pack_export,
            audio_cmds::voice_pack_import_plan,
            audio_cmds::voice_pack_import_exec,
            audio_cmds::sfx_scan,
            audio_cmds::sfx_preview,
            audio_cmds::sfx_pick_rep,
            audio_cmds::sfx_batch,
            audio_cmds::sfx_clear,
            audio_cmds::sfx_export,
            audio_cmds::sfx_match,
            audio_cmds::sfx_match_apply,
            audio_cmds::sfx_align,
            audio_cmds::sfx_pack_export,
            audio_cmds::sfx_pack_import_plan,
            audio_cmds::sfx_pack_import_exec,
            audio_cmds::sfx_generate,
            audio_cmds::sfx_install_plan,
            audio_cmds::sfx_install_do,
            audio_cmds::sfx_restore_plan,
            audio_cmds::sfx_restore_do,
            edit_cmds::ed_state,
            edit_cmds::ed_env,
            edit_cmds::ed_open_clip,
            edit_cmds::ed_load_orig,
            edit_cmds::ed_load_rep,
            edit_cmds::ed_clear_target,
            edit_cmds::ed_open_wav,
            edit_cmds::ed_probe,
            edit_cmds::ed_save_as,
            edit_cmds::ed_play,
            edit_cmds::ed_assign,
            edit_cmds::ed_op,
            edit_cmds::ed_mix,
            edit_cmds::ed_place_audition,
            edit_cmds::ed_place_apply
        ])
        .build(tauri::generate_context!())
        .expect("error while building Rainy")
        .run(move |_app, event| {
            if let tauri::RunEvent::Exit = event {
                img_cmds::clear_imports(&base);
            }
        });
}
