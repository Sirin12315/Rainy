use image::{RgbImage, RgbaImage};
use image::imageops::FilterType;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TexFormat {
    Alpha8,
    Rgba32,
    Dxt1,
    Dxt5,
    Bc7,
    Dxt1Crunched,
    Dxt5Crunched,
    Other(i32),
}

impl TexFormat {
    pub fn from_code(code: i32) -> Self {
        match code {
            1 => Self::Alpha8,
            4 => Self::Rgba32,
            10 => Self::Dxt1,
            12 => Self::Dxt5,
            25 => Self::Bc7,
            28 => Self::Dxt1Crunched,
            29 => Self::Dxt5Crunched,
            other => Self::Other(other),
        }
    }

    pub fn code(self) -> i32 {
        match self {
            Self::Alpha8 => 1,
            Self::Rgba32 => 4,
            Self::Dxt1 => 10,
            Self::Dxt5 => 12,
            Self::Bc7 => 25,
            Self::Dxt1Crunched => 28,
            Self::Dxt5Crunched => 29,
            Self::Other(other) => other,
        }
    }

    pub fn is_writable(self) -> bool {
        matches!(
            self,
            Self::Rgba32 | Self::Dxt1 | Self::Dxt5 | Self::Bc7 | Self::Dxt1Crunched | Self::Dxt5Crunched
        )
    }

    pub fn name(code: i32) -> String {
        match code {
            1 => "Alpha8".to_string(),
            36 => "RGBA16".to_string(),
            4 => "RGBA32".to_string(),
            10 => "DXT1".to_string(),
            12 => "DXT5".to_string(),
            25 => "BC7".to_string(),
            28 => "DXT1c".to_string(),
            29 => "DXT5c".to_string(),
            other => other.to_string(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Quality {
    Fast,
    Balanced,
    Quality,
}

impl Quality {
    fn to_effort(self) -> texture_compressor::Effort {
        match self {
            Self::Fast => texture_compressor::Effort::Fast,
            Self::Balanced => texture_compressor::Effort::Balanced,
            Self::Quality => texture_compressor::Effort::Quality,
        }
    }
}

/// Serializes a top-down RGB image in Unity's bottom-up texture memory order as RGBA8.
fn rgba_bottom_up(img: &RgbImage) -> Vec<u8> {
    let (w, h) = img.dimensions();
    let mut out = Vec::with_capacity((w as usize) * (h as usize) * 4);
    for y in (0..h).rev() {
        for x in 0..w {
            let p = img.get_pixel(x, y);
            out.extend_from_slice(&[p[0], p[1], p[2], 255]);
        }
    }
    out
}

/// Encodes one mip level from a top-down RGB canvas.
pub fn encode_level_canvas(img: &RgbImage, fmt: TexFormat, quality: Quality) -> Result<Vec<u8>, String> {
    let (w, h) = img.dimensions();
    let raw = rgba_bottom_up(img);
    match fmt {
        TexFormat::Rgba32 => Ok(raw),
        TexFormat::Dxt1 | TexFormat::Dxt1Crunched => {
            encode_bc(&raw, texture_compressor::Format::Bc1, w, h, quality)
        }
        TexFormat::Dxt5 | TexFormat::Dxt5Crunched => {
            encode_bc(&raw, texture_compressor::Format::Bc3, w, h, quality)
        }
        TexFormat::Bc7 => encode_bc(&raw, texture_compressor::Format::Bc7, w, h, quality),
        other => Err(format!("texture format {} is not writable", other.code())),
    }
}

fn encode_bc(
    raw: &[u8],
    format: texture_compressor::Format,
    w: u32,
    h: u32,
    quality: Quality,
) -> Result<Vec<u8>, String> {
    let stride = usize::try_from(w).map_err(|_| "width overflow".to_string())? * 4;
    let view = texture_compressor::ImageView::rgba8(raw, w, h, stride)
        .map_err(|e| format!("image view: {e}"))?;
    let settings = texture_compressor::Settings::new(format, quality.to_effort());
    texture_compressor::encode(view, &settings).map_err(|e| format!("encode: {e}"))
}

/// Encodes a full mip chain the same way the legacy engine does: level 0 is
/// the given top-down canvas, each following level is half the previous size
/// (bicubic), levels smaller than 4x4 on a side are edge-replicated to at
/// least 4x4 before block compression so the encoded byte count stays fixed,
/// and every level is flipped to Unity's bottom-up memory order before
/// compression (equivalent to UnityPy's `image_to_texture2d(..., flip=True)`).
pub fn encode_mips_canvas(
    img: &RgbImage,
    fmt: TexFormat,
    mips: u32,
    quality: Quality,
) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    let mut cur = img.clone();
    for level in 0..mips {
        let (lw, lh) = cur.dimensions();
        let padded;
        let enc: &RgbImage = if lw >= 4 && lh >= 4 {
            &cur
        } else {
            padded = image::imageops::resize(&cur, lw.max(4), lh.max(4), FilterType::Nearest);
            &padded
        };
        out.extend_from_slice(&encode_level_canvas(enc, fmt, quality)?);
        if level + 1 < mips {
            let nw = (lw / 2).max(1);
            let nh = (lh / 2).max(1);
            cur = image::imageops::resize(&cur, nw, nh, FilterType::CatmullRom);
        }
    }
    Ok(out)
}

/// Serializes a top-down RGBA image in Unity's bottom-up texture memory order,
/// keeping the alpha channel (used by decals, whose silhouette lives in alpha).
fn rgba_bottom_up_rgba(img: &RgbaImage) -> Vec<u8> {
    let (w, h) = img.dimensions();
    let mut out = Vec::with_capacity((w as usize) * (h as usize) * 4);
    for y in (0..h).rev() {
        for x in 0..w {
            let p = img.get_pixel(x, y);
            out.extend_from_slice(&[p[0], p[1], p[2], p[3]]);
        }
    }
    out
}

/// Encodes one mip level from a top-down RGBA canvas.
pub fn encode_level_canvas_rgba(img: &RgbaImage, fmt: TexFormat, quality: Quality) -> Result<Vec<u8>, String> {
    let (w, h) = img.dimensions();
    let raw = rgba_bottom_up_rgba(img);
    match fmt {
        TexFormat::Rgba32 => Ok(raw),
        TexFormat::Dxt1 | TexFormat::Dxt1Crunched => {
            encode_bc(&raw, texture_compressor::Format::Bc1, w, h, quality)
        }
        TexFormat::Dxt5 | TexFormat::Dxt5Crunched => {
            encode_bc(&raw, texture_compressor::Format::Bc3, w, h, quality)
        }
        TexFormat::Bc7 => encode_bc(&raw, texture_compressor::Format::Bc7, w, h, quality),
        other => Err(format!("texture format {} is not writable", other.code())),
    }
}

/// Same mip chain layout as `encode_mips_canvas`, but from an RGBA canvas so the
/// alpha channel survives block compression (DXT5 keeps the decal silhouette).
pub fn encode_mips_canvas_rgba(
    img: &RgbaImage,
    fmt: TexFormat,
    mips: u32,
    quality: Quality,
) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    let mut cur = img.clone();
    for level in 0..mips {
        let (lw, lh) = cur.dimensions();
        let padded;
        let enc: &RgbaImage = if lw >= 4 && lh >= 4 {
            &cur
        } else {
            padded = image::imageops::resize(&cur, lw.max(4), lh.max(4), FilterType::Nearest);
            &padded
        };
        out.extend_from_slice(&encode_level_canvas_rgba(enc, fmt, quality)?);
        if level + 1 < mips {
            let nw = (lw / 2).max(1);
            let nh = (lh / 2).max(1);
            cur = image::imageops::resize(&cur, nw, nh, FilterType::CatmullRom);
        }
    }
    Ok(out)
}

/// Number of bytes a full mip chain of `fmt` occupies for a `w`x`h` texture.
pub fn encoded_mip_bytes(fmt: TexFormat, w: u32, h: u32, mips: u32) -> Option<usize> {
    let block = |w: u32, h: u32| -> Option<usize> {
        let bw = w.div_ceil(4) as usize;
        let bh = h.div_ceil(4) as usize;
        match fmt {
            TexFormat::Rgba32 => Some(w as usize * h as usize * 4),
            TexFormat::Dxt1 | TexFormat::Dxt1Crunched => Some(bw * bh * 8),
            TexFormat::Dxt5 | TexFormat::Dxt5Crunched | TexFormat::Bc7 => Some(bw * bh * 16),
            _ => None,
        }
    };
    let mut total = 0usize;
    let (mut lw, mut lh) = (w, h);
    for _ in 0..mips {
        let bw = lw.max(4).div_ceil(4) as usize;
        let bh = lh.max(4).div_ceil(4) as usize;
        let sz = match fmt {
            TexFormat::Rgba32 => bw * 4 * bh * 4 * 4,
            _ => block(lw.max(4), lh.max(4))?,
        };
        total += sz;
        lw = (lw / 2).max(1);
        lh = (lh / 2).max(1);
    }
    Some(total)
}
