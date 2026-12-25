use std::fmt;

const FLAG_BLOCKS_INFO_AT_END: u32 = 0x80;
const FLAG_BLOCK_INFO_PADDING: u32 = 0x200;
const COMPRESSION_NONE: u32 = 0;
const COMPRESSION_LZ4: u32 = 2;
const COMPRESSION_LZ4HC: u32 = 3;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FsError {
    Format(String),
    Unsupported(String),
}

impl fmt::Display for FsError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            FsError::Format(m) => write!(f, "unityfs format error: {m}"),
            FsError::Unsupported(m) => write!(f, "unityfs unsupported: {m}"),
        }
    }
}

impl std::error::Error for FsError {}

pub type FsResult<T> = std::result::Result<T, FsError>;

#[derive(Debug, Clone)]
pub struct FsBlock {
    pub uncompressed_size: u32,
    pub flags: u16,
    pub compressed: Vec<u8>,
}

#[derive(Debug, Clone)]
pub struct FsEntry {
    pub offset: u64,
    pub size: u64,
    pub flags: u32,
    pub path: String,
}

#[derive(Debug, Clone)]
pub struct UnityFs {
    pub version: u32,
    pub unity_version: String,
    pub unity_revision: String,
    pub flags: u32,
    pub blocks: Vec<FsBlock>,
    pub entries: Vec<FsEntry>,
}

struct Cursor<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> Cursor<'a> {
    fn new(data: &'a [u8]) -> Self {
        Self { data, pos: 0 }
    }

    fn take(&mut self, n: usize) -> FsResult<&'a [u8]> {
        let end = self
            .pos
            .checked_add(n)
            .ok_or_else(|| FsError::Format("offset overflow".into()))?;
        if end > self.data.len() {
            return Err(FsError::Format(format!(
                "truncated data: need {n} bytes at {}, have {}",
                self.pos,
                self.data.len()
            )));
        }
        let slice = &self.data[self.pos..end];
        self.pos = end;
        Ok(slice)
    }

    fn u16_be(&mut self) -> FsResult<u16> {
        Ok(u16::from_be_bytes(self.take(2)?.try_into().unwrap()))
    }

    fn u32_be(&mut self) -> FsResult<u32> {
        Ok(u32::from_be_bytes(self.take(4)?.try_into().unwrap()))
    }

    fn i32_be(&mut self) -> FsResult<i32> {
        Ok(i32::from_be_bytes(self.take(4)?.try_into().unwrap()))
    }

    fn i64_be(&mut self) -> FsResult<i64> {
        Ok(i64::from_be_bytes(self.take(8)?.try_into().unwrap()))
    }

    fn cstr(&mut self) -> FsResult<String> {
        let rest = &self.data[self.pos..];
        let Some(end) = rest.iter().position(|b| *b == 0) else {
            return Err(FsError::Format("unterminated string".into()));
        };
        let text = String::from_utf8_lossy(&rest[..end]).into_owned();
        self.pos += end + 1;
        Ok(text)
    }
}

fn align16(pos: usize) -> usize {
    (pos + 15) & !15
}

fn lz4_block_decompress(input: &[u8], expected: usize) -> FsResult<Vec<u8>> {
    let mut out = vec![0u8; expected];
    let written = lz4_flex::block::decompress_into(input, &mut out)
        .map_err(|e| FsError::Format(format!("lz4 block decode failed: {e}")))?;
    if written != expected {
        return Err(FsError::Format(format!(
            "lz4 block decoded {written} bytes, expected {expected}"
        )));
    }
    Ok(out)
}

fn decompress_chunk(kind: u32, input: &[u8], expected: usize) -> FsResult<Vec<u8>> {
    match kind {
        COMPRESSION_NONE => {
            if input.len() != expected {
                return Err(FsError::Format(format!(
                    "raw chunk is {} bytes, expected {expected}",
                    input.len()
                )));
            }
            Ok(input.to_vec())
        }
        COMPRESSION_LZ4 | COMPRESSION_LZ4HC => lz4_block_decompress(input, expected),
        other => Err(FsError::Unsupported(format!(
            "compression kind {other}"
        ))),
    }
}

fn compress_chunk(kind: u32, input: &[u8]) -> FsResult<Vec<u8>> {
    match kind {
        COMPRESSION_NONE => Ok(input.to_vec()),
        COMPRESSION_LZ4 | COMPRESSION_LZ4HC => Ok(lz4_flex::block::compress(input)),
        other => Err(FsError::Unsupported(format!(
            "compression kind {other}"
        ))),
    }
}

impl UnityFs {
    pub fn parse(bytes: &[u8]) -> FsResult<Self> {
        let mut c = Cursor::new(bytes);
        let signature = c.cstr()?;
        if signature != "UnityFS" {
            return Err(FsError::Format(format!(
                "unexpected signature {signature:?}"
            )));
        }
        let version = c.u32_be()?;
        if version < 7 {
            return Err(FsError::Unsupported(format!(
                "UnityFS version {version} (< 7)"
            )));
        }
        let unity_version = c.cstr()?;
        let unity_revision = c.cstr()?;
        let declared_size = c.i64_be()?;
        if declared_size < 0 || declared_size as usize > bytes.len() {
            return Err(FsError::Format(format!(
                "declared bundle size {declared_size} exceeds input {}",
                bytes.len()
            )));
        }
        let compressed_info_size = c.u32_be()? as usize;
        let uncompressed_info_size = c.u32_be()? as usize;
        let flags = c.u32_be()?;
        if flags & FLAG_BLOCKS_INFO_AT_END != 0 {
            return Err(FsError::Unsupported(
                "blocks info stored at end of bundle".into(),
            ));
        }
        let info_start = align16(c.pos);
        let info_end = info_start
            .checked_add(compressed_info_size)
            .ok_or_else(|| FsError::Format("blocks info range overflow".into()))?;
        if info_end > bytes.len() {
            return Err(FsError::Format("blocks info exceeds input".into()));
        }
        let info_raw = &bytes[info_start..info_end];
        let mut data_start = info_end;
        if flags & FLAG_BLOCK_INFO_PADDING != 0 {
            data_start = align16(data_start);
        }
        let info_bytes = decompress_chunk(flags & 0x3f, info_raw, uncompressed_info_size)?;
        let mut ic = Cursor::new(&info_bytes);
        let _hash = ic.take(16)?;
        let block_count = ic.i32_be()?;
        if block_count < 0 || block_count > 1_000_000 {
            return Err(FsError::Format(format!(
                "invalid block count {block_count}"
            )));
        }
        let mut table = Vec::with_capacity(block_count as usize);
        for _ in 0..block_count {
            let uncompressed = ic.u32_be()?;
            let compressed = ic.u32_be()?;
            let bflags = ic.u16_be()?;
            table.push((uncompressed, compressed, bflags));
        }
        let node_count = ic.i32_be()?;
        if node_count < 0 || node_count > 1_000_000 {
            return Err(FsError::Format(format!(
                "invalid node count {node_count}"
            )));
        }
        let mut entries = Vec::with_capacity(node_count as usize);
        for _ in 0..node_count {
            let offset = ic.i64_be()?;
            let size = ic.i64_be()?;
            let eflags = ic.u32_be()?;
            let path = ic.cstr()?;
            if offset < 0 || size < 0 {
                return Err(FsError::Format("negative node range".into()));
            }
            entries.push(FsEntry {
                offset: offset as u64,
                size: size as u64,
                flags: eflags,
                path,
            });
        }
        let mut blocks = Vec::with_capacity(table.len());
        let mut off = data_start;
        for (uncompressed, compressed, bflags) in table {
            let end = off
                .checked_add(compressed as usize)
                .ok_or_else(|| FsError::Format("block range overflow".into()))?;
            if end > bytes.len() {
                return Err(FsError::Format(format!(
                    "block data ends at {end}, beyond input {}",
                    bytes.len()
                )));
            }
            blocks.push(FsBlock {
                uncompressed_size: uncompressed,
                flags: bflags,
                compressed: bytes[off..end].to_vec(),
            });
            off = end;
        }
        Ok(Self {
            version,
            unity_version,
            unity_revision,
            flags,
            blocks,
            entries,
        })
    }

    pub fn stream_len(&self) -> u64 {
        self.blocks
            .iter()
            .map(|b| u64::from(b.uncompressed_size))
            .sum()
    }

    pub fn decompress_block(block: &FsBlock) -> FsResult<Vec<u8>> {
        decompress_chunk(
            u32::from(block.flags & 0x3f),
            &block.compressed,
            block.uncompressed_size as usize,
        )
    }

    pub fn uncompressed_stream(&self) -> FsResult<Vec<u8>> {
        let total = self.stream_len();
        let total = usize::try_from(total)
            .map_err(|_| FsError::Format("stream too large".into()))?;
        let mut out = Vec::with_capacity(total);
        for block in &self.blocks {
            out.extend_from_slice(&Self::decompress_block(block)?);
        }
        Ok(out)
    }

    pub fn entry(&self, path_suffix: &str) -> Option<&FsEntry> {
        self.entries
            .iter()
            .find(|e| e.path.ends_with(path_suffix))
    }

    /// Rebuilds the container around `stream`, keeping the original block
    /// segmentation, block flags, entries and header flags.
    pub fn pack(&self, stream: &[u8]) -> FsResult<Vec<u8>> {
        let mut blocks: Vec<(u32, u16, Vec<u8>)> = Vec::with_capacity(self.blocks.len());
        let mut pos = 0usize;
        for block in &self.blocks {
            let end = pos
                .checked_add(block.uncompressed_size as usize)
                .ok_or_else(|| FsError::Format("block offset overflow".into()))?;
            if end > stream.len() {
                return Err(FsError::Format(format!(
                    "stream is {} bytes, block needs up to {end}",
                    stream.len()
                )));
            }
            let chunk = &stream[pos..end];
            let compressed = compress_chunk(u32::from(block.flags & 0x3f), chunk)?;
            let compressed_len = u32::try_from(compressed.len())
                .map_err(|_| FsError::Format("compressed block too large".into()))?;
            if compressed_len == 0 || compressed_len > block.uncompressed_size.max(1) * 2 + 4096 {
                return Err(FsError::Format("compressed block size implausible".into()));
            }
            blocks.push((block.uncompressed_size, block.flags, compressed));
            pos = end;
        }
        if pos != stream.len() {
            return Err(FsError::Format(format!(
                "stream is {} bytes, block layout covers {pos}",
                stream.len()
            )));
        }
        self.serialize_blocks(&blocks)
    }

    /// Replaces `stream[stream_off..stream_off + data.len()]` by recompressing
    /// only the blocks the range touches; every other block keeps its original
    /// compressed bytes. Call [`Self::pack_current`] afterwards to emit the file.
    pub fn patch_stream_range(&mut self, stream_off: u64, data: &[u8]) -> FsResult<()> {
        let start = usize::try_from(stream_off)
            .map_err(|_| FsError::Format("stream offset overflow".into()))?;
        let end = start
            .checked_add(data.len())
            .ok_or_else(|| FsError::Format("stream offset overflow".into()))?;
        if end as u64 > self.stream_len() {
            return Err(FsError::Format(format!(
                "patch range {start}..{end} exceeds stream {}",
                self.stream_len()
            )));
        }
        let mut pos = 0usize;
        for block in self.blocks.iter_mut() {
            let bus = block.uncompressed_size as usize;
            let bend = pos + bus;
            if bend > start && pos < end {
                let mut raw = Self::decompress_block(block)?;
                let a = start.max(pos) - pos;
                let b = end.min(bend) - pos;
                let src = start.max(pos) - start;
                raw[a..b].copy_from_slice(&data[src..src + (b - a)]);
                let compressed = compress_chunk(u32::from(block.flags & 0x3f), &raw)?;
                let compressed_len = u32::try_from(compressed.len())
                    .map_err(|_| FsError::Format("compressed block too large".into()))?;
                if compressed_len == 0
                    || compressed_len > block.uncompressed_size.max(1) * 2 + 4096
                {
                    return Err(FsError::Format("compressed block size implausible".into()));
                }
                block.compressed = compressed;
            }
            pos = bend;
            if pos >= end {
                break;
            }
        }
        Ok(())
    }

    /// Re-chunks a changed uncompressed stream (128 KiB blocks, LZ4) and
    /// serializes the container with the current `entries` table.
    pub fn repack_stream(&self, stream: &[u8]) -> FsResult<Vec<u8>> {
        const CHUNK: usize = 0x20000;
        let mut blocks: Vec<(u32, u16, Vec<u8>)> = Vec::new();
        for chunk in stream.chunks(CHUNK) {
            let compressed = compress_chunk(3, chunk)?;
            if compressed.len() < chunk.len() {
                blocks.push((chunk.len() as u32, 3u16, compressed));
            } else {
                blocks.push((chunk.len() as u32, 0u16, chunk.to_vec()));
            }
        }
        self.serialize_blocks(&blocks)
    }

    /// Serializes the container from the blocks currently held in memory,
    /// without recompressing anything.
    pub fn pack_current(&self) -> FsResult<Vec<u8>> {
        let blocks: Vec<(u32, u16, Vec<u8>)> = self
            .blocks
            .iter()
            .map(|b| (b.uncompressed_size, b.flags, b.compressed.clone()))
            .collect();
        self.serialize_blocks(&blocks)
    }

    fn serialize_blocks(&self, blocks: &[(u32, u16, Vec<u8>)]) -> FsResult<Vec<u8>> {
        let mut info = Vec::new();
        info.extend_from_slice(&[0u8; 16]);
        let block_count = i32::try_from(blocks.len())
            .map_err(|_| FsError::Format("too many blocks".into()))?;
        info.extend_from_slice(&block_count.to_be_bytes());
        for (uncompressed, bflags, compressed) in blocks {
            info.extend_from_slice(&uncompressed.to_be_bytes());
            info.extend_from_slice(&(compressed.len() as u32).to_be_bytes());
            info.extend_from_slice(&bflags.to_be_bytes());
        }
        let node_count = i32::try_from(self.entries.len())
            .map_err(|_| FsError::Format("too many entries".into()))?;
        info.extend_from_slice(&node_count.to_be_bytes());
        for entry in &self.entries {
            info.extend_from_slice(&entry.offset.to_be_bytes());
            info.extend_from_slice(&entry.size.to_be_bytes());
            info.extend_from_slice(&entry.flags.to_be_bytes());
            info.extend_from_slice(entry.path.as_bytes());
            info.push(0);
        }
        let info_raw = compress_chunk(self.flags & 0x3f, &info)?;
        let mut out = Vec::new();
        out.extend_from_slice(b"UnityFS\0");
        out.extend_from_slice(&self.version.to_be_bytes());
        out.extend_from_slice(self.unity_version.as_bytes());
        out.push(0);
        out.extend_from_slice(self.unity_revision.as_bytes());
        out.push(0);
        let size_pos = out.len();
        out.extend_from_slice(&0u64.to_be_bytes());
        out.extend_from_slice(&(info_raw.len() as u32).to_be_bytes());
        out.extend_from_slice(&(info.len() as u32).to_be_bytes());
        out.extend_from_slice(&self.flags.to_be_bytes());
        while out.len() % 16 != 0 {
            out.push(0);
        }
        out.extend_from_slice(&info_raw);
        if self.flags & FLAG_BLOCK_INFO_PADDING != 0 {
            while out.len() % 16 != 0 {
                out.push(0);
            }
        }
        for (_, _, compressed) in blocks {
            out.extend_from_slice(compressed);
        }
        let total = out.len() as u64;
        out[size_pos..size_pos + 8].copy_from_slice(&total.to_be_bytes());
        Ok(out)
    }
}
