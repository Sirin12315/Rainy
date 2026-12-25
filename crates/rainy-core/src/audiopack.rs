//! Raw AudioClip (class 83) field parser / patcher. Mirrors the byte order
//! used by unity-rs-core's `read_audio_clip_asset_impl` so we can rewrite the
//! streamed-resource offset/size and duration fields in place.

#[derive(Debug, Clone)]
pub struct ClipFields {
    pub name: String,
    pub channels: i32,
    pub freq: i32,
    pub decoded_bits: i32,
    pub length: f32,
    pub source: String,
    pub offset: i64,
    pub size: i64,
    pub compression_format: i32,
    pub f_channels: usize,
    pub f_freq: usize,
    pub f_length: usize,
    pub f_offset: usize,
    pub f_size: usize,
    pub f_compression: usize,
}

fn align_abs(pos: usize, obj_start: u64) -> usize {
    let abs = obj_start + pos as u64;
    let rem = (abs % 4) as usize;
    if rem == 0 {
        pos
    } else {
        pos + (4 - rem)
    }
}

fn rd_i32(b: &[u8], at: usize) -> Result<i32, String> {
    b.get(at..at + 4)
        .map(|s| i32::from_le_bytes(s.try_into().unwrap()))
        .ok_or_else(|| "AudioClip 数据截断".to_string())
}

fn read_aligned_string(
    b: &[u8],
    pos: &mut usize,
    obj_start: u64,
) -> Result<String, String> {
    let len = rd_i32(b, *pos)?;
    if len < 0 || len > 65536 {
        return Err(format!("AudioClip 字符串长度异常: {len}"));
    }
    let len = len as usize;
    *pos += 4;
    let end = pos.checked_add(len).ok_or_else(|| "AudioClip 字符串溢出".to_string())?;
    let s = b
        .get(*pos..end)
        .ok_or_else(|| "AudioClip 字符串截断".to_string())?;
    let text = String::from_utf8_lossy(s).into_owned();
    *pos = end;
    if len != 0 {
        *pos = align_abs(*pos, obj_start);
    }
    Ok(text)
}

pub fn parse_clip(
    raw: &[u8],
    object_byte_start: u64,
    format_version: u32,
    target_platform: i32,
) -> Result<ClipFields, String> {
    let mut pos = 0usize;
    if target_platform == -2 {
        pos += 4;
        let pptr = if format_version >= 14 { 12 } else { 8 };
        pos += pptr * 2;
    }
    let name = read_aligned_string(raw, &mut pos, object_byte_start)?;
    let name_end = pos;
    if name_end + 21 > raw.len() {
        return Err("AudioClip 对象缺少运动字段".into());
    }
    let channels_at = name_end + 4;
    let freq_at = name_end + 8;
    let bits_at = name_end + 12;
    let length_at = name_end + 16;
    let channels = rd_i32(raw, channels_at)?;
    let freq = rd_i32(raw, freq_at)?;
    let decoded_bits = rd_i32(raw, bits_at)?;
    let length = f32::from_le_bytes(raw[length_at..length_at + 4].try_into().unwrap());
    pos = name_end + 20;
    pos += 1; // tracker flag
    pos = align_abs(pos, object_byte_start);
    pos += 4; // subsound index
    pos += 3; // preload flags
    pos = align_abs(pos, object_byte_start);
    let source = read_aligned_string(raw, &mut pos, object_byte_start)?;
    if pos + 16 > raw.len() {
        return Err("AudioClip 缺少 m_Resource 偏移/大小".into());
    }
    let offset_at = pos;
    let offset = i64::from_le_bytes(raw[pos..pos + 8].try_into().unwrap());
    pos += 8;
    let size_at = pos;
    let size = i64::from_le_bytes(raw[pos..pos + 8].try_into().unwrap());
    pos += 8;
    if pos + 4 > raw.len() {
        return Err("AudioClip 缺少 m_CompressionFormat".into());
    }
    let compression_at = pos;
    let compression_format = rd_i32(raw, compression_at)?;
    Ok(ClipFields {
        name,
        channels,
        freq,
        decoded_bits,
        length,
        source,
        offset,
        size,
        compression_format,
        f_channels: channels_at,
        f_freq: freq_at,
        f_length: length_at,
        f_offset: offset_at,
        f_size: size_at,
        f_compression: compression_at,
    })
}

pub fn patch_clip(
    raw: &mut [u8],
    f: &ClipFields,
    offset: i64,
    size: i64,
    length: f32,
    channels: i32,
    freq: i32,
) {
    let put = |b: &mut [u8], at: usize, v: &[u8]| {
        b[at..at + v.len()].copy_from_slice(v);
    };
    put(raw, f.f_channels, &channels.to_le_bytes());
    put(raw, f.f_freq, &freq.to_le_bytes());
    put(raw, f.f_length, &length.to_le_bytes());
    put(raw, f.f_offset, &offset.to_le_bytes());
    put(raw, f.f_size, &size.to_le_bytes());
    put(raw, f.f_compression, &0i32.to_le_bytes());
}

/// Python-style repr of the first bytes, e.g. `b'RIFF'`.
pub fn py_bytes_repr(blob: &[u8]) -> String {
    let mut out = String::from("b'");
    for b in blob.iter().take(4) {
        match *b {
            0x20..=0x7e if *b != b'\'' && *b != b'\\' => out.push(*b as char),
            0x09 => out.push_str("\\t"),
            0x0a => out.push_str("\\n"),
            0x0d => out.push_str("\\r"),
            other => out.push_str(&format!("\\x{other:02x}")),
        }
    }
    out.push('\'');
    out
}
