use crate::{b64, unb64, w64_of, AppState};
use rainy_core::avatar;
use rainy_core::texcodec::Quality;
use serde::Serialize;
use tauri::State;

#[derive(Serialize)]
pub struct AvatarItemOut {
    name: String,
    zh: String,
    en: String,
    modified: bool,
}

#[derive(Serialize)]
pub struct AvatarListOut {
    game_dir_ok: bool,
    items: Vec<AvatarItemOut>,
}

#[tauri::command]
pub fn avatar_list(state: State<'_, AppState>) -> Result<AvatarListOut, String> {
    let inner = state.inner.lock().map_err(|_| "状态锁异常".to_string())?;
    let game_dir_ok = w64_of(&inner.game_dir).is_ok();
    let items = avatar::list(&inner.base)
        .into_iter()
        .map(|a| AvatarItemOut {
            name: a.name,
            zh: a.zh,
            en: a.en,
            modified: a.modified,
        })
        .collect();
    Ok(AvatarListOut { game_dir_ok, items })
}

#[derive(Serialize)]
pub struct AvatarCurrentOut {
    w_png: String,
    i_png: String,
}

#[tauri::command]
pub async fn avatar_current(
    state: State<'_, AppState>,
    name: String,
) -> Result<AvatarCurrentOut, String> {
    let inner_arc = state.inner.clone();
    tauri::async_runtime::spawn_blocking(move || -> Result<AvatarCurrentOut, String> {
        let game_dir = {
            let inner = inner_arc.lock().map_err(|_| "状态锁异常".to_string())?;
            inner.game_dir.clone()
        };
        let def = avatar::find(&name).ok_or_else(|| format!("未知头像：{name}"))?;
        let w64 = w64_of(&game_dir)?;
        let out = avatar::current_pngs(&w64, &def)?;
        Ok(AvatarCurrentOut {
            w_png: b64(&out.w_png),
            i_png: b64(&out.i_png),
        })
    })
    .await
    .map_err(|e| format!("任务失败: {e}"))?
}

#[tauri::command]
pub async fn avatar_apply(
    state: State<'_, AppState>,
    name: String,
    png_b64: String,
) -> Result<avatar::AvatarWriteResult, String> {
    let inner_arc = state.inner.clone();
    tauri::async_runtime::spawn_blocking(move || -> Result<avatar::AvatarWriteResult, String> {
        let (base, game_dir) = {
            let inner = inner_arc.lock().map_err(|_| "状态锁异常".to_string())?;
            (inner.base.clone(), inner.game_dir.clone())
        };
        let def = avatar::find(&name).ok_or_else(|| format!("未知头像：{name}"))?;
        let raw = unb64(&png_b64)?;
        let img = rainy_core::texture::decode_png_rgba(&raw)?;
        let w64 = w64_of(&game_dir)?;
        avatar::write_avatar(&w64, &def, &img, &base, Quality::Balanced)
    })
    .await
    .map_err(|e| format!("任务失败: {e}"))?
}

#[tauri::command]
pub async fn avatar_restore(
    state: State<'_, AppState>,
    name: String,
) -> Result<avatar::AvatarRestoreResult, String> {
    let inner_arc = state.inner.clone();
    tauri::async_runtime::spawn_blocking(move || -> Result<avatar::AvatarRestoreResult, String> {
        let (base, game_dir) = {
            let inner = inner_arc.lock().map_err(|_| "状态锁异常".to_string())?;
            (inner.base.clone(), inner.game_dir.clone())
        };
        let def = avatar::find(&name).ok_or_else(|| format!("未知头像：{name}"))?;
        let w64 = w64_of(&game_dir)?;
        avatar::restore_avatar(&w64, &def, &base)
    })
    .await
    .map_err(|e| format!("任务失败: {e}"))?
}
