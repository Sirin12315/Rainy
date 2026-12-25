use std::collections::{HashMap, HashSet};
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::builtin::BuiltinFile;
use crate::sfx::BundleInfo;

const PFX: usize = 4;
const CAND_CAP: usize = 200;

pub const AUDIO_EXTS: [&str; 10] = [
    ".wav", ".wave", ".mp3", ".ogg", ".flac", ".m4a", ".aac", ".aif", ".aiff", ".wma",
];

const STOP: [&str; 26] = [
    "sfx", "sound", "sounds", "audio", "clip", "clips", "fx", "vfx", "sfx2", "loop", "loops",
    "long", "short", "one", "shot", "oneshot", "new", "final", "copy", "the", "and", "for",
    "with", "mix", "master", "preview",
];

fn is_word_char(c: char) -> bool {
    c.is_ascii_lowercase()
        || c.is_ascii_digit()
        || ('\u{4e00}'..='\u{9fff}').contains(&c)
}

fn file_stem(name: &str) -> String {
    let base = name.rsplit(['/', '\\']).next().unwrap_or(name);
    match base.rfind('.') {
        Some(i) => base[..i].to_string(),
        None => base.to_string(),
    }
}

fn file_name(name: &str) -> String {
    name.rsplit(['/', '\\']).next().unwrap_or(name).to_string()
}

/// 把名字拆成词列表（小写，驼峰 / 分隔符拆开）。
pub fn words(name: &str) -> Vec<String> {
    let stem = file_stem(name);
    let chars: Vec<char> = stem.chars().collect();
    let mut spaced = String::new();
    for i in 0..chars.len() {
        let c = chars[i];
        if i > 0 {
            let p = chars[i - 1];
            let next_lower = chars
                .get(i + 1)
                .map(|n| n.is_ascii_lowercase())
                .unwrap_or(false);
            if ((p.is_ascii_lowercase() || p.is_ascii_digit()) && c.is_ascii_uppercase())
                || (p.is_ascii_uppercase() && c.is_ascii_uppercase() && next_lower)
            {
                spaced.push(' ');
            }
        }
        spaced.push(c);
    }
    let mut toks = Vec::new();
    let mut cur = String::new();
    for c in spaced.chars().flat_map(|c| c.to_lowercase()) {
        if is_word_char(c) {
            cur.push(c);
        } else if !cur.is_empty() {
            toks.push(std::mem::take(&mut cur));
        }
    }
    if !cur.is_empty() {
        toks.push(cur);
    }
    toks
}

/// 归一化字符串（去分隔符，纯字母数字），用于子串判断。
pub fn norm(name: &str) -> String {
    words(name).concat()
}

fn bigrams(s: &str) -> HashSet<String> {
    let cs: Vec<char> = s.chars().collect();
    let mut out = HashSet::new();
    if cs.len() < 2 {
        return out;
    }
    for w in cs.windows(2) {
        out.insert(w.iter().collect::<String>());
    }
    out
}

fn grams3(s: &str) -> HashSet<String> {
    let cs: Vec<char> = s.chars().collect();
    let mut out = HashSet::new();
    if cs.len() < 3 {
        return out;
    }
    for w in cs.windows(3) {
        out.insert(w.iter().collect::<String>());
    }
    out
}

fn dice(a: &HashSet<String>, b: &HashSet<String>) -> f64 {
    if a.is_empty() || b.is_empty() {
        return 0.0;
    }
    let inter = a.intersection(b).count() as f64;
    2.0 * inter / (a.len() + b.len()) as f64
}

fn prefix4(w: &str) -> String {
    w.chars().take(PFX).collect()
}

fn soft_dice(a: &HashSet<String>, b: &HashSet<String>) -> f64 {
    if a.is_empty() || b.is_empty() {
        return 0.0;
    }
    let one_way = |x: &HashSet<String>, y: &HashSet<String>| -> f64 {
        let mut tot = 0.0f64;
        for w in x {
            if y.contains(w) {
                tot += 1.0;
            } else if w.chars().count() >= PFX {
                let p = prefix4(w);
                if y.iter()
                    .any(|o| o.chars().count() >= PFX && prefix4(o) == p)
                {
                    tot += 0.6;
                }
            }
        }
        tot
    };
    let tot = (one_way(a, b) + one_way(b, a)) / 2.0;
    2.0 * tot / (a.len() + b.len()) as f64
}

#[derive(Clone, Debug)]
pub struct Feat {
    pub name: String,
    pub raw: String,
    pub toks: HashSet<String>,
    pub core: HashSet<String>,
    pub nstr: String,
    pub bigr: HashSet<String>,
    pub grams3: HashSet<String>,
    pub dur: Option<f64>,
}

impl Feat {
    pub fn new(name: &str, dur: Option<f64>) -> Feat {
        let ws = words(name);
        let toks: HashSet<String> = ws.iter().cloned().collect();
        let core: HashSet<String> = ws
            .iter()
            .filter(|w| !STOP.contains(&w.as_str()))
            .cloned()
            .collect();
        let nstr: String = ws.concat();
        Feat {
            name: name.to_string(),
            raw: file_stem(&file_name(name)),
            bigr: bigrams(&nstr),
            grams3: grams3(&nstr),
            toks,
            core,
            nstr,
            dur,
        }
    }

    pub fn raw_feat(&self) -> &str {
        &self.raw
    }
}

pub fn feat_of(name: &str, dur: Option<f64>) -> Feat {
    Feat::new(name, dur)
}

/// 两个特征之间的相似度，0~1。
pub fn score_pair(fa: &Feat, fb: &Feat, use_dur: bool) -> f64 {
    if fa.toks.is_empty() || fb.toks.is_empty() {
        return 0.0;
    }
    if !fa.nstr.is_empty() && fa.nstr == fb.nstr {
        return 1.0;
    }
    let mut s = 0.50 * soft_dice(&fa.toks, &fb.toks)
        + 0.22 * soft_dice(&fa.core, &fb.core)
        + 0.28 * dice(&fa.bigr, &fb.bigr);
    if !fa.core.is_empty() && fa.core == fb.core {
        s += 0.10;
    }
    if !fa.nstr.is_empty()
        && !fb.nstr.is_empty()
        && (fa.nstr.contains(&fb.nstr) || fb.nstr.contains(&fa.nstr))
    {
        s += 0.06;
    }
    if use_dur {
        if let (Some(da), Some(db)) = (fa.dur, fb.dur) {
            if da != 0.0 && db != 0.0 {
                let m = da.max(db);
                let rel = (da - db).abs() / m;
                if rel < 0.5 {
                    s += 0.08 * (1.0 - rel / 0.5);
                }
            }
        }
    }
    if s < 1.0 {
        s
    } else {
        1.0
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct CatalogEntry {
    pub kind: String,
    pub cont: String,
    pub name: String,
    pub dur: Option<f64>,
}

/// 从 sfx 目录（音效扫描 + 内置扫描）抽出待匹配的音频名；同名同容器只留一条。
pub fn entries_from_catalog(aa: &[BundleInfo], builtin: &[BuiltinFile]) -> Vec<CatalogEntry> {
    let mut out = Vec::new();
    let mut seen: HashSet<(String, String, String)> = HashSet::new();
    for b in aa {
        for c in &b.clips {
            let key = ("aa".to_string(), b.file.clone(), c.name.clone());
            if seen.insert(key) {
                out.push(CatalogEntry {
                    kind: "aa".into(),
                    cont: b.file.clone(),
                    name: c.name.clone(),
                    dur: Some(c.length),
                });
            }
        }
    }
    for f in builtin {
        for c in &f.clips {
            let key = ("builtin".to_string(), f.file.clone(), c.name.clone());
            if seen.insert(key) {
                out.push(CatalogEntry {
                    kind: "builtin".into(),
                    cont: f.file.clone(),
                    name: c.name.clone(),
                    dur: Some(c.length),
                });
            }
        }
    }
    out
}

/// 列出目录下的音频文件（跳过我们自己产出的中间目录）。
pub fn iter_audio(folder: &str, recursive: bool) -> Vec<String> {
    let skip = ["_mw_edit_out", "_mw_voicepacks", "_mw_sfx_backup"];
    let is_audio = |name: &str| -> bool {
        let lower = name.to_lowercase();
        AUDIO_EXTS.iter().any(|a| lower.ends_with(a))
    };
    fn win_path(p: &Path) -> String {
        let s = p.to_string_lossy().into_owned();
        if cfg!(windows) { s.replace('/', "\\") } else { s }
    }
    fn walk(dir: &Path, skip: &[&str], is_audio: &dyn Fn(&str) -> bool, out: &mut Vec<String>) {
        let Ok(rd) = std::fs::read_dir(dir) else {
            return;
        };
        let mut files: Vec<String> = Vec::new();
        let mut dirs: Vec<std::path::PathBuf> = Vec::new();
        for e in rd.flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            let p = e.path();
            if p.is_dir() {
                if !skip.contains(&name.as_str()) {
                    dirs.push(p);
                }
            } else {
                files.push(name);
            }
        }
        files.sort();
        dirs.sort();
        for f in files {
            if is_audio(&f) {
                out.push(win_path(&dir.join(&f)));
            }
        }
        for d in dirs {
            walk(&d, skip, is_audio, out);
        }
    }
    let mut out = Vec::new();
    if recursive {
        walk(Path::new(folder), &skip, &is_audio, &mut out);
    } else {
        let Ok(rd) = std::fs::read_dir(folder) else {
            return out;
        };
        let mut files: Vec<String> = Vec::new();
        for e in rd.flatten() {
            if e.path().is_file() {
                let name = e.file_name().to_string_lossy().into_owned();
                if is_audio(&name) {
                    files.push(name);
                }
            }
        }
        files.sort();
        for f in files {
            out.push(win_path(&Path::new(folder).join(f)));
        }
    }
    out
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Match {
    pub src: String,
    pub name: String,
    pub score: f64,
    pub alt: String,
    pub alt_score: f64,
    pub conflict: bool,
    pub reason: String,
    pub kind: String,
    pub cont: String,
}

impl Match {
    pub fn ok(&self) -> bool {
        !self.name.is_empty() && !self.conflict
    }
}

/// 读 WAV 头拿时长（秒）；非 WAV 或读不出返回 None。
pub fn wav_seconds(path: &str) -> Option<f64> {
    let lower = path.to_lowercase();
    if !(lower.ends_with(".wav") || lower.ends_with(".wave")) {
        return None;
    }
    let bytes = std::fs::read(path).ok()?;
    if bytes.len() < 44 || &bytes[0..4] != b"RIFF" || &bytes[8..12] != b"WAVE" {
        return None;
    }
    let file_len = bytes.len() as u64;
    let mut pos = 12usize;
    let mut sr = 0u32;
    let mut block_align = 0u16;
    let mut is_pcm = false;
    let mut frames = 0u64;
    while pos + 8 <= bytes.len() {
        let id = &bytes[pos..pos + 4];
        let size = u32::from_le_bytes(bytes[pos + 4..pos + 8].try_into().ok()?) as u64;
        let bs = (pos + 8) as u64;
        if id == b"fmt " && pos + 8 + 16 <= bytes.len() {
            let b = &bytes[pos + 8..pos + 8 + 16];
            let fmt = u16::from_le_bytes([b[0], b[1]]);
            is_pcm = fmt == 1 || (fmt == 0xFFFE);
            sr = u32::from_le_bytes(b[4..8].try_into().ok()?);
            block_align = u16::from_le_bytes([b[12], b[13]]);
        } else if id == b"data" {
            let avail = file_len.saturating_sub(bs);
            frames = if size == 0 || size == 0xFFFF_FFFF || size > avail {
                avail
            } else {
                size
            };
            break;
        }
        pos = (bs + size + (size & 1)) as usize;
    }
    if !is_pcm || sr == 0 || block_align == 0 {
        return None;
    }
    let n = frames / block_align as u64;
    Some(n as f64 / sr as f64)
}

struct Index {
    by_word: HashMap<String, Vec<usize>>,
    by_pre: HashMap<String, Vec<usize>>,
    by_gram: HashMap<String, Vec<usize>>,
}

fn build_index(feats: &[Feat]) -> Index {
    let mut by_word: HashMap<String, Vec<usize>> = HashMap::new();
    let mut by_pre: HashMap<String, Vec<usize>> = HashMap::new();
    let mut by_gram: HashMap<String, Vec<usize>> = HashMap::new();
    for (i, f) in feats.iter().enumerate() {
        for w in &f.toks {
            by_word.entry(w.clone()).or_default().push(i);
            if w.chars().count() >= PFX {
                by_pre.entry(prefix4(w)).or_default().push(i);
            }
        }
        for g in &f.grams3 {
            by_gram.entry(g.clone()).or_default().push(i);
        }
    }
    Index {
        by_word,
        by_pre,
        by_gram,
    }
}

fn candidates(fa: &Feat, idx: &Index) -> Vec<usize> {
    let mut hits: HashMap<usize, i32> = HashMap::new();
    for w in &fa.toks {
        if let Some(list) = idx.by_word.get(w) {
            for &i in list {
                *hits.entry(i).or_insert(0) += 4;
            }
        }
        if w.chars().count() >= PFX {
            if let Some(list) = idx.by_pre.get(&prefix4(w)) {
                for &i in list {
                    *hits.entry(i).or_insert(0) += 2;
                }
            }
        }
    }
    for g in &fa.grams3 {
        if let Some(list) = idx.by_gram.get(g) {
            for &i in list {
                *hits.entry(i).or_insert(0) += 1;
            }
        }
    }
    if hits.is_empty() {
        return Vec::new();
    }
    let mut v: Vec<(usize, i32)> = hits.into_iter().collect();
    if v.len() <= CAND_CAP {
        v.sort_by_key(|(i, _)| *i);
        return v.into_iter().map(|(i, _)| i).collect();
    }
    v.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
    v.truncate(CAND_CAP);
    v.into_iter().map(|(i, _)| i).collect()
}

/// 把素材文件模糊匹配到 MW 条目。
pub fn match_files(
    files: &[String],
    entries: &[CatalogEntry],
    min_score: f64,
    use_dur: bool,
    mut progress: Option<&mut dyn FnMut(usize, usize, &str)>,
) -> (Vec<Match>, serde_json::Value) {
    let feats: Vec<Feat> = entries
        .iter()
        .map(|e| Feat::new(&e.name, e.dur))
        .collect();
    let idx = build_index(&feats);
    let mut out: Vec<Match> = Vec::new();
    let total = files.len();
    for (n, path) in files.iter().enumerate() {
        if let Some(p) = progress.as_deref_mut() {
            if n % 25 == 0 || n + 1 == total {
                p(n + 1, total, &file_name(path));
            }
        }
        let fa = Feat::new(path, if use_dur { wav_seconds(path) } else { None });
        let cands = candidates(&fa, &idx);
        let mut scored: Vec<(f64, usize)> = Vec::new();
        for i in cands {
            let sc = score_pair(&fa, &feats[i], use_dur);
            if sc > 0.0 {
                scored.push((sc, i));
            }
        }
        scored.sort_by(|a, b| {
            b.0.partial_cmp(&a.0)
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        if scored.is_empty() {
            out.push(Match {
                src: path.clone(),
                name: String::new(),
                score: 0.0,
                alt: String::new(),
                alt_score: 0.0,
                conflict: false,
                reason: "与任何 MW 条目的名字都无关".into(),
                kind: String::new(),
                cont: String::new(),
            });
            continue;
        }
        let (best_sc, best_i) = scored[0];
        let mut alt = String::new();
        let mut alt_sc = 0.0f64;
        if scored.len() > 1 {
            alt_sc = scored[1].0;
            alt = entries[scored[1].1].name.clone();
        }
        if best_sc < min_score {
            out.push(Match {
                src: path.clone(),
                name: String::new(),
                score: best_sc,
                alt,
                alt_score: alt_sc,
                conflict: false,
                reason: format!("最高分 {best_sc:.2} 低于阈值 {min_score:.2}"),
                kind: String::new(),
                cont: String::new(),
            });
            continue;
        }
        let e = &entries[best_i];
        out.push(Match {
            src: path.clone(),
            name: e.name.clone(),
            score: best_sc,
            alt,
            alt_score: alt_sc,
            conflict: false,
            reason: String::new(),
            kind: e.kind.clone(),
            cont: e.cont.clone(),
        });
    }

    // 一对一消歧：同一条目被多个素材争抢时只留最高分
    let mut best_of: HashMap<String, usize> = HashMap::new();
    for (i, m) in out.iter().enumerate() {
        if m.name.is_empty() {
            continue;
        }
        match best_of.get(&m.name) {
            None => {
                best_of.insert(m.name.clone(), i);
            }
            Some(&cur) => {
                if m.score > out[cur].score {
                    best_of.insert(m.name.clone(), i);
                }
            }
        }
    }
    let mut conflict_n = 0usize;
    let mut conflicts: Vec<(usize, usize)> = Vec::new();
    for (i, m) in out.iter().enumerate() {
        if m.name.is_empty() {
            continue;
        }
        if let Some(&wi) = best_of.get(&m.name) {
            if wi != i {
                conflicts.push((i, wi));
            }
        }
    }
    for (i, wi) in conflicts {
        let ws = out[wi].score;
        let ms = out[i].score;
        let wsrc = file_name(&out[wi].src);
        let m = &mut out[i];
        m.conflict = true;
        m.reason = format!(
            "与「{wsrc}」争抢同一槽位，对方分更高（{ws:.2} > {ms:.2}）"
        );
        conflict_n += 1;
    }
    let kept: Vec<&Match> = out.iter().filter(|m| m.ok()).collect();
    let matched = kept.len();
    let unmatched = out.iter().filter(|m| m.name.is_empty()).count();
    let low = out
        .iter()
        .filter(|m| m.name.is_empty() && m.reason.contains("低于阈值"))
        .count();
    let slots_used: HashSet<&String> = kept.iter().map(|m| &m.name).collect();
    let stats = serde_json::json!({
        "files": total,
        "matched": matched,
        "unmatched": unmatched,
        "low": low,
        "conflict": conflict_n,
        "slots": entries.len(),
        "slots_used": slots_used.len()
    });
    (out, stats)
}

/// 写映射表，可直接给 sfx-build --map；重名跨容器时写成 `<容器文件>|<音频名>`。
pub fn write_map(matches: &[Match], path: &str, min_score: f64) -> Result<usize, String> {
    let rows: Vec<&Match> = matches
        .iter()
        .filter(|m| m.ok() && m.score >= min_score)
        .collect();
    let mut where_: HashMap<&str, HashSet<&str>> = HashMap::new();
    for m in &rows {
        if !m.cont.is_empty() {
            where_.entry(m.name.as_str()).or_default().insert(m.cont.as_str());
        }
    }
    let mut sorted: Vec<&Match> = rows.clone();
    sorted.sort_by(|a, b| b.score.partial_cmp(&a.score).unwrap_or(std::cmp::Ordering::Equal));
    let mut out = String::new();
    out.push_str("# Rainy · 自动匹配映射表（可直接用于 sfx-build --map）\r\n");
    out.push_str("# 格式：<音频名><TAB><WAV路径>；重名时自动写成 <容器文件>|<音频名>\r\n");
    for m in &sorted {
        let multi = where_
            .get(m.name.as_str())
            .map(|s| s.len() > 1)
            .unwrap_or(false);
        let key = if !m.cont.is_empty() && multi {
            format!("{}|{}", m.cont, m.name)
        } else {
            m.name.clone()
        };
        out.push_str(&format!("{key}\t{}\r\n", m.src));
    }
    if let Some(parent) = Path::new(path).parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
    }
    std::fs::write(path, out.as_bytes()).map_err(|e| e.to_string())?;
    Ok(rows.len())
}

fn csv_field(s: &str) -> String {
    if s.contains(',') || s.contains('"') || s.contains('\n') || s.contains('\r') {
        format!("\"{}\"", s.replace('"', "\"\""))
    } else {
        s.to_string()
    }
}

/// 写复核 CSV（含未匹配 / 冲突项），UTF-8-SIG 便于 Excel 直接打开。
pub fn write_report(matches: &[Match], path: &str) -> Result<usize, String> {
    let mut rows: Vec<&Match> = matches.iter().collect();
    rows.sort_by(|a, b| {
        (!a.ok())
            .cmp(&!b.ok())
            .then(b.score.partial_cmp(&a.score).unwrap_or(std::cmp::Ordering::Equal))
    });
    let mut out = String::from("\u{feff}");
    out.push_str("状态,素材文件,匹配到的音频名,得分,次优候选,次优得分,说明\r\n");
    for m in rows {
        let status = if m.ok() {
            "命中"
        } else if m.conflict {
            "冲突"
        } else {
            "未匹配"
        };
        let score = if m.score != 0.0 {
            format!("{:.3}", m.score)
        } else {
            String::new()
        };
        let alt_score = if m.alt_score != 0.0 {
            format!("{:.3}", m.alt_score)
        } else {
            String::new()
        };
        let cols = [
            status.to_string(),
            file_name(&m.src),
            m.name.clone(),
            score,
            m.alt.clone(),
            alt_score,
            m.reason.clone(),
        ];
        out.push_str(
            &cols
                .iter()
                .map(|c| csv_field(c))
                .collect::<Vec<_>>()
                .join(","),
        );
        out.push_str("\r\n");
    }
    if let Some(parent) = Path::new(path).parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
    }
    std::fs::write(path, out.as_bytes()).map_err(|e| e.to_string())?;
    Ok(matches.len())
}
