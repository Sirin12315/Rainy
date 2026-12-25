use crate::unit::{fmt_name, is_writable_fmt, BundleSet, CabHandle, UnitItem};
use crate::uvsplit::{self, PlanMesh, SplitMesh, SplitPlan};
use serde::Serialize;
use serde_json::Value;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::io::Cursor;
use std::path::Path;
use std::rc::Rc;
use std::sync::Arc;
use unity_rs_core::animation_clip::{AnimationClip, AnimationClipReadLimits};
use unity_rs_core::animator_controller::{AnimatorControllerReadLimits, AnimatorController};
use unity_rs_core::material::MaterialReadLimits;
use unity_rs_core::mesh::MeshReadLimits;
use unity_rs_core::studio::Studio;
use unity_rs_core::texture::TextureReadLimits;

/// 装备贴图写入支持的最大边长：不超过它的定长块贴图按原尺寸预览与写回，超过的只做 1024 预览。
pub const MAX_EQUIP_WRITE_SIDE: u32 = 2048;

#[derive(Debug, Clone, Serialize)]
pub struct NodeOut {
    pub n: String,
    pub p: i32,
    pub t: [f32; 3],
    pub r: [f32; 4],
    pub s: [f32; 3],
}

#[derive(Debug, Clone, Serialize)]
pub struct PartOut {
    pub node: usize,
    pub tex: i32,
    pub mat: String,
    pub glass: bool,
    pub alpha: bool,
    pub skin: bool,
    pub bones: usize,
    pub v: usize,
    pub t: usize,
}

#[derive(Debug, Clone, Serialize)]
pub struct TexOut {
    pub name: String,
    pub w: u32,
    pub h: u32,
}

#[derive(Debug, Clone, Serialize)]
pub struct TrackOut {
    pub node: i32,
    pub a: u8,
    pub v: Vec<f32>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ClipOut {
    pub name: String,
    pub dur: f32,
    pub frames: u32,
    pub tracks: Vec<TrackOut>,
}

#[derive(Debug, Clone, Serialize)]
pub struct StateOut {
    pub name: String,
    pub clip: i32,
    pub lp: bool,
    pub sp: f32,
}

#[derive(Debug, Clone, Serialize)]
pub struct TransOut {
    pub from: usize,
    pub to: usize,
    pub dur: f32,
}

#[derive(Debug, Clone, Serialize)]
pub struct LayerOut {
    pub default: usize,
    pub states: Vec<StateOut>,
    pub trans: Vec<TransOut>,
}

#[derive(Debug, Clone, Serialize)]
pub struct AnimOut {
    pub name: String,
    pub layers: Vec<LayerOut>,
    pub clips: Vec<ClipOut>,
}

#[derive(Debug, Clone, Serialize)]
pub struct SceneModel {
    pub nodes: Vec<NodeOut>,
    pub parts: Vec<PartOut>,
    pub textures: Vec<TexOut>,
    pub anim: Option<AnimOut>,
}

pub struct BuiltScene {
    pub model: SceneModel,
    pub mesh_bin: Vec<u8>,
    pub extra_pngs: Vec<Vec<u8>>,
    pub vertex_count: usize,
    pub triangle_count: usize,
}

fn jpptr(v: Option<&Value>) -> (i32, i64) {
    let Some(v) = v else { return (0, 0) };
    let fid = v.get("m_FileID").map(j_i64).unwrap_or(0) as i32;
    let pid = v.get("m_PathID").map(j_i64).unwrap_or(0);
    (fid, pid)
}

fn j_i64(v: &Value) -> i64 {
    v.as_i64()
        .or_else(|| v.as_u64().map(|u| u as i64))
        .or_else(|| v.as_f64().map(|f| f as i64))
        .unwrap_or(0)
}

fn j_f32(v: Option<&Value>, key: &str, def: f32) -> f32 {
    v.and_then(|x| x.get(key)).and_then(|x| x.as_f64()).map(|x| x as f32).unwrap_or(def)
}

fn j_bool(v: Option<&Value>, def: bool) -> bool {
    match v {
        Some(Value::Bool(b)) => *b,
        Some(v) => j_i64(v) != 0,
        None => def,
    }
}

struct RawTr {
    go: i64,
    father: i64,
    pos: [f32; 3],
    rot: [f32; 4],
    scale: [f32; 3],
}

#[derive(Clone)]
struct NodeInfo {
    name: String,
    path: String,
    go: i64,
    comps: Vec<i64>,
}

struct SkinGeom {
    bind: Vec<[f32; 16]>,
    indices: Vec<u32>,
    weights: Vec<f32>,
}

struct PartGeom {
    pos: Vec<f32>,
    uv: Vec<f32>,
    idx: Vec<u32>,
    skin: Option<SkinGeom>,
}

struct Builder {
    w64: std::path::PathBuf,
    cabs: Arc<BTreeMap<String, String>>,
    set: BundleSet,
    mat_cache: HashMap<(String, i64), Option<MatInfo>>,
    tex_cache: HashMap<(String, i64), Option<TexOut>>,
    mesh_cache: HashMap<(String, i64), Option<Rc<PartGeom>>>,
    tex_png_cache: HashMap<String, Option<Studio>>,
}

/// 材质关键信息：名字、主贴图、Unity `_MainTex_ST`（scale.xy + offset.xy）。
#[derive(Clone)]
struct MatInfo {
    name: String,
    main_tex: Option<(String, i64)>,
    st: [f32; 4],
}

impl Builder {
    fn handle(&mut self, cab: &str) -> Option<Rc<CabHandle>> {
        self.set.cab(cab)
    }

    fn read_mat(&mut self, cab: &str, pid: i64) -> Option<MatInfo> {
        let key = (cab.to_string(), pid);
        if let Some(v) = self.mat_cache.get(&key) {
            return v.clone();
        }
        let info = (|| {
            let ch = self.handle(cab)?;
            let &(fi, oi, cls) = ch.by_pid.get(&pid)?;
            if cls != 21 {
                return None;
            }
            let lf = ch.studio.collection().serialized_files().get(fi)?;
            let mat = unity_rs_core::material::read_material(&lf.file, oi, MaterialReadLimits::default()).ok()?;
            let mut main_tex = None;
            let mut st = [1.0f32, 1.0, 0.0, 0.0];
            for te in &mat.saved_properties.texture_environments {
                if te.name != "_MainTex" {
                    continue;
                }
                let t = &te.value.texture;
                if t.path_id == 0 {
                    continue;
                }
                if let Some(r) = resolve(&ch, t.file_id, t.path_id) {
                    main_tex = Some(r);
                    st = [te.value.scale[0], te.value.scale[1], te.value.offset[0], te.value.offset[1]];
                }
            }
            Some(MatInfo { name: mat.name, main_tex, st })
        })();
        self.mat_cache.insert(key, info.clone());
        info
    }

    /// 装备贴图写回游戏包所需的信息（流式切片 + 尺寸/格式/mip）。
    fn read_equip_tex(&mut self, cab: &str, pid: i64) -> Option<EquipTexOut> {
        let ch = self.handle(cab)?;
        let &(fi, oi, cls) = ch.by_pid.get(&pid)?;
        if cls != 28 {
            return None;
        }
        let tt = ch.tt_of(fi, oi)?;
        let w = tt.get("m_Width").map(j_i64).unwrap_or(0).max(0) as u32;
        let h = tt.get("m_Height").map(j_i64).unwrap_or(0).max(0) as u32;
        let fmt = tt.get("m_TextureFormat").map(j_i64).unwrap_or(0) as i32;
        let mips_raw = tt.get("m_MipCount").map(j_i64).unwrap_or(1).max(0) as u64;
        let mips = if mips_raw == 0 { 1 } else { mips_raw as u32 };
        let mut ress = String::new();
        let mut off = 0u64;
        let mut size = 0u64;
        if let Some(sd) = tt.get("m_StreamData") {
            if let Some(p) = sd.get("path").and_then(|v| v.as_str()) {
                if !p.is_empty() {
                    ress = crate::texture::basename_lower(p);
                    off = sd.get("offset").map(j_i64).unwrap_or(0).max(0) as u64;
                    size = sd.get("size").map(j_i64).unwrap_or(0).max(0) as u64;
                }
            }
        }
        let bundle = self.cabs.get(cab).cloned().unwrap_or_default();
        let enc_ok = crate::texcodec::encoded_mip_bytes(crate::texcodec::TexFormat::from_code(fmt), w, h, mips)
            .map(|n| n as u64 == size)
            .unwrap_or(false);
        let writable = is_writable_fmt(fmt)
            && enc_ok
            && size > 0
            && !bundle.is_empty()
            && w > 0
            && h > 0
            && w <= MAX_EQUIP_WRITE_SIDE
            && h <= MAX_EQUIP_WRITE_SIDE;
        Some(EquipTexOut {
            cab: cab.to_string(),
            pid,
            uid: format!("{cab}_{pid}"),
            bundle,
            ress,
            off,
            size,
            fmt,
            fmtn: fmt_name(fmt),
            mips,
            w,
            h,
            writable,
            split: false,
        })
    }

    fn read_tex_meta(&mut self, cab: &str, pid: i64) -> Option<TexOut> {
        let key = (cab.to_string(), pid);
        if let Some(v) = self.tex_cache.get(&key) {
            return v.clone();
        }
        let info = (|| {
            let ch = self.handle(cab)?;
            let &(fi, oi, cls) = ch.by_pid.get(&pid)?;
            if cls != 28 {
                return None;
            }
            let tt = ch.tt_of(fi, oi)?;
            let name = tt.get("m_Name").and_then(|v| v.as_str()).unwrap_or("").to_string();
            let w = tt.get("m_Width").and_then(|v| v.as_u64()).unwrap_or(0) as u32;
            let h = tt.get("m_Height").and_then(|v| v.as_u64()).unwrap_or(0) as u32;
            Some(TexOut { name, w, h })
        })();
        self.tex_cache.insert(key, info.clone());
        info
    }

    fn read_mesh(&mut self, cab: &str, pid: i64) -> Option<Rc<PartGeom>> {
        let key = (cab.to_string(), pid);
        if let Some(v) = self.mesh_cache.get(&key) {
            return v.clone();
        }
        let geom = (|| {
            let ch = self.handle(cab)?;
            let o = ch.object(pid)?;
            if o.class_id() != 43 {
                return None;
            }
            let geo = o.read_mesh(MeshReadLimits::default()).ok()?;
            let mesh = &geo.mesh;
            if mesh.vertices.is_empty() {
                return None;
            }
            let uv0 = mesh.uv0.as_ref()?;
            if uv0.len() < mesh.vertices.len() {
                return None;
            }
            let mut idx: Vec<u32> = Vec::new();
            for sm in &mesh.sub_meshes {
                idx.extend_from_slice(&sm.indices);
            }
            if idx.is_empty() || idx.len() % 3 != 0 {
                return None;
            }
            let mut pos = Vec::with_capacity(mesh.vertices.len() * 3);
            for v in &mesh.vertices {
                pos.push(-v[0]);
                pos.push(v[1]);
                pos.push(v[2]);
            }
            let mut uv = Vec::with_capacity(mesh.vertices.len() * 2);
            for (i, _) in mesh.vertices.iter().enumerate() {
                let p = uv0.get(i).copied().unwrap_or([0.0, 0.0]);
                uv.push(p[0]);
                uv.push(p[1]);
            }
            let nv = mesh.vertices.len();
            let skin = mesh.skin.as_ref().filter(|s| s.len() == nv).map(|s| {
                let mut indices = Vec::with_capacity(nv * 4);
                let mut weights = Vec::with_capacity(nv * 4);
                for bw in s {
                    for k in 0..4 {
                        indices.push(bw.bone_indices[k]);
                        weights.push(bw.weights[k]);
                    }
                }
                SkinGeom { bind: mesh.bind_poses.clone(), indices, weights }
            });
            Some(Rc::new(PartGeom { pos, uv, idx, skin }))
        })();
        self.mesh_cache.insert(key, geom.clone());
        geom
    }

    fn decode_tex_png(&mut self, cab: &str, pid: i64) -> Option<Vec<u8>> {
        self.decode_tex_png_cap(cab, pid, 1024)
    }

    fn decode_tex_rgba(&mut self, cab: &str, pid: i64, max_side: u32) -> Option<image::RgbaImage> {
        let bn = self.cabs.get(cab)?.clone();
        let path = self.w64.join(bn);
        if !path.is_file() {
            return None;
        }
        if !self.tex_png_cache.contains_key(cab) {
            let st = crate::unity::open_studio(&path).ok();
            self.tex_png_cache.insert(cab.to_string(), st);
        }
        let st = self.tex_png_cache.get(cab)?.as_ref()?;
        let mut target = None;
        for o in st.objects() {
            if o.class_id() == 28 && o.path_id() == pid {
                target = Some(o);
                break;
            }
        }
        let o = target?;
        let img = o.decode_texture_mip(0, TextureReadLimits::default()).ok()?;
        let (w, h) = (img.width as usize, img.height as usize);
        if w == 0 || h == 0 || img.pixels.len() < w * h * 4 {
            return None;
        }
        let mut out = vec![0u8; w * h * 4];
        for y in 0..h {
            let src_row = h - 1 - y;
            for x in 0..w {
                let si = (src_row * w + x) * 4;
                let di = (y * w + x) * 4;
                out[di..di + 4].copy_from_slice(&img.pixels[si..si + 4]);
            }
        }
        let mut rgba = image::RgbaImage::from_raw(w as u32, h as u32, out)?;
        let (mut iw, mut ih) = rgba.dimensions();
        if iw > max_side || ih > max_side {
            let scale = f64::from(max_side) / f64::from(iw.max(ih));
            iw = ((f64::from(iw) * scale).round() as u32).max(1);
            ih = ((f64::from(ih) * scale).round() as u32).max(1);
            rgba = image::imageops::resize(&rgba, iw, ih, image::imageops::FilterType::Triangle);
        }
        Some(rgba)
    }

    fn decode_tex_png_cap(&mut self, cab: &str, pid: i64, max_side: u32) -> Option<Vec<u8>> {
        let rgba = self.decode_tex_rgba(cab, pid, max_side)?;
        let mut png = Vec::new();
        image::DynamicImage::ImageRgba8(rgba)
            .write_to(&mut Cursor::new(&mut png), image::ImageFormat::Png)
            .ok()?;
        Some(png)
    }
}

fn resolve(h: &CabHandle, fid: i32, pid: i64) -> Option<(String, i64)> {
    if pid == 0 {
        return None;
    }
    if fid == 0 {
        return Some((h.cab.clone(), pid));
    }
    if fid < 1 {
        return None;
    }
    let idx = (fid - 1) as usize;
    let names = h.externals.first()?;
    let cab = names.get(idx)?;
    if cab.is_empty() {
        return None;
    }
    Some((cab.clone(), pid))
}

fn go_components(go_tt: &Value, h: &CabHandle) -> Vec<i64> {
    let mut out = Vec::new();
    let Some(comps) = go_tt.get("m_Component").and_then(|v| v.as_array()) else {
        return out;
    };
    for c in comps {
        let p = c
            .get("component")
            .filter(|v| v.is_object())
            .or_else(|| c.get("m_Component").filter(|v| v.is_object()))
            .unwrap_or(c);
        let (f, pid) = jpptr(Some(p));
        if pid == 0 {
            continue;
        }
        if let Some((cab, rpid)) = resolve(h, f, pid) {
            if cab == h.cab {
                out.push(rpid);
            }
        }
    }
    out
}

pub fn build_scene(
    w64: &Path,
    cabs: &Arc<BTreeMap<String, String>>,
    item: &UnitItem,
) -> Result<BuiltScene, String> {
    let path = w64.join(&item.bundle);
    let h0 = Rc::new(CabHandle::open_path(&path, None).ok_or_else(|| "unit bundle open failed".to_string())?);
    let main_cab = h0.cab.clone();
    let mut b = Builder {
        w64: w64.to_path_buf(),
        cabs: cabs.clone(),
        set: BundleSet::new(w64, cabs.clone()),
        mat_cache: HashMap::new(),
        tex_cache: HashMap::new(),
        mesh_cache: HashMap::new(),
        tex_png_cache: HashMap::new(),
    };
    b.set.handles.insert(main_cab.clone(), Some(h0.clone()));

    // prefab root from AssetBundle container
    let mut cont: Vec<(String, i64)> = Vec::new();
    {
        let mut list = Vec::new();
        for o in h0.studio.objects() {
            if o.class_id() == 142 {
                list.push((o.file_index(), o.object_index()));
            }
        }
        for (fi, oi) in list {
            let Some(obj) = h0.studio.object_by_index(fi, oi) else { continue };
            if let Ok(meta) = obj.read_asset_bundle(unity_rs_core::serialized::ContainerMetadataReadLimits::default()) {
                cont = meta.container.iter().map(|c| (c.key.clone(), c.asset.path_id)).collect();
                break;
            }
        }
    }
    let root_pid = match crate::unit::pick_container_root(&cont, |pid| h0.class_of(pid)) {
        Some((_, pid)) if h0.class_of(pid) == Some(1) => pid,
        _ => return Err("prefab root missing".into()),
    };

    // read transforms + game objects from main serialized file
    let files = h0.studio.collection().serialized_files();
    let lf0 = files.first().ok_or_else(|| "no serialized file".to_string())?;
    let mut trs: HashMap<i64, RawTr> = HashMap::new();
    let mut go_data: HashMap<i64, (String, bool)> = HashMap::new();
    let mut go_comps: HashMap<i64, Vec<i64>> = HashMap::new();
    let mut tr_list: Vec<i64> = Vec::new();
    let objs: Vec<(i64, i32)> = lf0.file.objects.iter().map(|o| (o.path_id, o.class_id)).collect();
    let mut tr_raw: Vec<(i64, usize)> = Vec::new();
    let mut go_raw: Vec<(i64, usize)> = Vec::new();
    for (oi, (pid, cls)) in objs.iter().enumerate() {
        if *cls == 4 {
            tr_raw.push((*pid, oi));
        } else if *cls == 1 {
            go_raw.push((*pid, oi));
        }
    }
    for (pid, oi) in tr_raw {
        let Some(t) = h0.tt_of(0, oi) else { continue };
        let (_, gpid) = jpptr(t.get("m_GameObject"));
        let (ff, fp) = jpptr(t.get("m_Father"));
        let father = if fp == 0 {
            0
        } else {
            match resolve(&h0, ff, fp) {
                Some((c, p)) if c == main_cab => p,
                _ => 0,
            }
        };
        let p = t.get("m_LocalPosition");
        let q = t.get("m_LocalRotation");
        let s = t.get("m_LocalScale");
        trs.insert(
            pid,
            RawTr {
                go: gpid,
                father,
                pos: [j_f32(p, "x", 0.0), j_f32(p, "y", 0.0), j_f32(p, "z", 0.0)],
                rot: [
                    j_f32(q, "x", 0.0),
                    j_f32(q, "y", 0.0),
                    j_f32(q, "z", 0.0),
                    q.and_then(|v| v.get("w")).and_then(|v| v.as_f64()).map(|v| v as f32).unwrap_or(1.0),
                ],
                scale: [j_f32(s, "x", 1.0), j_f32(s, "y", 1.0), j_f32(s, "z", 1.0)],
            },
        );
        tr_list.push(pid);
    }
    for (pid, oi) in go_raw {
        let Some(g) = h0.tt_of(0, oi) else { continue };
        let name = g.get("m_Name").and_then(|v| v.as_str()).unwrap_or("").to_string();
        let active = match g.get("m_IsActive") {
            Some(Value::Bool(v)) => *v,
            Some(v) => j_i64(v) != 0,
            None => true,
        };
        go_data.insert(pid, (name, active));
        go_comps.insert(pid, go_components(&g, &h0));
    }
    let mut tr_by_go: HashMap<i64, i64> = HashMap::new();
    for (tp, t) in &trs {
        tr_by_go.insert(t.go, *tp);
    }
    let mut children: HashMap<i64, Vec<i64>> = HashMap::new();
    for tp in &tr_list {
        if let Some(t) = trs.get(tp) {
            if t.father != 0 {
                children.entry(t.father).or_default().push(*tp);
            }
        }
    }
    let root_tr = *tr_by_go.get(&root_pid).ok_or_else(|| "root transform missing".to_string())?;

    // DFS collect active nodes
    let mut nodes: Vec<NodeOut> = Vec::new();
    let mut infos: Vec<NodeInfo> = Vec::new();
    let mut tr_node: HashMap<i64, usize> = HashMap::new();
    let mut stack: Vec<(i64, i32, String, bool)> = vec![(root_tr, -1, String::new(), false)];
    let mut visited: HashSet<i64> = HashSet::new();
    while let Some((tp, parent, parent_path, lod_bad)) = stack.pop() {
        if visited.contains(&tp) || nodes.len() > 20000 {
            continue;
        }
        visited.insert(tp);
        let Some(t) = trs.get(&tp) else { continue };
        let Some((name, own_active)) = go_data.get(&t.go) else { continue };
        if !own_active {
            continue;
        }
        let lower = name.to_ascii_lowercase();
        if lower.contains("outline") {
            continue;
        }
        if lod_bad || lower.contains("_lod1") || lower.contains("_lod2") || lower.contains("_lod3") || lower.contains("_lod4") {
            continue;
        }
        let path = if parent < 0 {
            String::new()
        } else if parent_path.is_empty() {
            name.clone()
        } else {
            format!("{parent_path}/{name}")
        };
        let idx = nodes.len();
        tr_node.insert(tp, idx);
        let comps = go_comps.get(&t.go).cloned().unwrap_or_default();
        nodes.push(NodeOut {
            n: name.clone(),
            p: parent,
            t: t.pos,
            r: t.rot,
            s: t.scale,
        });
        infos.push(NodeInfo { name: name.clone(), path: path.clone(), go: t.go, comps });
        let mut kids = children.get(&tp).cloned().unwrap_or_default();
        kids.reverse();
        for k in kids {
            stack.push((k, idx as i32, path.clone(), false));
        }
    }
    if nodes.is_empty() {
        return Err("empty hierarchy".into());
    }

    // collect parts
    let main_cab_l = item.tex_cab.to_ascii_lowercase();
    let mut tex_keys: Vec<(String, i64)> = vec![(main_cab_l.clone(), item.tex_pid)];
    let mut textures: Vec<TexOut> = vec![TexOut { name: item.tex.clone(), w: item.w, h: item.h }];
    let mut parts: Vec<PartOut> = Vec::new();
    let mut mesh_bin: Vec<u8> = Vec::new();
    let mut vertex_count = 0usize;
    let mut triangle_count = 0usize;
    let mut animators: Vec<(usize, i64)> = Vec::new();

    for (ni, info) in infos.iter().enumerate() {
        for &cpid in &info.comps {
            let Some(cls) = h0.class_of(cpid) else { continue };
            if cls == 95 {
                animators.push((ni, cpid));
                continue;
            }
            if cls != 23 && cls != 137 {
                continue;
            }
            let Some(rtt) = h0.tt_pid(cpid) else { continue };
            if !j_bool(rtt.get("m_Enabled"), true) {
                continue;
            }
            let is_skin = cls == 137;
            // mesh ref
            let mref: Option<(String, i64)> = if is_skin {
                let (f, p) = jpptr(rtt.get("m_Mesh"));
                resolve(&h0, f, p)
            } else {
                let mut found = None;
                for &mc in &info.comps {
                    if h0.class_of(mc) != Some(33) {
                        continue;
                    }
                    let Some(mtt) = h0.tt_pid(mc) else { continue };
                    let (f, p) = jpptr(mtt.get("m_Mesh"));
                    if let Some(r) = resolve(&h0, f, p) {
                        found = Some(r);
                        break;
                    }
                }
                found
            };
            let Some((mcab, mpid)) = mref else { continue };
            if mcab.is_empty() || mpid == 0 {
                continue;
            }
            // first readable material
            let mut mat_name = String::new();
            let mut main_tex: Option<(String, i64)> = None;
            let mut uv_st = [1.0f32, 1.0, 0.0, 0.0];
            if let Some(matarr) = rtt.get("m_Materials").and_then(|v| v.as_array()) {
                for mat in matarr {
                    let (mf, mp) = jpptr(Some(mat));
                    let Some((rcab, rpid)) = resolve(&h0, mf, mp) else { continue };
                    if rcab.is_empty() || rpid == 0 {
                        continue;
                    }
                    if let Some(mi) = b.read_mat(&rcab, rpid) {
                        mat_name = mi.name;
                        main_tex = mi.main_tex;
                        uv_st = mi.st;
                        break;
                    }
                }
            }
            let mat_l = mat_name.to_ascii_lowercase();
            if mat_l.contains("outline") {
                continue;
            }
            let geom = match b.read_mesh(&mcab, mpid) {
                Some(g) => g,
                None => continue,
            };
            let glass = mat_l.contains("glass") || main_tex.is_none();
            let alpha = !glass && mat_l.contains("alpha");
            let mut tex_idx: i32 = -1;
            if !glass {
                if let Some((tcab, tpid)) = main_tex.clone() {
                    let tcab_l = tcab.to_ascii_lowercase();
                    if tcab_l == main_cab_l && tpid == item.tex_pid {
                        tex_idx = 0;
                    } else if let Some(pos) = tex_keys.iter().position(|x| x.0 == tcab_l && x.1 == tpid) {
                        tex_idx = pos as i32;
                    } else if let Some(meta) = b.read_tex_meta(&tcab_l, tpid) {
                        tex_keys.push((tcab_l, tpid));
                        textures.push(meta);
                        tex_idx = (tex_keys.len() - 1) as i32;
                    }
                }
            }
            if tex_idx < 0 && !glass {
                continue;
            }
            let vc = geom.pos.len() / 3;
            let tc = geom.idx.len() / 3;
            if vc == 0 || tc == 0 {
                continue;
            }
            let use_skin = is_skin && geom.skin.is_some();
            let mut bone_nodes: Vec<i32> = Vec::new();
            if use_skin {
                if let Some(arr) = rtt.get("m_Bones").and_then(|v| v.as_array()) {
                    for bp in arr {
                        let (bf, bpid) = jpptr(Some(bp));
                        let node = match resolve(&h0, bf, bpid) {
                            Some((bcab, rp)) if bcab == main_cab => {
                                tr_node.get(&rp).map(|&x| x as i32).unwrap_or(-1)
                            }
                            _ => -1,
                        };
                        bone_nodes.push(node);
                    }
                }
            }
            mesh_bin.extend_from_slice(&(vc as u32).to_le_bytes());
            mesh_bin.extend_from_slice(&(tc as u32).to_le_bytes());
            for v in &geom.pos {
                mesh_bin.extend_from_slice(&v.to_le_bytes());
            }
            // Unity 采样 _MainTex 时执行 uv * _MainTex_ST.xy + _MainTex_ST.zw；
            // 新单位图集普遍把 UV 压缩在 v∈[0, 1/2] 或 [0, 1/4]，ST=(1,2)/(1,4) 才是最终 UV。
            let (st_u, st_v, st_off_u, st_off_v) = (
                if uv_st[0].is_finite() { uv_st[0] } else { 1.0 },
                if uv_st[1].is_finite() { uv_st[1] } else { 1.0 },
                if uv_st[2].is_finite() { uv_st[2] } else { 0.0 },
                if uv_st[3].is_finite() { uv_st[3] } else { 0.0 },
            );
            for ch in geom.uv.chunks_exact(2) {
                let u = ch[0] * st_u + st_off_u;
                let v = ch[1] * st_v + st_off_v;
                mesh_bin.extend_from_slice(&u.to_le_bytes());
                mesh_bin.extend_from_slice(&v.to_le_bytes());
            }
            for v in &geom.idx {
                mesh_bin.extend_from_slice(&v.to_le_bytes());
            }
            if use_skin {
                let sg = geom.skin.as_ref().unwrap();
                let nb = bone_nodes.len();
                mesh_bin.extend_from_slice(&1u32.to_le_bytes());
                mesh_bin.extend_from_slice(&(nb as u32).to_le_bytes());
                for &n in &bone_nodes {
                    mesh_bin.extend_from_slice(&n.to_le_bytes());
                }
                for bi in 0..nb {
                    let bp = sg.bind.get(bi).copied().unwrap_or([
                        1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0,
                    ]);
                    for f in bp {
                        mesh_bin.extend_from_slice(&f.to_le_bytes());
                    }
                }
                for v in 0..vc {
                    for k in 0..4 {
                        mesh_bin.extend_from_slice(&sg.indices[v * 4 + k].to_le_bytes());
                    }
                }
                for v in 0..vc {
                    for k in 0..4 {
                        mesh_bin.extend_from_slice(&sg.weights[v * 4 + k].to_le_bytes());
                    }
                }
            } else {
                mesh_bin.extend_from_slice(&0u32.to_le_bytes());
            }
            vertex_count += vc;
            triangle_count += tc;
            parts.push(PartOut {
                node: ni,
                tex: tex_idx,
                mat: mat_name,
                glass,
                alpha,
                skin: use_skin,
                bones: if use_skin { bone_nodes.len() } else { 0 },
                v: vc,
                t: tc,
            });
        }
    }
    if parts.is_empty() {
        return Err("该单位没有可用的网格数据（可能索引过期，试试强制重扫）".into());
    }
    let mut extra_pngs: Vec<Vec<u8>> = Vec::new();
    for i in 1..tex_keys.len() {
        let (cab, pid) = tex_keys[i].clone();
        let png = b.decode_tex_png(&cab, pid).unwrap_or_default();
        extra_pngs.push(png);
    }

    // animation: pick the animator whose binding paths match the most nodes
    let mut anim: Option<AnimOut> = None;
    let mut best_score = 0usize;
    for (host, comp) in &animators {
        if let Some(a) = build_anim(&mut b, &h0, &nodes, *host, *comp) {
            let score: usize = a.clips.iter().map(|c| c.tracks.len()).sum();
            if anim.is_none() || score > best_score {
                best_score = score;
                anim = Some(a);
            }
        }
    }

    let model = SceneModel { nodes, parts, textures, anim };
    Ok(BuiltScene { model, mesh_bin, extra_pngs, vertex_count, triangle_count })
}

// ---------------------------------------------------------------------------
// 锁定装备 / 挂载：按 TitleData 硬点把子系统的挂架/炮塔/弹体模型放到单位骨架的挂点上
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize)]
pub struct EquipModel {
    pub nodes: Vec<NodeOut>,
    pub parts: Vec<PartOut>,
    pub textures: Vec<TexOut>,
    pub anim: Option<AnimOut>,
}

#[derive(Debug, Clone, Serialize)]
pub struct PlacementOut {
    pub t: [f32; 3],
    pub r: [f32; 4],
    pub s: [f32; 3],
}

#[derive(Debug, Clone, Serialize)]
pub struct EquipTexOut {
    pub cab: String,
    pub pid: i64,
    pub uid: String,
    pub bundle: String,
    pub ress: String,
    pub off: u64,
    pub size: u64,
    pub fmt: i32,
    pub fmtn: String,
    pub mips: u32,
    pub w: u32,
    pub h: u32,
    pub writable: bool,
    /// 预览/写入按 1024 图集拆分（原 512 贴图 UV 重叠时自动启用，写入时同步改写网格 UV）
    pub split: bool,
}

impl EquipTexOut {
    fn missing(cab: &str, pid: i64) -> Self {
        Self {
            cab: cab.to_string(),
            pid,
            uid: format!("{cab}_{pid}"),
            bundle: String::new(),
            ress: String::new(),
            off: 0,
            size: 0,
            fmt: 0,
            fmtn: String::new(),
            mips: 0,
            w: 0,
            h: 0,
            writable: false,
            split: false,
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct EquipOut {
    pub key: String,
    pub name: String,
    pub item: String,
    pub count: usize,
    pub model: EquipModel,
    #[serde(skip)]
    pub mesh_bin: Vec<u8>,
    #[serde(skip)]
    pub extra_pngs: Vec<Vec<u8>>,
    /// 与 `extra_pngs` / `model.textures` 一一对应的贴图写回信息
    pub tex_meta: Vec<EquipTexOut>,
    #[serde(skip)]
    pub split_plans: Vec<Option<SplitPlan>>,
    pub placements: Vec<PlacementOut>,
}

#[derive(Debug, Clone)]
pub struct HpDef {
    pub i: i32,
    pub item: String,
    pub name: String,
    pub bt: String,
}

pub fn load_hp_defs(base: &Path, unit_id: &str) -> Vec<HpDef> {
    let Ok(txt) = std::fs::read_to_string(base.join("unit_equips.json")) else { return Vec::new() };
    let Ok(v) = serde_json::from_str::<Value>(&txt) else { return Vec::new() };
    let Some(arr) = v.get("units").and_then(|u| u.get(unit_id)).and_then(|x| x.as_array()) else { return Vec::new() };
    let mut out = Vec::new();
    for e in arr {
        let item = e.get("item").and_then(|x| x.as_str()).unwrap_or("").to_string();
        if item.is_empty() {
            continue;
        }
        out.push(HpDef {
            i: e.get("i").and_then(|x| x.as_i64()).unwrap_or(0) as i32,
            item,
            name: e.get("name").and_then(|x| x.as_str()).unwrap_or("").to_string(),
            bt: e.get("bt").and_then(|x| x.as_str()).unwrap_or("").to_string(),
        });
    }
    out
}

fn q_mul(a: [f32; 4], b: [f32; 4]) -> [f32; 4] {
    let (ax, ay, az, aw) = (a[0], a[1], a[2], a[3]);
    let (bx, by, bz, bw) = (b[0], b[1], b[2], b[3]);
    [
        aw * bx + ax * bw + ay * bz - az * by,
        aw * by - ax * bz + ay * bw + az * bx,
        aw * bz + ax * by - ay * bx + az * bw,
        aw * bw - ax * bx - ay * by - az * bz,
    ]
}

fn q_rot(q: [f32; 4], v: [f32; 3]) -> [f32; 3] {
    let (x, y, z, w) = (q[0], q[1], q[2], q[3]);
    let tx = 2.0 * (y * v[2] - z * v[1]);
    let ty = 2.0 * (z * v[0] - x * v[2]);
    let tz = 2.0 * (x * v[1] - y * v[0]);
    [
        v[0] + w * tx + (y * tz - z * ty),
        v[1] + w * ty + (z * tx - x * tz),
        v[2] + w * tz + (x * ty - y * tx),
    ]
}

fn q_norm(q: [f32; 4]) -> [f32; 4] {
    let n = (q[0] * q[0] + q[1] * q[1] + q[2] * q[2] + q[3] * q[3]).sqrt();
    if n > 1e-12 && n.is_finite() {
        [q[0] / n, q[1] / n, q[2] / n, q[3] / n]
    } else {
        [0.0, 0.0, 0.0, 1.0]
    }
}

#[derive(Clone, Copy)]
struct Xf {
    t: [f32; 3],
    r: [f32; 4],
    s: [f32; 3],
}

fn xf_mul(p: Xf, c: Xf) -> Xf {
    let st = [p.s[0] * c.t[0], p.s[1] * c.t[1], p.s[2] * c.t[2]];
    let rt = q_rot(p.r, st);
    Xf {
        t: [p.t[0] + rt[0], p.t[1] + rt[1], p.t[2] + rt[2]],
        r: q_norm(q_mul(p.r, c.r)),
        s: [p.s[0] * c.s[0], p.s[1] * c.s[1], p.s[2] * c.s[2]],
    }
}

fn world_of(nodes: &[NodeOut]) -> Vec<Xf> {
    let mut out = vec![Xf { t: [0.0; 3], r: [0.0, 0.0, 0.0, 1.0], s: [1.0; 3] }; nodes.len()];
    for i in 0..nodes.len() {
        let nd = &nodes[i];
        let loc = Xf { t: nd.t, r: q_norm(nd.r), s: nd.s };
        let p = nd.p;
        out[i] = if p >= 0 && (p as usize) < i { xf_mul(out[p as usize], loc) } else { loc };
    }
    out
}

fn hp_node_index(name: &str) -> Option<i32> {
    let mut it = name.split('_');
    let a = it.next()?;
    let b = it.next()?;
    let c = it.next()?;
    if it.next().is_some() {
        return None;
    }
    if a.is_empty() || !a.bytes().all(|x| x.is_ascii_alphabetic()) {
        return None;
    }
    if c.is_empty() || !c.bytes().all(|x| x.is_ascii_digit()) {
        return None;
    }
    b.parse::<i32>().ok()
}

fn is_point_name(name: &str) -> bool {
    let l = name.to_ascii_lowercase();
    if l.starts_with("pylonpoint") || l.starts_with("firepoint") {
        return true;
    }
    let rest = if let Some(r) = l.strip_prefix("pylon") {
        r
    } else if let Some(r) = l.strip_prefix("pylin") {
        r
    } else {
        return false;
    };
    rest.as_bytes().first().map_or(false, |b| b.is_ascii_digit())
}

fn hp_tail_kind(name: &str) -> Option<(u8, i32)> {
    let s = name.trim();
    let s = if s.len() > 1
        && s.as_bytes()[s.len() - 1].is_ascii_alphabetic()
        && s.as_bytes()[s.len() - 2].is_ascii_digit()
    {
        &s[..s.len() - 1]
    } else {
        s
    };
    let mut cut = s.len();
    while cut > 0 && s.as_bytes()[cut - 1].is_ascii_digit() {
        cut -= 1;
    }
    if cut == 0 || cut == s.len() {
        return None;
    }
    let head = &s[..cut];
    if !head.bytes().all(|c| c.is_ascii_alphabetic()) {
        return None;
    }
    let n = s[cut..].parse::<i32>().ok()?;
    let h = head.to_ascii_lowercase();
    if h == "gun" || h == "cannon" {
        Some((0, n))
    } else if h == "battery" {
        Some((1, n))
    } else {
        None
    }
}

struct OrphanGroup {
    pts: Vec<usize>,
    used: bool,
    key: (f32, f32),
}

fn take_orphan_points(groups: &mut [OrphanGroup], world: &[Xf], mut k: usize, out: &mut Vec<PlacementOut>) -> usize {
    let mut got = 0usize;
    while k > 0 {
        let mut best: Option<usize> = None;
        for (gi, g) in groups.iter().enumerate() {
            if g.pts.len() < k {
                continue;
            }
            if let Some(bi) = best {
                let b = &groups[bi];
                let a_sc = (g.used as u8, g.pts.len(), g.key.0, g.key.1);
                let b_sc = (b.used as u8, b.pts.len(), b.key.0, b.key.1);
                if a_sc < b_sc {
                    best = Some(gi);
                }
            } else {
                best = Some(gi);
            }
        }
        if best.is_none() {
            for (gi, g) in groups.iter().enumerate() {
                if g.pts.is_empty() {
                    continue;
                }
                if best.is_none() || g.pts.len() < groups[best.unwrap()].pts.len() {
                    best = Some(gi);
                }
            }
        }
        let Some(gi) = best else { break };
        let g = &mut groups[gi];
        let n = k.min(g.pts.len());
        for ci in g.pts.drain(..n) {
            let w = world[ci];
            out.push(PlacementOut { t: w.t, r: w.r, s: w.s });
        }
        g.used = true;
        got += n;
        k -= n;
    }
    got
}

struct RawEqPart {
    ni: usize,
    glass: bool,
    alpha: bool,
    mat: String,
    mcab: String,
    mpid: i64,
    geom: Rc<PartGeom>,
    uv_st: [f32; 4],
    v: usize,
    t: usize,
    tex_key: Option<(String, i64)>,
    tex_meta: Option<TexOut>,
}

/// 一件装备某张贴图的 UV 拆分结果（预览用 1024 图集 + 写入游戏用的网格 UV 改写计划）。
struct EquipSplit {
    plan: SplitPlan,
    atlas_png: Vec<u8>,
    mesh_uv: HashMap<(String, i64), Vec<[f32; 2]>>,
    meta: EquipTexOut,
}

/// 由原始网格 UV / 三角形 + 原 512 贴图算出 UV 去重拆分计划（写入 1024 图集）。
fn make_split_plan(
    w64: &Path,
    b: &mut Builder,
    mcab: &str,
    meshes: &[(i64, Rc<PartGeom>)],
) -> Option<(SplitPlan, Vec<Vec<[f32; 2]>>)> {
    let mut plan_meshes = Vec::with_capacity(meshes.len());
    for (_, geom) in meshes {
        let mut uv = Vec::with_capacity(geom.uv.len() / 2);
        for ch in geom.uv.chunks_exact(2) {
            uv.push([ch[0], ch[1]]);
        }
        let mut tris = Vec::with_capacity(geom.idx.len() / 3);
        for ch in geom.idx.chunks_exact(3) {
            tris.push([ch[0], ch[1], ch[2]]);
        }
        plan_meshes.push(PlanMesh { uv, tris });
    }
    let out = uvsplit::plan_split(&plan_meshes)?;
    let mesh_bundle = b.cabs.get(mcab)?.clone();
    let bundle_path = w64.join(&mesh_bundle);
    let bytes = std::fs::read(&bundle_path).ok()?;
    let fs = crate::unityfs::UnityFs::parse(&bytes).ok()?;
    let ch = b.handle(mcab)?;
    let mut split_meshes = Vec::with_capacity(meshes.len());
    for (mi, (pid, _)) in meshes.iter().enumerate() {
        let &(fi, oi, _) = ch.by_pid.get(pid)?;
        let files = ch.studio.collection().serialized_files();
        let lf = files.get(fi)?;
        let raw_obj = lf.file.read_object_bytes(oi, 64 * 1024 * 1024).ok()?;
        let tt = ch.tt_of(fi, oi)?;
        let uv_tt = tt.get("m_CompressedMesh")?.get("m_UV")?;
        let ruv = uvsplit::parse_raw_uv(&raw_obj, uv_tt)?;
        if ruv.uv.len() != plan_meshes[mi].uv.len() {
            return None;
        }
        let new_blob = out.new_blobs.get(mi)?;
        if new_blob.len() != ruv.orig_blob.len() {
            return None;
        }
        let o = lf.file.objects.get(oi)?;
        let rel = o.byte_start + ruv.uv_off as u64;
        let entry = fs.entries.iter().find(|e| (e.flags & 4) != 0 && rel + new_blob.len() as u64 <= e.size)?;
        split_meshes.push(SplitMesh {
            pid: *pid,
            stream_off: entry.offset + rel,
            orig_range: ruv.range,
            orig_start: ruv.start,
            orig_blob: ruv.orig_blob,
            new_blob: new_blob.clone(),
        });
    }
    let plan = SplitPlan {
        mesh_cab: mcab.to_string(),
        mesh_bundle,
        orig_w: uvsplit::SRC,
        orig_h: uvsplit::SRC,
        orig_mips: 10,
        orig_size: 0,
        meshes: split_meshes,
        copies: out.copies,
    };
    Some((plan, out.new_uv))
}

/// 拆分后的贴图元数据：1024×1024 / 11 级 mip / DXT5 / 定长流。
pub fn split_meta_for(meta: &EquipTexOut) -> Option<EquipTexOut> {
    let new_size = crate::texcodec::encoded_mip_bytes(crate::texcodec::TexFormat::Dxt5, 1024, 1024, 11)?;
    let mut m = meta.clone();
    m.w = 1024;
    m.h = 1024;
    m.mips = 11;
    m.off = 0;
    m.size = new_size as u64;
    m.fmt = 12;
    m.fmtn = fmt_name(12);
    m.writable = true;
    m.split = true;
    Some(m)
}

#[derive(Debug, Clone)]
pub struct SplitRestoreMesh {
    pub bundle: String,
    pub cab: String,
    pub pids: Vec<i64>,
}

/// 「写入过拆分版 → 还原为原版」后：按还原出的原 512 贴图与原始网格包重新算拆分计划和 1024 图集。
pub fn rebuild_split_after_restore(
    w64: &Path,
    cabs: &Arc<BTreeMap<String, String>>,
    tex_cab: &str,
    tex_pid: i64,
    meshes: &[SplitRestoreMesh],
) -> Option<(SplitPlan, image::RgbaImage)> {
    let mut b = Builder {
        w64: w64.to_path_buf(),
        cabs: cabs.clone(),
        set: BundleSet::new(w64, cabs.clone()),
        mat_cache: HashMap::new(),
        tex_cache: HashMap::new(),
        mesh_cache: HashMap::new(),
        tex_png_cache: HashMap::new(),
    };
    let orig = b.decode_tex_rgba(&tex_cab.to_ascii_lowercase(), tex_pid, 512)?;
    if orig.dimensions() != (512, 512) {
        return None;
    }
    let mut plan: Option<SplitPlan> = None;
    for m in meshes {
        let cab = m.cab.to_ascii_lowercase();
        let mut geoms: Vec<(i64, Rc<PartGeom>)> = Vec::new();
        for &pid in &m.pids {
            let geom = b.read_mesh(&cab, pid)?;
            geoms.push((pid, geom));
        }
        let (p, _) = make_split_plan(w64, &mut b, &cab, &geoms)?;
        plan = Some(p);
    }
    let plan = plan?;
    let atlas = uvsplit::build_atlas(&orig, &plan.copies);
    Some((plan, atlas))
}

fn read_prefab_tree(
    w64: &Path,
    b: &mut Builder,
    bundle: &str,
) -> Option<(Rc<CabHandle>, Vec<NodeOut>, Vec<Vec<i64>>)> {
    let path = w64.join(bundle);
    if !path.is_file() {
        return None;
    }
    let opened = Rc::new(CabHandle::open_path(&path, None)?);
    let main_cab = opened.cab.clone();
    let h0 = if let Some(h) = b.set.handles.get(&main_cab).and_then(|x| x.clone()) {
        h
    } else {
        b.set.handles.insert(main_cab.clone(), Some(opened.clone()));
        opened
    };
    let mut cont: Vec<(String, i64)> = Vec::new();
    let mut list = Vec::new();
    for o in h0.studio.objects() {
        if o.class_id() == 142 {
            list.push((o.file_index(), o.object_index()));
        }
    }
    for (fi, oi) in list {
        let Some(obj) = h0.studio.object_by_index(fi, oi) else { continue };
        if let Ok(meta) = obj.read_asset_bundle(unity_rs_core::serialized::ContainerMetadataReadLimits::default()) {
            cont = meta.container.iter().map(|c| (c.key.clone(), c.asset.path_id)).collect();
            break;
        }
    }
    let root_pid = match crate::unit::pick_container_root(&cont, |pid| h0.class_of(pid)) {
        Some((_, pid)) if h0.class_of(pid) == Some(1) => pid,
        _ => 0,
    };
    let files = h0.studio.collection().serialized_files();
    let lf0 = files.first()?;
    let mut trs: HashMap<i64, RawTr> = HashMap::new();
    let mut go_data: HashMap<i64, (String, bool)> = HashMap::new();
    let mut go_comps: HashMap<i64, Vec<i64>> = HashMap::new();
    let mut tr_list: Vec<i64> = Vec::new();
    let mut tr_raw: Vec<(i64, usize)> = Vec::new();
    let mut go_raw: Vec<(i64, usize)> = Vec::new();
    for (oi, o) in lf0.file.objects.iter().enumerate() {
        if o.class_id == 4 {
            tr_raw.push((o.path_id, oi));
        } else if o.class_id == 1 {
            go_raw.push((o.path_id, oi));
        }
    }
    for (pid, oi) in tr_raw {
        let Some(t) = h0.tt_of(0, oi) else { continue };
        let (_, gpid) = jpptr(t.get("m_GameObject"));
        let (ff, fp) = jpptr(t.get("m_Father"));
        let father = if fp == 0 {
            0
        } else {
            match resolve(&h0, ff, fp) {
                Some((c, p)) if c == main_cab => p,
                _ => 0,
            }
        };
        let p = t.get("m_LocalPosition");
        let q = t.get("m_LocalRotation");
        let s = t.get("m_LocalScale");
        trs.insert(
            pid,
            RawTr {
                go: gpid,
                father,
                pos: [j_f32(p, "x", 0.0), j_f32(p, "y", 0.0), j_f32(p, "z", 0.0)],
                rot: [
                    j_f32(q, "x", 0.0),
                    j_f32(q, "y", 0.0),
                    j_f32(q, "z", 0.0),
                    q.and_then(|v| v.get("w")).and_then(|v| v.as_f64()).map(|v| v as f32).unwrap_or(1.0),
                ],
                scale: [j_f32(s, "x", 1.0), j_f32(s, "y", 1.0), j_f32(s, "z", 1.0)],
            },
        );
        tr_list.push(pid);
    }
    for (pid, oi) in go_raw {
        let Some(g) = h0.tt_of(0, oi) else { continue };
        let name = g.get("m_Name").and_then(|v| v.as_str()).unwrap_or("").to_string();
        let active = match g.get("m_IsActive") {
            Some(Value::Bool(v)) => *v,
            Some(v) => j_i64(v) != 0,
            None => true,
        };
        go_data.insert(pid, (name, active));
        go_comps.insert(pid, go_components(&g, &h0));
    }
    let mut tr_by_go: HashMap<i64, i64> = HashMap::new();
    for (tp, t) in &trs {
        tr_by_go.insert(t.go, *tp);
    }
    let mut children: HashMap<i64, Vec<i64>> = HashMap::new();
    for tp in &tr_list {
        if let Some(t) = trs.get(tp) {
            if t.father != 0 && trs.contains_key(&t.father) {
                children.entry(t.father).or_default().push(*tp);
            }
        }
    }
    let mut roots: Vec<i64> = Vec::new();
    if root_pid != 0 {
        if let Some(rt) = tr_by_go.get(&root_pid) {
            if trs.contains_key(rt) {
                roots.push(*rt);
            }
        }
    }
    for tp in &tr_list {
        if let Some(t) = trs.get(tp) {
            if t.father == 0 && !roots.contains(tp) {
                roots.push(*tp);
            }
        }
    }
    if roots.is_empty() {
        return None;
    }
    let mut nodes: Vec<NodeOut> = Vec::new();
    let mut comps_v: Vec<Vec<i64>> = Vec::new();
    let mut stack: Vec<(i64, i32)> = roots.iter().rev().map(|&r| (r, -1)).collect();
    let mut visited: HashSet<i64> = HashSet::new();
    while let Some((tp, parent)) = stack.pop() {
        if visited.contains(&tp) || nodes.len() > 20000 {
            continue;
        }
        visited.insert(tp);
        let Some(t) = trs.get(&tp) else { continue };
        let Some((name, own_active)) = go_data.get(&t.go) else { continue };
        if !own_active || name.to_ascii_lowercase().contains("outline") {
            continue;
        }
        let idx = nodes.len();
        let comps = go_comps.get(&t.go).cloned().unwrap_or_default();
        nodes.push(NodeOut { n: name.clone(), p: parent, t: t.pos, r: t.rot, s: t.scale });
        comps_v.push(comps);
        let mut kids = children.get(&tp).cloned().unwrap_or_default();
        kids.reverse();
        for k in kids {
            stack.push((k, idx as i32));
        }
    }
    if nodes.is_empty() {
        return None;
    }
    Some((h0, nodes, comps_v))
}

/// 返回 (模型, mesh_bin, extra_pngs, tex_meta, 是否只有弹体可视化)。`skip_proj` 为真且只有弹体时返回 None。
fn build_equip_prefab(
    w64: &Path,
    b: &mut Builder,
    bundle: &str,
    skip_proj: bool,
) -> Option<(EquipModel, Vec<u8>, Vec<Vec<u8>>, Vec<EquipTexOut>, bool, Vec<Option<SplitPlan>>)> {
    let (h0, nodes, comps_v) = read_prefab_tree(w64, b, bundle)?;
    let mut animators: Vec<(usize, i64)> = Vec::new();
    for ni in 0..nodes.len() {
        if let Some(comps) = comps_v.get(ni) {
            for &cpid in comps {
                if h0.class_of(cpid) == Some(95) {
                    animators.push((ni, cpid));
                }
            }
        }
    }
    let mut raw: Vec<RawEqPart> = Vec::new();
    for ni in 0..nodes.len() {
        if ni >= comps_v.len() {
            break;
        }
        let comps = &comps_v[ni];
        for &cpid in comps {
            let Some(cls) = h0.class_of(cpid) else { continue };
            if cls != 23 && cls != 137 {
                continue;
            }
            let Some(rtt) = h0.tt_pid(cpid) else { continue };
            if !j_bool(rtt.get("m_Enabled"), true) {
                continue;
            }
            let is_skin = cls == 137;
            let mref: Option<(String, i64)> = if is_skin {
                let (f, p) = jpptr(rtt.get("m_Mesh"));
                resolve(&h0, f, p)
            } else {
                let mut found = None;
                for &mc in comps {
                    if h0.class_of(mc) != Some(33) {
                        continue;
                    }
                    let Some(mtt) = h0.tt_pid(mc) else { continue };
                    let (f, p) = jpptr(mtt.get("m_Mesh"));
                    if let Some(r) = resolve(&h0, f, p) {
                        found = Some(r);
                        break;
                    }
                }
                found
            };
            let Some((mcab, mpid)) = mref else { continue };
            if mcab.is_empty() || mpid == 0 {
                continue;
            }
            let mut mat_name = String::new();
            let mut main_tex: Option<(String, i64)> = None;
            let mut uv_st = [1.0f32, 1.0, 0.0, 0.0];
            if let Some(matarr) = rtt.get("m_Materials").and_then(|v| v.as_array()) {
                for mat in matarr {
                    let (mf, mp) = jpptr(Some(mat));
                    let Some((rcab, rpid)) = resolve(&h0, mf, mp) else { continue };
                    if rcab.is_empty() || rpid == 0 {
                        continue;
                    }
                    if let Some(mi) = b.read_mat(&rcab, rpid) {
                        mat_name = mi.name;
                        main_tex = mi.main_tex;
                        uv_st = mi.st;
                        break;
                    }
                }
            }
            let mat_l = mat_name.to_ascii_lowercase();
            if mat_l.contains("outline") {
                continue;
            }
            let Some(geom) = b.read_mesh(&mcab, mpid) else { continue };
            let glass = mat_l.contains("glass") || main_tex.is_none();
            let alpha = !glass && mat_l.contains("alpha");
            let mut tex_key: Option<(String, i64)> = None;
            let mut tex_meta: Option<TexOut> = None;
            if !glass {
                let Some((tcab, tpid)) = main_tex.clone() else { continue };
                let tcab_l = tcab.to_ascii_lowercase();
                let Some(meta) = b.read_tex_meta(&tcab_l, tpid) else { continue };
                tex_key = Some((tcab_l, tpid));
                tex_meta = Some(meta);
            }
            let vc = geom.pos.len() / 3;
            let tc = geom.idx.len() / 3;
            if vc == 0 || tc == 0 {
                continue;
            }
            let (st_u, st_v, st_off_u, st_off_v) = (
                if uv_st[0].is_finite() { uv_st[0] } else { 1.0 },
                if uv_st[1].is_finite() { uv_st[1] } else { 1.0 },
                if uv_st[2].is_finite() { uv_st[2] } else { 0.0 },
                if uv_st[3].is_finite() { uv_st[3] } else { 0.0 },
            );
            raw.push(RawEqPart {
                ni,
                glass,
                alpha,
                mat: mat_name,
                mcab: mcab.to_ascii_lowercase(),
                mpid,
                geom,
                uv_st: [st_u, st_v, st_off_u, st_off_v],
                v: vc,
                t: tc,
                tex_key,
                tex_meta,
            });
        }
    }
    if raw.is_empty() {
        return None;
    }
    // 贴图 512×512 且 UV 岛大量镜像/重叠时：拆分 UV 岛到 1024×1024 图集（左下象限保留不冲突的岛，冲突岛搬到右半区），
    // 预览用图集 PNG + 重映射后的 UV，写入游戏时同步改写网格包里的 m_UV 并把贴图包扩成 1024。
    let mut splits: HashMap<(String, i64), EquipSplit> = HashMap::new();
    {
        let mut tex_order: Vec<(String, i64)> = Vec::new();
        for rp in &raw {
            if let Some(k) = &rp.tex_key {
                if !tex_order.contains(k) {
                    tex_order.push(k.clone());
                }
            }
        }
        for key in &tex_order {
            let Some(meta0) = b.read_equip_tex(&key.0, key.1) else { continue };
            if !(meta0.w == 512 && meta0.h == 512 && meta0.mips == 10 && meta0.fmt == 12 && meta0.writable) {
                continue;
            }
            let parts: Vec<&RawEqPart> = raw.iter().filter(|r| r.tex_key.as_ref() == Some(key)).collect();
            if parts.is_empty() || parts.iter().any(|r| r.uv_st != [1.0, 1.0, 0.0, 0.0]) {
                continue;
            }
            let mut mesh_ids: Vec<(String, i64)> = Vec::new();
            let mut meshes: Vec<(i64, Rc<PartGeom>)> = Vec::new();
            for r in &parts {
                if !mesh_ids.iter().any(|m| m.0 == r.mcab && m.1 == r.mpid) {
                    mesh_ids.push((r.mcab.clone(), r.mpid));
                    meshes.push((r.mpid, r.geom.clone()));
                }
            }
            let m_cab = mesh_ids.first().map(|m| m.0.clone()).unwrap_or_default();
            if m_cab.is_empty() || mesh_ids.iter().any(|m| m.0 != m_cab) {
                continue;
            }
            let Some((mut plan, new_uv)) = make_split_plan(w64, b, &m_cab, &meshes) else { continue };
            plan.orig_size = meta0.size;
            let Some(orig_rgba) = b.decode_tex_rgba(&key.0, key.1, 512) else { continue };
            if orig_rgba.dimensions() != (512, 512) {
                continue;
            }
            let atlas = uvsplit::build_atlas(&orig_rgba, &plan.copies);
            let Ok(atlas_png) = crate::texture::rgba_png_bytes(&atlas) else { continue };
            let Some(meta) = split_meta_for(&meta0) else { continue };
            let mut mesh_uv = HashMap::new();
            for (mi, id) in mesh_ids.iter().enumerate() {
                if let Some(u) = new_uv.get(mi) {
                    mesh_uv.insert(id.clone(), u.clone());
                }
            }
            splits.insert(key.clone(), EquipSplit { plan, atlas_png, mesh_uv, meta });
        }
    }
    let n = nodes.len();
    let lower: Vec<String> = nodes.iter().map(|x| x.n.to_ascii_lowercase()).collect();
    let mut under_proj = vec![false; n];
    let mut under_pylon = vec![false; n];
    for i in 0..n {
        let mut up = lower[i].ends_with("_projectile");
        let mut upl = lower[i].ends_with("_pylon");
        let mut p = nodes[i].p;
        while p >= 0 && (p as usize) < n {
            let pi = p as usize;
            if lower[pi].ends_with("_projectile") {
                up = true;
            }
            if lower[pi].ends_with("_pylon") {
                upl = true;
            }
            p = nodes[pi].p;
        }
        under_proj[i] = up;
        under_pylon[i] = upl;
    }
    let pylon_parts: Vec<usize> = (0..raw.len()).filter(|&i| under_pylon[raw[i].ni] && !under_proj[raw[i].ni]).collect();
    let mount_parts: Vec<usize> = (0..raw.len()).filter(|&i| !under_proj[raw[i].ni]).collect();
    let proj_parts: Vec<usize> = (0..raw.len()).filter(|&i| under_proj[raw[i].ni]).collect();
    let is_proj = pylon_parts.is_empty() && mount_parts.is_empty();
    let (selected, keep): (Vec<usize>, Vec<bool>) = if !pylon_parts.is_empty() {
        // 只保留 *_Pylon 子树（及其祖先路径）
        let mut sub_has = vec![false; n];
        for &ri in &pylon_parts {
            let mut p = nodes[raw[ri].ni].p;
            while p >= 0 && (p as usize) < n {
                let pi = p as usize;
                if sub_has[pi] {
                    break;
                }
                sub_has[pi] = true;
                p = nodes[pi].p;
            }
        }
        let keep: Vec<bool> = (0..n)
            .map(|i| !under_proj[i] && (under_pylon[i] || sub_has[i]))
            .collect();
        (pylon_parts, keep)
    } else if !mount_parts.is_empty() {
        let keep: Vec<bool> = (0..n).map(|i| !under_proj[i]).collect();
        (mount_parts, keep)
    } else if !proj_parts.is_empty() {
        if skip_proj {
            return None;
        }
        // 只要 _Projectile 子树，但跳过 _Projectile 节点自身的位移（炮弹/导弹飞出时的生成偏移）
        let keep: Vec<bool> = (0..n).map(|i| under_proj[i] && !lower[i].ends_with("_projectile")).collect();
        (proj_parts, keep)
    } else {
        return None;
    };
    let mut active = vec![false; n];
    active[0] = true;
    for &ri in &selected {
        let ni = raw[ri].ni;
        active[ni] = true;
        let mut p = nodes[ni].p;
        while p >= 0 && (p as usize) < n {
            let pi = p as usize;
            if !keep[pi] || active[pi] {
                break;
            }
            active[pi] = true;
            p = nodes[pi].p;
        }
    }
    let mut remap: Vec<i32> = vec![-1; n];
    let mut new_nodes: Vec<NodeOut> = Vec::new();
    for i in 0..n {
        if !active[i] {
            continue;
        }
        let mut pnew = -1i32;
        if i != 0 {
            let mut p = nodes[i].p;
            while p >= 0 && (p as usize) < n {
                let pi = p as usize;
                if active[pi] {
                    pnew = remap[pi];
                    break;
                }
                p = nodes[pi].p;
            }
        }
        remap[i] = new_nodes.len() as i32;
        let nd = &nodes[i];
        new_nodes.push(NodeOut { n: nd.n.clone(), p: pnew, t: nd.t, r: nd.r, s: nd.s });
    }
    let mut tex_keys: Vec<(String, i64)> = Vec::new();
    let mut textures: Vec<TexOut> = Vec::new();
    let mut parts: Vec<PartOut> = Vec::new();
    let mut mesh_bin: Vec<u8> = Vec::new();
    for &ri in &selected {
        let rp = &raw[ri];
        let tex_idx: i32 = if rp.glass {
            -1
        } else {
            let Some(key) = rp.tex_key.clone() else { continue };
            if let Some(pos) = tex_keys.iter().position(|x| *x == key) {
                pos as i32
            } else {
                let Some(meta) = rp.tex_meta.clone() else { continue };
                tex_keys.push(key.clone());
                if let Some(sp) = splits.get(&key) {
                    textures.push(TexOut { name: meta.name, w: sp.meta.w, h: sp.meta.h });
                } else {
                    textures.push(meta);
                }
                (tex_keys.len() - 1) as i32
            }
        };
        let node = remap[rp.ni];
        if node < 0 {
            continue;
        }
        let geom = &rp.geom;
        let mut bytes: Vec<u8> = Vec::with_capacity(8 + geom.pos.len() * 4 + geom.uv.len() * 4 + geom.idx.len() * 4 + 4);
        bytes.extend_from_slice(&(rp.v as u32).to_le_bytes());
        bytes.extend_from_slice(&(rp.t as u32).to_le_bytes());
        for v in &geom.pos {
            bytes.extend_from_slice(&v.to_le_bytes());
        }
        let new_uv = rp.tex_key.as_ref().and_then(|k| splits.get(k)).and_then(|sp| sp.mesh_uv.get(&(rp.mcab.clone(), rp.mpid)));
        if let Some(nuv) = new_uv {
            for p in nuv.iter().take(rp.v) {
                bytes.extend_from_slice(&p[0].to_le_bytes());
                bytes.extend_from_slice(&p[1].to_le_bytes());
            }
            for _ in nuv.len().min(rp.v)..rp.v {
                bytes.extend_from_slice(&0f32.to_le_bytes());
                bytes.extend_from_slice(&0f32.to_le_bytes());
            }
        } else {
            let (st_u, st_v, st_off_u, st_off_v) = (rp.uv_st[0], rp.uv_st[1], rp.uv_st[2], rp.uv_st[3]);
            for ch in geom.uv.chunks_exact(2) {
                let u = ch[0] * st_u + st_off_u;
                let v = ch[1] * st_v + st_off_v;
                bytes.extend_from_slice(&u.to_le_bytes());
                bytes.extend_from_slice(&v.to_le_bytes());
            }
        }
        for v in &geom.idx {
            bytes.extend_from_slice(&v.to_le_bytes());
        }
        bytes.extend_from_slice(&0u32.to_le_bytes());
        mesh_bin.extend_from_slice(&bytes);
        parts.push(PartOut {
            node: node as usize,
            tex: tex_idx,
            mat: rp.mat.clone(),
            glass: rp.glass,
            alpha: rp.alpha,
            skin: false,
            bones: 0,
            v: rp.v,
            t: rp.t,
        });
    }
    if parts.is_empty() {
        return None;
    }
    let mut extra_pngs: Vec<Vec<u8>> = Vec::new();
    let mut tex_meta: Vec<EquipTexOut> = Vec::new();
    let mut split_plans: Vec<Option<SplitPlan>> = Vec::new();
    for (cab, pid) in &tex_keys {
        let key = (cab.clone(), *pid);
        if let Some(sp) = splits.get(&key) {
            extra_pngs.push(sp.atlas_png.clone());
            tex_meta.push(sp.meta.clone());
            split_plans.push(Some(sp.plan.clone()));
        } else {
            let meta = b.read_equip_tex(cab, *pid).unwrap_or_else(|| EquipTexOut::missing(cab, *pid));
            let cap = if meta.writable { meta.w.max(meta.h).min(MAX_EQUIP_WRITE_SIDE) } else { 1024 };
            let png = b.decode_tex_png_cap(cab, *pid, cap).unwrap_or_default();
            extra_pngs.push(png);
            tex_meta.push(meta);
            split_plans.push(None);
        }
    }
    let mut anim: Option<AnimOut> = None;
    let mut best_score = 0usize;
    for (oni, comp) in &animators {
        let host = remap.get(*oni).copied().unwrap_or(-1);
        if host < 0 {
            continue;
        }
        if let Some(a) = build_anim(b, &h0, &new_nodes, host as usize, *comp) {
            let score: usize = a.clips.iter().map(|c| c.tracks.len()).sum();
            if score > 0 && (anim.is_none() || score > best_score) {
                best_score = score;
                anim = Some(a);
            }
        }
    }
    let model = EquipModel { nodes: new_nodes, parts, textures, anim };
    Some((model, mesh_bin, extra_pngs, tex_meta, is_proj, split_plans))
}

pub fn build_equips(
    w64: &Path,
    cabs: &Arc<BTreeMap<String, String>>,
    unit_nodes: &[NodeOut],
    hps: &[HpDef],
) -> Vec<EquipOut> {
    if hps.is_empty() || unit_nodes.is_empty() {
        return Vec::new();
    }
    let world = world_of(unit_nodes);
    let mut node_hp: Vec<Option<i32>> = vec![None; unit_nodes.len()];
    for (ni, nd) in unit_nodes.iter().enumerate() {
        node_hp[ni] = hp_node_index(&nd.n);
    }
    let mut cannon_i: Option<i32> = None;
    let mut non_cannon: Vec<i32> = Vec::new();
    for hp in hps {
        if hp.bt.eq_ignore_ascii_case("AircraftCannon") {
            if cannon_i.is_none() {
                cannon_i = Some(hp.i);
            }
        } else if !non_cannon.contains(&hp.i) {
            non_cannon.push(hp.i);
        }
    }
    non_cannon.sort_unstable();
    let mut bat_nums: Vec<i32> = Vec::new();
    for (ni, nd) in unit_nodes.iter().enumerate() {
        if node_hp[ni].is_none() {
            if let Some((1, n)) = hp_tail_kind(&nd.n) {
                bat_nums.push(n);
            }
        }
    }
    bat_nums.sort_unstable();
    bat_nums.dedup();
    for (ni, nd) in unit_nodes.iter().enumerate() {
        if node_hp[ni].is_some() {
            continue;
        }
        if let Some((kind, n)) = hp_tail_kind(&nd.n) {
            if kind == 0 {
                node_hp[ni] = cannon_i;
            } else if let Some(&ti) = bat_nums.iter().position(|&x| x == n).and_then(|k| non_cannon.get(k)) {
                node_hp[ni] = Some(ti);
            }
        }
    }
    let mut in_hp: Vec<bool> = vec![false; unit_nodes.len()];
    let mut pylon_of: Vec<Option<usize>> = vec![None; unit_nodes.len()];
    for i in 0..unit_nodes.len() {
        let p = unit_nodes[i].p;
        let par_ok = p >= 0 && (p as usize) < i;
        in_hp[i] = node_hp[i].is_some() || (par_ok && in_hp[p as usize]);
        let low = unit_nodes[i].n.to_ascii_lowercase();
        pylon_of[i] = if low.contains("pylon") && !low.starts_with("pylonpoint") {
            Some(i)
        } else if par_ok {
            pylon_of[p as usize]
        } else {
            None
        };
    }
    let mut og_map: Vec<Vec<usize>> = Vec::new();
    let mut og_idx: HashMap<usize, usize> = HashMap::new();
    for (ni, nd) in unit_nodes.iter().enumerate() {
        if in_hp[ni] || !nd.n.to_ascii_lowercase().starts_with("pylonpoint") {
            continue;
        }
        let Some(py) = pylon_of[ni] else { continue };
        let e = match og_idx.get(&py) {
            Some(&e) => e,
            None => {
                og_map.push(Vec::new());
                og_idx.insert(py, og_map.len() - 1);
                og_map.len() - 1
            }
        };
        og_map[e].push(ni);
    }
    let mut ogroups: Vec<OrphanGroup> = og_map
        .into_iter()
        .filter(|v| !v.is_empty())
        .map(|mut pts| {
            pts.sort_by(|&a, &b| {
                let wa = world[a].t;
                let wb = world[b].t;
                let ka = (-wa[0].abs(), wa[0], -wa[2]);
                let kb = (-wb[0].abs(), wb[0], -wb[2]);
                ka.partial_cmp(&kb).unwrap_or(std::cmp::Ordering::Equal)
            });
            let w0 = world[pts[0]].t;
            OrphanGroup { pts, used: false, key: (w0[0].abs(), w0[0]) }
        })
        .collect();
    ogroups.sort_by(|a, b| {
        a.key
            .0
            .partial_cmp(&b.key.0)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then(a.key.1.partial_cmp(&b.key.1).unwrap_or(std::cmp::Ordering::Equal))
    });
    let mut order: Vec<String> = Vec::new();
    let mut groups: HashMap<String, (String, String, Vec<i32>)> = HashMap::new();
    for hp in hps {
        if hp.item.is_empty() {
            continue;
        }
        if !groups.contains_key(&hp.item) {
            order.push(hp.item.clone());
            groups.insert(hp.item.clone(), (hp.name.clone(), hp.bt.clone(), Vec::new()));
        }
        let g = groups.get_mut(&hp.item).unwrap();
        if !g.2.contains(&hp.i) {
            g.2.push(hp.i);
        }
    }
    let mut b = Builder {
        w64: w64.to_path_buf(),
        cabs: cabs.clone(),
        set: BundleSet::new(w64, cabs.clone()),
        mat_cache: HashMap::new(),
        tex_cache: HashMap::new(),
        mesh_cache: HashMap::new(),
        tex_png_cache: HashMap::new(),
    };
    let mut out: Vec<EquipOut> = Vec::new();
    for item in order {
        let Some((name, bt, idxs)) = groups.remove(&item) else { continue };
        let mut seen: HashSet<usize> = HashSet::new();
        let mut places: Vec<PlacementOut> = Vec::new();
        let mut empty_nodes: Vec<usize> = Vec::new();
        let is_cannon = bt.eq_ignore_ascii_case("AircraftCannon");
        for idx in &idxs {
            for (ni, _) in unit_nodes.iter().enumerate() {
                if node_hp[ni] != Some(*idx) {
                    continue;
                }
                if !seen.insert(ni) {
                    continue;
                }
                let kids: Vec<usize> = (0..unit_nodes.len())
                    .filter(|&ci| unit_nodes[ci].p == ni as i32 && is_point_name(&unit_nodes[ci].n))
                    .collect();
                if kids.is_empty() {
                    if is_cannon {
                        let w = world[ni];
                        places.push(PlacementOut { t: w.t, r: w.r, s: w.s });
                    } else {
                        empty_nodes.push(ni);
                    }
                } else {
                    for ci in kids {
                        let w = world[ci];
                        places.push(PlacementOut { t: w.t, r: w.r, s: w.s });
                    }
                }
            }
        }
        if !empty_nodes.is_empty() {
            let got = take_orphan_points(&mut ogroups, &world, empty_nodes.len(), &mut places);
            for &ni in empty_nodes.iter().skip(got) {
                let w = world[ni];
                places.push(PlacementOut { t: w.t, r: w.r, s: w.s });
            }
        }
        if places.is_empty() {
            continue;
        }
        let itl = item.to_ascii_lowercase();
        let pylon_bundle = format!("contentseparated_assets_assets_content_prefabs_pylons_{itl}_pylon.prefab.bundle");
        let sub_bundle = format!("contentseparated_assets_subsystems_{itl}.bundle");
        let mut built = build_equip_prefab(w64, &mut b, &pylon_bundle, false);
        if built.is_none() {
            let skip_proj = bt.eq_ignore_ascii_case("AircraftCannon");
            built = build_equip_prefab(w64, &mut b, &sub_bundle, skip_proj);
        }
        let Some((model, mesh_bin, extra_pngs, tex_meta, _proj, split_plans)) = built else { continue };
        out.push(EquipOut {
            key: item.clone(),
            name: if name.is_empty() { item.clone() } else { name },
            item,
            count: places.len(),
            model,
            mesh_bin,
            extra_pngs,
            tex_meta,
            split_plans,
            placements: places,
        });
    }
    out
}

fn rel_path(nodes: &[NodeOut], host: usize, mut idx: usize) -> String {
    let mut segs: Vec<&str> = Vec::new();
    let mut guard = 0;
    while idx != host && guard < 10000 {
        guard += 1;
        segs.push(nodes[idx].n.as_str());
        let p = nodes[idx].p;
        if p < 0 {
            break;
        }
        idx = p as usize;
    }
    segs.reverse();
    segs.join("/")
}

fn build_anim(
    b: &mut Builder,
    h0: &CabHandle,
    nodes: &[NodeOut],
    host: usize,
    animator_pid: i64,
) -> Option<AnimOut> {
    let att = h0.tt_pid(animator_pid)?;
    let (cf, cp) = jpptr(att.get("m_Controller"));
    let (ccab, cpid) = resolve(h0, cf, cp)?;
    if cpid == 0 {
        return None;
    }
    let ch = b.handle(&ccab)?;
    let &(cfi, coi, ccls) = ch.by_pid.get(&cpid)?;
    if ccls != 91 {
        return None;
    }
    let lf = ch.studio.collection().serialized_files().get(cfi)?;
    let ctrl: AnimatorController =
        unity_rs_core::animator_controller::read_animator_controller(&lf.file, coi, AnimatorControllerReadLimits::default()).ok()?;

    let mut tos: HashMap<u32, String> = HashMap::new();
    for t in &ctrl.tos {
        tos.insert(t.key, t.value.clone());
    }

    // read every clip referenced by the controller once
    let mut raw_clips: HashMap<usize, AnimationClip> = HashMap::new();
    for (ci, r) in ctrl.animation_clips.iter().enumerate() {
        if r.path_id == 0 {
            continue;
        }
        let Some((kcab, kpid)) = resolve(&ch, r.file_id, r.path_id) else { continue };
        let Some(kh) = b.handle(&kcab) else { continue };
        let Some(&(_, _, kcls)) = kh.by_pid.get(&kpid) else { continue };
        if kcls != 74 {
            continue;
        }
        if let Some(clip) = kh.object(kpid).and_then(|o| o.read_animation_clip(AnimationClipReadLimits::default()).ok()) {
            raw_clips.insert(ci, clip);
        }
    }

    // pick the path base node (avatar root) whose relative paths match the most binding hashes
    let mut all_hashes: Vec<u32> = Vec::new();
    for cl in raw_clips.values() {
        for g in &cl.binding_constant.generic_bindings {
            if (1..=4).contains(&g.attribute) {
                all_hashes.push(g.path);
            }
        }
    }
    all_hashes.sort_unstable();
    all_hashes.dedup();
    let mut hash_to_node: HashMap<u32, usize> = HashMap::new();
    if all_hashes.is_empty() {
        let h = host.min(nodes.len().saturating_sub(1));
        for i in 0..nodes.len() {
            hash_to_node.insert(crc32(rel_path(nodes, h, i).as_bytes()), i);
        }
    } else {
        let mut best_match = 0usize;
        for h in 0..nodes.len().min(600) {
            let mut map: HashMap<u32, usize> = HashMap::with_capacity(nodes.len());
            for i in 0..nodes.len() {
                map.insert(crc32(rel_path(nodes, h, i).as_bytes()), i);
            }
            let mut m = 0usize;
            for p in &all_hashes {
                if map.contains_key(p) {
                    m += 1;
                }
            }
            if m > best_match {
                best_match = m;
                hash_to_node = map;
            }
        }
    }

    let mut clips: Vec<ClipOut> = Vec::new();
    let mut decoded: HashMap<usize, i32> = HashMap::new();
    let mut layers: Vec<LayerOut> = Vec::new();
    for layer in &ctrl.controller.layers {
        let Some(sm) = ctrl.controller.state_machines.get(layer.state_machine_index as usize) else { continue };
        if sm.states.is_empty() {
            continue;
        }
        let mut states: Vec<StateOut> = Vec::new();
        let mut trans: Vec<TransOut> = Vec::new();
        for (si, st) in sm.states.iter().enumerate() {
            let name = tos.get(&st.name_id).cloned().unwrap_or_else(|| format!("State{si}"));
            let mut clip_idx: i32 = -1;
            if let Some(bt) = st.blend_trees.first() {
                if let Some(nd) = bt.nodes.first() {
                    let cid = nd.clip_id as usize;
                    if let Some(clip) = raw_clips.get(&cid) {
                        if let Some(&idx) = decoded.get(&cid) {
                            clip_idx = idx;
                        } else {
                            let idx = match decode_clip(clip, &hash_to_node) {
                                Some(out) => {
                                    clips.push(out);
                                    (clips.len() - 1) as i32
                                }
                                None => -1,
                            };
                            decoded.insert(cid, idx);
                            clip_idx = idx;
                        }
                    }
                }
            }
            let speed = if st.speed.is_finite() && st.speed.abs() > 1e-6 { st.speed.abs() } else { 1.0 };
            states.push(StateOut {
                name,
                clip: clip_idx,
                lp: st.flags.looped(),
                sp: speed,
            });
            for tr in &st.transitions {
                let to = tr.destination_state as usize;
                if to < sm.states.len() {
                    let dur = if tr.transition_duration.is_finite() {
                        tr.transition_duration.max(0.0)
                    } else {
                        0.0
                    };
                    trans.push(TransOut { from: si, to, dur });
                }
            }
        }
        let default = (sm.default_state as usize).min(states.len() - 1);
        layers.push(LayerOut { default, states, trans });
    }
    if layers.is_empty() {
        return None;
    }
    let has_any_clip = layers.iter().any(|l| l.states.iter().any(|s| s.clip >= 0));
    if !has_any_clip {
        return None;
    }
    Some(AnimOut { name: ctrl.name, layers, clips })
}

// ---------------------------------------------------------------------------
// Animation clip decoding
// ---------------------------------------------------------------------------

struct StreamFrame {
    time: f32,
    keys: HashMap<i32, [f32; 4]>,
}

fn crc32(data: &[u8]) -> u32 {
    let mut crc: u32 = 0xFFFF_FFFF;
    for &b in data {
        crc ^= u32::from(b);
        for _ in 0..8 {
            let mask = (crc & 1).wrapping_neg();
            crc = (crc >> 1) ^ (0xEDB8_8320 & mask);
        }
    }
    !crc
}

fn width_of(attr: u32) -> usize {
    match attr {
        1 => 3,
        2 => 4,
        3 => 3,
        4 => 3,
        _ => 1,
    }
}

fn decode_clip(clip: &AnimationClip, hash_to_node: &HashMap<u32, usize>) -> Option<ClipOut> {
    let mc = clip.muscle_clip.as_ref()?;
    let cd = &mc.clip;
    let s_count = cd.streamed.curve_count as usize;
    let d_count = cd.dense.curve_count as usize;
    let d_frames = cd.dense.frame_count;
    let d_rate = {
        let r = cd.dense.sample_rate();
        if r.is_finite() && r > 0.0 { r } else { 30.0 }
    };
    let d_begin = {
        let t = cd.dense.begin_time();
        if t.is_finite() { t } else { 0.0 }
    };
    let const_vals: Vec<f32> = cd.constant.values.read_values(16 * 1024 * 1024).unwrap_or_default();
    let dense_samples: Vec<f32> = cd.dense.samples.read_values(64 * 1024 * 1024).unwrap_or_default();

    // streamed frames
    let words: Vec<u32> = cd.streamed.data.read_values(64 * 1024 * 1024).unwrap_or_default();
    let mut s_frames: Vec<StreamFrame> = Vec::new();
    {
        let mut i = 0usize;
        let mut guard = 0usize;
        while i + 1 < words.len() && guard < 200000 {
            guard += 1;
            let tm = f32::from_bits(words[i]);
            let nk = words[i + 1] as i32;
            i += 2;
            if nk <= 0 || nk > 100000 {
                s_frames.push(StreamFrame { time: tm, keys: HashMap::new() });
                if !tm.is_finite() {
                    break;
                }
                continue;
            }
            if i + (nk as usize) * 5 > words.len() {
                break;
            }
            let mut keys: HashMap<i32, [f32; 4]> = HashMap::with_capacity(nk as usize);
            for _ in 0..nk {
                let idx = words[i] as i32;
                let c = [
                    f32::from_bits(words[i + 1]),
                    f32::from_bits(words[i + 2]),
                    f32::from_bits(words[i + 3]),
                    f32::from_bits(words[i + 4]),
                ];
                i += 5;
                keys.insert(idx, c);
            }
            s_frames.push(StreamFrame { time: tm, keys });
            if !tm.is_finite() {
                break;
            }
        }
    }

    let mut dur = mc.stop_time;
    if !dur.is_finite() || dur <= 0.0 {
        let dense_dur = if d_frames > 0 { d_frames as f32 / d_rate } else { 0.0 };
        dur = dense_dur;
    }
    if !dur.is_finite() || dur <= 0.0 {
        dur = 1.0 / 30.0;
    }
    let frames = (((dur * 30.0).ceil() as i64) + 1).clamp(2, 601) as usize;
    let mut times: Vec<f32> = Vec::with_capacity(frames);
    for f in 0..frames {
        let t = (f as f32 / 30.0).min(dur);
        times.push(if f + 1 == frames { dur } else { t });
    }

    let eval_streamed = |curve: usize, t: f32| -> f32 {
        let ci = curve as i32;
        for fi in (0..s_frames.len()).rev() {
            let fr = &s_frames[fi];
            if fr.time.is_finite() && fr.time > t + 1e-6 {
                continue;
            }
            if !fr.time.is_finite() {
                continue;
            }
            let Some(c) = fr.keys.get(&ci) else { continue };
            let mut tau = if fr.time < -1e20 { 0.0 } else { (t - fr.time).max(0.0) };
            if let Some(next) = s_frames.get(fi + 1) {
                if next.time.is_finite() {
                    let span = next.time - fr.time;
                    if span > 1e-7 {
                        tau = tau.min(span);
                    } else {
                        tau = 0.0;
                    }
                } else {
                    tau = 0.0;
                }
            } else {
                tau = 0.0;
            }
            return ((c[0] * tau + c[1]) * tau + c[2]) * tau + c[3];
        }
        0.0
    };
    let eval_dense = |curve: usize, t: f32| -> f32 {
        if d_count == 0 || d_frames == 0 || curve < s_count {
            return 0.0;
        }
        let dc = curve - s_count;
        if dc >= d_count {
            return 0.0;
        }
        let need = d_frames.saturating_mul(d_count);
        if dense_samples.len() < need {
            return 0.0;
        }
        let x = ((t - d_begin) * d_rate).clamp(0.0, (d_frames - 1) as f32);
        let f0 = x.floor() as usize;
        let f1 = (f0 + 1).min(d_frames - 1);
        let frac = x - f0 as f32;
        let a = dense_samples[f0 * d_count + dc];
        let b = dense_samples[f1 * d_count + dc];
        a + (b - a) * frac
    };
    let const_len = const_vals.len();
    let eval_const = |curve: usize| -> f32 {
        let idx = curve.saturating_sub(s_count + d_count);
        if idx < const_len { const_vals[idx] } else { 0.0 }
    };

    let mut tracks: Vec<TrackOut> = Vec::new();
    let mut off = 0usize;
    for g in &clip.binding_constant.generic_bindings {
        let w = width_of(g.attribute);
        let start = off;
        off += w;
        if !(1..=4).contains(&g.attribute) {
            continue;
        }
        let Some(&node) = hash_to_node.get(&g.path) else { continue };
        if tracks.len() >= 600 {
            break;
        }
        if start >= s_count + d_count + const_len {
            continue;
        }
        let mut vals: Vec<f32> = Vec::with_capacity(frames * w);
        for &t in &times {
            for c in 0..w {
                let curve = start + c;
                let v = if curve < s_count {
                    eval_streamed(curve, t)
                } else if curve < s_count + d_count {
                    eval_dense(curve, t)
                } else {
                    eval_const(curve)
                };
                vals.push(if v.is_finite() { v } else { 0.0 });
            }
            if g.attribute == 2 {
                let base = vals.len() - 4;
                let n = (vals[base] * vals[base] + vals[base + 1] * vals[base + 1] + vals[base + 2] * vals[base + 2] + vals[base + 3] * vals[base + 3]).sqrt();
                if n > 1e-8 {
                    for k in 0..4 {
                        vals[base + k] /= n;
                    }
                }
            }
        }
        tracks.push(TrackOut { node: node as i32, a: g.attribute as u8, v: vals });
    }
    Some(ClipOut { name: clip.name.clone(), dur, frames: frames as u32, tracks })
}
