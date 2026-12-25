#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    let base = match std::env::var_os("RAINY_BASE") {
        Some(p) if !p.is_empty() => Some(std::path::PathBuf::from(p)),
        _ => std::env::current_exe()
            .ok()
            .and_then(|e| e.parent().map(|p| p.to_path_buf())),
    };
    let mut fallback = std::env::var("RAINY_SANDBOX_FALLBACK").map(|v| v == "1").unwrap_or(false);
    if !fallback {
        if let Some(b) = &base {
            if b.join("_rainy_sandbox_fallback.flag").exists() {
                fallback = true;
            }
        }
    }
    if fallback {
        let cur = std::env::var("WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS").unwrap_or_default();
        if !cur.split_whitespace().any(|a| a == "--no-sandbox") {
            let next = if cur.trim().is_empty() {
                "--no-sandbox".to_string()
            } else {
                format!("{cur} --no-sandbox")
            };
            unsafe {
                std::env::set_var("WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS", next);
            }
        }
    }
    if std::env::var_os("WEBVIEW2_USER_DATA_FOLDER").is_none() {
        if let Some(base) = base {
            let data = base.join(if fallback { "_rainy_webview_fb" } else { "_rainy_webview" });
            let _ = std::fs::create_dir_all(&data);
            unsafe {
                std::env::set_var("WEBVIEW2_USER_DATA_FOLDER", &data);
            }
        }
    }
    rainy_app_lib::run();
}
