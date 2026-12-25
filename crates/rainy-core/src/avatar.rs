use crate::paths;
use crate::texcodec::{self, Quality, TexFormat};
use crate::texture;
use crate::unit::{self, UnitItem};
use image::imageops::FilterType;
use image::{Rgba, RgbaImage};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

/// 头像分两张精灵图集页：W = 大厅 / 资料 512×512 不透明大头像（DXT1），
/// I = 头像列表小图标（BC7，约 376×376，圆角带透明）。一个头像只占页内一格，
/// 写入要把整页解码、换掉这一格、再整页重编码写回。
const AVATARS_JSON: &str = include_str!("../data/avatars.json");
pub const SIZE: u32 = 512;
const APPLIED_FILE: &str = "avatar_applied.json";

#[derive(Debug, Clone, Deserialize)]
pub struct PageDef {
    pub bundle: String,
    pub ress: String,
    pub off: u64,
    pub size: u64,
    pub w: u32,
    pub h: u32,
    pub fmt: i32,
    pub mips: u32,
}

#[derive(Debug, Clone, Deserialize)]
struct GeoRec {
    p: String,
    r: [f64; 4],
}

#[derive(Debug, Clone, Deserialize)]
struct AvatarRec {
    n: String,
    #[serde(default)]
    z: String,
    #[serde(default)]
    e: String,
    w: GeoRec,
    i: GeoRec,
}

#[derive(Deserialize)]
struct FileRec {
    pages: HashMap<String, PageDef>,
    avatars: Vec<AvatarRec>,
}

/// 一个头像在某张图集页里的位置（x/y 为 Unity 自下而上的浮点矩形）。
#[derive(Debug, Clone)]
pub struct Geo {
    pub page: String,
    pub pid: i64,
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

#[derive(Debug, Clone)]
pub struct AvatarDef {
    pub name: String,
    pub zh: String,
    pub en: String,
    pub w: Geo,
    pub i: Geo,
}

struct Data {
    pages: HashMap<String, PageDef>,
    avatars: Vec<AvatarDef>,
    by_name: HashMap<String, usize>,
}

fn data() -> &'static Data {
    static D: OnceLock<Data> = OnceLock::new();
    D.get_or_init(|| {
        let rec = serde_json::from_str::<FileRec>(AVATARS_JSON).unwrap_or(FileRec {
            pages: HashMap::new(),
            avatars: Vec::new(),
        });
        let pages = rec.pages;
        let mut avatars = Vec::new();
        let mut by_name = HashMap::new();
        for a in rec.avatars {
            let (Ok(wp), Ok(ip)) = (a.w.p.parse::<i64>(), a.i.p.parse::<i64>()) else {
                continue;
            };
            let wkey = format!("w_{wp}");
            let ikey = format!("i_{ip}");
            if !pages.contains_key(&wkey) || !pages.contains_key(&ikey) {
                continue;
            }
            let def = AvatarDef {
                name: a.n,
                zh: a.z,
                en: a.e,
                w: Geo {
                    page: wkey,
                    pid: wp,
                    x: a.w.r[0],
                    y: a.w.r[1],
                    w: a.w.r[2],
                    h: a.w.r[3],
                },
                i: Geo {
                    page: ikey,
                    pid: ip,
                    x: a.i.r[0],
                    y: a.i.r[1],
                    w: a.i.r[2],
                    h: a.i.r[3],
                },
            };
            by_name.insert(def.name.clone(), avatars.len());
            avatars.push(def);
        }
        Data {
            pages,
            avatars,
            by_name,
        }
    })
}

#[derive(Debug, Clone, Serialize)]
pub struct AvatarInfo {
    pub name: String,
    pub zh: String,
    pub en: String,
    pub modified: bool,
}

pub fn find(name: &str) -> Option<AvatarDef> {
    let d = data();
    d.by_name.get(name).map(|&i| d.avatars[i].clone())
}

pub fn page_of(def: &AvatarDef, icon: bool) -> Option<&'static PageDef> {
    data().pages.get(if icon { &def.i.page } else { &def.w.page })
}

fn page_uid(key: &str) -> String {
    format!("avatar_{key}")
}

/// 精灵矩形换算成页内整数像素框（左上原点，x0/y0 含、x1/y1 不含）。
pub fn box_px(g: &Geo, page: &PageDef) -> (u32, u32, u32, u32) {
    let x0 = (g.x.round().max(0.0) as u32).min(page.w);
    let x1 = (((g.x + g.w).round().max(0.0) as u32).min(page.w)).max(x0);
    let yb0 = (g.y.round().max(0.0) as u32).min(page.h);
    let yb1 = (((g.y + g.h).round().max(0.0) as u32).min(page.h)).max(yb0);
    let y0 = page.h - yb1;
    let y1 = page.h - yb0;
    (x0, y0, x1, y1)
}

fn page_item(g: &Geo, p: &PageDef) -> UnitItem {
    UnitItem {
        src: "bundle".into(),
        tex: format!("头像图集 {}", g.page),
        tex_uid: page_uid(&g.page),
        tex_bundle: p.bundle.clone(),
        tex_pid: g.pid,
        w: p.w,
        h: p.h,
        fmt: p.fmt,
        fmtn: TexFormat::name(p.fmt),
        mips: p.mips,
        off: p.off,
        size: p.size,
        ress: p.ress.clone(),
        writable: true,
        ..Default::default()
    }
}

fn applied_path(base: &Path) -> PathBuf {
    base.join(unit::BACKUP_DIR).join(APPLIED_FILE)
}

fn load_applied(base: &Path) -> HashSet<String> {
    std::fs::read(applied_path(base))
        .ok()
        .and_then(|b| serde_json::from_slice::<Vec<String>>(&b).ok())
        .map(|v| v.into_iter().collect())
        .unwrap_or_default()
}

fn save_applied(base: &Path, set: &HashSet<String>) -> Result<(), String> {
    let p = applied_path(base);
    if set.is_empty() {
        let _ = std::fs::remove_file(&p);
        return Ok(());
    }
    let mut v: Vec<&str> = set.iter().map(|s| s.as_str()).collect();
    v.sort();
    let txt = serde_json::to_string(&v).map_err(|e| e.to_string())?;
    paths::atomic_write(&p, txt.as_bytes())
}

/// 每个头像单独记一笔是否被替换过（同页其他头像共用图集页，不能只看备份文件在不在）。
pub fn list(base: &Path) -> Vec<AvatarInfo> {
    let d = data();
    let applied = load_applied(base);
    d.avatars
        .iter()
        .map(|a| {
            let modified = applied.contains(&a.name)
                && (texture::is_modified(base, &page_uid(&a.w.page))
                    || texture::is_modified(base, &page_uid(&a.i.page)));
            AvatarInfo {
                name: a.name.clone(),
                zh: a.zh.clone(),
                en: a.en.clone(),
                modified,
            }
        })
        .collect()
}

pub struct CurrentOut {
    pub w_png: Vec<u8>,
    pub i_png: Vec<u8>,
}

/// 当前游戏里这个头像的两张图：512×512 大头像与圆角列表图标（从图集页里裁出来）。
pub fn current_pngs(w64: &Path, def: &AvatarDef) -> Result<CurrentOut, String> {
    let wp = page_of(def, false).ok_or_else(|| "缺少大头像图集页".to_string())?;
    let ip = page_of(def, true).ok_or_else(|| "缺少列表图标图集页".to_string())?;
    Ok(CurrentOut {
        w_png: cell_png(w64, &def.w, wp)?,
        i_png: cell_png(w64, &def.i, ip)?,
    })
}

fn cell_png(w64: &Path, g: &Geo, p: &PageDef) -> Result<Vec<u8>, String> {
    let full = texture::decode_bundle_texture_rgba(w64, &p.bundle, g.pid, p.w.max(p.h))?;
    if full.dimensions() != (p.w, p.h) {
        return Err(format!(
            "头像图集 {} 解码尺寸 {}×{} 与清单 {}×{} 不符",
            g.page,
            full.width(),
            full.height(),
            p.w,
            p.h
        ));
    }
    let (x0, y0, x1, y1) = box_px(g, p);
    let cell = image::imageops::crop_imm(&full, x0, y0, x1 - x0, y1 - y0).to_image();
    texture::rgba_png_bytes(&cell)
}

fn write_cell(
    w64: &Path,
    g: &Geo,
    p: &PageDef,
    img: &RgbaImage,
    base: &Path,
    quality: Quality,
) -> Result<texture::WriteResult, String> {
    let fmt = TexFormat::from_code(p.fmt);
    let expect = texcodec::encoded_mip_bytes(fmt, p.w, p.h, p.mips)
        .ok_or_else(|| format!("头像图集 {} 的贴图格式 {} 不支持写入", g.page, p.fmt))?;
    if expect as u64 != p.size {
        return Err(format!(
            "头像图集 {} 页大小不符：重编码 {} 字节 ≠ 原切片 {} 字节",
            g.page, expect, p.size
        ));
    }
    let mut page_img = texture::decode_bundle_texture_rgba(w64, &p.bundle, g.pid, p.w.max(p.h))?;
    if page_img.dimensions() != (p.w, p.h) {
        return Err(format!(
            "头像图集 {} 解码尺寸 {}×{} ≠ 清单 {}×{}",
            g.page,
            page_img.width(),
            page_img.height(),
            p.w,
            p.h
        ));
    }
    let (x0, y0, x1, y1) = box_px(g, p);
    let (bw, bh) = (x1 - x0, y1 - y0);
    if bw == 0 || bh == 0 {
        return Err(format!("头像图集 {} 的位置换算结果为空", g.page));
    }
    let resized;
    let cell: &RgbaImage = if img.dimensions() == (bw, bh) {
        img
    } else {
        resized = image::imageops::resize(img, bw, bh, FilterType::Lanczos3);
        &resized
    };
    // 大头像页（DXT1）不留透明，alpha 一律写 255；列表图标页（BC7）沿用原图集这一格的
    // alpha 轮廓，只换里面的 RGB。
    let keep_alpha = fmt != TexFormat::Dxt1 && fmt != TexFormat::Dxt1Crunched;
    for y in 0..bh {
        for x in 0..bw {
            let s = cell.get_pixel(x, y);
            let dst = page_img.get_pixel_mut(x0 + x, y0 + y);
            let a = if keep_alpha { dst[3] } else { 255 };
            *dst = Rgba([s[0], s[1], s[2], a]);
        }
    }
    let item = page_item(g, p);
    texture::write_texture_rgba(w64, &item, &page_img, base, quality)
}

#[derive(Debug, Clone, Serialize)]
pub struct AvatarWriteResult {
    pub ok: bool,
    pub elapsed_ms: f64,
    pub w_bytes: u64,
    pub i_bytes: u64,
    pub w_ms: f64,
    pub i_ms: f64,
}

/// 把 512×512 RGBA 画布换进这个头像的两张图集页：大头像铺满 512×512 格，列表图标缩到
/// 该格大小并沿用原 alpha 轮廓。两张页分别整页重编码写回并回读校验。
pub fn write_avatar(
    w64: &Path,
    def: &AvatarDef,
    img: &RgbaImage,
    base: &Path,
    quality: Quality,
) -> Result<AvatarWriteResult, String> {
    if img.dimensions() != (SIZE, SIZE) {
        return Err(format!(
            "头像画布尺寸 {}×{} ≠ {}×{}",
            img.width(),
            img.height(),
            SIZE,
            SIZE
        ));
    }
    let wp = page_of(def, false).ok_or_else(|| "缺少大头像图集页".to_string())?;
    let ip = page_of(def, true).ok_or_else(|| "缺少列表图标图集页".to_string())?;
    let t0 = std::time::Instant::now();
    let wr = write_cell(w64, &def.w, wp, img, base, quality)?;
    // 大头像页一写成就记下这个头像：列表图标页失败时仍能如实显示「已修改」并可还原
    let mut applied = load_applied(base);
    if applied.insert(def.name.clone()) {
        let _ = save_applied(base, &applied);
    }
    let ir = write_cell(w64, &def.i, ip, img, base, quality)
        .map_err(|e| format!("大头像已写入，但列表图标页写入失败：{e}"))?;
    Ok(AvatarWriteResult {
        ok: wr.ok && ir.ok,
        elapsed_ms: t0.elapsed().as_secs_f64() * 1000.0,
        w_bytes: wr.bytes,
        i_bytes: ir.bytes,
        w_ms: wr.elapsed_ms,
        i_ms: ir.elapsed_ms,
    })
}

#[derive(Debug, Clone, Serialize)]
pub struct AvatarRestoreResult {
    pub ok: bool,
    pub elapsed_ms: f64,
    pub w_restored: bool,
    pub i_restored: bool,
    pub cleared: Vec<String>,
}

/// 还原这个头像：按整页还原它用到的图集页。同页的其他头像（已替换过的）会被一起还原，
/// 返回的 `cleared` 列出所有被清掉「已修改」标记的头像名。
pub fn restore_avatar(w64: &Path, def: &AvatarDef, base: &Path) -> Result<AvatarRestoreResult, String> {
    let d = data();
    let t0 = std::time::Instant::now();
    let mut applied = load_applied(base);
    let mut targets: HashSet<String> = HashSet::new();
    targets.insert(def.w.page.clone());
    targets.insert(def.i.page.clone());
    let mut cleared: HashSet<String> = HashSet::new();
    loop {
        let mut changed = false;
        for a in d.avatars.iter() {
            if cleared.contains(&a.name) {
                continue;
            }
            if a.name != def.name && !applied.contains(&a.name) {
                continue;
            }
            if !targets.contains(&a.w.page) && !targets.contains(&a.i.page) {
                continue;
            }
            cleared.insert(a.name.clone());
            targets.insert(a.w.page.clone());
            targets.insert(a.i.page.clone());
            changed = true;
        }
        if !changed {
            break;
        }
    }
    let mut keys: Vec<String> = targets.into_iter().collect();
    keys.sort();
    let mut w_restored = false;
    let mut i_restored = false;
    let mut any = false;
    for key in &keys {
        let uid = page_uid(key);
        if !texture::is_modified(base, &uid) {
            continue;
        }
        let page = d
            .pages
            .get(key)
            .ok_or_else(|| format!("清单里缺少图集页 {key}"))?;
        let pid: i64 = key[2..]
            .parse()
            .map_err(|_| format!("图集页键无效：{key}"))?;
        let g = Geo {
            page: key.clone(),
            pid,
            x: 0.0,
            y: 0.0,
            w: 0.0,
            h: 0.0,
        };
        let item = page_item(&g, page);
        let r = texture::restore_texture(w64, &item, base)?;
        if r.ok {
            any = true;
            if key.starts_with("w_") {
                w_restored = true;
            } else {
                i_restored = true;
            }
        }
    }
    if !any {
        return Err(format!("{} 没有备份，说明它没被本工具改过", def.name));
    }
    let mut cleared_vec: Vec<String> = cleared.into_iter().collect();
    cleared_vec.sort();
    for n in &cleared_vec {
        applied.remove(n);
    }
    let _ = save_applied(base, &applied);
    Ok(AvatarRestoreResult {
        ok: true,
        elapsed_ms: t0.elapsed().as_secs_f64() * 1000.0,
        w_restored,
        i_restored,
        cleared: cleared_vec,
    })
}
