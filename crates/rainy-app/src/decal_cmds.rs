use rainy_core::texcodec::Quality;
use crate::{b64, unb64, w64_of, AppState};
use rainy_core::decal;
use rainy_core::texture::{RestoreResult, WriteResult};
use serde::Serialize;
use tauri::State;

#[derive(Serialize)]
pub struct DecalItemOut {
    name: String,
    zh: String,
    en: String,
    bundle: String,
    modified: bool,
}

#[derive(Serialize)]
pub struct DecalListOut {
    game_dir_ok: bool,
    items: Vec<DecalItemOut>,
}

#[tauri::command]
pub fn decal_list(state: State<'_, AppState>) -> Result<DecalListOut, String> {
    let inner = state.inner.lock().map_err(|_| "状态锁异常".to_string())?;
    let game_dir_ok = w64_of(&inner.game_dir).is_ok();
    let items = decal::list(&inner.base)
        .into_iter()
        .map(|d| DecalItemOut {
            name: d.name,
            zh: d.zh,
            en: d.en,
            bundle: d.bundle,
            modified: d.modified,
        })
        .collect();
    Ok(DecalListOut { game_dir_ok, items })
}

#[derive(Serialize)]
pub struct DecalThumbOut {
    png: String,
}

#[tauri::command]
pub async fn decal_thumb(
    state: State<'_, AppState>,
    name: String,
    size: Option<u32>,
) -> Result<DecalThumbOut, String> {
    let inner_arc = state.inner.clone();
    tauri::async_runtime::spawn_blocking(move || -> Result<DecalThumbOut, String> {
        let (base, game_dir) = {
            let inner = inner_arc.lock().map_err(|_| "状态锁异常".to_string())?;
            (inner.base.clone(), inner.game_dir.clone())
        };
        let def = decal::find(&name).ok_or_else(|| format!("未知贴花：{name}"))?;
        let w64 = w64_of(&game_dir)?;
        let bytes = decal::thumb_png(&w64, &def, &base, size.unwrap_or(128).clamp(32, 512))?;
        Ok(DecalThumbOut { png: b64(&bytes) })
    })
    .await
    .map_err(|e| format!("任务失败: {e}"))?
}

#[tauri::command]
pub async fn decal_apply(
    state: State<'_, AppState>,
    name: String,
    png_b64: String,
) -> Result<WriteResult, String> {
    let inner_arc = state.inner.clone();
    tauri::async_runtime::spawn_blocking(move || -> Result<WriteResult, String> {
        let (base, game_dir) = {
            let inner = inner_arc.lock().map_err(|_| "状态锁异常".to_string())?;
            (inner.base.clone(), inner.game_dir.clone())
        };
        let def = decal::find(&name).ok_or_else(|| format!("未知贴花：{name}"))?;
        let raw = unb64(&png_b64)?;
        let img = rainy_core::texture::decode_png_rgba(&raw)?;
        let w64 = w64_of(&game_dir)?;
        decal::write_decal(&w64, &def, &img, &base, Quality::Balanced)
    })
    .await
    .map_err(|e| format!("任务失败: {e}"))?
}

#[tauri::command]
pub async fn decal_restore(state: State<'_, AppState>, name: String) -> Result<RestoreResult, String> {
    let inner_arc = state.inner.clone();
    tauri::async_runtime::spawn_blocking(move || -> Result<RestoreResult, String> {
        let (base, game_dir) = {
            let inner = inner_arc.lock().map_err(|_| "状态锁异常".to_string())?;
            (inner.base.clone(), inner.game_dir.clone())
        };
        let def = decal::find(&name).ok_or_else(|| format!("未知贴花：{name}"))?;
        let w64 = w64_of(&game_dir)?;
        decal::restore_decal(&w64, &def, &base)
    })
    .await
    .map_err(|e| format!("任务失败: {e}"))?
}
