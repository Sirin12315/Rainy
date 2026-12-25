use image::RgbaImage;
use serde_json::Value;

pub const SRC: u32 = 512;
pub const ATLAS: u32 = 1024;
const PAD: i32 = 2;
const BITS: u32 = 10;
const QMAX: f32 = 1023.0;

#[derive(Debug, Clone)]
pub struct RawUv {
    pub uv_off: usize,
    pub num_items: u32,
    pub range: f32,
    pub start: f32,
    pub bit_size: u32,
    pub dlen: usize,
    pub orig_blob: Vec<u8>,
    pub uv: Vec<[f32; 2]>,
}

#[derive(Debug, Clone)]
pub struct SplitMesh {
    pub pid: i64,
    /// `m_UV`（PackedFloatVector）在网格包未压缩流中的起始偏移
    pub stream_off: u64,
    pub orig_range: f32,
    pub orig_start: f32,
    pub orig_blob: Vec<u8>,
    pub new_blob: Vec<u8>,
}

#[derive(Debug, Clone)]
pub struct SplitPlan {
    pub mesh_cab: String,
    pub mesh_bundle: String,
    pub orig_w: u32,
    pub orig_h: u32,
    pub orig_mips: u32,
    pub orig_size: u64,
    pub meshes: Vec<SplitMesh>,
    pub copies: Vec<CopyOp>,
}

#[derive(Debug, Clone)]
pub struct PlanMesh {
    pub uv: Vec<[f32; 2]>,
    pub tris: Vec<[u32; 3]>,
}

#[derive(Debug, Clone, Copy)]
pub struct CopyOp {
    pub dx: i32,
    pub dy: i32,
    pub sx: i32,
    pub sy: i32,
    pub w: i32,
    pub h: i32,
}

pub struct SplitOut {
    pub new_uv: Vec<Vec<[f32; 2]>>,
    pub new_blobs: Vec<Vec<u8>>,
    pub copies: Vec<CopyOp>,
}

fn unpack_bits(data: &[u8], count: usize, bits: u32) -> Vec<u32> {
    let mut out = Vec::with_capacity(count);
    for i in 0..count {
        let bitpos = i * bits as usize;
        let mut v: u32 = 0;
        for b in 0..bits as usize {
            let sp = bitpos + b;
            let byte = data.get(sp >> 3).copied().unwrap_or(0);
            v |= (((byte >> (sp & 7)) & 1) as u32) << b;
        }
        out.push(v);
    }
    out
}

fn pack_bits(vals: &[u32], bits: u32) -> Vec<u8> {
    let total_bits = vals.len() * bits as usize;
    let mut out = vec![0u8; total_bits.div_ceil(8)];
    for (i, &v) in vals.iter().enumerate() {
        let bitpos = i * bits as usize;
        for b in 0..bits as usize {
            if (v >> b) & 1 != 0 {
                let sp = bitpos + b;
                out[sp >> 3] |= 1 << (sp & 7);
            }
        }
    }
    out
}

pub fn decode_floats(data: &[u8], num_items: usize, range: f32, start: f32, bits: u32) -> Vec<f32> {
    let maximum = (u32::MAX >> (32 - bits)) as f32;
    let denom = (1.0f32 / range) * maximum;
    unpack_bits(data, num_items, bits)
        .into_iter()
        .map(|v| v as f32 / denom + start)
        .collect()
}

/// 在 Mesh 对象原始字节里定位 `m_CompressedMesh.m_UV`（PackedFloatVector），返回偏移、原始 blob 和解码后的 UV。
pub fn parse_raw_uv(raw: &[u8], tt: &Value) -> Option<RawUv> {
    let num_items = tt.get("m_NumItems")?.as_u64()? as u32;
    let range = tt.get("m_Range")?.as_f64()? as f32;
    let start = tt.get("m_Start")?.as_f64()? as f32;
    let bit_size = tt.get("m_BitSize")?.as_u64()? as u32;
    if num_items == 0 || bit_size == 0 || bit_size > 16 {
        return None;
    }
    let dlen = ((num_items as usize) * (bit_size as usize)).div_ceil(8);
    if raw.len() < 16 + dlen {
        return None;
    }
    let prefix: Vec<u8> = tt
        .get("m_Data")
        .and_then(|v| v.as_array())
        .map(|a| a.iter().filter_map(|x| x.as_u64().map(|u| u as u8)).collect())
        .unwrap_or_default();
    let plen = prefix.len().min(dlen);
    let rb = range.to_bits();
    let sb = start.to_bits();
    let mut found = None;
    let max_off = raw.len() - 16 - dlen;
    for off in 0..=max_off {
        if u32::from_le_bytes(raw[off..off + 4].try_into().ok()?) != num_items {
            continue;
        }
        if u32::from_le_bytes(raw[off + 4..off + 8].try_into().ok()?) != rb {
            continue;
        }
        if u32::from_le_bytes(raw[off + 8..off + 12].try_into().ok()?) != sb {
            continue;
        }
        if u32::from_le_bytes(raw[off + 12..off + 16].try_into().ok()?) as usize != dlen {
            continue;
        }
        let data_off = off + 16;
        if plen > 0 && raw[data_off..data_off + plen] != prefix[..plen] {
            continue;
        }
        let bs_pos = (data_off + dlen + 3) & !3;
        if bs_pos >= raw.len() || raw[bs_pos] != bit_size as u8 {
            continue;
        }
        found = Some(off);
        break;
    }
    let uv_off = found?;
    let data = &raw[uv_off + 16..uv_off + 16 + dlen];
    let floats = decode_floats(data, num_items as usize, range, start, bit_size);
    if floats.len() % 2 != 0 {
        return None;
    }
    let uv: Vec<[f32; 2]> = floats.chunks_exact(2).map(|c| [c[0], c[1]]).collect();
    let orig_blob = raw[uv_off..uv_off + 16 + dlen].to_vec();
    Some(RawUv { uv_off, num_items, range, start, bit_size, dlen, orig_blob, uv })
}

fn uf_find(parent: &mut [u32], mut x: u32) -> u32 {
    let mut r = x;
    while parent[r as usize] != r {
        r = parent[r as usize];
    }
    while parent[x as usize] != r {
        let n = parent[x as usize];
        parent[x as usize] = r;
        x = n;
    }
    r
}

fn uf_union(parent: &mut [u32], a: u32, b: u32) {
    let ra = uf_find(parent, a);
    let rb = uf_find(parent, b);
    if ra == rb {
        return;
    }
    if ra < rb {
        parent[rb as usize] = ra;
    } else {
        parent[ra as usize] = rb;
    }
}

fn raster_tri(uv: [[f32; 2]; 3], out: &mut Vec<u32>) {
    let mw = f64::from(SRC);
    let mh = f64::from(SRC);
    let (u0, v0) = (f64::from(uv[0][0]), f64::from(uv[0][1]));
    let (u1, v1) = (f64::from(uv[1][0]), f64::from(uv[1][1]));
    let (u2, v2) = (f64::from(uv[2][0]), f64::from(uv[2][1]));
    let bu = u0.min(u1).min(u2).floor();
    let bv = v0.min(v1).min(v2).floor();
    let ax = (u0 - bu) * mw;
    let ay = (1.0 - (v0 - bv)) * mh;
    let bx = (u1 - bu) * mw;
    let by = (1.0 - (v1 - bv)) * mh;
    let cx = (u2 - bu) * mw;
    let cy = (1.0 - (v2 - bv)) * mh;
    let area = (bx - ax) * (cy - ay) - (cx - ax) * (by - ay);
    if area.abs() <= 1e-9 {
        return;
    }
    let x_min = 0i32.max((ax.min(bx).min(cx) - 0.5).floor() as i32);
    let x_max = ((ax.max(bx).max(cx) - 0.5).ceil() as i32).min(SRC as i32 - 1);
    let y_min = 0i32.max((ay.min(by).min(cy) - 0.5).floor() as i32);
    let y_max = ((ay.max(by).max(cy) - 0.5).ceil() as i32).min(SRC as i32 - 1);
    if x_min > x_max || y_min > y_max {
        return;
    }
    let bui = bu as i32;
    let bvi = bv as i32;
    for y in y_min..=y_max {
        let qy = f64::from(y) + 0.5;
        for x in x_min..=x_max {
            let qx = f64::from(x) + 0.5;
            let l0 = ((bx - qx) * (cy - qy) - (cx - qx) * (by - qy)) / area;
            let l1 = ((cx - qx) * (ay - qy) - (ax - qx) * (cy - qy)) / area;
            let l2 = 1.0 - l0 - l1;
            if l0 < 0.0 || l1 < 0.0 || l2 < 0.0 {
                continue;
            }
            let tx = bui * SRC as i32 + x;
            let ty = bvi * SRC as i32 + y;
            if tx < 0 || tx >= SRC as i32 || ty < 0 || ty >= SRC as i32 {
                continue;
            }
            out.push((ty as u32) * SRC + tx as u32);
        }
    }
}

/// 把多张网格的 UV 连通分量去重：互不重叠的分量留在原贴图（缩放进 1024 图集左下象限），
/// 冲突（镜像/复制）分量搬到图集右上/左上空白区，返回新 UV、新的 10bit 压缩 blob 和贴图拷贝表。
pub fn plan_split(meshes: &[PlanMesh]) -> Option<SplitOut> {
    if meshes.is_empty() {
        return None;
    }
    let mut offsets = Vec::with_capacity(meshes.len());
    let mut total_v = 0usize;
    let mut guv: Vec<[f32; 2]> = Vec::new();
    for m in meshes {
        offsets.push(total_v);
        total_v += m.uv.len();
        guv.extend_from_slice(&m.uv);
    }
    if total_v == 0 || total_v > 2_000_000 {
        return None;
    }
    let mut parent: Vec<u32> = (0..total_v as u32).collect();
    let mut tris: Vec<[u32; 3]> = Vec::new();
    for (mi, m) in meshes.iter().enumerate() {
        let off = offsets[mi] as u32;
        let nv = m.uv.len() as u32;
        for t in &m.tris {
            if t[0] >= nv || t[1] >= nv || t[2] >= nv {
                return None;
            }
            let g = [off + t[0], off + t[1], off + t[2]];
            uf_union(&mut parent, g[0], g[1]);
            uf_union(&mut parent, g[0], g[2]);
            tris.push(g);
        }
    }
    if tris.is_empty() {
        return None;
    }
    let mut roots: Vec<u32> = Vec::with_capacity(total_v);
    for v in 0..total_v as u32 {
        roots.push(uf_find(&mut parent, v));
    }
    let mut comp_tex: Vec<Vec<u32>> = vec![Vec::new(); total_v];
    let mut comp_tris: Vec<Vec<u32>> = vec![Vec::new(); total_v];
    for (ti, t) in tris.iter().enumerate() {
        let c = roots[t[0] as usize] as usize;
        comp_tris[c].push(ti as u32);
        let uv3 = [guv[t[0] as usize], guv[t[1] as usize], guv[t[2] as usize]];
        raster_tri(uv3, &mut comp_tex[c]);
    }
    let mut comp_ids: Vec<u32> = Vec::new();
    for v in 0..total_v {
        if roots[v] == v as u32 && !comp_tris[v].is_empty() {
            comp_ids.push(v as u32);
        }
    }
    let mut comp_count = vec![0usize; total_v];
    let mut comp_bbox = vec![(0.0f32, 0.0f32, 0.0f32, 0.0f32); total_v];
    for &c in &comp_ids {
        let ci = c as usize;
        comp_tex[ci].sort_unstable();
        comp_tex[ci].dedup();
        comp_count[ci] = comp_tex[ci].len();
        let mut u0 = f32::INFINITY;
        let mut v0 = f32::INFINITY;
        let mut u1 = f32::NEG_INFINITY;
        let mut v1 = f32::NEG_INFINITY;
        for &ti in &comp_tris[ci] {
            for &g in &tris[ti as usize] {
                let p = guv[g as usize];
                u0 = u0.min(p[0]);
                v0 = v0.min(p[1]);
                u1 = u1.max(p[0]);
                v1 = v1.max(p[1]);
            }
        }
        comp_bbox[ci] = (u0, v0, u1, v1);
    }
    comp_ids.sort_by(|&a, &b| {
        comp_count[b as usize]
            .cmp(&comp_count[a as usize])
            .then(a.cmp(&b))
    });
    let mut occupied = vec![false; (SRC * SRC) as usize];
    let mut is_primary = vec![false; total_v];
    let mut reloc: Vec<u32> = Vec::new();
    for &c in &comp_ids {
        let ci = c as usize;
        let conflict = comp_tex[ci].iter().any(|&t| occupied[t as usize]);
        if conflict {
            reloc.push(c);
        } else {
            is_primary[ci] = true;
            for &t in &comp_tex[ci] {
                occupied[t as usize] = true;
            }
        }
    }
    if reloc.is_empty() {
        return None;
    }
    struct Item {
        c: u32,
        w: i32,
        h: i32,
        sx: i32,
        sy: i32,
    }
    let mut items: Vec<Item> = Vec::with_capacity(reloc.len());
    for &c in &reloc {
        let (u0, v0, u1, v1) = comp_bbox[c as usize];
        let mut sx = (u0 * SRC as f32).floor() as i32;
        sx = sx.clamp(0, SRC as i32 - 1);
        let mut sy = ((1.0 - v1) * SRC as f32).floor() as i32;
        sy = sy.clamp(0, SRC as i32 - 1);
        let mut ex = (u1 * SRC as f32).ceil() as i32;
        ex = ex.clamp(1, SRC as i32);
        let mut ey = ((1.0 - v0) * SRC as f32).ceil() as i32;
        ey = ey.clamp(1, SRC as i32);
        if ex <= sx {
            ex = (sx + 1).min(SRC as i32);
            if ex <= sx {
                sx = ex - 1;
            }
        }
        if ey <= sy {
            ey = (sy + 1).min(SRC as i32);
            if ey <= sy {
                sy = ey - 1;
            }
        }
        items.push(Item { c, w: ex - sx, h: ey - sy, sx, sy });
    }
    items.sort_by(|a, b| {
        b.h.cmp(&a.h)
            .then(b.w.cmp(&a.w))
            .then(a.c.cmp(&b.c))
    });
    const REGIONS: [(i32, i32, i32, i32); 2] = [
        (ATLAS as i32 / 2, 0, ATLAS as i32 / 2, ATLAS as i32),
        (0, 0, ATLAS as i32 / 2, ATLAS as i32 / 2),
    ];
    let mut ri = 0usize;
    let mut shelf_x = REGIONS[0].0 + PAD;
    let mut shelf_y = REGIONS[0].1 + PAD;
    let mut shelf_h = 0i32;
    let mut placed: Vec<Option<CopyOp>> = vec![None; total_v];
    let mut copies: Vec<CopyOp> = Vec::with_capacity(items.len());
    for it in &items {
        let pw = it.w + 2 * PAD;
        let ph = it.h + 2 * PAD;
        let mut ok = false;
        while ri < REGIONS.len() {
            let (rx, ry, rw, rh) = REGIONS[ri];
            if shelf_x + pw > rx + rw {
                shelf_x = rx + PAD;
                shelf_y += shelf_h + PAD;
                shelf_h = 0;
            }
            if shelf_y + ph <= ry + rh && shelf_x + pw <= rx + rw {
                let op = CopyOp {
                    dx: shelf_x + PAD,
                    dy: shelf_y + PAD,
                    sx: it.sx,
                    sy: it.sy,
                    w: it.w,
                    h: it.h,
                };
                placed[it.c as usize] = Some(op);
                copies.push(op);
                shelf_h = shelf_h.max(ph);
                shelf_x += pw;
                ok = true;
                break;
            }
            ri += 1;
            if ri < REGIONS.len() {
                shelf_x = REGIONS[ri].0 + PAD;
                shelf_y = REGIONS[ri].1 + PAD;
                shelf_h = 0;
            }
        }
        if !ok {
            return None;
        }
    }
    let mut new_uv: Vec<Vec<[f32; 2]>> = meshes
        .iter()
        .map(|m| vec![[0.0f32, 0.0f32]; m.uv.len()])
        .collect();
    let mut new_blobs: Vec<Vec<u8>> = Vec::with_capacity(meshes.len());
    for (mi, m) in meshes.iter().enumerate() {
        let mut qvals: Vec<u32> = Vec::with_capacity(m.uv.len() * 2);
        for (vi, uv) in m.uv.iter().enumerate() {
            let g = offsets[mi] + vi;
            let c = roots[g] as usize;
            let (nu, nv) = if is_primary[c] {
                (uv[0] * 0.5, uv[1] * 0.5)
            } else if let Some(cp) = placed[c] {
                let u = uv[0] * SRC as f32;
                let v = uv[1] * SRC as f32;
                (
                    (u - cp.sx as f32 + cp.dx as f32) / ATLAS as f32,
                    (512.0 + v + cp.sy as f32 - cp.dy as f32) / ATLAS as f32,
                )
            } else {
                (uv[0] * 0.5, uv[1] * 0.5)
            };
            let qu = ((nu.clamp(0.0, 1.0) * QMAX).round() as u32).min(QMAX as u32);
            let qv = ((nv.clamp(0.0, 1.0) * QMAX).round() as u32).min(QMAX as u32);
            qvals.push(qu);
            qvals.push(qv);
            new_uv[mi][vi] = [qu as f32 / QMAX, qv as f32 / QMAX];
        }
        let data = pack_bits(&qvals, BITS);
        let num_items = (m.uv.len() * 2) as u32;
        let mut blob = Vec::with_capacity(16 + data.len());
        blob.extend_from_slice(&num_items.to_le_bytes());
        blob.extend_from_slice(&1.0f32.to_le_bytes());
        blob.extend_from_slice(&0.0f32.to_le_bytes());
        blob.extend_from_slice(&(data.len() as u32).to_le_bytes());
        blob.extend_from_slice(&data);
        new_blobs.push(blob);
    }
    Some(SplitOut { new_uv, new_blobs, copies })
}

/// 生成 1024×1024 图集：左下象限放原贴图 1:1，其他区域先铺原贴图 2× 放大底，再把要搬移的分量（带 1px 边缘）拷到指定位置。
pub fn build_atlas(orig: &RgbaImage, copies: &[CopyOp]) -> RgbaImage {
    let (w, h) = orig.dimensions();
    let mut out = RgbaImage::new(ATLAS, ATLAS);
    for y in 0..ATLAS {
        let sy = ((y * h) / ATLAS).min(h.saturating_sub(1));
        for x in 0..ATLAS {
            let sx = ((x * w) / ATLAS).min(w.saturating_sub(1));
            out.put_pixel(x, y, *orig.get_pixel(sx, sy));
        }
    }
    for y in 0..h {
        for x in 0..w {
            let dy = y + SRC;
            if dy < ATLAS && x < ATLAS {
                out.put_pixel(x, dy, *orig.get_pixel(x, y));
            }
        }
    }
    for c in copies {
        for yy in (c.sy - 1)..(c.sy + c.h + 1) {
            if yy < 0 || yy >= h as i32 {
                continue;
            }
            for xx in (c.sx - 1)..(c.sx + c.w + 1) {
                if xx < 0 || xx >= w as i32 {
                    continue;
                }
                let dx = c.dx + (xx - c.sx);
                let dy = c.dy + (yy - c.sy);
                if dx < 0 || dx >= ATLAS as i32 || dy < 0 || dy >= ATLAS as i32 {
                    continue;
                }
                out.put_pixel(dx as u32, dy as u32, *orig.get_pixel(xx as u32, yy as u32));
            }
        }
    }
    out
}
