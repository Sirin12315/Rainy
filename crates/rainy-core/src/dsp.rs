use std::io::Write as _;
use std::process::Command;

use serde::Serialize;
use serde_json::{json, Value};

use crate::audio::encode_wav_raw;

pub const SR_DEFAULT: u32 = 44100;
const FIR_LIMIT: usize = 4_000_000;
pub const REF_RMS_DB: f64 = -12.0;
pub const PEAK_CEIL_DB: f64 = -0.3;

#[derive(Clone, Debug)]
pub struct Buffer {
    pub samples: Vec<f32>,
    pub ch: usize,
    pub sr: u32,
    pub name: String,
    pub origin: String,
    pub note: Option<Value>,
}

#[derive(Clone, Debug, Serialize)]
pub struct BufferInfo {
    pub frames: usize,
    pub channels: usize,
    pub sr: u32,
    pub duration: f64,
    pub size_bytes: usize,
    pub peak_db: f64,
    pub rms_db: f64,
    pub name: String,
    pub origin: String,
    pub info: String,
}

fn round_even(v: f64) -> i64 {
    v.round_ties_even() as i64
}

fn linspace(a: f64, b: f64, n: usize) -> Vec<f64> {
    if n == 0 {
        return Vec::new();
    }
    if n == 1 {
        return vec![a];
    }
    let step = (b - a) / (n - 1) as f64;
    (0..n).map(|i| a + step * i as f64).collect()
}

fn db_of(v: f64) -> f64 {
    if v <= 1e-9 {
        -999.0
    } else {
        20.0 * v.log10()
    }
}

impl Buffer {
    pub fn new(samples: Vec<f32>, ch: usize, sr: u32) -> Self {
        let ch = ch.max(1);
        let frames = samples.len() / ch;
        Self {
            samples: samples[..frames * ch].to_vec(),
            ch,
            sr: sr.max(1),
            name: String::new(),
            origin: String::new(),
            note: None,
        }
    }

    pub fn with_name(samples: Vec<f32>, ch: usize, sr: u32, name: &str) -> Self {
        let mut b = Self::new(samples, ch, sr);
        b.name = name.to_string();
        b
    }

    fn derive(&self, samples: Vec<f32>, ch: usize, sr: u32) -> Self {
        let mut b = Self::new(samples, ch, sr);
        b.name = self.name.clone();
        b.origin = self.origin.clone();
        b
    }

    pub fn copy(&self) -> Self {
        self.clone()
    }

    pub fn frames(&self) -> usize {
        self.samples.len() / self.ch.max(1)
    }

    pub fn channels(&self) -> usize {
        self.ch
    }

    pub fn duration(&self) -> f64 {
        if self.sr == 0 {
            0.0
        } else {
            self.frames() as f64 / self.sr as f64
        }
    }

    pub fn size_bytes(&self) -> usize {
        self.samples.len() * 2
    }

    pub fn peak(&self) -> f32 {
        self.samples.iter().fold(0.0f32, |m, v| m.max(v.abs()))
    }

    pub fn peak_db(&self) -> f64 {
        db_of(self.peak() as f64)
    }

    pub fn rms_db(&self) -> f64 {
        if self.samples.is_empty() {
            return -999.0;
        }
        let s: f64 = self
            .samples
            .iter()
            .map(|v| (*v as f64) * (*v as f64))
            .sum();
        db_of((s / self.samples.len() as f64).sqrt())
    }

    pub fn note(&mut self, v: Value) {
        self.note = Some(v);
    }

    pub fn take_note(&mut self) -> Option<Value> {
        self.note.take()
    }

    /// 一条用于显示 / 分析的通道曲线（多声道取均值）。
    pub fn mono(&self) -> Vec<f32> {
        let frames = self.frames();
        if self.ch == 1 {
            return self.samples.clone();
        }
        let mut out = Vec::with_capacity(frames);
        for f in 0..frames {
            let mut s = 0f32;
            for c in 0..self.ch {
                s += self.samples[f * self.ch + c];
            }
            out.push(s / self.ch as f32);
        }
        out
    }

    pub fn info(&self) -> String {
        let chs = if self.ch == 1 {
            "单声道".to_string()
        } else {
            format!("{} 声道", self.ch)
        };
        format!("{:.3}s  {} Hz  {}", self.duration(), self.sr, chs)
    }

    pub fn stats(&self) -> BufferInfo {
        BufferInfo {
            frames: self.frames(),
            channels: self.ch,
            sr: self.sr,
            duration: self.duration(),
            size_bytes: self.size_bytes(),
            peak_db: self.peak_db(),
            rms_db: self.rms_db(),
            name: self.name.clone(),
            origin: self.origin.clone(),
            info: self.info(),
        }
    }

    pub fn to_wav_bytes(&self) -> Vec<u8> {
        let mut pcm = Vec::with_capacity(self.samples.len() * 2);
        for s in &self.samples {
            let v = (*s).clamp(-1.0, 1.0) * 32767.0;
            let q = v.round_ties_even() as i32;
            let q = q.clamp(i16::MIN as i32, i16::MAX as i32) as i16;
            pcm.extend_from_slice(&q.to_le_bytes());
        }
        encode_wav_raw(&pcm, self.sr, self.ch as u16)
    }
}

// --------------------------------------------------------------------------
// 读写
// --------------------------------------------------------------------------
fn parse_wave_std(bytes: &[u8]) -> Result<(Vec<f32>, usize, u32), String> {
    if bytes.len() < 12 || &bytes[0..4] != b"RIFF" || &bytes[8..12] != b"WAVE" {
        return Err("文件不是 RIFF/WAVE".into());
    }
    let mut pos = 12usize;
    let mut fmt: Option<(u16, u16, u32, u16)> = None;
    let mut data: Option<&[u8]> = None;
    while pos + 8 <= bytes.len() {
        let id = &bytes[pos..pos + 4];
        let size = u32::from_le_bytes(bytes[pos + 4..pos + 8].try_into().unwrap()) as usize;
        let bs = pos + 8;
        let be = bs.saturating_add(size).min(bytes.len());
        if id == b"fmt " && size >= 16 {
            let b = &bytes[bs..be];
            fmt = Some((
                u16::from_le_bytes([b[0], b[1]]),
                u16::from_le_bytes([b[2], b[3]]),
                u32::from_le_bytes(b[4..8].try_into().unwrap()),
                u16::from_le_bytes([b[14], b[15]]),
            ));
        } else if id == b"data" {
            data = Some(&bytes[bs..be]);
            break;
        }
        pos = bs + size + (size & 1);
    }
    let (format, ch, sr, bits) = fmt.ok_or_else(|| "未找到 fmt 块".to_string())?;
    if ch < 1 {
        return Err(format!("WAV 声道数异常: {ch}"));
    }
    let raw = data.ok_or_else(|| "未找到 data 块".to_string())?;
    let mut out: Vec<f32> = Vec::new();
    match (format, bits) {
        (1, 8) => {
            for b in raw {
                out.push((*b as f32 - 128.0) / 128.0);
            }
        }
        (1, 16) => {
            for c in raw.chunks_exact(2) {
                out.push(i16::from_le_bytes([c[0], c[1]]) as f32 / 32768.0);
            }
        }
        (1, 24) => {
            for c in raw.chunks_exact(3) {
                let v = (c[0] as i32) | ((c[1] as i32) << 8) | ((c[2] as i32) << 16);
                let v = if v >= 0x80_0000 { v - 0x100_0000 } else { v };
                out.push(v as f32 / 8388608.0);
            }
        }
        (1, 32) => {
            for c in raw.chunks_exact(4) {
                let v = i32::from_le_bytes(c.try_into().unwrap());
                out.push(v as f32 / 2147483648.0);
            }
        }
        (3, 32) => {
            for c in raw.chunks_exact(4) {
                out.push(f32::from_le_bytes(c.try_into().unwrap()));
            }
        }
        (_, b) => return Err(format!("不支持的位深: {b} bit")),
    }
    let chn = ch as usize;
    let frames = out.len() / chn;
    out.truncate(frames * chn);
    Ok((out, chn, sr))
}

fn read_wave_ffmpeg(path: &str) -> Result<(Vec<f32>, usize), String> {
    let ch = Command::new("ffprobe")
        .args([
            "-v",
            "error",
            "-select_streams",
            "a:0",
            "-show_entries",
            "stream=channels",
            "-of",
            "csv=p=0",
            path,
        ])
        .output()
        .ok()
        .and_then(|o| {
            let s = String::from_utf8_lossy(&o.stdout).trim().to_string();
            s.lines()
                .next()
                .and_then(|l| l.split(',').next())
                .and_then(|v| v.trim().parse::<usize>().ok())
        })
        .unwrap_or(2)
        .max(1);
    let output = Command::new("ffmpeg")
        .args([
            "-v",
            "error",
            "-i",
            path,
            "-f",
            "f32le",
            "-ac",
            &ch.to_string(),
            "-",
        ])
        .output()
        .map_err(|_| "系统里找不到 ffmpeg，无法读取该音频".to_string())?;
    if !output.status.success() || output.stdout.is_empty() {
        let err = String::from_utf8_lossy(&output.stderr);
        let msg: String = err.chars().take(300).collect();
        return Err(format!(
            "ffmpeg 解码失败: {}",
            if msg.trim().is_empty() { "无输出" } else { msg.trim() }
        ));
    }
    let raw = output.stdout;
    let n = raw.len() / 4;
    if n % ch != 0 {
        return Err(format!("ffmpeg 输出字节数与声道数不整除（{n} % {ch}）"));
    }
    let mut out = Vec::with_capacity(n);
    for c in raw.chunks_exact(4) {
        out.push(f32::from_le_bytes(c.try_into().unwrap()));
    }
    Ok((out, ch))
}

fn file_stem(path: &str) -> String {
    let name = path.rsplit(['/', '\\']).next().unwrap_or(path);
    match name.rfind('.') {
        Some(i) if i > 0 => name[..i].to_string(),
        _ => name.to_string(),
    }
}

/// 读任意 WAV（先标准解析，失败退 ffmpeg）。
pub fn load(path: &str, name: Option<&str>) -> Result<Buffer, String> {
    let nm = name
        .map(|s| s.to_string())
        .unwrap_or_else(|| file_stem(path));
    let bytes = std::fs::read(path).map_err(|e| format!("无法读取文件 {path}: {e}"))?;
    match parse_wave_std(&bytes) {
        Ok((samples, ch, sr)) => {
            let mut b = Buffer::with_name(samples, ch, sr, &nm);
            b.origin = path.to_string();
            Ok(b)
        }
        Err(std_err) => {
            let (samples, ch) = read_wave_ffmpeg(path)?;
            let mut b = Buffer::new(samples, ch, SR_DEFAULT);
            b.name = nm;
            b.origin = format!("{path} (ffmpeg 解码; 标准库失败: {std_err})");
            Ok(b)
        }
    }
}

/// 从内存中的 WAV 字节载入（游戏包内解码出来的就是这种）。
pub fn load_bytes(data: &[u8], name: &str) -> Result<Buffer, String> {
    match parse_wave_std(data) {
        Ok((samples, ch, sr)) => {
            let mut b = Buffer::new(samples, ch, sr);
            b.name = name.to_string();
            Ok(b)
        }
        Err(std_err) => {
            let tmp = std::env::temp_dir().join("_mw_edit_bytes.wav");
            std::fs::write(&tmp, data).map_err(|e| format!("写入临时文件失败: {e}"))?;
            let p = tmp.to_string_lossy().to_string();
            match load(&p, Some(name)) {
                Ok(mut b) => {
                    b.origin = String::new();
                    Ok(b)
                }
                Err(e) => Err(format!("{e}（标准库失败: {std_err}）")),
            }
        }
    }
}

fn export_prepared(buf: &Buffer, sr: Option<u32>, channels: Option<usize>) -> Buffer {
    let mut b = buf.copy();
    if let Some(s) = sr {
        if s != 0 && s != b.sr {
            b = resample(&b, s);
        }
    }
    if let Some(c) = channels {
        if c != 0 && c != b.ch {
            b = to_channels(&b, c as i64);
        }
    }
    b
}

/// 兼容旧接口：从内存字节解析为 Buffer（标准 WAV 解析失败时走临时文件 + ffmpeg）。
pub fn load_wav_f32(bytes: &[u8]) -> Result<Buffer, String> {
    load_bytes(bytes, "")
}

/// 导出为 WAV 字节。
pub fn encode(buf: &Buffer, sr: Option<u32>, channels: Option<usize>) -> Vec<u8> {
    export_prepared(buf, sr, channels).to_wav_bytes()
}

/// 导出 PCM16 WAV 到文件。
pub fn save(buf: &Buffer, path: &str, sr: Option<u32>, channels: Option<usize>) -> Result<String, String> {
    let b = export_prepared(buf, sr, channels);
    if let Some(parent) = std::path::Path::new(path).parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent).map_err(|e| format!("无法创建目录: {e}"))?;
        }
    }
    std::fs::write(path, b.to_wav_bytes()).map_err(|e| format!("写入失败: {e}"))?;
    Ok(path.to_string())
}

// --------------------------------------------------------------------------
// 重采样 / 时间伸缩
// --------------------------------------------------------------------------
fn np_sinc(x: f64) -> f64 {
    if x.abs() < 1e-12 {
        1.0
    } else {
        let px = std::f64::consts::PI * x;
        px.sin() / px
    }
}

fn fir_lowpass(input: &Buffer, cutoff: f64) -> Buffer {
    if cutoff >= 0.99 {
        return input.clone();
    }
    let taps = 65usize;
    let mid = (taps - 1) as f64 / 2.0;
    let mut h = vec![0f64; taps];
    let mut s = 0f64;
    for (i, hv) in h.iter_mut().enumerate() {
        let n = i as f64 - mid;
        let w = 0.54 - 0.46 * (2.0 * std::f64::consts::PI * i as f64 / (taps - 1) as f64).cos();
        *hv = np_sinc(cutoff * n) * cutoff * w;
        s += *hv;
    }
    if s.abs() < 1e-12 {
        return input.clone();
    }
    for hv in &mut h {
        *hv /= s;
    }
    let frames = input.frames();
    let ch = input.ch;
    let half = (taps / 2) as isize;
    let mut out = vec![0f32; input.samples.len()];
    for f in 0..frames {
        for c in 0..ch {
            let mut acc = 0f64;
            for (i, hv) in h.iter().enumerate() {
                let idx = f as isize + half - i as isize;
                if idx >= 0 && (idx as usize) < frames {
                    acc += input.samples[idx as usize * ch + c] as f64 * hv;
                }
            }
            out[f * ch + c] = acc as f32;
        }
    }
    input.derive(out, ch, input.sr)
}

fn box_lowpass(input: &Buffer, k: usize) -> Buffer {
    if k <= 1 {
        return input.clone();
    }
    let frames = input.frames();
    let ch = input.ch;
    let pad = (k / 2) as isize;
    let mut out = vec![0f32; input.samples.len()];
    for f in 0..frames {
        for c in 0..ch {
            let mut s = 0f64;
            for j in 0..k as isize {
                let idx = (f as isize + j - pad).clamp(0, frames as isize - 1) as usize;
                s += input.samples[idx * ch + c] as f64;
            }
            out[f * ch + c] = (s / k as f64) as f32;
        }
    }
    input.derive(out, ch, input.sr)
}

fn antialias(input: &Buffer, keep_ratio: f64) -> Buffer {
    if keep_ratio >= 0.99 {
        return input.clone();
    }
    if input.frames() > FIR_LIMIT {
        let k = ((1.0 / keep_ratio.max(1e-6)).round_ties_even() as usize) * 2 + 1;
        box_lowpass(input, k.max(1))
    } else {
        fir_lowpass(input, 0.92 * keep_ratio)
    }
}

fn interp_to(input: &Buffer, n_out: usize) -> Buffer {
    let n_in = input.frames();
    let ch = input.ch;
    if n_out == 0 || n_in == 0 {
        return input.derive(Vec::new(), ch, input.sr);
    }
    if n_out == n_in {
        return input.derive(input.samples.clone(), ch, input.sr);
    }
    let pos = linspace(0.0, n_in as f64 - 1.0, n_out);
    let mut out = vec![0f32; n_out * ch];
    for (i, p) in pos.iter().enumerate() {
        let mut i0 = p.floor() as usize;
        if i0 >= n_in - 1 {
            i0 = n_in - 1;
        }
        let i1 = (i0 + 1).min(n_in - 1);
        let frac = p - i0 as f64;
        for c in 0..ch {
            let a = input.samples[i0 * ch + c] as f64;
            let b = input.samples[i1 * ch + c] as f64;
            out[i * ch + c] = (a + (b - a) * frac) as f32;
        }
    }
    input.derive(out, ch, input.sr)
}

/// 改采样率；时长与音高都不变。
pub fn resample(buf: &Buffer, sr: u32) -> Buffer {
    if sr == buf.sr || buf.frames() == 0 {
        let mut b = buf.copy();
        b.sr = sr;
        return b;
    }
    let ratio = sr as f64 / buf.sr as f64;
    let x = if sr < buf.sr {
        antialias(buf, ratio)
    } else {
        buf.copy()
    };
    let n_out = round_even(buf.frames() as f64 * ratio).max(0) as usize;
    let y = interp_to(&x, n_out);
    let mut out = buf.derive(y.samples, y.ch, sr);
    out.name = buf.name.clone();
    out.origin = buf.origin.clone();
    out
}

fn hann(n: usize) -> Vec<f32> {
    let mut out = Vec::with_capacity(n);
    for i in 0..n {
        let v = 0.5 - 0.5 * (2.0 * std::f64::consts::PI * i as f64 / (n as f64 - 1.0)).cos();
        out.push(v as f32);
    }
    out
}

/// 时间伸缩：时长 × factor，音高不变（WSOLA）。
pub fn time_stretch(buf: &Buffer, factor: f64) -> Result<Buffer, String> {
    time_stretch_ex(buf, factor, 2048, 10.0)
}

pub fn time_stretch_ex(
    buf: &Buffer,
    factor: f64,
    frame: usize,
    search_ms: f64,
) -> Result<Buffer, String> {
    if factor <= 0.0 {
        return Err("伸缩倍率必须 > 0".into());
    }
    if (factor - 1.0).abs() < 1e-6 || buf.frames() < frame * 2 {
        return Ok(buf.copy());
    }
    let n_in = buf.frames();
    let ch = buf.ch;
    let x = &buf.samples;
    let hop_syn = frame / 4;
    let overlap = frame - hop_syn;
    let match_len = overlap.min(512);
    let search = round_even(buf.sr as f64 * search_ms / 1000.0).max(1);
    let hop_ana = hop_syn as f64 / factor;
    let want = round_even(n_in as f64 * factor).max(0) as usize;
    let n_out = want + frame;
    let win = hann(frame + 1);
    let win = &win[..frame];
    let mono = buf.mono();
    let mut out = vec![0f32; n_out * ch];
    let mut wsum = vec![0f32; n_out];
    let mut prev_pos: Option<usize> = None;
    let mut k = 0usize;
    loop {
        let center = round_even(k as f64 * hop_ana);
        let j = k * hop_syn;
        if center < 0 || center + frame as i64 > n_in as i64 || j + frame > n_out {
            break;
        }
        let center = center as usize;
        let mut pos = center;
        if let Some(pp) = prev_pos {
            let ref_start = pp + hop_syn;
            if ref_start + match_len <= n_in {
                let mut rmean = 0f64;
                for m in 0..match_len {
                    rmean += mono[ref_start + m] as f64;
                }
                rmean /= match_len as f64;
                let lo = -(search as i64);
                let lo = lo.max(-(center as i64));
                let hi = (search as i64).min(n_in as i64 - frame as i64 - center as i64);
                if hi >= lo {
                    let mut best_c = 0i64;
                    let mut best_s = f64::NEG_INFINITY;
                    let mut found = false;
                    for cand in lo..=hi {
                        let st = (center as i64 + cand) as usize;
                        let mut cmean = 0f64;
                        for m in 0..match_len {
                            cmean += mono[st + m] as f64;
                        }
                        cmean /= match_len as f64;
                        let mut dot = 0f64;
                        for m in 0..match_len {
                            dot += (mono[st + m] as f64 - cmean) * (mono[ref_start + m] as f64 - rmean);
                        }
                        if !found || dot > best_s {
                            found = true;
                            best_s = dot;
                            best_c = cand;
                        }
                    }
                    if found {
                        pos = (center as i64 + best_c).max(0) as usize;
                    }
                }
            }
        }
        let copy_len = frame.min(n_in - pos);
        let w = &mut out[j * ch..(j + copy_len) * ch];
        for f in 0..copy_len {
            let wf = win[f];
            for c in 0..ch {
                w[f * ch + c] += x[(pos + f) * ch + c] * wf;
            }
            wsum[j + f] += wf;
        }
        prev_pos = Some(pos);
        k += 1;
    }
    if k == 0 {
        return Ok(buf.copy());
    }
    for i in 0..n_out {
        if wsum[i] > 1e-6 {
            for c in 0..ch {
                out[i * ch + c] /= wsum[i];
            }
        }
    }
    let want = want.min(n_out);
    Ok(buf.derive(out[..want * ch].to_vec(), ch, buf.sr))
}

/// 变速：时长 ÷ factor，音高同步升降（磁带式）。
pub fn change_speed(buf: &Buffer, factor: f64) -> Result<Buffer, String> {
    if factor <= 0.0 {
        return Err("速度倍率必须 > 0".into());
    }
    let n_out = round_even(buf.frames() as f64 / factor).max(0) as usize;
    let x = if factor > 1.0 {
        antialias(buf, 1.0 / factor)
    } else {
        buf.copy()
    };
    let y = interp_to(&x, n_out);
    Ok(buf.derive(y.samples, buf.ch, buf.sr))
}

/// 变调：音高 × 2^(n/12)，时长不变。
pub fn change_pitch(buf: &Buffer, semitones: f64) -> Result<Buffer, String> {
    if semitones.abs() < 1e-6 {
        return Ok(buf.copy());
    }
    let r = 2f64.powf(semitones / 12.0);
    let y = time_stretch(buf, r)?;
    let z = if r > 1.0 {
        antialias(&y, 1.0 / r)
    } else {
        y
    };
    let w = interp_to(&z, buf.frames());
    Ok(buf.derive(w.samples, buf.ch, buf.sr))
}

// --------------------------------------------------------------------------
// 基础编辑
// --------------------------------------------------------------------------
fn clip_range(buf: &Buffer, a: i64, b: i64) -> (usize, usize) {
    let n = buf.frames() as i64;
    let mut a = a.clamp(0, n);
    let mut b = b.clamp(0, n);
    if b < a {
        std::mem::swap(&mut a, &mut b);
    }
    (a as usize, b as usize)
}

/// 保留 [a, b) 区间。
pub fn trim(buf: &Buffer, a: i64, b: i64) -> Result<Buffer, String> {
    let (a, b) = clip_range(buf, a, b);
    if b <= a {
        return Err("选区为空，无法裁剪".into());
    }
    Ok(buf.derive(
        buf.samples[a * buf.ch..b * buf.ch].to_vec(),
        buf.ch,
        buf.sr,
    ))
}

/// 删掉 [a, b) 并把前后接上。
pub fn delete_range(buf: &Buffer, a: i64, b: i64) -> Result<Buffer, String> {
    let (a, b) = clip_range(buf, a, b);
    if b <= a {
        return Err("选区为空，无法删除".into());
    }
    if a == 0 && b >= buf.frames() {
        return Err("选区覆盖了整段音频".into());
    }
    let mut s = Vec::with_capacity((buf.frames() - (b - a)) * buf.ch);
    s.extend_from_slice(&buf.samples[..a * buf.ch]);
    s.extend_from_slice(&buf.samples[b * buf.ch..]);
    Ok(buf.derive(s, buf.ch, buf.sr))
}

/// 把 [a, b) 区间置为静音（保留时长）。
pub fn silence_range(buf: &Buffer, a: i64, b: i64) -> Result<Buffer, String> {
    let (a, b) = clip_range(buf, a, b);
    if b <= a {
        return Err("选区为空".into());
    }
    let mut s = buf.samples.clone();
    for v in &mut s[a * buf.ch..b * buf.ch] {
        *v = 0.0;
    }
    Ok(buf.derive(s, buf.ch, buf.sr))
}

fn ramp(n: usize, up: bool) -> Vec<f32> {
    if n == 0 {
        return Vec::new();
    }
    let mut t: Vec<f32> = linspace(0.0, 1.0, n).iter().map(|v| *v as f32).collect();
    if !up {
        t.reverse();
    }
    t
}

pub fn fade_in(buf: &Buffer, ms: f64) -> Buffer {
    let n = round_even(buf.sr as f64 * ms / 1000.0)
        .max(0)
        .min(buf.frames() as i64) as usize;
    if n == 0 {
        return buf.copy();
    }
    let r = ramp(n, true);
    let mut s = buf.samples.clone();
    for f in 0..n {
        let g = r[f];
        for c in 0..buf.ch {
            s[f * buf.ch + c] *= g;
        }
    }
    buf.derive(s, buf.ch, buf.sr)
}

pub fn fade_out(buf: &Buffer, ms: f64) -> Buffer {
    let n = round_even(buf.sr as f64 * ms / 1000.0)
        .max(0)
        .min(buf.frames() as i64) as usize;
    if n == 0 {
        return buf.copy();
    }
    let r = ramp(n, false);
    let frames = buf.frames();
    let mut s = buf.samples.clone();
    for i in 0..n {
        let g = r[i];
        let f = frames - n + i;
        for c in 0..buf.ch {
            s[f * buf.ch + c] *= g;
        }
    }
    buf.derive(s, buf.ch, buf.sr)
}

/// 两端加极短淡化，去掉截断产生的咔哒声。
pub fn declick(buf: &Buffer, ms: f64) -> Buffer {
    let a = fade_in(buf, ms);
    fade_out(&a, ms)
}

pub fn remove_dc(buf: &Buffer) -> Buffer {
    if buf.frames() == 0 {
        return buf.copy();
    }
    let frames = buf.frames();
    let ch = buf.ch;
    let mut means = vec![0f64; ch];
    for f in 0..frames {
        for c in 0..ch {
            means[c] += buf.samples[f * ch + c] as f64;
        }
    }
    for m in &mut means {
        *m /= frames as f64;
    }
    let mut s = buf.samples.clone();
    for f in 0..frames {
        for c in 0..ch {
            s[f * ch + c] -= means[c] as f32;
        }
    }
    buf.derive(s, ch, buf.sr)
}

/// 掐掉首尾的静音，保留 pad_ms 的余量。
pub fn trim_silence(
    buf: &Buffer,
    thresh_db: f64,
    env_ms: f64,
    pad_ms: f64,
) -> Result<Buffer, String> {
    if buf.frames() == 0 {
        return Ok(buf.copy());
    }
    let th = 10f64.powf(thresh_db / 20.0);
    let ch = buf.ch;
    let mut env: Buffer = {
        let mut e = vec![0f32; buf.frames()];
        for f in 0..buf.frames() {
            let mut m = 0f32;
            for c in 0..ch {
                m = m.max(buf.samples[f * ch + c].abs());
            }
            e[f] = m;
        }
        Buffer::new(e, 1, buf.sr)
    };
    let k = round_even(buf.sr as f64 * env_ms / 1000.0).max(1) as usize;
    if k > 1 {
        env = box_lowpass(&env, k);
    }
    let mut first: Option<usize> = None;
    let mut last: Option<usize> = None;
    for (i, v) in env.samples.iter().enumerate() {
        if (*v as f64) > th {
            if first.is_none() {
                first = Some(i);
            }
            last = Some(i);
        }
    }
    let (Some(fi), Some(li)) = (first, last) else {
        return Err(format!(
            "整段都在 -{:.0} dB 以下，没有可保留的内容",
            thresh_db.abs()
        ));
    };
    let pad = round_even(buf.sr as f64 * pad_ms / 1000.0).max(0);
    let a = (fi as i64 - pad).max(0);
    let b = ((li as i64) + 1 + pad).min(buf.frames() as i64);
    trim(buf, a, b)
}

pub fn normalize(buf: &Buffer, target_db: f64) -> Result<Buffer, String> {
    let p = buf.peak();
    if p <= 1e-9 {
        return Err("这段音频是静音，无法归一化".into());
    }
    let g = (10f64.powf(target_db / 20.0) / p as f64) as f32;
    let s: Vec<f32> = buf.samples.iter().map(|v| *v * g).collect();
    Ok(buf.derive(s, buf.ch, buf.sr))
}

pub fn gain(buf: &Buffer, db: f64) -> Buffer {
    let g = 10f64.powf(db / 20.0) as f32;
    let s: Vec<f32> = buf.samples.iter().map(|v| *v * g).collect();
    buf.derive(s, buf.ch, buf.sr)
}

/// 门控有效值（dBFS）：以自身峰值往下 rel_floor_db 为门限，只统计有声部分。
pub fn gated_rms_db_of(buf: &Buffer, rel_floor_db: f64) -> f64 {
    if buf.samples.is_empty() {
        return -999.0;
    }
    let p = buf.peak() as f64;
    if p <= 1e-9 {
        return -999.0;
    }
    let thr = p * 10f64.powf(rel_floor_db / 20.0);
    let mut sum = 0f64;
    let mut n = 0usize;
    for v in &buf.samples {
        if (*v as f64).abs() >= thr {
            sum += (*v as f64) * (*v as f64);
            n += 1;
        }
    }
    if n == 0 {
        return -999.0;
    }
    db_of((sum / n as f64).sqrt())
}

pub fn gated_rms_db(buf: &Buffer) -> f64 {
    gated_rms_db_of(buf, -50.0)
}

/// 把 buf 的响度对齐到 ref（原音效）或直接目标值 target_db（优先级更高）。
pub fn match_loudness(
    buf: &Buffer,
    reference: Option<&Buffer>,
    target_db: Option<f64>,
    ceil_db: f64,
    max_gain_db: f64,
) -> Result<(Buffer, Value), String> {
    let target = match (target_db, reference) {
        (Some(t), _) => t,
        (None, Some(r)) => gated_rms_db(r),
        (None, None) => return Err("必须给出 ref 或 target_db".into()),
    };
    if target <= -900.0 {
        return Err("参考音频是静音，无法对齐响度".into());
    }
    let cur = gated_rms_db(buf);
    if cur <= -900.0 {
        return Err("这段音频是静音，无法对齐响度".into());
    }
    let mut want = target - cur;
    want = want.clamp(-max_gain_db, max_gain_db);
    let peak_db = buf.peak_db();
    let mut limited = false;
    if peak_db + want > ceil_db {
        want = ceil_db - peak_db;
        limited = true;
    }
    let g = 10f64.powf(want / 20.0) as f32;
    let s: Vec<f32> = buf.samples.iter().map(|v| *v * g).collect();
    let out = buf.derive(s, buf.ch, buf.sr);
    let note = json!({
        "kind": "loudness",
        "gain_db": want,
        "src_db": cur,
        "src_peak_db": peak_db,
        "ref_db": target,
        "limited": limited,
        "ceil_db": ceil_db,
        "ref_peak_db": reference.map(|r| r.peak_db()),
    });
    Ok((out, note))
}

/// 便捷封装：用旧工具的默认参数（ceil=-0.3 dBFS，max_gain=36 dB）。
pub fn match_loudness_simple(
    buf: &Buffer,
    reference: Option<&Buffer>,
    target_db: Option<f64>,
) -> Result<(Buffer, Value), String> {
    match_loudness(buf, reference, target_db, PEAK_CEIL_DB, 36.0)
}

pub fn reverse(buf: &Buffer) -> Buffer {
    let frames = buf.frames();
    let ch = buf.ch;
    let mut s = vec![0f32; buf.samples.len()];
    for f in 0..frames {
        for c in 0..ch {
            s[f * ch + c] = buf.samples[(frames - 1 - f) * ch + c];
        }
    }
    buf.derive(s, ch, buf.sr)
}

pub fn to_channels(buf: &Buffer, channels: i64) -> Buffer {
    let ch = buf.ch;
    if channels < 1 || channels as usize == ch {
        return buf.copy();
    }
    let channels = channels as usize;
    let frames = buf.frames();
    let mut out = Vec::with_capacity(frames * channels);
    if channels == 1 {
        for f in 0..frames {
            let mut s = 0f32;
            for c in 0..ch {
                s += buf.samples[f * ch + c];
            }
            out.push(s / ch as f32);
        }
    } else if ch == 1 && channels == 2 {
        for f in 0..frames {
            let v = buf.samples[f];
            out.push(v);
            out.push(v);
        }
    } else if channels == 2 {
        for f in 0..frames {
            let mut s = 0f32;
            for c in 0..ch {
                s += buf.samples[f * ch + c];
            }
            let m = s / ch as f32;
            out.push(m);
            out.push(m);
        }
    } else {
        for f in 0..frames {
            for c in 0..channels {
                out.push(buf.samples[f * ch + c % ch]);
            }
        }
    }
    buf.derive(out, channels, buf.sr)
}

/// 生成 ms 毫秒的静音。
pub fn silence(buf: &Buffer, ms: f64) -> Buffer {
    let n = round_even(buf.sr as f64 * ms / 1000.0).max(0) as usize;
    buf.derive(vec![0f32; n * buf.ch], buf.ch, buf.sr)
}

// --------------------------------------------------------------------------
// 合并
// --------------------------------------------------------------------------
fn unify(
    buffers: &[Buffer],
    sr: Option<u32>,
    channels: Option<usize>,
) -> Result<(Vec<Buffer>, u32, usize), String> {
    if buffers.is_empty() {
        return Err("没有可合并的音频".into());
    }
    let sr = sr.filter(|v| *v != 0).unwrap_or(buffers[0].sr);
    let ch = channels.filter(|v| *v != 0).unwrap_or(buffers[0].ch);
    let mut out = Vec::with_capacity(buffers.len());
    for b in buffers {
        let x = if b.sr != sr { resample(b, sr) } else { b.copy() };
        let y = if x.ch != ch {
            to_channels(&x, ch as i64)
        } else {
            x
        };
        out.push(y);
    }
    Ok((out, sr, ch))
}

/// 顺序拼接；gap_ms 在每段之间插入静音。
pub fn concat(
    buffers: &[Buffer],
    sr: Option<u32>,
    channels: Option<usize>,
    gap_ms: f64,
) -> Result<Buffer, String> {
    let (bufs, sr, ch) = unify(buffers, sr, channels)?;
    let gap_frames = round_even(sr as f64 * gap_ms / 1000.0).max(0) as usize;
    let mut out: Vec<f32> = Vec::new();
    let gap = vec![0f32; gap_frames * ch];
    for (i, b) in bufs.iter().enumerate() {
        if i > 0 && gap_frames > 0 {
            out.extend_from_slice(&gap);
        }
        out.extend_from_slice(&b.samples);
    }
    let name = if bufs.len() == 1 {
        bufs[0].name.clone()
    } else {
        format!("{} 等 {} 段", bufs[0].name, bufs.len())
    };
    let mut r = Buffer::new(out, ch, sr);
    r.name = name;
    Ok(r)
}

/// 多层叠加混音，长度取最长的一段。
pub fn mix(
    buffers: &[Buffer],
    gains_db: Option<&[f64]>,
    sr: Option<u32>,
    channels: Option<usize>,
    clip_guard: bool,
) -> Result<Buffer, String> {
    let (bufs, sr, ch) = unify(buffers, sr, channels)?;
    let n = bufs.iter().map(|b| b.frames()).max().unwrap_or(0);
    let mut acc = vec![0f64; n * ch];
    for (i, b) in bufs.iter().enumerate() {
        let gv = gains_db.and_then(|g| g.get(i).copied()).unwrap_or(0.0);
        let g = 10f64.powf(gv / 20.0) as f32;
        let frames = b.frames();
        for f in 0..frames {
            for c in 0..ch {
                acc[f * ch + c] += (b.samples[f * ch + c] * g) as f64;
            }
        }
    }
    let mut cut_db = 0.0f64;
    let mut p_out = 0.0f64;
    if clip_guard {
        let p = acc.iter().fold(0f64, |m, v| m.max(v.abs()));
        p_out = p;
        if p > 1.0 {
            cut_db = -20.0 * p.log10();
            for v in &mut acc {
                *v /= p;
            }
        }
    }
    let name = if bufs.len() == 1 {
        bufs[0].name.clone()
    } else {
        format!("{} 混音 {} 层", bufs[0].name, bufs.len())
    };
    let out: Vec<f32> = acc.iter().map(|v| *v as f32).collect();
    let mut r = Buffer::new(out, ch, sr);
    r.name = name;
    if cut_db != 0.0 {
        r.note(json!({
            "kind": "clip_guard",
            "cut_db": cut_db,
            "peak": p_out,
            "layers": bufs.len(),
            "op": "mix"
        }));
    }
    Ok(r)
}

#[derive(Clone, Debug)]
pub struct PlaceClip {
    pub buf: Buffer,
    pub start_ms: f64,
    pub track: i64,
}

/// 按时间轴摆放多段素材（分轨拼接）。
pub fn place(
    clips: &[PlaceClip],
    sr: Option<u32>,
    channels: Option<usize>,
    mode: &str,
    clip_guard: bool,
) -> Result<Buffer, String> {
    struct Item {
        buf: Buffer,
        ms: f64,
        track: i64,
        start: usize,
    }
    let mut items: Vec<Item> = Vec::new();
    for c in clips {
        if c.buf.frames() == 0 {
            continue;
        }
        items.push(Item {
            buf: c.buf.copy(),
            ms: c.start_ms.max(0.0),
            track: c.track.max(0),
            start: 0,
        });
    }
    if items.is_empty() {
        return Err("时间轴上没有素材".into());
    }
    let sr = sr
        .filter(|v| *v != 0)
        .unwrap_or_else(|| items.iter().map(|it| it.buf.sr).max().unwrap_or(SR_DEFAULT));
    let channels = channels
        .filter(|v| *v != 0)
        .unwrap_or_else(|| items.iter().map(|it| it.buf.ch).max().unwrap_or(1));
    let raw: Vec<Buffer> = items.iter().map(|it| it.buf.copy()).collect();
    let (ub, sr, ch) = unify(&raw, Some(sr), Some(channels))?;
    for (it, b) in items.iter_mut().zip(ub.into_iter()) {
        it.buf = b;
        it.start = round_even(it.ms * sr as f64 / 1000.0).max(0) as usize;
    }
    let total = items
        .iter()
        .map(|it| it.start + it.buf.frames())
        .max()
        .unwrap_or(0);
    let mut lanes: std::collections::BTreeMap<i64, Vec<usize>> = std::collections::BTreeMap::new();
    for (i, it) in items.iter().enumerate() {
        lanes.entry(it.track).or_default().push(i);
    }
    let mut acc = vec![0f64; total * ch];
    let crossfade = mode == "crossfade";
    for (_lane, idxs) in lanes.iter_mut() {
        idxs.sort_by(|a, b| {
            items[*a]
                .start
                .cmp(&items[*b].start)
                .then(a.cmp(b))
        });
        for (pos_i, &i) in idxs.iter().enumerate() {
            let it = &items[i];
            let n = it.buf.frames();
            let mut head = 0usize;
            let mut tail = 0usize;
            if crossfade {
                if pos_i > 0 {
                    let p = &items[idxs[pos_i - 1]];
                    let ov = (p.start + p.buf.frames()) as i64 - it.start as i64;
                    head = ov.max(0).min(n as i64).min(p.buf.frames() as i64) as usize;
                }
                if pos_i + 1 < idxs.len() {
                    let q = &items[idxs[pos_i + 1]];
                    let ov = (it.start + n) as i64 - q.start as i64;
                    tail = ov.max(0).min(n as i64).min(q.buf.frames() as i64) as usize;
                }
                if head + tail > n {
                    tail = n.saturating_sub(head);
                }
            }
            if head > 0 {
                let r = ramp(head, true);
                for f in 0..head {
                    let g = r[f] as f64;
                    for c in 0..ch {
                        acc[(it.start + f) * ch + c] += it.buf.samples[f * ch + c] as f64 * g;
                    }
                }
            }
            if tail > 0 {
                let r = ramp(tail, false);
                let base = n - tail;
                for f in 0..tail {
                    let g = r[f] as f64;
                    for c in 0..ch {
                        acc[(it.start + base + f) * ch + c] +=
                            it.buf.samples[(base + f) * ch + c] as f64 * g;
                    }
                }
            }
            let mid_start = head;
            let mid_end = n - tail;
            if mid_end > mid_start {
                for f in mid_start..mid_end {
                    for c in 0..ch {
                        acc[(it.start + f) * ch + c] += it.buf.samples[f * ch + c] as f64;
                    }
                }
            }
        }
    }
    let mut cut_db = 0.0f64;
    let mut p_out = 0.0f64;
    if clip_guard {
        let p = acc.iter().fold(0f64, |m, v| m.max(v.abs()));
        p_out = p;
        if p > 1.0 {
            cut_db = -20.0 * p.log10();
            for v in &mut acc {
                *v /= p;
            }
        }
    }
    let out: Vec<f32> = acc.iter().map(|v| *v as f32).collect();
    let mut r = Buffer::new(out, ch, sr);
    r.name = format!("分轨拼接 {} 段", items.len());
    if cut_db != 0.0 {
        r.note(json!({
            "kind": "clip_guard",
            "cut_db": cut_db,
            "peak": p_out,
            "clips": items.len(),
            "op": "place"
        }));
    }
    Ok(r)
}

/// 做成无缝循环：尾部与头部等功率交叉淡化，输出长度 = 原长 - 交叉淡化长度。
pub fn make_loop(buf: &Buffer, xfade_ms: f64) -> Result<Buffer, String> {
    let n = buf.frames();
    if n < 16 {
        return Err("音频太短，无法做循环".into());
    }
    let xf = round_even(buf.sr as f64 * xfade_ms / 1000.0).max(0) as usize;
    let xf = xf.min(n / 2);
    if xf < 2 {
        return Ok(buf.copy());
    }
    let ch = buf.ch;
    let mut out = buf.samples[..(n - xf) * ch].to_vec();
    let t = linspace(0.0, 1.0, xf);
    for (i, tv) in t.iter().enumerate() {
        let t32 = *tv as f32;
        let a = (t32 * std::f32::consts::FRAC_PI_2).cos();
        let b = (t32 * std::f32::consts::FRAC_PI_2).sin();
        for c in 0..ch {
            let tail = buf.samples[(n - xf + i) * ch + c];
            let head = buf.samples[i * ch + c];
            out[i * ch + c] = tail * a + head * b;
        }
    }
    Ok(buf.derive(out, ch, buf.sr))
}

/// 首尾衔接的不连续度（做循环前后对比用）。
pub fn seam_error(buf: &Buffer) -> f32 {
    let frames = buf.frames();
    if frames < 2 {
        return 0.0;
    }
    let ch = buf.ch;
    let mut m = 0f32;
    for c in 0..ch {
        m = m.max((buf.samples[c] - buf.samples[(frames - 1) * ch + c]).abs());
    }
    m
}

/// 把 [a, b) 区间压缩成 cols 列的包络，供界面画波形。
pub fn envelope(buf: &Buffer, a: i64, b: i64, cols: i64) -> (Vec<f32>, Vec<f32>) {
    let n = buf.frames();
    let a = a.clamp(0, n as i64);
    let b = b.clamp(0, n as i64);
    if b <= a || cols < 1 || n == 0 {
        return (Vec::new(), Vec::new());
    }
    let cols = cols.min(b - a) as usize;
    if cols < 1 {
        return (Vec::new(), Vec::new());
    }
    let mono = buf.mono();
    let lin = linspace(a as f64, b as f64, cols + 1);
    let edges: Vec<usize> = lin
        .iter()
        .map(|v| {
            let t = v.trunc() as i64;
            t.clamp(0, n as i64 - 1) as usize
        })
        .collect();
    let mut mins = Vec::with_capacity(cols);
    let mut maxs = Vec::with_capacity(cols);
    for i in 0..cols {
        let s = edges[i];
        let e = if i + 1 < cols { edges[i + 1] } else { n };
        if e <= s {
            let v = mono[s];
            mins.push(v);
            maxs.push(v);
            continue;
        }
        let mut lo = f32::MAX;
        let mut hi = f32::MIN;
        for v in &mono[s..e] {
            lo = lo.min(*v);
            hi = hi.max(*v);
        }
        mins.push(lo);
        maxs.push(hi);
    }
    (mins, maxs)
}

// --------------------------------------------------------------------------
// 算子字符串
// --------------------------------------------------------------------------
fn op_f(args: &[&str], i: usize, default: f64) -> f64 {
    if i < args.len() {
        args[i].trim().parse::<f64>().unwrap_or(default)
    } else {
        default
    }
}

fn op_int(args: &[&str], i: usize, default: i64) -> i64 {
    if i < args.len() {
        args[i].trim().parse::<i64>().unwrap_or(default)
    } else {
        default
    }
}

/// 执行一个算子。语法 名称=参数，参数用逗号分隔。
pub fn apply_op(buf: &Buffer, spec: &str) -> Result<Buffer, String> {
    let s = spec.trim();
    if s.is_empty() || s.starts_with('#') {
        return Ok(buf.copy());
    }
    let (name, arg) = match s.split_once('=') {
        Some((n, a)) => (n.trim().to_lowercase(), a.trim()),
        None => (s.to_lowercase(), ""),
    };
    let args: Vec<&str> = if arg.is_empty() {
        Vec::new()
    } else {
        arg.split(',').map(|a| a.trim()).collect()
    };
    match name.as_str() {
        "trim-silence" => trim_silence(
            buf,
            op_f(&args, 0, -50.0),
            op_f(&args, 1, 5.0),
            op_f(&args, 2, 10.0),
        ),
        "trim" => {
            if args.len() < 2 {
                return Err("trim 需要两个参数: 起点,终点".into());
            }
            trim(buf, op_int(&args, 0, 0), op_int(&args, 1, 0))
        }
        "delete" => {
            if args.len() < 2 {
                return Err("delete 需要两个参数: 起点,终点".into());
            }
            delete_range(buf, op_int(&args, 0, 0), op_int(&args, 1, 0))
        }
        "silence-range" => {
            if args.len() < 2 {
                return Err("silence-range 需要两个参数: 起点,终点".into());
            }
            silence_range(buf, op_int(&args, 0, 0), op_int(&args, 1, 0))
        }
        "silence" => Ok(silence(buf, op_f(&args, 0, 100.0))),
        "fade" => Ok(declick(buf, op_f(&args, 0, 3.0))),
        "fade-in" => Ok(fade_in(buf, op_f(&args, 0, 10.0))),
        "fade-out" => Ok(fade_out(buf, op_f(&args, 0, 10.0))),
        "declick" => Ok(declick(buf, op_f(&args, 0, 3.0))),
        "dc" => Ok(remove_dc(buf)),
        "normalize" => normalize(buf, op_f(&args, 0, -1.0)),
        "loudness" => {
            let (b, _n) = match_loudness_simple(buf, None, Some(op_f(&args, 0, REF_RMS_DB)))?;
            Ok(b)
        }
        "gain" => Ok(gain(buf, op_f(&args, 0, 0.0))),
        "reverse" => Ok(reverse(buf)),
        "speed" => change_speed(buf, op_f(&args, 0, 1.0)),
        "pitch" => change_pitch(buf, op_f(&args, 0, 0.0)),
        "stretch" => time_stretch(buf, op_f(&args, 0, 1.0)),
        "rate" => Ok(resample(buf, op_f(&args, 0, 44100.0).max(1.0) as u32)),
        "channels" => Ok(to_channels(buf, op_int(&args, 0, 1).max(1))),
        "loop" => make_loop(buf, op_f(&args, 0, 30.0)),
        other => Err(format!("未知算子: {other}")),
    }
}

pub fn op_help() -> Vec<(String, String)> {
    [
        ("normalize=-1", "峰值归一化到 -1 dBFS"),
        ("loudness=-12", "按有效值对齐响度（放最后一步；不带参数用 -12 dBFS）"),
        ("gain=+3", "整体增益（dB，可负）"),
        ("trim-silence=-50,5,10", "掐首尾静音（阈值dB/包络ms/保留ms）"),
        ("fade=3", "两端淡化，消除截断咔哒"),
        ("trim=起点,终点", "只保留指定帧区间"),
        ("delete=起点,终点", "删除指定帧区间"),
        ("speed=1.2", "变速（音高跟着变）"),
        ("pitch=-2", "变调（半音，时长不变）"),
        ("stretch=1.1", "时间伸缩（时长变，音高不变）"),
        ("rate=44100", "重采样到指定采样率"),
        ("channels=1", "声道转换"),
        ("loop=30", "无缝循环（交叉淡化 ms）"),
        ("dc", "去除直流偏置"),
        ("reverse", "反转"),
    ]
    .iter()
    .map(|(a, b)| (a.to_string(), b.to_string()))
    .collect()
}

// --------------------------------------------------------------------------
// 自检
// --------------------------------------------------------------------------
fn synth_tone(sr: u32, freq: f32, amp: f32, secs: f32) -> Buffer {
    let n = (sr as f32 * secs) as usize;
    let mut s = Vec::with_capacity(n);
    for i in 0..n {
        let t = i as f32 / sr as f32;
        s.push((2.0 * std::f32::consts::PI * freq * t).sin() * amp);
    }
    Buffer::new(s, 1, sr)
}

pub fn selfcheck() -> Vec<(String, bool, String)> {
    let mut res: Vec<(String, bool, String)> = Vec::new();
    let mut add = |nm: &str, ok: bool, msg: String| {
        res.push((nm.to_string(), ok, msg));
    };
    let sr = 44100u32;
    let tone = synth_tone(sr, 440.0, 0.5, 1.0);
    let b = Buffer::with_name(tone.samples.clone(), 1, sr, "test");
    add(
        "Buffer 基本属性",
        b.frames() == sr as usize
            && b.channels() == 1
            && (b.duration() - 1.0).abs() < 1e-6,
        String::new(),
    );
    match trim(&b, 1000, 3000) {
        Ok(c) => add("裁剪", c.frames() == 2000, String::new()),
        Err(e) => add("裁剪", false, e),
    }
    {
        let flat = Buffer::with_name(vec![0.5f32; sr as usize], 1, sr, "flat");
        let f = fade_in(&flat, 100.0);
        let n = (0.1f32 * sr as f32) as usize;
        let ok = f.samples[0].abs() < 1e-6
            && (f.samples[n - 1] - 0.5).abs() < 1e-3
            && (f.samples[f.samples.len() - 1] - 0.5).abs() < 1e-6;
        add(
            "淡入",
            ok,
            format!("0 → {:.3} @100ms", f.samples[n - 1]),
        );
    }
    match normalize(&gain(&b, -12.0), -1.0) {
        Ok(n) => add(
            "归一化/增益",
            (n.peak_db() + 1.0).abs() < 0.05,
            format!("峰值 {:.3} dB", n.peak_db()),
        ),
        Err(e) => add("归一化/增益", false, e),
    }
    {
        let r = resample(&b, 22050);
        add(
            "重采样",
            (r.duration() - 1.0).abs() < 0.01,
            format!("{:.4}s @ {}Hz", r.duration(), r.sr),
        );
    }
    match change_speed(&b, 2.0) {
        Ok(s2) => add(
            "变速",
            (s2.duration() - 0.5).abs() < 0.005,
            format!("{:.4}s", s2.duration()),
        ),
        Err(e) => add("变速", false, e),
    }
    match change_pitch(&b, 12.0) {
        Ok(p) => add(
            "变调",
            (p.duration() - 1.0).abs() < 0.02,
            format!("{:.4}s", p.duration()),
        ),
        Err(e) => add("变调", false, e),
    }
    match concat(&[b.clone(), b.clone()], None, None, 100.0) {
        Ok(cc) => add(
            "拼接",
            (cc.duration() - 2.1).abs() < 0.01,
            format!("{:.3}s", cc.duration()),
        ),
        Err(e) => add("拼接", false, e),
    }
    match mix(&[b.clone(), b.clone()], None, None, None, true) {
        Ok(mx) => add("混音", mx.frames() == b.frames() && mx.peak() > 0.9, String::new()),
        Err(e) => add("混音", false, e),
    }
    {
        let fa = Buffer::with_name(vec![1.0f32; sr as usize], 1, sr, "A");
        let fb = Buffer::with_name(vec![1.0f32; (sr as f64 * 0.5) as usize], 1, sr, "B");
        let spec = vec![
            PlaceClip { buf: fa.clone(), start_ms: 0.0, track: 0 },
            PlaceClip { buf: fb.clone(), start_ms: 800.0, track: 0 },
        ];
        match place(&spec, None, None, "crossfade", false) {
            Ok(pc) => {
                add(
                    "分轨摆放",
                    pc.frames() == (1.3f64 * sr as f64) as usize,
                    format!("{:.3}s", pc.duration()),
                );
                let mid = pc.samples[(0.9 * sr as f64) as usize];
                add(
                    "交叉淡化",
                    (mid - 1.0).abs() < 0.02 && pc.peak() <= 1.001,
                    format!("重叠中点 {:.3} / 峰值 {:.3}", mid, pc.peak()),
                );
            }
            Err(e) => add("分轨摆放", false, e.clone()),
        }
    }
    {
        let fa = Buffer::with_name(vec![1.0f32; sr as usize], 1, sr, "A");
        let fb = Buffer::with_name(vec![1.0f32; (sr as f64 * 0.5) as usize], 1, sr, "B");
        let spec = vec![
            PlaceClip { buf: fa.clone(), start_ms: 0.0, track: 0 },
            PlaceClip { buf: fb.clone(), start_ms: 800.0, track: 0 },
        ];
        match place(&spec, None, None, "mix", false) {
            Ok(pm) => {
                let mid = pm.samples[(0.9 * sr as f64) as usize];
                add("直接叠加", (mid - 2.0).abs() < 0.02, format!("重叠中点 {:.3}", mid));
            }
            Err(e) => add("直接叠加", false, e),
        }
    }
    {
        let fa = Buffer::with_name(vec![1.0f32; sr as usize], 1, sr, "A");
        let spec = vec![
            PlaceClip { buf: fa.clone(), start_ms: 0.0, track: 0 },
            PlaceClip { buf: fa.clone(), start_ms: 500.0, track: 1 },
        ];
        match place(&spec, None, None, "crossfade", false) {
            Ok(p2) => {
                let o = p2.samples[(0.75 * sr as f64) as usize];
                let s1 = p2.samples[(0.25 * sr as f64) as usize];
                add(
                    "跨轨叠加",
                    (o - 2.0).abs() < 0.02 && (s1 - 1.0).abs() < 0.02,
                    format!("重叠 {:.3} / 单轨 {:.3}", o, s1),
                );
            }
            Err(e) => add("跨轨叠加", false, e),
        }
    }
    match make_loop(&b, 30.0) {
        Ok(lp) => add(
            "无缝循环",
            lp.frames() == b.frames() - (0.03 * sr as f64) as usize,
            String::new(),
        ),
        Err(e) => add("无缝循环", false, e),
    }
    {
        let data = encode(&b, None, None);
        match load_bytes(&data, "rt") {
            Ok(back) => {
                let mut err = 0f32;
                for (i, s) in b.samples.iter().enumerate() {
                    let t = back.samples.get(i).copied().unwrap_or(0.0);
                    err = err.max((t - s.clamp(-1.0, 1.0)).abs());
                }
                add(
                    "导出/回读一致",
                    err as f64 <= 1.0 / 32767.0 + 1e-6,
                    format!("最大误差 {:.2e}", err),
                );
            }
            Err(e) => add("导出/回读一致", false, e),
        }
    }
    {
        let mut samples = vec![0f32; 2000];
        samples.extend_from_slice(&tone.samples);
        let buf = Buffer::new(samples, 1, sr);
        match trim_silence(&buf, -50.0, 5.0, 10.0) {
            Ok(ts) => add(
                "静音裁剪",
                (ts.duration() - 1.01).abs() < 0.03,
                format!("{:.3}s", ts.duration()),
            ),
            Err(e) => add("静音裁剪", false, e),
        }
    }
    {
        let refb = Buffer::with_name(tone.samples.iter().map(|v| *v * 1.6).collect(), 1, sr, "ref");
        match match_loudness_simple(&b, Some(&refb), None) {
            Ok((al, note)) => {
                let d = (gated_rms_db(&al) - gated_rms_db(&refb)).abs();
                let g = note.get("gain_db").and_then(|v| v.as_f64()).unwrap_or(0.0);
                let lim = note.get("limited").and_then(|v| v.as_bool()).unwrap_or(true);
                let ok = d < 0.05 && !lim && (g - 4.08).abs() < 0.2;
                add(
                    "响度对齐(按有效值)",
                    ok,
                    format!("增益 {:+0.2} dB / 差 {:.3} dB / 峰值 {:.2} dB", g, d, al.peak_db()),
                );
            }
            Err(e) => add("响度对齐(按有效值)", false, e),
        }
    }
    {
        let mut samples = tone.samples.clone();
        samples.extend(std::iter::repeat(0.9f32).take(100));
        let hot = Buffer::with_name(samples, 1, sr, "hot");
        let ref2 = Buffer::with_name(tone.samples.iter().map(|v| *v * 3.0).collect(), 1, sr, "ref2");
        match match_loudness_simple(&hot, Some(&ref2), None) {
            Ok((al2, note)) => {
                let lim = note.get("limited").and_then(|v| v.as_bool()).unwrap_or(false);
                let ok = lim && al2.peak_db() <= PEAK_CEIL_DB + 0.05;
                add(
                    "响度对齐(峰值保护)",
                    ok,
                    format!("受限={} 峰值 {:.2} dB（上限 {:.2}）", lim, al2.peak_db(), PEAK_CEIL_DB),
                );
            }
            Err(e) => add("响度对齐(峰值保护)", false, e),
        }
    }
    {
        let mut samples = tone.samples.clone();
        samples.extend(std::iter::repeat(0.0f32).take(sr as usize * 2));
        let tail = Buffer::with_name(samples, 1, sr, "tail");
        let d = (gated_rms_db(&tail) - gated_rms_db(&b)).abs();
        add(
            "门控有效值(抗静音尾巴)",
            d < 0.05,
            format!("差 {:.4} dB", d),
        );
    }
    {
        let four = [b.clone(), b.clone(), b.clone(), b.clone()];
        match mix(&four, None, None, None, true) {
            Ok(mx2) => {
                let n = mx2.note.clone().unwrap_or(Value::Null);
                let kind = n.get("kind").and_then(|v| v.as_str()).unwrap_or("");
                let cut = n.get("cut_db").and_then(|v| v.as_f64()).unwrap_or(0.0);
                let layers = n.get("layers").and_then(|v| v.as_i64()).unwrap_or(0);
                let pk = n.get("peak").and_then(|v| v.as_f64()).unwrap_or(0.0);
                let ok = kind == "clip_guard" && (cut + 6.02).abs() < 0.2 && layers == 4 && mx2.peak() <= 1.001;
                add(
                    "混音限幅如实上报",
                    ok,
                    format!("4 层压低 {:.2} dB（峰值 {:.0}%）", cut, pk * 100.0),
                );
            }
            Err(e) => add("混音限幅如实上报", false, e),
        }
    }
    {
        let fa = Buffer::with_name(vec![1.0f32; sr as usize], 1, sr, "A");
        let spec = vec![
            PlaceClip { buf: fa.clone(), start_ms: 0.0, track: 0 },
            PlaceClip { buf: fa.clone(), start_ms: 0.0, track: 1 },
        ];
        match place(&spec, None, None, "crossfade", true) {
            Ok(pl) => {
                let n = pl.note.clone().unwrap_or(Value::Null);
                let ok = n.get("kind").and_then(|v| v.as_str()) == Some("clip_guard")
                    && n.get("op").and_then(|v| v.as_str()) == Some("place");
                let cut = n.get("cut_db").and_then(|v| v.as_f64()).unwrap_or(0.0);
                add("分轨限幅如实上报", ok, format!("压低 {:.2} dB", cut));
            }
            Err(e) => add("分轨限幅如实上报", false, e),
        }
    }
    match apply_op(&b, "loudness=-20") {
        Ok(op) => add(
            "算子 loudness",
            (gated_rms_db(&op) + 20.0).abs() < 0.1,
            format!("有效值 {:.2} dB", gated_rms_db(&op)),
        ),
        Err(e) => add("算子 loudness", false, e),
    }
    res
}

/// 供 spike 回归：把 Buffer 写到文件（用于 view 比对）。
pub fn dump_f32_le(buf: &Buffer, path: &str) -> std::io::Result<()> {
    let mut f = std::fs::File::create(path)?;
    for s in &buf.samples {
        f.write_all(&s.to_le_bytes())?;
    }
    Ok(())
}
