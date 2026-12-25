use std::path::Path;

use unity_rs_core::audio::{detect_direct_wav, write_direct_wav};
use unity_rs_core::source::Region;

pub const ALIGN: usize = 32;
pub const FREQ_TABLE: [u32; 11] = [
    4000, 8000, 11000, 12000, 16000, 22050, 24000, 32000, 44100, 48000, 96000,
];

#[derive(Debug, Clone)]
pub struct Fsb5Info {
    pub version: u32,
    pub num_samples: u32,
    pub sample_header_size: u32,
    pub name_table_size: u32,
    pub data_size: u32,
    pub mode: u32,
    pub codec: String,
}

pub fn codec_name(mode: u32) -> String {
    match mode {
        0 => "NONE".into(),
        1 => "PCM8".into(),
        2 => "PCM16".into(),
        4 => "PCM24".into(),
        5 => "PCM32".into(),
        6 => "PCMFLOAT".into(),
        15 => "VORBIS".into(),
        16 => "FADPCM".into(),
        other => other.to_string(),
    }
}

fn rd_u32(b: &[u8], at: usize) -> u32 {
    u32::from_le_bytes(b[at..at + 4].try_into().unwrap())
}

pub fn fsb5_info(blob: &[u8]) -> Option<Fsb5Info> {
    if blob.len() < 28 || &blob[..4] != b"FSB5" {
        return None;
    }
    let mode = rd_u32(blob, 24);
    Some(Fsb5Info {
        version: rd_u32(blob, 4),
        num_samples: rd_u32(blob, 8),
        sample_header_size: rd_u32(blob, 12),
        name_table_size: rd_u32(blob, 16),
        data_size: rd_u32(blob, 20),
        mode,
        codec: codec_name(mode),
    })
}

pub fn nearest_freq_index(freq: u32) -> usize {
    if let Some(i) = FREQ_TABLE.iter().position(|f| *f == freq) {
        return i;
    }
    let mut best = 0usize;
    let mut best_d = u32::MAX;
    for (i, f) in FREQ_TABLE.iter().enumerate() {
        let d = f.abs_diff(freq);
        if d < best_d {
            best_d = d;
            best = i;
        }
    }
    best
}

pub fn freq_field(freq: u32, channels: u32) -> u32 {
    nearest_freq_index(freq) as u32 * 2 + if channels >= 2 { 32 } else { 0 }
}

pub fn build_fsb5_pcm16(pcm: &[u8], frames: usize, channels: u32, freq: u32) -> Vec<u8> {
    let mut sh = [0u8; 36];
    sh[24..28].copy_from_slice(&freq_field(freq, channels).to_le_bytes());
    sh[28..32].copy_from_slice(&((frames as u32) * 4).to_le_bytes());
    sh[32..36].copy_from_slice(&0u32.to_le_bytes());

    let mut head = [0u8; 36];
    head[0..4].copy_from_slice(b"FSB5");
    head[4..8].copy_from_slice(&1u32.to_le_bytes());
    head[8..12].copy_from_slice(&1u32.to_le_bytes());
    head[12..16].copy_from_slice(&(36u32).to_le_bytes());
    head[16..20].copy_from_slice(&0u32.to_le_bytes());
    head[20..24].copy_from_slice(&(pcm.len() as u32).to_le_bytes());
    head[24..28].copy_from_slice(&2u32.to_le_bytes());

    let total = 36 + 36 + pcm.len();
    let pad = (ALIGN - (total % ALIGN)) % ALIGN;
    let mut out = Vec::with_capacity(total + pad);
    out.extend_from_slice(&head);
    out.extend_from_slice(&sh);
    out.extend_from_slice(pcm);
    out.resize(out.len() + pad, 0);
    out
}

/// Decodes the minimal PCM16 FSB5 layout written by `build_fsb5_pcm16`
/// (36-byte main header + 36-byte sample header, FMOD tolerant layout).
fn decode_synth_pcm16(blob: &[u8]) -> Option<Vec<u8>> {
    let info = fsb5_info(blob)?;
    if info.mode != 2 || blob.len() < 72 {
        return None;
    }
    let freq_val = rd_u32(blob, 60);
    let (sr, ch) = if freq_val >= 32 {
        let idx = ((freq_val - 32) / 2) as usize;
        (*FREQ_TABLE.get(idx)?, 2u16)
    } else {
        let idx = (freq_val / 2) as usize;
        (*FREQ_TABLE.get(idx)?, 1u16)
    };
    let data_len = info.data_size as usize;
    let end = 72usize.checked_add(data_len)?;
    if end > blob.len() {
        return None;
    }
    Some(encode_wav_raw(&blob[72..end], sr, ch))
}

pub fn decode_fsb5_wav(blob: &[u8], decoded_bits: Option<u16>) -> Result<Vec<u8>, String> {
    if blob.len() < 4 || &blob[..4] != b"FSB5" {
        return Err(format!(
            "包内数据不是 FSB5 块(前 4 字节 {:?})",
            &blob[..blob.len().min(4)]
        ));
    }
    let region = Region::from_bytes(blob.to_vec());
    let kind = detect_direct_wav(&region, decoded_bits)
        .ok()
        .flatten();
    if let Some(kind) = kind {
        let mut out = Vec::new();
        if write_direct_wav(&region, kind, 2_000_000_000, &mut out).is_ok() {
            return Ok(out);
        }
    }
    if let Some(wav) = decode_synth_pcm16(blob) {
        return Ok(wav);
    }
    Err("FMOD 未返回音频数据".to_string())
}

/// Loads a 16-bit PCM WAV into interleaved samples. Mirrors the old tool's
/// `wave` based loader (16-bit PCM only).
pub fn load_wav(path: &Path) -> Result<(Vec<i16>, u32, u16), String> {
    let data = std::fs::read(path).map_err(|e| format!("{e}"))?;
    load_wav_bytes(&data)
}

pub fn load_wav_bytes(data: &[u8]) -> Result<(Vec<i16>, u32, u16), String> {
    if data.len() < 12 || &data[0..4] != b"RIFF" || &data[8..12] != b"WAVE" {
        return Err("文件不是 RIFF/WAVE".into());
    }
    let mut pos = 12usize;
    let mut fmt: Option<(u16, u16, u32, u16)> = None;
    let mut pcm: Option<&[u8]> = None;
    while pos + 8 <= data.len() {
        let id = &data[pos..pos + 4];
        let size = rd_u32(data, pos + 4) as usize;
        let body_start = pos + 8;
        let body_end = body_start.saturating_add(size).min(data.len());
        if id == b"fmt " && size >= 16 {
            let b = &data[body_start..body_end];
            let format = u16::from_le_bytes([b[0], b[1]]);
            let ch = u16::from_le_bytes([b[2], b[3]]);
            let sr = rd_u32(b, 4);
            let bits = u16::from_le_bytes([b[14], b[15]]);
            fmt = Some((format, ch, sr, bits));
        } else if id == b"data" {
            pcm = Some(&data[body_start..body_end]);
            break;
        }
        pos = body_start + size + (size & 1);
    }
    let (format, ch, sr, bits) = fmt.ok_or_else(|| "WAV 缺少 fmt 块".to_string())?;
    if bits != 16 || format != 1 {
        return Err(format!(
            "仅支持 16bit PCM WAV（当前 {bits} bit）。请先转成 16bit。"
        ));
    }
    if ch == 0 || sr == 0 {
        return Err("WAV 声道数或采样率无效".into());
    }
    let raw = pcm.ok_or_else(|| "WAV 缺少 data 块".to_string())?;
    let n = raw.len() / 2;
    let mut out = Vec::with_capacity(n);
    for i in 0..n {
        out.push(i16::from_le_bytes([raw[i * 2], raw[i * 2 + 1]]));
    }
    Ok((out, sr, ch))
}

fn trunc_i16(v: f64) -> i16 {
    let t = v.trunc();
    if t > i16::MAX as f64 {
        i16::MAX
    } else if t < i16::MIN as f64 {
        i16::MIN
    } else {
        t as i16
    }
}

pub fn resample_to(a: &[i16], ch: usize, src_sr: u32, dst_sr: u32) -> Vec<i16> {
    if src_sr == dst_sr || ch == 0 {
        return a.to_vec();
    }
    let frames = a.len() / ch;
    if frames == 0 {
        return Vec::new();
    }
    let n_out = ((frames as f64) * (dst_sr as f64) / (src_sr as f64)).round_ties_even() as usize;
    let ratio = src_sr as f64 / dst_sr as f64;
    let mut out = Vec::with_capacity(n_out * ch);
    for j in 0..n_out {
        let idx = j as f64 * ratio;
        let i0 = idx.floor() as usize;
        let i0 = i0.min(frames - 1);
        let i1 = (i0 + 1).min(frames - 1);
        let frac = idx - i0 as f64;
        for c in 0..ch {
            let s0 = a[i0 * ch + c] as f64;
            let s1 = a[i1 * ch + c] as f64;
            out.push(trunc_i16(s0 * (1.0 - frac) + s1 * frac));
        }
    }
    out
}

/// 1->2 duplicates, >=2 -> 1 averages (truncating toward zero, like numpy).
pub fn adapt_channels(a: &[i16], ch: usize, target: i32) -> (Vec<i16>, usize) {
    if ch == 1 && target == 2 {
        let mut out = Vec::with_capacity(a.len() * 2);
        for s in a {
            out.push(*s);
            out.push(*s);
        }
        return (out, 2);
    }
    if ch >= 2 && target == 1 {
        let frames = a.len() / ch;
        let mut out = Vec::with_capacity(frames);
        for f in 0..frames {
            let mut sum = 0.0f64;
            for c in 0..ch {
                sum += a[f * ch + c] as f64;
            }
            out.push(trunc_i16(sum / ch as f64));
        }
        return (out, 1);
    }
    (a.to_vec(), ch)
}

/// Converts interleaved f32 samples to 16-bit PCM bytes (round + clamp).
pub fn pcm16_bytes_from_f32(samples: &[f32]) -> Vec<u8> {
    let mut out = Vec::with_capacity(samples.len() * 2);
    for s in samples {
        let v = (*s as f64).clamp(-1.0, 1.0);
        let q = (v * 32767.0).round() as i16;
        out.extend_from_slice(&q.to_le_bytes());
    }
    out
}

pub fn encode_wav_pcm16(samples: &[f32], sr: u32, ch: u16) -> Vec<u8> {
    let pcm = pcm16_bytes_from_f32(samples);
    encode_wav_raw(&pcm, sr, ch)
}

pub fn encode_wav_raw(pcm: &[u8], sr: u32, ch: u16) -> Vec<u8> {
    let data_len = pcm.len() as u32;
    let byte_rate = sr * ch as u32 * 2;
    let block_align = ch * 2;
    let mut out = Vec::with_capacity(44 + pcm.len());
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36 + data_len).to_le_bytes());
    out.extend_from_slice(b"WAVEfmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&ch.to_le_bytes());
    out.extend_from_slice(&sr.to_le_bytes());
    out.extend_from_slice(&byte_rate.to_le_bytes());
    out.extend_from_slice(&block_align.to_le_bytes());
    out.extend_from_slice(&16u16.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data_len.to_le_bytes());
    out.extend_from_slice(pcm);
    out
}

/// Recovers the PCM16 payload of a WAV produced by `write_direct_wav`.
pub fn wav_bytes_to_f32(wav: &[u8]) -> Result<(Vec<f32>, u32, u16), String> {
    let (pcm, sr, ch) = load_wav_bytes(wav)?;
    let out: Vec<f32> = pcm.iter().map(|v| *v as f32 / 32768.0).collect();
    Ok((out, sr, ch))
}
