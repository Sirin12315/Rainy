use crate::unit::{CabsCache, UnitItem};
use std::collections::HashMap;
use std::path::Path;
use unity_rs_core::mesh::MeshReadLimits;
use unity_rs_core::studio::Studio;

pub struct UnitMesh {
    pub ngon: usize,
    pub ntri: usize,
    pub vertex_count: usize,
    pub w: u32,
    pub h: u32,
    pub positions: Vec<f32>,
    pub uvs: Vec<f32>,
    pub indices: Vec<u32>,
}

impl UnitMesh {
    /// Serializes the binary payload the 3D viewer consumes:
    /// `u32le vertexCount, triangleCount, uvCanvasWidth, uvCanvasHeight` followed
    /// by `f32 positions`, `f32 uvs`, `u32 indices`.
    pub fn mesh_bin(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(16 + self.positions.len() * 4 + self.uvs.len() * 4 + self.indices.len() * 4);
        out.extend_from_slice(&(self.vertex_count as u32).to_le_bytes());
        out.extend_from_slice(&(self.ntri as u32).to_le_bytes());
        out.extend_from_slice(&self.w.to_le_bytes());
        out.extend_from_slice(&self.h.to_le_bytes());
        for v in &self.positions {
            out.extend_from_slice(&v.to_le_bytes());
        }
        for v in &self.uvs {
            out.extend_from_slice(&v.to_le_bytes());
        }
        for v in &self.indices {
            out.extend_from_slice(&v.to_le_bytes());
        }
        out
    }
}

pub fn build_unit_mesh(w64: &Path, cabs: &CabsCache, item: &UnitItem) -> Result<UnitMesh, String> {
    let mut cache: HashMap<String, Option<Studio>> = HashMap::new();
    let mut positions: Vec<f32> = Vec::new();
    let mut uvs: Vec<f32> = Vec::new();
    let mut indices: Vec<u32> = Vec::new();
    let mut off: u32 = 0;
    let mut used = 0usize;
    for p in &item.pdata {
        let Some((cab, pid)) = p.mesh.as_ref() else { continue };
        let cab_l = cab.to_ascii_lowercase();
        if !cache.contains_key(&cab_l) {
            let opened = match cabs.cabs.get(&cab_l) {
                Some(bn) => {
                    let path = w64.join(bn);
                    if path.is_file() {
                        crate::unity::open_studio(&path).ok()
                    } else {
                        None
                    }
                }
                None => None,
            };
            cache.insert(cab_l.clone(), opened);
        }
        let Some(Some(studio)) = cache.get(&cab_l) else { continue };
        let mut found = None;
        for o in studio.objects() {
            if o.class_id() == 43 && o.path_id() == *pid {
                found = Some(o);
                break;
            }
        }
        let Some(o) = found else { continue };
        let geo = match o.read_mesh(MeshReadLimits::default()) {
            Ok(g) => g,
            Err(_) => continue,
        };
        let mesh = &geo.mesh;
        if mesh.vertices.is_empty() {
            continue;
        }
        let Some(uv0) = mesh.uv0.as_ref() else { continue };
        if uv0.is_empty() {
            continue;
        }
        let mut part_idx: Vec<u32> = Vec::new();
        for sm in &mesh.sub_meshes {
            part_idx.extend_from_slice(&sm.indices);
        }
        if part_idx.is_empty() || part_idx.len() % 3 != 0 {
            continue;
        }
        let m: [f64; 16] = if p.m.len() == 16 {
            let mut arr = [0.0f64; 16];
            for (i, v) in p.m.iter().enumerate() {
                arr[i] = *v;
            }
            arr
        } else {
            [1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0]
        };
        let nv = mesh.vertices.len();
        for v in &mesh.vertices {
            let (x, y, z) = (f64::from(v[0]), f64::from(v[1]), f64::from(v[2]));
            let wx = -(x * m[0] + y * m[1] + z * m[2] + m[3]);
            let wy = x * m[4] + y * m[5] + z * m[6] + m[7];
            let wz = x * m[8] + y * m[9] + z * m[10] + m[11];
            positions.push(wx as f32);
            positions.push(wy as f32);
            positions.push(wz as f32);
        }
        for i in 0..nv {
            let uv = uv0.get(i).copied().unwrap_or([0.0, 0.0]);
            uvs.push(uv[0]);
            uvs.push(uv[1]);
        }
        for t in part_idx {
            indices.push(t.wrapping_add(off));
        }
        off = off.wrapping_add(nv as u32);
        used += 1;
    }
    if used == 0 {
        return Err("该单位没有可用的网格数据（可能索引过期，试试强制重扫）".into());
    }
    Ok(UnitMesh {
        ngon: used,
        ntri: indices.len() / 3,
        vertex_count: positions.len() / 3,
        w: item.w,
        h: item.h,
        positions,
        uvs,
        indices,
    })
}
