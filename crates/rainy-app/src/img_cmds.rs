// 导入图片与素材库：读取本地图片文件、持久化保存（PNG + 缩略图 + 索引）。

use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use image::{imageops::FilterType, Rgb, RgbImage};
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Manager, State};

use crate::{b64, now_ms, unb64, AppState};
use rainy_core::texture;

const IMG_ROOT: &str = "_rainy_images";

/// 贴纸在某个模型上的投影摆放（世界坐标平面框：中心 c、右/上单位向量 r/u、世界尺寸 w/h）。
#[derive(Serialize, Deserialize, Clone, Default)]
pub(crate) struct DecalPlace {
    #[serde(default)]
    pub unit: String,
    pub cx: f64,
    pub cy: f64,
    pub cz: f64,
    pub rx: f64,
    pub ry: f64,
    pub rz: f64,
    pub ux: f64,
    pub uy: f64,
    pub uz: f64,
    pub w: f64,
    pub h: f64,
    /// 贴花落在 UV 重叠/镜像纹素上，只做投影贴花层显示、不烘进贴图。
    #[serde(default)]
    pub layer: bool,
}

#[derive(Serialize, Deserialize, Clone, Default)]
pub(crate) struct ImgMeta {
    pub id: String,
    pub name: String,
    pub w: u32,
    pub h: u32,
    pub added: i64,
    #[serde(default)]
    pub thumb: String,
    /// 旧版数据：贴在船只贴图上的像素矩形（新数据改用 decals，仅保留字段兼容旧索引）。
    #[serde(default)]
    pub set_x: i32,
    #[serde(default)]
    pub set_y: i32,
    #[serde(default)]
    pub set_w: u32,
    #[serde(default)]
    pub set_h: u32,
    /// 各模型上已贴的贴纸摆放（同一图片可在多个模型上各有一份）。
    #[serde(default)]
    pub decals: Vec<DecalPlace>,
}

#[derive(Serialize)]
pub(crate) struct ImgData {
    pub id: String,
    pub name: String,
    pub png: String,
}

#[derive(Serialize)]
pub(crate) struct FileData {
    pub name: String,
    pub mime: String,
    pub b64: String,
    pub size: usize,
}

fn store_dir(base: &Path, store: &str) -> Result<PathBuf, String> {
    let sub = match store {
        "imports" => "imports",
        "library" => "library",
        _ => return Err("未知的图片分类".to_string()),
    };
    Ok(base.join(IMG_ROOT).join(sub))
}

fn read_index(dir: &Path) -> Vec<ImgMeta> {
    let mut list: Vec<ImgMeta> = std::fs::read_to_string(dir.join("index.json"))
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default();
    list.retain(|m| dir.join(format!("{}.png", m.id)).is_file());
    list
}

fn write_index(dir: &Path, list: &mut [ImgMeta]) -> Result<(), String> {
    std::fs::create_dir_all(dir).map_err(|e| format!("创建图片目录失败: {e}"))?;
    let mut stripped: Vec<ImgMeta> = list.to_vec();
    for m in &mut stripped {
        m.thumb.clear();
    }
    let txt = serde_json::to_string_pretty(&stripped).map_err(|e| format!("写入图片索引失败: {e}"))?;
    rainy_core::paths::atomic_write(&dir.join("index.json"), txt.as_bytes())
}

fn new_id(dir: &Path) -> String {
    let mut n = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    loop {
        let id = format!("{n:x}");
        if !dir.join(format!("{id}.png")).exists() {
            return id;
        }
        n += 1;
    }
}

fn flatten_rgb(img: image::DynamicImage) -> RgbImage {
    if img.color().has_alpha() {
        let rgba = img.to_rgba8();
        let (w, h) = rgba.dimensions();
        let mut out = RgbImage::new(w, h);
        for (x, y, p) in rgba.enumerate_pixels() {
            let a = p[3] as u32;
            out.put_pixel(
                x,
                y,
                Rgb([
                    ((p[0] as u32 * a) / 255) as u8,
                    ((p[1] as u32 * a) / 255) as u8,
                    ((p[2] as u32 * a) / 255) as u8,
                ]),
            );
        }
        out
    } else {
        img.to_rgb8()
    }
}

fn decode_rgb(data_b64: &str) -> Result<RgbImage, String> {
    let bytes = unb64(data_b64)?;
    if bytes.is_empty() {
        return Err("图片数据为空".to_string());
    }
    let img = image::load_from_memory(&bytes).map_err(|e| format!("UNSUPPORTED: {e}"))?;
    Ok(flatten_rgb(img))
}

fn write_thumb(dir: &Path, id: &str, rgb: &RgbImage) -> Result<String, String> {
    let (w, h) = rgb.dimensions();
    let scale = (160.0 / w.max(h).max(1) as f32).min(1.0);
    let tw = ((w as f32 * scale).round() as u32).max(1);
    let th = ((h as f32 * scale).round() as u32).max(1);
    let thumb = if tw == w && th == h {
        rgb.clone()
    } else {
        image::imageops::resize(rgb, tw, th, FilterType::Triangle)
    };
    let bytes = texture::png_bytes(&thumb)?;
    std::fs::write(dir.join(format!("{id}.thumb.png")), &bytes)
        .map_err(|e| format!("写入缩略图失败: {e}"))?;
    Ok(format!("data:image/png;base64,{}", b64(&bytes)))
}

fn load_thumb(dir: &Path, id: &str) -> String {
    match std::fs::read(dir.join(format!("{id}.thumb.png"))) {
        Ok(bytes) => format!("data:image/png;base64,{}", b64(&bytes)),
        Err(_) => String::new(),
    }
}

fn clean_name(name: &str) -> String {
    let mut s = name.trim().to_string();
    if s.is_empty() {
        s = "未命名图片".to_string();
    }
    if s.chars().count() > 80 {
        s = s.chars().take(80).collect();
    }
    s
}

fn base_of(state: &State<'_, AppState>) -> Result<PathBuf, String> {
    let inner = state.inner.lock().map_err(|_| "状态锁异常".to_string())?;
    Ok(inner.base.clone())
}

#[tauri::command]
pub fn img_list(state: State<'_, AppState>, store: String) -> Result<Vec<ImgMeta>, String> {
    let base = base_of(&state)?;
    let dir = store_dir(&base, &store)?;
    let mut list = read_index(&dir);
    list.sort_by(|a, b| b.added.cmp(&a.added).then_with(|| b.id.cmp(&a.id)));
    for m in &mut list {
        m.thumb = load_thumb(&dir, &m.id);
    }
    Ok(list)
}

#[tauri::command]
pub fn img_get(state: State<'_, AppState>, store: String, id: String) -> Result<ImgData, String> {
    let base = base_of(&state)?;
    let dir = store_dir(&base, &store)?;
    let path = dir.join(format!("{id}.png"));
    if !path.is_file() {
        return Err("图片不存在或已被移除".to_string());
    }
    let bytes = std::fs::read(&path).map_err(|e| format!("读取图片失败: {e}"))?;
    let name = read_index(&dir)
        .into_iter()
        .find(|m| m.id == id)
        .map(|m| m.name)
        .unwrap_or_else(|| "图片".to_string());
    Ok(ImgData {
        id,
        name,
        png: format!("data:image/png;base64,{}", b64(&bytes)),
    })
}

#[tauri::command]
pub fn img_add(
    state: State<'_, AppState>,
    store: String,
    name: String,
    data_b64: String,
) -> Result<ImgMeta, String> {
    let base = base_of(&state)?;
    let dir = store_dir(&base, &store)?;
    std::fs::create_dir_all(&dir).map_err(|e| format!("创建图片目录失败: {e}"))?;
    let rgb = decode_rgb(&data_b64)?;
    let name = clean_name(&name);
    let id = new_id(&dir);
    let (w, h) = rgb.dimensions();
    let bytes = texture::png_bytes(&rgb)?;
    std::fs::write(dir.join(format!("{id}.png")), &bytes).map_err(|e| format!("保存图片失败: {e}"))?;
    let thumb = write_thumb(&dir, &id, &rgb)?;
    let meta = ImgMeta {
        id,
        name,
        w,
        h,
        added: now_ms() as i64,
        thumb,
        set_x: 0,
        set_y: 0,
        set_w: 0,
        set_h: 0,
        decals: Vec::new(),
    };
    let mut list = read_index(&dir);
    list.insert(0, meta.clone());
    list.sort_by(|a, b| b.added.cmp(&a.added).then_with(|| b.id.cmp(&a.id)));
    write_index(&dir, &mut list)?;
    Ok(meta)
}

#[tauri::command]
pub fn img_update(
    state: State<'_, AppState>,
    store: String,
    id: String,
    data_b64: String,
) -> Result<ImgMeta, String> {
    let base = base_of(&state)?;
    let dir = store_dir(&base, &store)?;
    let rgb = decode_rgb(&data_b64)?;
    let mut list = read_index(&dir);
    let pos = list
        .iter()
        .position(|m| m.id == id)
        .ok_or_else(|| "图片不存在或已被移除".to_string())?;
    let (w, h) = rgb.dimensions();
    let bytes = texture::png_bytes(&rgb)?;
    std::fs::write(dir.join(format!("{id}.png")), &bytes).map_err(|e| format!("保存图片失败: {e}"))?;
    let thumb = write_thumb(&dir, &id, &rgb)?;
    list[pos].w = w;
    list[pos].h = h;
    list[pos].thumb = thumb;
    let meta = list[pos].clone();
    write_index(&dir, &mut list)?;
    Ok(meta)
}

/// 设置图片贴在船只贴图上的像素矩形（左上角 x/y，宽高 w/h）；w/h 传 0 表示恢复默认（整图铺满缩放）。
#[tauri::command]
pub fn img_set_rect(
    state: State<'_, AppState>,
    store: String,
    id: String,
    x: i32,
    y: i32,
    w: u32,
    h: u32,
) -> Result<ImgMeta, String> {
    let base = base_of(&state)?;
    let dir = store_dir(&base, &store)?;
    let (x, y, w, h) = if w == 0 || h == 0 {
        (0, 0, 0, 0)
    } else if w <= 16384 && h <= 16384 && (-32768..=32768).contains(&x) && (-32768..=32768).contains(&y) {
        (x, y, w, h)
    } else {
        return Err("图片大小需在 1 ~ 16384 像素之间".to_string());
    };
    let mut list = read_index(&dir);
    let pos = list
        .iter()
        .position(|m| m.id == id)
        .ok_or_else(|| "图片不存在或已被移除".to_string())?;
    list[pos].set_x = x;
    list[pos].set_y = y;
    list[pos].set_w = w;
    list[pos].set_h = h;
    let mut meta = list[pos].clone();
    write_index(&dir, &mut list)?;
    meta.thumb = load_thumb(&dir, &id);
    Ok(meta)
}

/// 保存/移除某张图片在当前模型上的贴纸摆放（decal 为 None 表示移除该模型的摆放记录）。
#[tauri::command]
pub fn img_place(
    state: State<'_, AppState>,
    store: String,
    id: String,
    unit: String,
    decal: Option<DecalPlace>,
) -> Result<ImgMeta, String> {
    let base = base_of(&state)?;
    let dir = store_dir(&base, &store)?;
    let unit = unit.trim().to_string();
    if unit.is_empty() {
        return Err("缺少模型标识".to_string());
    }
    if let Some(d) = &decal {
        if !(d.w.is_finite() && d.h.is_finite() && d.w > 0.0 && d.h > 0.0 && d.w <= 1.0e7 && d.h <= 1.0e7) {
            return Err("贴纸尺寸无效".to_string());
        }
    }
    let mut list = read_index(&dir);
    let pos = list
        .iter()
        .position(|m| m.id == id)
        .ok_or_else(|| "图片不存在或已被移除".to_string())?;
    list[pos].decals.retain(|d| d.unit != unit);
    if let Some(mut d) = decal {
        d.unit = unit;
        list[pos].decals.push(d);
    }
    let mut meta = list[pos].clone();
    write_index(&dir, &mut list)?;
    meta.thumb = load_thumb(&dir, &id);
    Ok(meta)
}

/// 删除一张图片素材：从索引移除并删掉 PNG 与缩略图（已贴到船体贴图上的像素不受影响）。
#[tauri::command]
pub fn img_delete(state: State<'_, AppState>, store: String, id: String) -> Result<(), String> {
    let base = base_of(&state)?;
    let dir = store_dir(&base, &store)?;
    let mut list = read_index(&dir);
    let pos = list
        .iter()
        .position(|m| m.id == id)
        .ok_or_else(|| "图片不存在或已被移除".to_string())?;
    list.remove(pos);
    write_index(&dir, &mut list)?;
    let _ = std::fs::remove_file(dir.join(format!("{id}.png")));
    let _ = std::fs::remove_file(dir.join(format!("{id}.thumb.png")));
    Ok(())
}

/// 清空未存入素材库的导入图片（软件启动与退出时调用；素材库不受影响）。
pub(crate) fn clear_imports(base: &Path) {
    let Ok(dir) = store_dir(base, "imports") else {
        return;
    };
    let _ = std::fs::remove_dir_all(&dir);
    let _ = std::fs::create_dir_all(&dir);
}

#[tauri::command]
pub fn img_to_library(state: State<'_, AppState>, id: String) -> Result<ImgMeta, String> {
    let base = base_of(&state)?;
    let src_dir = store_dir(&base, "imports")?;
    let dst_dir = store_dir(&base, "library")?;
    let mut dst_list = read_index(&dst_dir);
    if let Some(existing) = dst_list.iter().find(|m| m.id == id) {
        let mut m = existing.clone();
        m.thumb = load_thumb(&dst_dir, &id);
        return Ok(m);
    }
    let src = read_index(&src_dir)
        .into_iter()
        .find(|m| m.id == id)
        .ok_or_else(|| "要存入素材库的图片不存在".to_string())?;
    std::fs::create_dir_all(&dst_dir).map_err(|e| format!("创建素材库目录失败: {e}"))?;
    std::fs::copy(src_dir.join(format!("{id}.png")), dst_dir.join(format!("{id}.png")))
        .map_err(|e| format!("写入素材库失败: {e}"))?;
    if let Ok(t) = std::fs::read(src_dir.join(format!("{id}.thumb.png"))) {
        let _ = std::fs::write(dst_dir.join(format!("{id}.thumb.png")), t);
    }
    let meta = ImgMeta {
        id: id.clone(),
        name: src.name,
        w: src.w,
        h: src.h,
        added: now_ms() as i64,
        thumb: String::new(),
        set_x: src.set_x,
        set_y: src.set_y,
        set_w: src.set_w,
        set_h: src.set_h,
        decals: src.decals,
    };
    let mut out = meta.clone();
    out.thumb = load_thumb(&dst_dir, &id);
    dst_list.insert(0, meta);
    write_index(&dst_dir, &mut dst_list)?;
    Ok(out)
}

#[tauri::command]
pub fn read_image_file(path: String) -> Result<FileData, String> {
    let p = Path::new(&path);
    let md = std::fs::metadata(p).map_err(|e| format!("无法读取文件: {e}"))?;
    if !md.is_file() {
        return Err("不是图片文件".to_string());
    }
    if md.len() > 256 * 1024 * 1024 {
        return Err("图片过大（超过 256 MB）".to_string());
    }
    let name = p
        .file_name()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| "图片".to_string());
    let ext = p
        .extension()
        .map(|s| s.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    let mime = match ext.as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "webp" => "image/webp",
        "bmp" => "image/bmp",
        "gif" => "image/gif",
        _ => "application/octet-stream",
    };
    let bytes = std::fs::read(p).map_err(|e| format!("读取文件失败: {e}"))?;
    Ok(FileData {
        name,
        mime: mime.to_string(),
        b64: b64(&bytes),
        size: bytes.len(),
    })
}

/// 在独立窗口中打开 PhotoCraft 图片编辑器（同一个窗口复用；再次调用时切换图片）。
/// 必须是 async：同步命令会在主线程执行，而建窗/切图都要等主线程事件循环，会死锁。
#[tauri::command]
pub async fn open_img_editor(app: AppHandle, store: String, id: String) -> Result<(), String> {
    let store = if store == "library" { "library" } else { "imports" };
    let cfg = serde_json::json!({ "store": store, "id": id });
    if let Some(win) = app.get_webview_window("img-editor") {
        let js = format!("window.__rainyOpenImage && window.__rainyOpenImage({cfg})");
        win.eval(&js).map_err(|e| format!("切换编辑图片失败: {e}"))?;
        let _ = win.unminimize();
        let _ = win.set_focus();
        return Ok(());
    }
    let script = format!("window.__RAINY_EDITOR__ = {cfg};");
    let url = "http://rainyedit.localhost/photocraft-editor.html"
        .parse::<tauri::Url>()
        .map_err(|e| format!("编辑窗口地址无效: {e}"))?;
    // 无系统标题栏：整窗只保留 PhotoCraft 自己的菜单栏这一条，Rainy 徽标（替代其左端图标）与
    // 状态、「贴上船只」、窗口按钮以透明叠加层放在菜单栏两端（见 ui/photocraft-editor.html）。
    let built = tauri::WebviewWindowBuilder::new(&app, "img-editor", tauri::WebviewUrl::External(url))
        .title("Rainy · 图片编辑")
        .inner_size(1340.0, 860.0)
        .min_inner_size(980.0, 640.0)
        .decorations(false)
        .shadow(true)
        .center()
        .initialization_script(script)
        .build()
        .map_err(|e| format!("打开图片编辑窗口失败: {e}"))?;
    #[cfg(windows)]
    crate::apply_taskbar_icon(&built);
    #[cfg(not(windows))]
    let _ = built;
    Ok(())
}
