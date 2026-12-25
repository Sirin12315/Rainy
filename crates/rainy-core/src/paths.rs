use std::path::{Path, PathBuf};

pub const DATA_SUB: &str = "Modern Warships_Data";
pub const ASSETS_NAME: &str = "resources.assets";

pub fn norm_data_dir(game_dir: &str) -> Option<PathBuf> {
    let gd = game_dir.trim().trim_matches('"').trim_end_matches(['\\', '/']);
    if gd.is_empty() {
        return None;
    }
    let p = Path::new(gd);
    let data = p.join(DATA_SUB);
    if data.is_dir() {
        return Some(data);
    }
    let base = p.file_name().and_then(|s| s.to_str()).unwrap_or("").to_ascii_lowercase();
    if base == DATA_SUB.to_ascii_lowercase() && p.is_dir() {
        return Some(p.to_path_buf());
    }
    if base == "w64" && p.is_dir() {
        let mut cur = std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
        for _ in 0..3 {
            cur = cur.parent().map(|x| x.to_path_buf()).unwrap_or(cur);
        }
        let b = cur.file_name().and_then(|s| s.to_str()).unwrap_or("").to_ascii_lowercase();
        if b == DATA_SUB.to_ascii_lowercase() {
            return Some(cur);
        }
    }
    if p.is_file() && base == ASSETS_NAME {
        return p.parent().map(|x| x.to_path_buf());
    }
    if p.join(ASSETS_NAME).is_file() {
        return Some(p.to_path_buf());
    }
    None
}

pub fn w64_path(game_dir: &str) -> Option<PathBuf> {
    norm_data_dir(game_dir).map(|d| d.join("StreamingAssets").join("aa").join("w64"))
}

/// Returns the w64 directory when the game installation looks usable.
pub fn ready(game_dir: &str) -> Result<PathBuf, String> {
    let w = w64_path(game_dir).ok_or_else(|| "找不到 Modern Warships_Data 目录".to_string())?;
    if !w.is_dir() {
        return Err("找不到单位资源包目录（StreamingAssets\\aa\\w64）".to_string());
    }
    Ok(w)
}

/// Collects Steam library roots from the usual locations plus libraryfolders.vdf.
pub fn steam_library_roots() -> Vec<PathBuf> {
    let mut cands: Vec<PathBuf> = vec![
        r"C:\Program Files (x86)\Steam".into(),
        r"C:\Program Files\Steam".into(),
        r"D:\Steam".into(),
        r"E:\Steam".into(),
        r"D:\steam".into(),
        r"E:\steam".into(),
        r"D:\SteamLibrary".into(),
        r"E:\SteamLibrary".into(),
        r"F:\SteamLibrary".into(),
    ];
    for d in ["C", "D", "E", "F", "G", "H"] {
        for sub in ["SteamLibrary", "Steam", "steam", "Games\\SteamLibrary"] {
            cands.push(PathBuf::from(format!("{d}:\\{sub}")));
        }
    }
    let mut roots: Vec<PathBuf> = Vec::new();
    for base in cands {
        if roots.iter().any(|x| x == &base) || !base.is_dir() {
            continue;
        }
        roots.push(base.clone());
        let vdf = base.join("steamapps").join("libraryfolders.vdf");
        if vdf.is_file() {
            if let Ok(txt) = std::fs::read_to_string(&vdf) {
                for p in vdf_paths(&txt) {
                    let p = PathBuf::from(p.replace("\\\\", "\\"));
                    if p.is_dir() && !roots.iter().any(|x| x == &p) {
                        roots.push(p);
                    }
                }
            }
        }
    }
    roots
}

fn vdf_paths(txt: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut rest = txt;
    while let Some(i) = rest.find("\"path\"") {
        rest = &rest[i + 6..];
        let trimmed = rest.trim_start();
        if let Some(after) = trimmed.strip_prefix('"') {
            if let Some(end) = after.find('"') {
                out.push(after[..end].to_string());
                rest = &after[end + 1..];
                continue;
            }
        }
        if rest.is_empty() {
            break;
        }
    }
    out
}

pub fn detect_game_dirs() -> Vec<PathBuf> {
    let mut out = Vec::new();
    for root in steam_library_roots() {
        for cand in [
            root.join("steamapps").join("common").join("Modern Warships"),
            root.join("common").join("Modern Warships"),
        ] {
            if cand.join(DATA_SUB).join("StreamingAssets").join("aa").join("w64").is_dir()
                && !out.iter().any(|x| x == &cand)
            {
                out.push(cand);
            }
        }
    }
    out
}

pub fn atomic_write(path: &Path, data: &[u8]) -> Result<(), String> {
    let tmp = PathBuf::from(format!("{}.rainy.tmp", path.display()));
    let res = (|| -> Result<(), String> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| format!("创建目录失败: {e}"))?;
        }
        std::fs::write(&tmp, data).map_err(|e| format!("写入临时文件失败: {e}"))?;
        std::fs::rename(&tmp, path).map_err(|e| format!("替换文件失败: {e}"))?;
        Ok(())
    })();
    if res.is_err() && tmp.exists() {
        let _ = std::fs::remove_file(&tmp);
    }
    res
}
