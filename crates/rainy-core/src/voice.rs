use std::collections::HashMap;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::audio;
use crate::audiopack::{patch_clip, parse_clip, py_bytes_repr, ClipFields};
use crate::unityfs::UnityFs;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VoiceEntry {
    pub index: usize,
    pub path_id: i64,
    pub name: String,
    pub offset: u64,
    pub size: u64,
    pub length: f64,
    pub channels: i32,
    pub freq: i32,
    #[serde(default)]
    pub codec: String,
}

#[derive(Debug, Clone)]
struct ClipLoc {
    path_id: i64,
    node_off: u64,
    obj_start: u64,
    fields: ClipFields,
}

#[derive(Debug, Clone)]
pub struct VoicePack {
    pub path: String,
    pub entries: Vec<VoiceEntry>,
    pub resource: Vec<u8>,
    fs: UnityFs,
    stream: Vec<u8>,
    res_node: usize,
    res_off: usize,
    res_size: usize,
    clips: Vec<ClipLoc>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Replaced {
    pub name: String,
    pub wav: String,
    pub old: f64,
    pub new: f64,
    pub freq: i32,
    pub channels: i32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Skipped {
    pub name: String,
    pub reason: String,
    pub wav: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct BuildStats {
    pub replaced: Vec<Replaced>,
    pub skipped: Vec<Skipped>,
    pub unchanged: usize,
    pub new_resource_size: usize,
    pub out_size: u64,
    pub total: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VerifyResult {
    pub entries: usize,
    pub resource_size: usize,
    pub contiguous: bool,
    pub end_ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lengths: Option<std::collections::BTreeMap<String, f64>>,
}

pub fn round3(v: f64) -> f64 {
    (v * 1000.0).round_ties_even() / 1000.0
}

fn node_suffix(loaded: &str) -> &str {
    match loaded.rfind("::") {
        Some(i) => &loaded[i + 2..],
        None => loaded,
    }
}

fn find_node(fs: &UnityFs, loaded: &str) -> Option<usize> {
    let suf = node_suffix(loaded);
    fs.entries.iter().position(|e| e.path == suf).or_else(|| {
        fs.entries
            .iter()
            .position(|e| e.path.replace('\\', "/").ends_with(suf))
    })
}

pub fn load_voice_pack(path: &str) -> Result<VoicePack, String> {
    let p = Path::new(path);
    if !p.is_file() {
        return Err(format!("文件不存在: {path}"));
    }
    let bytes = std::fs::read(p).map_err(|e| format!("{e}"))?;
    let file_size = bytes.len();
    let bad = format!(
        "无法解析为 Unity bundle（未读到任何数据）: {path}（大小 {file_size} 字节）"
    );
    let fs = UnityFs::parse(&bytes).map_err(|_| bad.clone())?;
    let studio = crate::unity::open_studio(p).map_err(|_| bad.clone())?;
    let col = studio.collection();
    if col.resources().is_empty() {
        return Err("该 bundle 内没有 .resource 流, 可能不是语音包".into());
    }
    let stream = fs.uncompressed_stream().map_err(|e| e.to_string())?;
    let res_path = &col.resources()[0].path;
    let res_node = find_node(&fs, res_path)
        .ok_or_else(|| "包里找不到 .resource 节点".to_string())?;
    let rent = &fs.entries[res_node];
    let res_off = rent.offset as usize;
    let res_size = rent.size as usize;
    if res_off + res_size > stream.len() {
        return Err("resource 节点超出解压流".into());
    }
    let resource = stream[res_off..res_off + res_size].to_vec();

    let mut clips: Vec<ClipLoc> = Vec::new();
    for loaded in col.serialized_files() {
        let sf = &loaded.file;
        let Some(node_idx) = find_node(&fs, &loaded.path) else {
            continue;
        };
        let node_off = fs.entries[node_idx].offset;
        let fmt = sf.header.version.0;
        for (oi, obj) in sf.objects.iter().enumerate() {
            if obj.class_id != 83 {
                continue;
            }
            let Ok(raw) = sf.read_object_bytes(oi, 1 << 20) else {
                continue;
            };
            let Ok(fields) = parse_clip(&raw, obj.byte_start, fmt, sf.target_platform) else {
                continue;
            };
            clips.push(ClipLoc {
                path_id: obj.path_id,
                node_off,
                obj_start: obj.byte_start,
                fields,
            });
        }
    }

    let mut entries: Vec<VoiceEntry> = clips
        .iter()
        .map(|c| {
            let off = c.fields.offset.max(0) as u64;
            let sz = c.fields.size.max(0) as u64;
            let codec = if off + 28 <= resource.len() as u64 {
                audio::fsb5_info(&resource[off as usize..off as usize + 28])
                    .map(|i| i.codec)
                    .unwrap_or_default()
            } else {
                String::new()
            };
            VoiceEntry {
                index: 0,
                path_id: c.path_id,
                name: c.fields.name.clone(),
                offset: off,
                size: sz,
                length: c.fields.length as f64,
                channels: c.fields.channels,
                freq: c.fields.freq,
                codec,
            }
        })
        .collect();
    entries.sort_by_key(|e| e.offset);
    for (i, e) in entries.iter_mut().enumerate() {
        e.index = i;
    }

    Ok(VoicePack {
        path: path.to_string(),
        entries,
        resource,
        fs,
        stream,
        res_node,
        res_off,
        res_size,
        clips,
    })
}

impl VoicePack {
    pub fn resource_size(&self) -> usize {
        self.resource.len()
    }

    pub fn blob_of(&self, e: &VoiceEntry) -> &[u8] {
        let off = e.offset as usize;
        let size = e.size as usize;
        if off <= self.resource.len() && off + size <= self.resource.len() {
            &self.resource[off..off + size]
        } else {
            &[]
        }
    }

    pub fn decode_entry_wav(&self, e: &VoiceEntry) -> Result<Vec<u8>, String> {
        let blob = self.blob_of(e);
        if blob.is_empty() {
            return Err(format!("解码「{}」失败。\n  包内条目为空", e.name));
        }
        audio::decode_fsb5_wav(blob, Some(16))
            .map_err(|err| format!("解码「{}」失败。\n  方式1(直接解 FSB5): {err}", e.name))
    }

    pub fn entry_by_name(&self, name: &str) -> Option<&VoiceEntry> {
        self.entries.iter().find(|e| e.name == name)
    }
}

/// Builds a new bundle with pcm16 FSB5 replacement blocks (same algorithm as
/// the old Python tool: rebuild resource in entry order, patch every AudioClip,
/// re-chunk container).
pub fn build_voice_bundle(
    pack: &VoicePack,
    replacements: &HashMap<String, String>,
    out_path: &str,
    keep_format: bool,
    mut progress: Option<&mut dyn FnMut(usize, usize, &str)>,
) -> Result<BuildStats, String> {
    let total = pack.entries.len();
    if let Some(p) = progress.as_deref_mut() {
        p(0, total, "准备中");
    }
    let mut stats = BuildStats::default();
    let mut new_resource: Vec<u8> = Vec::new();
    let mut metas: HashMap<i64, (i64, i64, f32, i32, i32)> = HashMap::new();

    for (i, e) in pack.entries.iter().enumerate() {
        let old_off = e.offset as usize;
        let old_size = e.size as usize;
        let mut blob: Vec<u8> = if old_off <= pack.resource.len()
            && old_off + old_size <= pack.resource.len()
        {
            pack.resource[old_off..old_off + old_size].to_vec()
        } else {
            Vec::new()
        };
        let mut new_len = e.length;
        let mut new_freq = e.freq;
        let mut new_ch = e.channels;

        if let Some(wav) = replacements.get(&e.name) {
            let mut attempted = None;
            let res: Result<(), String> = (|| {
                let (samples, mut sr, src_ch) = audio::load_wav(Path::new(wav))?;
                let mut a = samples;
                let mut ch = src_ch as usize;
                let target_sr = if keep_format
                    && e.freq >= 0
                    && audio::FREQ_TABLE.contains(&(e.freq as u32))
                {
                    e.freq as u32
                } else {
                    44100
                };
                if sr != target_sr {
                    a = audio::resample_to(&a, ch, sr, target_sr);
                    sr = target_sr;
                }
                let (aa, cch) = audio::adapt_channels(&a, ch, e.channels);
                a = aa;
                ch = cch;
                if ch == 0 {
                    return Err("声道数为 0".into());
                }
                let frames = a.len() / ch;
                let mut pcm = Vec::with_capacity(a.len() * 2);
                for s in &a {
                    pcm.extend_from_slice(&s.to_le_bytes());
                }
                blob = audio::build_fsb5_pcm16(&pcm, frames, ch as u32, sr);
                new_len = frames as f64 / sr as f64;
                new_freq = sr as i32;
                new_ch = ch as i32;
                attempted = Some(Replaced {
                    name: e.name.clone(),
                    wav: Path::new(wav)
                        .file_name()
                        .map(|s| s.to_string_lossy().into_owned())
                        .unwrap_or_else(|| wav.clone()),
                    old: e.length,
                    new: new_len,
                    freq: sr as i32,
                    channels: ch as i32,
                });
                Ok(())
            })();
            match (res, attempted) {
                (Ok(()), Some(r)) => stats.replaced.push(r),
                (Err(err), _) => stats.skipped.push(Skipped {
                    name: e.name.clone(),
                    reason: err,
                    wav: wav.clone(),
                }),
                (Ok(()), None) => {}
            }
        }

        let new_off = new_resource.len();
        new_resource.extend_from_slice(&blob);
        metas.insert(
            e.path_id,
            (
                new_off as i64,
                blob.len() as i64,
                new_len as f32,
                new_ch,
                new_freq,
            ),
        );

        if let Some(p) = progress.as_deref_mut() {
            if i % 20 == 0 || i == total - 1 {
                p(i + 1, total, &e.name);
            }
        }
    }

    let mut stream = pack.stream.clone();
    for clip in &pack.clips {
        let Some(m) = metas.get(&clip.path_id) else {
            continue;
        };
        let f = &clip.fields;
        let diff = f.offset != m.0
            || f.size != m.1
            || ((f.length as f64) - (m.2 as f64)).abs() > 1e-6
            || f.channels != m.3
            || f.freq != m.4;
        if diff {
            let abs = clip.node_off as usize + clip.obj_start as usize;
            if abs >= stream.len() {
                return Err("AudioClip 对象偏移超出数据流".into());
            }
            patch_clip(&mut stream[abs..], f, m.0, m.1, m.2, m.3, m.4);
        }
    }

    let res_off = pack.res_off;
    let res_size = pack.res_size;
    if res_off + res_size > stream.len() {
        return Err("resource 节点越界".into());
    }
    let mut new_stream = Vec::with_capacity(stream.len() - res_size + new_resource.len());
    new_stream.extend_from_slice(&stream[..res_off]);
    new_stream.extend_from_slice(&new_resource);
    new_stream.extend_from_slice(&stream[res_off + res_size..]);

    let mut fs2 = pack.fs.clone();
    fs2.entries[pack.res_node].size = new_resource.len() as u64;
    let out_bytes = fs2.repack_stream(&new_stream).map_err(|e| e.to_string())?;
    if let Some(parent) = Path::new(out_path).parent() {
        if !parent.as_os_str().is_empty() {
            let _ = std::fs::create_dir_all(parent);
        }
    }
    std::fs::write(out_path, &out_bytes).map_err(|e| format!("{e}"))?;

    stats.unchanged = total - stats.replaced.len() - stats.skipped.len();
    stats.new_resource_size = new_resource.len();
    stats.out_size = out_bytes.len() as u64;
    stats.total = total;
    Ok(stats)
}

pub fn verify_bundle(path: &str, expect: &[String]) -> Result<VerifyResult, String> {
    let pack = load_voice_pack(path)?;
    let ents = &pack.entries;
    let contiguous = ents
        .windows(2)
        .all(|w| w[1].offset == w[0].offset + w[0].size);
    let end_ok = ents
        .last()
        .map(|e| e.offset + e.size == pack.resource_size() as u64)
        .unwrap_or(false);
    let mut lengths = std::collections::BTreeMap::new();
    for e in ents {
        if expect.iter().any(|n| n == &e.name) {
            lengths.insert(e.name.clone(), round3(e.length));
        }
    }
    Ok(VerifyResult {
        entries: ents.len(),
        resource_size: pack.resource_size(),
        contiguous,
        end_ok,
        lengths: Some(lengths),
    })
}

/// Verifies a freshly generated audio bundle structurally and returns names.
pub fn verify_sfx(path: &str) -> Result<VerifyResult, String> {
    let pack = load_voice_pack(path)?;
    let ents = &pack.entries;
    let contiguous = ents
        .windows(2)
        .all(|w| w[1].offset == w[0].offset + w[0].size);
    let end_ok = ents
        .last()
        .map(|e| e.offset + e.size == pack.resource_size() as u64)
        .unwrap_or(false);
    Ok(VerifyResult {
        entries: ents.len(),
        resource_size: pack.resource_size(),
        contiguous,
        end_ok,
        lengths: None,
    })
}

pub fn decode_blob_error(prefix: &str, blob: &[u8]) -> String {
    format!("{prefix}（前 4 字节 {}）", py_bytes_repr(blob))
}
