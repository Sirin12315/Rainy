use crate::paths;
use crate::texcodec::Quality;
use crate::texture;
use crate::unit::UnitItem;
use image::RgbaImage;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// 游戏内贴花贴图统一规格（197 个贴花资源包全部一致）：单张 512×512 DXT5、
/// 10 级 mip、流式切片 349552 字节。原版贴花是各自的彩色 RGBA 图（部分单色/灰白），
/// 游戏按贴图本身着色显示。
pub const SIZE: u32 = 512;
pub const FMT: i32 = 12;
pub const MIPS: u32 = 10;
pub const BYTES: u64 = 349552;
pub const THUMB_DIR: &str = "_mw_decal_thumb";

const DECALS_JSON: &str = include_str!("../data/decals.json");

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DecalDef {
    pub name: String,
    pub zh: String,
    pub en: String,
    pub bundle: String,
    pub pid: i64,
    pub ress: String,
}

#[derive(Deserialize)]
struct DecalFile {
    decals: Vec<DecalDef>,
}

#[derive(Debug, Clone, Serialize)]
pub struct DecalInfo {
    pub name: String,
    pub zh: String,
    pub en: String,
    pub bundle: String,
    pub modified: bool,
}

pub fn defs() -> Vec<DecalDef> {
    serde_json::from_str::<DecalFile>(DECALS_JSON)
        .map(|f| f.decals)
        .unwrap_or_default()
}

pub fn find(name: &str) -> Option<DecalDef> {
    defs().into_iter().find(|d| d.name == name)
}

pub fn uid(name: &str) -> String {
    format!("decal_{name}")
}

pub fn list(base: &Path) -> Vec<DecalInfo> {
    defs()
        .into_iter()
        .map(|d| DecalInfo {
            modified: texture::is_modified(base, &uid(&d.name)),
            name: d.name,
            zh: d.zh,
            en: d.en,
            bundle: d.bundle,
        })
        .collect()
}

pub fn write_item(def: &DecalDef) -> UnitItem {
    UnitItem {
        src: "bundle".into(),
        tex: def.name.clone(),
        tex_uid: uid(&def.name),
        tex_bundle: def.bundle.clone(),
        tex_pid: def.pid,
        w: SIZE,
        h: SIZE,
        fmt: FMT,
        fmtn: "DXT5".into(),
        mips: MIPS,
        off: 0,
        size: BYTES,
        ress: def.ress.clone(),
        writable: true,
        ..Default::default()
    }
}

/// 把 512×512 RGBA 画布原样写成贴花（颜色与透明通道都保留），编码 DXT5 全 mip 后
/// 写回资源包流式切片并回读校验。
pub fn write_decal(
    w64: &Path,
    def: &DecalDef,
    img: &RgbaImage,
    base: &Path,
    quality: Quality,
) -> Result<texture::WriteResult, String> {
    if img.dimensions() != (SIZE, SIZE) {
        return Err(format!(
            "贴花画布尺寸 {}×{} ≠ {}×{}",
            img.width(),
            img.height(),
            SIZE,
            SIZE
        ));
    }
    let item = write_item(def);
    let r = texture::write_texture_rgba(w64, &item, img, base, quality)?;
    if r.ok {
        clear_thumb(base, &def.name);
    }
    Ok(r)
}

pub fn restore_decal(w64: &Path, def: &DecalDef, base: &Path) -> Result<texture::RestoreResult, String> {
    let r = texture::restore_texture(w64, &write_item(def), base)?;
    if r.ok {
        clear_thumb(base, &def.name);
    }
    Ok(r)
}

pub fn thumb_path(base: &Path, name: &str, size: u32) -> PathBuf {
    base.join(THUMB_DIR).join(format!("{name}_{size}.png"))
}

pub fn clear_thumb(base: &Path, name: &str) {
    let d = base.join(THUMB_DIR);
    let prefix = format!("{name}_");
    let Ok(rd) = std::fs::read_dir(&d) else { return };
    for e in rd.flatten() {
        let n = e.file_name().to_string_lossy().into_owned();
        if n.starts_with(&prefix) && n.to_ascii_lowercase().ends_with(".png") {
            let _ = std::fs::remove_file(e.path());
        }
    }
}

/// 贴花缩略图（PNG，保留颜色与 alpha），首次生成后缓存到 `base/_mw_decal_thumb/`。
pub fn thumb_png(w64: &Path, def: &DecalDef, base: &Path, size: u32) -> Result<Vec<u8>, String> {
    let p = thumb_path(base, &def.name, size);
    if let Ok(bytes) = std::fs::read(&p) {
        return Ok(bytes);
    }
    let img = texture::decode_bundle_texture_rgba(w64, &def.bundle, def.pid, size)?;
    let bytes = texture::rgba_png_bytes(&img)?;
    let dir = base.join(THUMB_DIR);
    if std::fs::create_dir_all(&dir).is_ok() {
        let _ = paths::atomic_write(&p, &bytes);
    }
    Ok(bytes)
}
