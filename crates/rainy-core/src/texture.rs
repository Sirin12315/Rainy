use crate::paths;
use crate::texcodec::{self, Quality, TexFormat};
use crate::unit::{self, CabHandle, UnitItem, BACKUP_DIR, THUMB_DIR};
use crate::unityfs::UnityFs;
use crate::uvsplit::{SplitPlan, ATLAS, SRC};
use image::{RgbImage, RgbaImage};
use image::imageops::FilterType;
use serde::{Deserialize, Serialize};
use std::io::Cursor;
use std::path::{Path, PathBuf};
use unity_rs_core::texture::TextureReadLimits;

pub(crate) fn basename_lower(s: &str) -> String {
    let n = s.replace('\\', "/").to_ascii_lowercase();
    let t = n.trim_end_matches('/');
    t.rsplit('/').next().unwrap_or("").to_string()
}

/// Converts Unity's decoded (bottom-up) RGBA rows into a top-down RGB canvas.
pub fn rgba_rows_to_canvas(img: &unity_rs_core::texture::RgbaImage) -> Result<RgbImage, String> {
    let (w, h) = (img.width as usize, img.height as usize);
    if w == 0 || h == 0 || img.pixels.len() < w * h * 4 {
        return Err("decoded texture has invalid dimensions".into());
    }
    let mut out = vec![0u8; w * h * 3];
    for y in 0..h {
        let src_row = h - 1 - y;
        for x in 0..w {
            let si = (src_row * w + x) * 4;
            let di = (y * w + x) * 3;
            out[di] = img.pixels[si];
            out[di + 1] = img.pixels[si + 1];
            out[di + 2] = img.pixels[si + 2];
        }
    }
    RgbImage::from_raw(w as u32, h as u32, out).ok_or_else(|| "canvas allocation failed".into())
}

/// Decodes mip 0 of the item's texture into a top-down RGB canvas.
pub fn read_canvas(w64: &Path, item: &UnitItem) -> Result<RgbImage, String> {
    if item.tex_bundle.is_empty() {
        return Err(format!("找不到贴图所在资源包（{}）", item.tex_cab));
    }
    let path = w64.join(&item.tex_bundle);
    if !path.is_file() {
        return Err(format!("找不到贴图所在资源包（{}）", item.tex_bundle));
    }
    let studio = crate::unity::open_studio(&path).map_err(|e| format!("打开资源包失败: {e}"))?;
    let mut target = None;
    for o in studio.objects() {
        if o.class_id() == 28 && o.path_id() == item.tex_pid {
            target = Some(o);
            break;
        }
    }
    let o = target.ok_or_else(|| format!("资源包中找不到贴图 {}", item.tex))?;
    let img = o
        .decode_texture_mip(0, TextureReadLimits::default())
        .map_err(|e| format!("贴图解码失败: {e}"))?;
    rgba_rows_to_canvas(&img)
}

/// Raw mip-chain bytes for a texture, read from the bundle's streamed `.resS` node.
pub fn read_raw_slice(w64: &Path, item: &UnitItem) -> Result<Vec<u8>, String> {
    let (path, raw) = read_slice_checked(w64, item)?;
    let _ = path;
    Ok(raw)
}

fn read_slice_checked(w64: &Path, item: &UnitItem) -> Result<(PathBuf, Vec<u8>), String> {
    if item.tex_bundle.is_empty() {
        return Err(format!("找不到贴图所在资源包（{}）", item.tex_cab));
    }
    let path = w64.join(&item.tex_bundle);
    if !path.is_file() {
        return Err(format!("找不到贴图所在资源包文件（{}）", item.tex_bundle));
    }
    let bytes = std::fs::read(&path).map_err(|e| format!("读取资源包失败: {e}"))?;
    let fs = UnityFs::parse(&bytes).map_err(|e| format!("解析资源包失败: {e}"))?;
    let want = basename_lower(&item.ress);
    if want.is_empty() {
        return Err(format!("贴图 {} 不是流式存储，暂不支持写入", item.tex));
    }
    let entry = fs
        .entries
        .iter()
        .find(|e| basename_lower(&e.path) == want)
        .cloned()
        .ok_or_else(|| format!("资源包内找不到流式数据 {want}"))?;
    let stream = fs.uncompressed_stream().map_err(|e| format!("解压资源包失败: {e}"))?;
    let off = (entry.offset + item.off) as usize;
    let size = item.size as usize;
    if off as u64 + size as u64 > stream.len() as u64 {
        return Err(format!(
            "贴图流式数据范围异常（offset {}, size {}）",
            item.off, item.size
        ));
    }
    Ok((path, stream[off..off + size].to_vec()))
}

pub fn png_bytes(img: &RgbImage) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    image::DynamicImage::ImageRgb8(img.clone())
        .write_to(&mut Cursor::new(&mut out), image::ImageFormat::Png)
        .map_err(|e| format!("PNG 编码失败: {e}"))?;
    Ok(out)
}

pub fn decode_png_rgb(bytes: &[u8]) -> Result<RgbImage, String> {
    let im = image::load_from_memory(bytes).map_err(|e| format!("图像解析失败: {e}"))?;
    Ok(im.to_rgb8())
}

pub fn rgba_png_bytes(img: &RgbaImage) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    image::DynamicImage::ImageRgba8(img.clone())
        .write_to(&mut Cursor::new(&mut out), image::ImageFormat::Png)
        .map_err(|e| format!("PNG 编码失败: {e}"))?;
    Ok(out)
}

pub fn decode_png_rgba(bytes: &[u8]) -> Result<RgbaImage, String> {
    let im = image::load_from_memory(bytes).map_err(|e| format!("图像解析失败: {e}"))?;
    Ok(im.to_rgba8())
}

/// 装备贴图另存目录：装备贴图来自子系统/挂架资源包，这里不改游戏文件，
/// 另存到 base 目录下，加载装备时优先读取（见 `equip_paint_path`）。
pub const EQUIP_PAINT_DIR: &str = "_mw_equip_paint";

pub fn equip_paint_path(base: &Path, item: &str, tex: usize) -> PathBuf {
    let safe: String = item
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || c == '_' || c == '-' || c == '.' { c } else { '_' })
        .collect();
    let safe = if safe.is_empty() || safe == "." || safe == ".." { "_".to_string() } else { safe };
    base.join(EQUIP_PAINT_DIR).join(safe).join(format!("{tex}.png"))
}

pub fn backup_path(base: &Path, uid: &str) -> PathBuf {
    base.join(BACKUP_DIR).join(format!("{uid}.bin"))
}

pub fn is_modified(base: &Path, uid: &str) -> bool {
    backup_path(base, uid).is_file()
}

pub fn modified_set(base: &Path) -> Vec<String> {
    let mut out = Vec::new();
    let d = base.join(BACKUP_DIR);
    if let Ok(rd) = std::fs::read_dir(d) {
        for e in rd.flatten() {
            let n = e.file_name().to_string_lossy().into_owned();
            if n.to_ascii_lowercase().ends_with(".bin") {
                out.push(n[..n.len() - 4].to_string());
            }
        }
    }
    out.sort();
    out
}

pub fn invalidate_thumbs(base: &Path, keys: &[&str]) {
    let d = base.join(THUMB_DIR);
    let Ok(rd) = std::fs::read_dir(&d) else { return };
    for e in rd.flatten() {
        let n = e.file_name().to_string_lossy().into_owned();
        let lower = n.to_ascii_lowercase();
        if !lower.ends_with(".png") {
            continue;
        }
        if keys
            .iter()
            .any(|k| !k.is_empty() && n.starts_with(&format!("{k}_")))
        {
            let _ = std::fs::remove_file(e.path());
        }
    }
}

pub fn thumb_path(base: &Path, uid: &str, size: u32) -> PathBuf {
    base.join(THUMB_DIR).join(format!("{uid}_{size}.png"))
}

/// Mirrors legacy `make_thumb`: thumbnails are named by item id, cached on
/// disk, and only produced when missing.
pub fn make_thumb(w64: &Path, item: &UnitItem, base: &Path, size: u32) -> String {
    let uid = if !item.id.is_empty() {
        item.id.clone()
    } else if !item.tex.is_empty() {
        item.tex.clone()
    } else {
        String::new()
    };
    if uid.is_empty() {
        return String::new();
    }
    let p = thumb_path(base, &uid, size);
    if p.is_file() {
        return p.display().to_string();
    }
    let Ok(canvas) = read_canvas(w64, item) else {
        return String::new();
    };
    let (w, h) = canvas.dimensions();
    let thumb = if w > size || h > size {
        let scale = size as f64 / f64::from(w.max(h));
        let nw = ((f64::from(w) * scale).round() as u32).max(1);
        let nh = ((f64::from(h) * scale).round() as u32).max(1);
        image::imageops::resize(&canvas, nw, nh, FilterType::Lanczos3)
    } else {
        canvas
    };
    let Ok(bytes) = png_bytes(&thumb) else {
        return String::new();
    };
    if paths::atomic_write(&p, &bytes).is_err() {
        return String::new();
    }
    p.display().to_string()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WriteResult {
    pub ok: bool,
    pub kind: String,
    pub offset: u64,
    pub size: u64,
    pub bytes: u64,
    pub bundle: String,
    pub backup: String,
    pub first: bool,
    pub elapsed_ms: f64,
}

fn verify_slice(path: &Path, item: &UnitItem, expect: &[u8]) -> Result<bool, String> {
    let bytes = std::fs::read(path).map_err(|e| format!("回读资源包失败: {e}"))?;
    let fs = UnityFs::parse(&bytes).map_err(|e| format!("回读解析失败: {e}"))?;
    let want = basename_lower(&item.ress);
    let Some(entry) = fs.entries.iter().find(|e| basename_lower(&e.path) == want) else {
        return Ok(false);
    };
    let stream = fs.uncompressed_stream().map_err(|e| format!("回读解压失败: {e}"))?;
    let off = (entry.offset + item.off) as usize;
    let size = expect.len();
    if off + size > stream.len() {
        return Ok(false);
    }
    Ok(&stream[off..off + size] == expect)
}

pub fn write_texture(
    w64: &Path,
    item: &UnitItem,
    img: &RgbImage,
    base: &Path,
    quality: Quality,
) -> Result<WriteResult, String> {
    check_writable(item)?;
    if img.dimensions() != (item.w, item.h) {
        return Err(format!(
            "贴图尺寸 {}×{} 与原图 {}×{} 不一致",
            img.width(),
            img.height(),
            item.w,
            item.h
        ));
    }
    let t0 = std::time::Instant::now();
    let fmt = TexFormat::from_code(item.fmt);
    let data = texcodec::encode_mips_canvas(img, fmt, item.mips, quality)?;
    write_encoded(w64, item, data, base, t0)
}

/// Same as `write_texture` but from a top-down RGBA canvas (keeps alpha for DXT5).
pub fn write_texture_rgba(
    w64: &Path,
    item: &UnitItem,
    img: &RgbaImage,
    base: &Path,
    quality: Quality,
) -> Result<WriteResult, String> {
    check_writable(item)?;
    if img.dimensions() != (item.w, item.h) {
        return Err(format!(
            "贴图尺寸 {}×{} 与原图 {}×{} 不一致",
            img.width(),
            img.height(),
            item.w,
            item.h
        ));
    }
    let t0 = std::time::Instant::now();
    let fmt = TexFormat::from_code(item.fmt);
    let data = texcodec::encode_mips_canvas_rgba(img, fmt, item.mips, quality)?;
    write_encoded(w64, item, data, base, t0)
}

fn check_writable(item: &UnitItem) -> Result<(), String> {
    if item.src != "bundle" {
        return Err("不支持的贴图来源".into());
    }
    if !item.writable {
        return Err(format!(
            "{} 不是定长块格式或不在资源包流中，暂不支持写入（{}）",
            item.tex, item.fmtn
        ));
    }
    Ok(())
}

fn write_encoded(
    w64: &Path,
    item: &UnitItem,
    data: Vec<u8>,
    base: &Path,
    t0: std::time::Instant,
) -> Result<WriteResult, String> {
    let (bundle_path, raw) = read_slice_checked(w64, item)?;
    if data.len() as u64 != item.size || raw.len() != item.size as usize {
        return Err(format!(
            "重编码 {} 字节 ≠ 原始 {} 字节，为安全起见拒绝写入",
            data.len(),
            item.size
        ));
    }
    let uid = item.tex_uid.clone();
    let bp = backup_path(base, &uid);
    let first = !bp.is_file();
    if first {
        paths::atomic_write(&bp, &raw)?;
    }
    let bytes = std::fs::read(&bundle_path).map_err(|e| format!("读取资源包失败: {e}"))?;
    let mut fs = UnityFs::parse(&bytes).map_err(|e| format!("解析资源包失败: {e}"))?;
    let want = basename_lower(&item.ress);
    let entry = fs
        .entries
        .iter()
        .find(|e| basename_lower(&e.path) == want)
        .cloned()
        .ok_or_else(|| format!("资源包内找不到流式数据 {want}"))?;
    let abs = entry.offset + item.off;
    fs.patch_stream_range(abs, &data)
        .map_err(|e| format!("写入流式数据失败: {e}"))?;
    let out = fs.pack_current().map_err(|e| format!("重新打包失败: {e}"))?;
    paths::atomic_write(&bundle_path, &out)?;
    let ok = verify_slice(&bundle_path, item, &data)?;
    if ok {
        invalidate_thumbs(base, &[uid.as_str(), item.id.as_str()]);
    }
    let bytes_len = std::fs::metadata(&bundle_path).map(|m| m.len()).unwrap_or(out.len() as u64);
    Ok(WriteResult {
        ok,
        kind: "bundle".into(),
        offset: item.off,
        size: item.size,
        bytes: bytes_len,
        bundle: item.tex_bundle.clone(),
        backup: bp.display().to_string(),
        first,
        elapsed_ms: t0.elapsed().as_secs_f64() * 1000.0,
    })
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RestoreResult {
    pub ok: bool,
    pub kind: String,
    pub size: u64,
    pub bundle: String,
    pub elapsed_ms: f64,
}

pub fn restore_texture(w64: &Path, item: &UnitItem, base: &Path) -> Result<RestoreResult, String> {
    let t0 = std::time::Instant::now();
    let uid = item.tex_uid.clone();
    let bp = backup_path(base, &uid);
    if !bp.is_file() {
        return Err(format!("{} 没有备份，说明它没被本工具改过", item.tex));
    }
    let old = std::fs::read(&bp).map_err(|e| format!("读取备份失败: {e}"))?;
    let (bundle_path, _raw) = read_slice_checked(w64, item)?;
    if old.len() as u64 != item.size {
        return Err(format!(
            "备份切片大小 {} ≠ 当前资源 {}，可能是游戏更新过，建议先恢复游戏文件",
            old.len(),
            item.size
        ));
    }
    let bytes = std::fs::read(&bundle_path).map_err(|e| format!("读取资源包失败: {e}"))?;
    let mut fs = UnityFs::parse(&bytes).map_err(|e| format!("解析资源包失败: {e}"))?;
    let want = basename_lower(&item.ress);
    let entry = fs
        .entries
        .iter()
        .find(|e| basename_lower(&e.path) == want)
        .cloned()
        .ok_or_else(|| format!("资源包内找不到流式数据 {want}"))?;
    let abs = entry.offset + item.off;
    fs.patch_stream_range(abs, &old)
        .map_err(|e| format!("写入流式数据失败: {e}"))?;
    let out = fs.pack_current().map_err(|e| format!("重新打包失败: {e}"))?;
    paths::atomic_write(&bundle_path, &out)?;
    let ok = verify_slice(&bundle_path, item, &old)?;
    if ok {
        let _ = std::fs::remove_file(&bp);
        invalidate_thumbs(base, &[uid.as_str(), item.id.as_str()]);
    }
    Ok(RestoreResult {
        ok,
        kind: "bundle".into(),
        size: item.size,
        bundle: item.tex_bundle.clone(),
        elapsed_ms: t0.elapsed().as_secs_f64() * 1000.0,
    })
}

const SPLIT_BAK_SUB: &str = "split";
const SPLIT_MIPS: u32 = 11;

/// 拆分版写入的原版备份信息（`_mw_tex_backup/split/<uid>.json`）。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SplitBackupMeta {
    pub mesh_cab: String,
    pub mesh_bundle: String,
    pub tex_bundle: String,
    pub orig_size: u64,
    pub new_size: u64,
    pub pids: Vec<i64>,
}

fn split_bak_paths(base: &Path, uid: &str) -> (PathBuf, PathBuf, PathBuf, PathBuf) {
    let d = base.join(BACKUP_DIR).join(SPLIT_BAK_SUB);
    (
        d.join(format!("{uid}.json")),
        d.join(format!("{uid}.tex")),
        d.join(format!("{uid}.mesh")),
        backup_path(base, uid),
    )
}

pub fn has_split_backup(base: &Path, uid: &str) -> bool {
    split_bak_paths(base, uid).0.is_file()
}

pub fn read_split_backup_meta(base: &Path, uid: &str) -> Option<SplitBackupMeta> {
    let txt = std::fs::read_to_string(split_bak_paths(base, uid).0).ok()?;
    serde_json::from_str::<SplitBackupMeta>(&txt).ok()
}

fn rd_u32(b: &[u8], off: usize) -> u32 {
    u32::from_le_bytes([b[off], b[off + 1], b[off + 2], b[off + 3]])
}

fn wr_u32(b: &mut [u8], off: usize, v: u32) {
    b[off..off + 4].copy_from_slice(&v.to_le_bytes());
}

struct TexObjLoc {
    obj_off: usize,
}

/// 定位资源包流里 Texture2D 对象原始字节的位置（SerializedFile 节点内偏移 + 节点在流里的偏移）。
fn locate_tex_object(
    fs: &UnityFs,
    stream: &[u8],
    bundle_path: &Path,
    bundle: &str,
    pid: i64,
) -> Result<TexObjLoc, String> {
    let ch = CabHandle::open_path(bundle_path, Some(basename_lower(bundle)))
        .ok_or_else(|| "打开贴图资源包失败".to_string())?;
    let &(fi, oi, cls) = ch.by_pid.get(&pid).ok_or_else(|| format!("贴图资源包里找不到对象 {pid}"))?;
    if cls != 28 {
        return Err(format!("对象 {pid} 不是 Texture2D"));
    }
    let files = ch.studio.collection().serialized_files();
    let lf = files.get(fi).ok_or_else(|| "贴图资源包结构异常".to_string())?;
    let o = lf.file.objects.get(oi).ok_or_else(|| "贴图资源包对象越界".to_string())?;
    let obj_rel = o.byte_start;
    let obj_size = o.byte_size as usize;
    if obj_size < 136 {
        return Err("Texture2D 对象大小异常".into());
    }
    let entry = fs
        .entries
        .iter()
        .find(|e| (e.flags & 4) != 0 && obj_rel + obj_size as u64 <= e.size)
        .ok_or_else(|| "找不到贴图对象所在的序列化节点".to_string())?;
    let obj_off = (entry.offset + obj_rel) as usize;
    if obj_off + obj_size > stream.len() {
        return Err("贴图对象超出资源包流范围".into());
    }
    Ok(TexObjLoc { obj_off })
}

fn verify_bundle_texture_dims(path: &Path, pid: i64, w: u32, h: u32) -> Result<bool, String> {
    let st = crate::unity::open_studio(path).map_err(|e| format!("回读打开资源包失败: {e}"))?;
    let mut target = None;
    for o in st.objects() {
        if o.class_id() == 28 && o.path_id() == pid {
            target = Some(o);
            break;
        }
    }
    let Some(o) = target else { return Ok(false) };
    let img = o
        .decode_texture_mip(0, TextureReadLimits::default())
        .map_err(|e| format!("回读贴图解码失败: {e}"))?;
    Ok(img.width == w && img.height == h)
}

fn verify_split_texture(path: &Path, meta: &crate::scene::EquipTexOut, data: &[u8]) -> Result<bool, String> {
    let bytes = std::fs::read(path).map_err(|e| format!("回读贴图资源包失败: {e}"))?;
    let fs = UnityFs::parse(&bytes).map_err(|e| format!("回读解析失败: {e}"))?;
    let want = basename_lower(&meta.ress);
    let Some(entry) = fs.entries.iter().find(|e| basename_lower(&e.path) == want) else {
        return Ok(false);
    };
    let stream = fs.uncompressed_stream().map_err(|e| format!("回读解压失败: {e}"))?;
    let off = entry.offset as usize;
    if entry.size != data.len() as u64 || off + data.len() > stream.len() {
        return Ok(false);
    }
    if &stream[off..off + data.len()] != data {
        return Ok(false);
    }
    verify_bundle_texture_dims(path, meta.pid, ATLAS, ATLAS)
}

fn verify_mesh_split(path: &Path, plan: &SplitPlan) -> Result<bool, String> {
    let bytes = std::fs::read(path).map_err(|e| format!("回读网格资源包失败: {e}"))?;
    let fs = UnityFs::parse(&bytes).map_err(|e| format!("回读网格资源包解析失败: {e}"))?;
    let stream = fs.uncompressed_stream().map_err(|e| format!("回读网格资源包解压失败: {e}"))?;
    for m in &plan.meshes {
        let a = m.stream_off as usize;
        let b = a + m.new_blob.len();
        if b > stream.len() || &stream[a..b] != m.new_blob.as_slice() {
            return Ok(false);
        }
    }
    Ok(true)
}

/// 拆分版写入：把 1024×1024 图集重编码扩进贴图包（Texture2D 字段同长改写 + resS 扩容重打包），
/// 同时等长改写网格包里的 `m_UV` 为新 UV；首次写入先备份原版整包。
fn write_split_texture(
    w64: &Path,
    meta: &crate::scene::EquipTexOut,
    plan: &SplitPlan,
    img: &RgbaImage,
    base: &Path,
    quality: Quality,
) -> Result<WriteResult, String> {
    let t0 = std::time::Instant::now();
    if img.dimensions() != (ATLAS, ATLAS) {
        return Err(format!(
            "图集画布尺寸 {}×{} 与拆分后的 {}×{} 不一致",
            img.width(),
            img.height(),
            ATLAS,
            ATLAS
        ));
    }
    let new_size = texcodec::encoded_mip_bytes(TexFormat::Dxt5, ATLAS, ATLAS, SPLIT_MIPS)
        .ok_or_else(|| "拆分图集编码长度计算失败".to_string())? as u64;
    if new_size != meta.size {
        return Err(format!(
            "拆分图集大小 {} 与元数据 {} 不一致，请重新打开该单位",
            new_size, meta.size
        ));
    }
    let rgb = rgba_to_rgb(img);
    let data = texcodec::encode_mips_canvas(&rgb, TexFormat::Dxt5, SPLIT_MIPS, quality)?;
    if data.len() as u64 != new_size {
        return Err(format!(
            "重编码 {} 字节 ≠ 拆分图集 {} 字节，为安全起见拒绝写入",
            data.len(),
            new_size
        ));
    }
    if meta.bundle.is_empty() || plan.mesh_bundle.is_empty() {
        return Err("找不到贴图或网格资源包".into());
    }
    let tex_path = w64.join(&meta.bundle);
    let mesh_path = w64.join(&plan.mesh_bundle);
    let bytes = std::fs::read(&tex_path).map_err(|e| format!("读取贴图资源包失败: {e}"))?;
    let mesh_bytes = std::fs::read(&mesh_path).map_err(|e| format!("读取网格资源包失败: {e}"))?;
    let mut fs = UnityFs::parse(&bytes).map_err(|e| format!("解析贴图资源包失败: {e}"))?;
    let stream = fs.uncompressed_stream().map_err(|e| format!("解压贴图资源包失败: {e}"))?;
    let loc = locate_tex_object(&fs, &stream, &tex_path, &meta.bundle, meta.pid)?;
    let obj_off = loc.obj_off;
    let old_w = rd_u32(&stream, obj_off + 32);
    let old_h = rd_u32(&stream, obj_off + 36);
    let old_fmt = rd_u32(&stream, obj_off + 48);
    let old_mips = rd_u32(&stream, obj_off + 52);
    let sd_off = u64::from_le_bytes(stream[obj_off + 120..obj_off + 128].try_into().unwrap());
    let sd_size = u64::from(rd_u32(&stream, obj_off + 128));
    if old_fmt != 12 {
        return Err(format!("贴图格式 {} 不是 DXT5，无法按拆分图集写入", old_fmt));
    }
    let pristine = old_w == SRC && old_h == SRC && old_mips == 10;
    let already = old_w == ATLAS && old_h == ATLAS && old_mips == SPLIT_MIPS && sd_size == new_size;
    if !pristine && !already {
        return Err(format!(
            "贴图当前为 {}×{}/{} 级 mip，与拆分写入所需状态不符",
            old_w, old_h, old_mips
        ));
    }
    let res_idx = fs
        .entries
        .iter()
        .position(|e| basename_lower(&e.path) == basename_lower(&meta.ress))
        .ok_or_else(|| format!("资源包内找不到流式数据 {}", meta.ress))?;
    let res_off = fs.entries[res_idx].offset;
    if res_off + fs.entries[res_idx].size != stream.len() as u64 {
        return Err("流式数据节点不是资源包流的末尾，暂不支持扩容写入".into());
    }
    let (jp, tp, mp, bp) = split_bak_paths(base, &meta.uid);
    let first = !jp.is_file();
    if first {
        let so = (res_off + sd_off) as usize;
        let cur_slice: &[u8] = stream
            .get(so..so + sd_size as usize)
            .ok_or_else(|| "贴图流式数据范围异常".to_string())?;
        let old_slice = if bp.is_file() {
            std::fs::read(&bp).ok().filter(|v| v.len() as u64 == sd_size)
        } else {
            None
        };
        let orig_tex_bytes = if pristine {
            match &old_slice {
                Some(old) if old.as_slice() != cur_slice => {
                    let mut fs2 = UnityFs::parse(&bytes).map_err(|e| format!("解析贴图资源包失败: {e}"))?;
                    fs2.patch_stream_range(res_off + sd_off, old)
                        .map_err(|e| format!("重建原版贴图包失败: {e}"))?;
                    fs2.pack_current().map_err(|e| format!("重建原版贴图包失败: {e}"))?
                }
                _ => bytes.clone(),
            }
        } else if bp.is_file() {
            let old = std::fs::read(&bp).map_err(|e| format!("读取原版切片备份失败: {e}"))?;
            let mut fs2 = UnityFs::parse(&bytes).map_err(|e| format!("解析贴图资源包失败: {e}"))?;
            fs2.patch_stream_range(res_off + sd_off, &old)
                .map_err(|e| format!("重建原版贴图包失败: {e}"))?;
            fs2.pack_current().map_err(|e| format!("重建原版贴图包失败: {e}"))?
        } else {
            return Err("贴图已经是 1024 图集但缺少原版备份，无法安全写入".into());
        };
        let orig_size = if pristine {
            sd_size
        } else if plan.orig_size > 0 {
            plan.orig_size
        } else {
            std::fs::metadata(&bp).map(|m| m.len()).unwrap_or(0)
        };
        paths::atomic_write(&tp, &orig_tex_bytes)?;
        paths::atomic_write(&mp, &mesh_bytes)?;
        let bm = SplitBackupMeta {
            mesh_cab: plan.mesh_cab.clone(),
            mesh_bundle: plan.mesh_bundle.clone(),
            tex_bundle: meta.bundle.clone(),
            orig_size,
            new_size,
            pids: plan.meshes.iter().map(|m| m.pid).collect(),
        };
        let jtxt = serde_json::to_string(&bm).map_err(|e| format!("备份信息序列化失败: {e}"))?;
        paths::atomic_write(&jp, jtxt.as_bytes())?;
        if !bp.is_file() {
            if !pristine || orig_size != sd_size {
                return Err("缺少原版贴图切片备份，无法安全写入".into());
            }
            paths::atomic_write(&bp, cur_slice)?;
        }
    }
    let mut new_stream = Vec::with_capacity(res_off as usize + data.len());
    new_stream.extend_from_slice(&stream[..res_off as usize]);
    new_stream.extend_from_slice(&data);
    wr_u32(&mut new_stream, obj_off + 32, ATLAS);
    wr_u32(&mut new_stream, obj_off + 36, ATLAS);
    wr_u32(&mut new_stream, obj_off + 40, data.len() as u32);
    wr_u32(&mut new_stream, obj_off + 52, SPLIT_MIPS);
    wr_u32(&mut new_stream, obj_off + 128, data.len() as u32);
    fs.entries[res_idx].size = data.len() as u64;
    let out = fs.repack_stream(&new_stream).map_err(|e| format!("重新打包贴图资源包失败: {e}"))?;
    let mut mfs = UnityFs::parse(&mesh_bytes).map_err(|e| format!("解析网格资源包失败: {e}"))?;
    for m in &plan.meshes {
        if m.new_blob.len() != m.orig_blob.len() {
            return Err("网格 UV 新数据长度与原数据不一致，无法等长改写".into());
        }
        mfs.patch_stream_range(m.stream_off, &m.new_blob)
            .map_err(|e| format!("写入网格 UV 失败: {e}"))?;
    }
    let mout = mfs.pack_current().map_err(|e| format!("重新打包网格资源包失败: {e}"))?;
    paths::atomic_write(&mesh_path, &mout)?;
    if let Err(e) = paths::atomic_write(&tex_path, &out) {
        let _ = paths::atomic_write(&mesh_path, &mesh_bytes);
        return Err(e);
    }
    let mut ok = true;
    let mut why = String::new();
    match verify_mesh_split(&mesh_path, plan) {
        Ok(true) => {}
        Ok(false) => {
            ok = false;
            why = "网格 UV 回读不一致".into();
        }
        Err(e) => {
            ok = false;
            why = e;
        }
    }
    if ok {
        match verify_split_texture(&tex_path, meta, &data) {
            Ok(true) => {}
            Ok(false) => {
                ok = false;
                why = "贴图流式数据回读不一致".into();
            }
            Err(e) => {
                ok = false;
                why = e;
            }
        }
    }
    if !ok {
        let _ = paths::atomic_write(&mesh_path, &mesh_bytes);
        let _ = paths::atomic_write(&tex_path, &bytes);
        return Err(format!("写入后回读校验失败（{why}），已回滚到写入前状态"));
    }
    invalidate_thumbs(base, &[meta.uid.as_str()]);
    let bytes_len = std::fs::metadata(&tex_path).map(|m| m.len()).unwrap_or(out.len() as u64);
    Ok(WriteResult {
        ok: true,
        kind: "split".into(),
        offset: 0,
        size: data.len() as u64,
        bytes: bytes_len,
        bundle: meta.bundle.clone(),
        backup: bp.display().to_string(),
        first,
        elapsed_ms: t0.elapsed().as_secs_f64() * 1000.0,
    })
}

fn restore_split_texture(w64: &Path, meta: &crate::scene::EquipTexOut, base: &Path) -> Result<RestoreResult, String> {
    let t0 = std::time::Instant::now();
    let uid = meta.uid.clone();
    let (jp, tp, mp, bp) = split_bak_paths(base, &uid);
    let bm = read_split_backup_meta(base, &uid).ok_or_else(|| "拆分版备份信息不可用".to_string())?;
    if !tp.is_file() || !mp.is_file() {
        return Err("拆分版备份文件缺失，无法还原，建议在游戏平台校验/恢复游戏文件".into());
    }
    let tex_bak = std::fs::read(&tp).map_err(|e| format!("读取原版贴图备份失败: {e}"))?;
    let mesh_bak = std::fs::read(&mp).map_err(|e| format!("读取原版网格备份失败: {e}"))?;
    let tex_path = w64.join(&bm.tex_bundle);
    let mesh_path = w64.join(&bm.mesh_bundle);
    let cur_tex = std::fs::read(&tex_path).unwrap_or_default();
    let cur_mesh = std::fs::read(&mesh_path).unwrap_or_default();
    paths::atomic_write(&mesh_path, &mesh_bak).map_err(|e| format!("还原网格资源包失败: {e}"))?;
    if let Err(e) = paths::atomic_write(&tex_path, &tex_bak) {
        let _ = paths::atomic_write(&mesh_path, &cur_mesh);
        return Err(e);
    }
    let ok = verify_bundle_texture_dims(&tex_path, meta.pid, SRC, SRC).unwrap_or(false)
        && std::fs::read(&mesh_path).map(|b| b == mesh_bak).unwrap_or(false);
    if !ok {
        let _ = paths::atomic_write(&mesh_path, &cur_mesh);
        let _ = paths::atomic_write(&tex_path, &cur_tex);
        return Err("还原后回读校验失败，已回滚到还原前状态".into());
    }
    for p in [&jp, &tp, &mp, &bp] {
        let _ = std::fs::remove_file(p);
    }
    if let Some(dir) = jp.parent() {
        let _ = std::fs::remove_dir(dir);
    }
    invalidate_thumbs(base, &[uid.as_str()]);
    Ok(RestoreResult {
        ok: true,
        kind: "split".into(),
        size: bm.orig_size,
        bundle: bm.tex_bundle,
        elapsed_ms: t0.elapsed().as_secs_f64() * 1000.0,
    })
}

pub fn rgba_to_rgb(img: &RgbaImage) -> RgbImage {
    let (w, h) = img.dimensions();
    let mut out = Vec::with_capacity((w as usize) * (h as usize) * 3);
    for p in img.pixels() {
        out.extend_from_slice(&[p[0], p[1], p[2]]);
    }
    RgbImage::from_raw(w, h, out).unwrap_or_else(|| RgbImage::new(w.max(1), h.max(1)))
}

/// Decodes mip 0 of a bundle texture (by path id) into a top-down RGBA image,
/// scaled down to `max_side` the same way scene equipment thumbnails are.
pub fn decode_bundle_texture_rgba(w64: &Path, bundle: &str, pid: i64, max_side: u32) -> Result<RgbaImage, String> {
    if bundle.is_empty() {
        return Err("找不到贴图所在资源包".into());
    }
    let path = w64.join(bundle);
    if !path.is_file() {
        return Err(format!("找不到贴图所在资源包（{bundle}）"));
    }
    let studio = crate::unity::open_studio(&path).map_err(|e| format!("打开资源包失败: {e}"))?;
    let mut target = None;
    for o in studio.objects() {
        if o.class_id() == 28 && o.path_id() == pid {
            target = Some(o);
            break;
        }
    }
    let o = target.ok_or_else(|| format!("资源包中找不到贴图 {pid}"))?;
    let img = o
        .decode_texture_mip(0, TextureReadLimits::default())
        .map_err(|e| format!("贴图解码失败: {e}"))?;
    let (w, h) = (img.width as usize, img.height as usize);
    if w == 0 || h == 0 || img.pixels.len() < w * h * 4 {
        return Err("贴图解码结果异常".into());
    }
    let mut out = vec![0u8; w * h * 4];
    for y in 0..h {
        let src_row = h - 1 - y;
        for x in 0..w {
            let si = (src_row * w + x) * 4;
            let di = (y * w + x) * 4;
            out[di..di + 4].copy_from_slice(&img.pixels[si..si + 4]);
        }
    }
    let mut rgba = RgbaImage::from_raw(w as u32, h as u32, out).ok_or_else(|| "贴图画布分配失败".to_string())?;
    let (mut iw, mut ih) = rgba.dimensions();
    if iw > max_side || ih > max_side {
        let scale = f64::from(max_side) / f64::from(iw.max(ih));
        iw = ((f64::from(iw) * scale).round() as u32).max(1);
        ih = ((f64::from(ih) * scale).round() as u32).max(1);
        rgba = image::imageops::resize(&rgba, iw, ih, FilterType::Triangle);
    }
    Ok(rgba)
}

fn equip_write_item(meta: &crate::scene::EquipTexOut) -> UnitItem {
    UnitItem {
        src: "bundle".into(),
        tex: meta.uid.clone(),
        tex_cab: meta.cab.clone(),
        tex_pid: meta.pid,
        tex_uid: meta.uid.clone(),
        tex_bundle: meta.bundle.clone(),
        w: meta.w,
        h: meta.h,
        fmt: meta.fmt,
        fmtn: meta.fmtn.clone(),
        mips: meta.mips,
        off: meta.off,
        size: meta.size,
        ress: meta.ress.clone(),
        writable: meta.writable,
        ..Default::default()
    }
}

/// 把装备贴图画布按原尺寸重编码写回其流式切片（先备份到 base/_mw_tex_backup/<uid>.bin）。
/// 拆分版（`meta.split`）走 1024 图集扩容写入：同时改写网格包里的 UV 并扩容贴图包。
pub fn write_equip_texture(
    w64: &Path,
    meta: &crate::scene::EquipTexOut,
    plan: Option<&SplitPlan>,
    img: &RgbaImage,
    base: &Path,
    quality: Quality,
) -> Result<WriteResult, String> {
    if !meta.writable {
        return Err(format!(
            "贴图 {}×{}（{}）不是定长块格式、压缩流与原尺寸不符或超过 {} 上限，暂不支持写入游戏",
            meta.w, meta.h, meta.fmtn, crate::scene::MAX_EQUIP_WRITE_SIDE
        ));
    }
    if meta.split {
        let plan = plan.ok_or_else(|| "这件装备贴图的 UV 拆分信息缺失，请重新打开该单位后再写入".to_string())?;
        return write_split_texture(w64, meta, plan, img, base, quality);
    }
    let rgb = rgba_to_rgb(img);
    let item = equip_write_item(meta);
    write_texture(w64, &item, &rgb, base, quality)
}

pub fn restore_equip_texture(w64: &Path, meta: &crate::scene::EquipTexOut, base: &Path) -> Result<RestoreResult, String> {
    if has_split_backup(base, &meta.uid) {
        return restore_split_texture(w64, meta, base);
    }
    let mut item = equip_write_item(meta);
    if meta.split {
        let bp = backup_path(base, &meta.uid);
        let old_len = std::fs::metadata(&bp).map(|m| m.len()).unwrap_or(0);
        if old_len > 0 && old_len != item.size {
            item.w = SRC;
            item.h = SRC;
            item.mips = 10;
            item.size = old_len;
            item.off = 0;
        }
    }
    restore_texture(w64, &item, base)
}

/// Convenience wrapper used by callers that hold only a game directory string.
pub fn resolve_w64(game_dir: &str) -> Result<PathBuf, String> {
    paths::ready(game_dir)
}

pub fn cabs_for_dir(game_dir: &str, base: &Path) -> Result<std::sync::Arc<unit::CabsCache>, String> {
    unit::cabs_for(game_dir, Some(base))
}
