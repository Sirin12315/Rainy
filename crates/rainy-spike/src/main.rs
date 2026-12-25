use std::path::Path;
use std::sync::Arc;

use rainy_core::texture;
use rainy_core::texcodec::Quality;
use rainy_core::unit::{self, CabsCache, IndexData, UnitItem};
use serde_json::json;

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if let Err(err) = run(&args) {
        eprintln!("RAINY_CHECK_FAILED: {err}");
        std::process::exit(1);
    }
}

fn arg(args: &[String], i: usize) -> Result<&str, String> {
    args.get(i).map(|s| s.as_str()).ok_or_else(|| format!("missing arg #{i}"))
}

fn load_index(base: &str) -> Result<IndexData, String> {
    unit::load_index(Path::new(base)).ok_or_else(|| "index missing or version mismatch".to_string())
}

fn find_item<'a>(idx: &'a IndexData, id: &str) -> Result<&'a UnitItem, String> {
    idx.items
        .iter()
        .find(|i| i.id == id)
        .ok_or_else(|| format!("item not found: {id}"))
}

fn load_cabs(_w64: &Path, base: &Path) -> Result<Arc<CabsCache>, String> {
    let txt = std::fs::read_to_string(unit::cab_cache_path(base)).map_err(|e| e.to_string())?;
    let d: CabsCache = serde_json::from_str(&txt).map_err(|e| e.to_string())?;
    Ok(Arc::new(d))
}

fn run(args: &[String]) -> Result<(), String> {
    let cmd = args.get(1).map(|s| s.as_str()).unwrap_or("help");
    match cmd {
        "nsig" => {
            let w64 = Path::new(arg(args, 2)?);
            println!("SIG {}", unit::w64_sig(w64));
        }
        "open" => {
            let p = arg(args, 2)?;
            let mut opts = unity_rs_core::loader::AssetLoadOptions::default();
            if let Some(vs) = args.get(3) {
                let v: unity_rs_core::unity_version::UnityVersion = vs.parse().map_err(|e| format!("bad ver: {e:?}"))?;
                opts.unity_version_override = Some(v);
            }
            match unity_rs_core::studio::Studio::open_with_options(Path::new(p), opts) {
                Ok(st) => {
                    let nf = st.files().count();
                    let sf = st.collection().serialized_files().len();
                    println!("OPEN ok files={nf} serialized={sf} objects={}", st.object_count());
                    let mut cc: std::collections::BTreeMap<i32, usize> = std::collections::BTreeMap::new();
                    for o in st.objects() {
                        *cc.entry(o.class_id()).or_default() += 1;
                    }
                    println!("CLASSES {cc:?}");
                    for lf in st.collection().serialized_files() {
                        for (oi, o) in lf.file.objects.iter().enumerate() {
                            if o.class_id == 142 {
                                match lf.file.read_type_tree_value_with_limits(oi, unity_rs_core::type_tree::TypeTreeReadLimits::default()) {
                                    Ok(tv) => {
                                        let j = rainy_core::unity::type_value_to_json(&tv);
                                        for k in ["m_Name", "m_Container", "m_MainAsset", "m_AssetBundleName", "m_Dependencies", "m_IsStreamedSceneAssetBundle", "m_PathFlags"] {
                                            if let Some(v) = j.get(k) {
                                                let s = serde_json::to_string(v).unwrap_or_default();
                                                println!("AB_TT {k} {}", s.chars().take(1800).collect::<String>());
                                            }
                                        }
                                        if let Some(v) = j.get("m_PreloadTable").and_then(|v| v.as_array()) {
                                            println!("AB_TT m_PreloadTable len={}", v.len());
                                        }
                                    }
                                    Err(e) => println!("AB_TT err {e:#?}"),
                                }
                            }
                        }
                    }
                    for o in st.objects() {
                        if o.class_id() == 142 {
                            match o.read_asset_bundle(unity_rs_core::serialized::ContainerMetadataReadLimits::default()) {
                                Ok(m) => println!("AB ok name={} container={} first={:?}", m.name, m.container.len(), m.container.first().map(|c| (c.key.clone(), c.asset.path_id))),
                                Err(e) => println!("AB err {e:#?}"),
                            }
                        }
                    }
                }
                Err(e) => println!("OPEN err {e:#?}"),
            }
        }
        "idx" => {
            let game_dir = arg(args, 2)?;
            let base = arg(args, 3)?;
            let force = args.iter().any(|a| a == "--force");
            let log = |m: &str| println!("LOG {m}");
            let d = unit::build_index_with_log(game_dir, Some(Path::new(base)), force, &log)?;
            let mut counts: std::collections::BTreeMap<String, usize> = std::collections::BTreeMap::new();
            for it in &d.items {
                *counts.entry(it.cat.clone()).or_default() += 1;
            }
            println!(
                "INDEX ver={} sig={} game_dir={} w64={} items={} failed={} counts={:?}",
                d.ver,
                d.sig,
                d.game_dir,
                d.w64,
                d.items.len(),
                d.failed.len(),
                counts
            );
            for f in d.failed.iter().take(20) {
                println!("FAILED {f}");
            }
        }
        "unit" => {
            let game_dir = arg(args, 2)?;
            let base = Path::new(arg(args, 3)?);
            let ucat = arg(args, 4)?;
            let key = arg(args, 5)?;
            let bn = arg(args, 6)?;
            let cabs = unit::ensure_cabs(game_dir, Some(base), false, &|_| {})?;
            let it = unit::scan_unit_item(
                &rainy_core::paths::w64_path(game_dir).ok_or("bad game dir")?,
                &Arc::new(cabs.cabs.clone()),
                ucat,
                key,
                bn,
            )?;
            println!("{}", serde_json::to_string(&it).unwrap());
        }
        "canvas" => {
            let w64 = Path::new(arg(args, 2)?);
            let base = Path::new(arg(args, 3)?);
            let id = arg(args, 4)?;
            let out = arg(args, 5)?;
            let idx = load_index(arg(args, 3)?)?;
            let it = find_item(&idx, id)?;
            let t0 = std::time::Instant::now();
            let img = texture::read_canvas(w64, it)?;
            let png = texture::png_bytes(&img)?;
            std::fs::write(out, &png).map_err(|e| e.to_string())?;
            let (w, h) = img.dimensions();
            let luma: u64 = img.as_raw().iter().map(|&v| u64::from(v)).sum();
            println!(
                "CANVAS id={id} {w}x{h} png={} luma_sum={luma} ms={:.1} out={out}",
                png.len(),
                t0.elapsed().as_secs_f64() * 1000.0
            );
            let _ = base;
        }
        "mesh" => {
            let w64 = Path::new(arg(args, 2)?);
            let base = Path::new(arg(args, 3)?);
            let id = arg(args, 4)?;
            let idx = load_index(arg(args, 3)?)?;
            let it = find_item(&idx, id)?;
            let cabs = load_cabs(w64, base)?;
            let t0 = std::time::Instant::now();
            let m = rainy_core::mesh::build_unit_mesh(w64, &cabs, it)?;
            let bin = m.mesh_bin();
            let ms = t0.elapsed().as_secs_f64() * 1000.0;
            if let Some(out) = args.get(5) {
                std::fs::write(out, &bin).map_err(|e| e.to_string())?;
            }
            println!(
                "MESH id={id} ngon={} ntri={} verts={} uv={} idx={} {}x{} bin={} ms={:.1}",
                m.ngon,
                m.ntri,
                m.vertex_count,
                m.uvs.len() / 2,
                m.indices.len(),
                m.w,
                m.h,
                bin.len(),
                ms
            );
        }
        "scene" => {
            let w64 = Path::new(arg(args, 2)?);
            let base = Path::new(arg(args, 3)?);
            let id = arg(args, 4)?;
            let outdir = args.get(5).map(|s| s.as_str());
            let idx = load_index(arg(args, 3)?)?;
            let it = find_item(&idx, id)?;
            let cabs = load_cabs(w64, base)?;
            let cabs_map = Arc::new(cabs.cabs.clone());
            let t0 = std::time::Instant::now();
            let sc = rainy_core::scene::build_scene(w64, &cabs_map, it)?;
            let ms = t0.elapsed().as_secs_f64() * 1000.0;
            let m = &sc.model;
            println!(
                "SCENE id={id} nodes={} parts={} textures={} verts={} tris={} bin={} pngs={} anim={} ms={:.1}",
                m.nodes.len(),
                m.parts.len(),
                m.textures.len(),
                sc.vertex_count,
                sc.triangle_count,
                sc.mesh_bin.len(),
                sc.extra_pngs.iter().map(|p| p.len()).sum::<usize>(),
                m.anim.as_ref().map(|a| format!("{}L/{}C", a.layers.len(), a.clips.len())).unwrap_or_default(),
                ms
            );
            if let Some(a) = &m.anim {
                for (li, l) in a.layers.iter().enumerate() {
                    let st: Vec<String> = l.states.iter().map(|s| format!("{}[{}{} sp{:.2}]", s.name, s.clip, if s.lp { ",lp" } else { "" }, s.sp)).collect();
                    let tr: Vec<String> = l.trans.iter().map(|t| format!("{}->{} {:.3}", t.from, t.to, t.dur)).collect();
                    println!("  L{li} def={} states=[{}] trans=[{}]", l.default, st.join(" "), tr.join(" "));
                }
                for (ci, c) in a.clips.iter().enumerate() {
                    let mut attrs: std::collections::BTreeMap<u8, usize> = std::collections::BTreeMap::new();
                    for t in &c.tracks {
                        *attrs.entry(t.a).or_default() += 1;
                    }
                    println!("  clip{ci} name={} dur={:.3} frames={} tracks={} attrs={:?}", c.name, c.dur, c.frames, c.tracks.len(), attrs);
                }
            }
            for (i, t) in m.textures.iter().enumerate() {
                let nparts = m.parts.iter().filter(|p| p.tex == i as i32).count();
                let glass = m.parts.iter().filter(|p| p.glass).count();
                println!("  tex{i} {} {}x{} parts={} glass_parts={}", t.name, t.w, t.h, nparts, glass);
            }
            let mut names: std::collections::BTreeMap<String, usize> = std::collections::BTreeMap::new();
            for t in &m.textures {
                *names.entry(t.name.clone()).or_default() += 1;
            }
            if let Some(dir) = outdir {
                std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
                std::fs::write(Path::new(dir).join("model.json"), serde_json::to_string(m).unwrap()).map_err(|e| e.to_string())?;
                std::fs::write(Path::new(dir).join("mesh.bin"), &sc.mesh_bin).map_err(|e| e.to_string())?;
                for (i, p) in sc.extra_pngs.iter().enumerate() {
                    std::fs::write(Path::new(dir).join(format!("tex{}.png", i + 1)), p).map_err(|e| e.to_string())?;
                }
            }
        }
        "equips" => {
            let w64 = Path::new(arg(args, 2)?);
            let base = Path::new(arg(args, 3)?);
            let id = arg(args, 4)?;
            let outdir = args.get(5).map(|s| s.as_str());
            let idx = load_index(arg(args, 3)?)?;
            let it = find_item(&idx, id)?;
            let cabs = load_cabs(w64, base)?;
            let cabs_map = Arc::new(cabs.cabs.clone());
            let t0 = std::time::Instant::now();
            let sc = rainy_core::scene::build_scene(w64, &cabs_map, it)?;
            let scene_ms = t0.elapsed().as_secs_f64() * 1000.0;
            let defs = rainy_core::scene::load_hp_defs(base, id);
            let t1 = std::time::Instant::now();
            let eqs = rainy_core::scene::build_equips(w64, &cabs_map, &sc.model.nodes, &defs);
            println!(
                "EQUIPS id={id} hps={} out={} scene={:.1}ms equips={:.1}ms",
                defs.len(),
                eqs.len(),
                scene_ms,
                t1.elapsed().as_secs_f64() * 1000.0
            );
            for e in &eqs {
                let verts: usize = e.model.parts.iter().map(|p| p.v).sum();
                let tris: usize = e.model.parts.iter().map(|p| p.t).sum();
                let pngs: usize = e.extra_pngs.iter().map(|p| p.len()).sum();
                println!(
                    "  E key={} name={:?} count={} nodes={} parts={} tex={} verts={} tris={} bin={} pngs={}",
                    e.key,
                    e.name,
                    e.count,
                    e.model.nodes.len(),
                    e.model.parts.len(),
                    e.model.textures.len(),
                    verts,
                    tris,
                    e.mesh_bin.len(),
                    pngs
                );
                if let Some(a) = &e.model.anim {
                    for (li, l) in a.layers.iter().enumerate() {
                        let st: Vec<String> = l.states.iter().map(|s| format!("{}[{}{} sp{:.2}]", s.name, s.clip, if s.lp { ",lp" } else { "" }, s.sp)).collect();
                        let tr: Vec<String> = l.trans.iter().map(|t| format!("{}->{} {:.3}", t.from, t.to, t.dur)).collect();
                        println!("    AN L{li} def={} controller={:?} states=[{}] trans=[{}]", l.default, a.name, st.join(" "), tr.join(" "));
                    }
                    for (ci, c) in a.clips.iter().enumerate() {
                        let mut attrs: std::collections::BTreeMap<u8, usize> = std::collections::BTreeMap::new();
                        for t in &c.tracks {
                            *attrs.entry(t.a).or_default() += 1;
                        }
                        println!("    clip{ci} name={} dur={:.3} frames={} tracks={} attrs={:?}", c.name, c.dur, c.frames, c.tracks.len(), attrs);
                    }
                }
                for (ti, m) in e.tex_meta.iter().enumerate() {
                    println!(
                        "    T{} uid={} fmt={}({}) mips={} {}x{} off={} size={} resS={} bundle={} writable={} split={}",
                        ti, m.uid, m.fmt, m.fmtn, m.mips, m.w, m.h, m.off, m.size, m.ress, m.bundle, m.writable, m.split
                    );
                }
                for (ti, sp) in e.split_plans.iter().enumerate() {
                    if let Some(p) = sp {
                        println!(
                            "    S{} split cab={} bundle={} meshes={} copies={} orig={}x{}x{} orig_size={}",
                            ti, p.mesh_cab, p.mesh_bundle, p.meshes.len(), p.copies.len(), p.orig_w, p.orig_h, p.orig_mips, p.orig_size
                        );
                        for m in &p.meshes {
                            println!("      M pid={} stream_off={} orig_blob={} new_blob={}", m.pid, m.stream_off, m.orig_blob.len(), m.new_blob.len());
                        }
                    }
                }
                if let Some(dir) = outdir {
                    let d = Path::new(dir).join(&e.key);
                    let _ = std::fs::create_dir_all(&d);
                    let _ = std::fs::write(d.join("model.json"), serde_json::to_string(&e.model).unwrap_or_default());
                    let _ = std::fs::write(d.join("mesh.bin"), &e.mesh_bin);
                    let _ = std::fs::write(d.join("placements.json"), serde_json::to_string(&e.placements).unwrap_or_default());
                    for (i, p) in e.extra_pngs.iter().enumerate() {
                        let _ = std::fs::write(d.join(format!("tex{}.png", i)), p);
                    }
                }
            }
        }
        "splitwr" => {
            let w64 = Path::new(arg(args, 2)?);
            let base = Path::new(arg(args, 3)?);
            let id = arg(args, 4)?;
            let ekey = arg(args, 5)?;
            let mode = arg(args, 6)?;
            let idx = load_index(arg(args, 3)?)?;
            let it = find_item(&idx, id)?;
            let cabs = load_cabs(w64, base)?;
            let cabs_map = Arc::new(cabs.cabs.clone());
            let sc = rainy_core::scene::build_scene(w64, &cabs_map, it)?;
            let defs = rainy_core::scene::load_hp_defs(base, id);
            let eqs = rainy_core::scene::build_equips(w64, &cabs_map, &sc.model.nodes, &defs);
            let e = eqs.iter().find(|e| e.key == ekey).ok_or_else(|| format!("equip not found: {ekey}"))?;
            let ti = e
                .split_plans
                .iter()
                .position(|p| p.is_some())
                .or_else(|| e.tex_meta.iter().position(|m| texture::has_split_backup(base, &m.uid)))
                .ok_or("no split plan or backup")?;
            let meta = &e.tex_meta[ti];
            let plan = e.split_plans.get(ti).and_then(|p| p.as_ref());
            println!(
                "SPLITWR mode={mode} key={} ti={} uid={} bundle={} meta={}x{} mips={} split={} writable={} has_bak={} plan={}",
                e.key,
                ti,
                meta.uid,
                meta.bundle,
                meta.w,
                meta.h,
                meta.mips,
                meta.split,
                meta.writable,
                texture::has_split_backup(base, &meta.uid),
                plan.is_some()
            );
            match mode {
                "write" => {
                    let plan = plan.ok_or("no split plan")?;
                    let mut img = texture::decode_png_rgba(&e.extra_pngs[ti])?;
                    let (w, h) = img.dimensions();
                    for y in 0..h {
                        for x in 0..w {
                            if (512..768).contains(&x) && y < 256 {
                                let c = if ((x / 16 + y / 16) % 2) == 0 { [255u8, 0, 0, 255] } else { [0, 255, 0, 255] };
                                img.put_pixel(x, y, image::Rgba(c));
                            }
                        }
                    }
                    let t0 = std::time::Instant::now();
                    let r = texture::write_equip_texture(w64, meta, Some(plan), &img, base, Quality::Balanced)?;
                    println!(
                        "WRITE ok={} kind={} bytes={} size={} backup={} first={} ms={:.1} elapsed_ms={:.1}",
                        r.ok,
                        r.kind,
                        r.bytes,
                        r.size,
                        r.backup,
                        r.first,
                        t0.elapsed().as_secs_f64() * 1000.0,
                        r.elapsed_ms
                    );
                    let back = texture::decode_bundle_texture_rgba(w64, &meta.bundle, meta.pid, 2048)?;
                    println!(
                        "READBACK dims={:?} has_bak={} meta={:?}",
                        back.dimensions(),
                        texture::has_split_backup(base, &meta.uid),
                        texture::read_split_backup_meta(base, &meta.uid)
                    );
                    println!("READBACK px(520,10)={:?} px(540,10)={:?}", back.get_pixel(520, 10), back.get_pixel(540, 10));
                    let mbytes = std::fs::read(w64.join(&plan.mesh_bundle)).map_err(|e| e.to_string())?;
                    let mfs = rainy_core::unityfs::UnityFs::parse(&mbytes).map_err(|e| e.to_string())?;
                    let mstream = mfs.uncompressed_stream().map_err(|e| e.to_string())?;
                    for m in &plan.meshes {
                        let s = m.stream_off as usize;
                        let ok = s + m.new_blob.len() <= mstream.len() && mstream[s..s + m.new_blob.len()] == m.new_blob[..];
                        println!("MESHCHECK pid={} off={} ok={}", m.pid, m.stream_off, ok);
                    }
                }
                "restore" => {
                    let t0 = std::time::Instant::now();
                    let r = texture::restore_equip_texture(w64, meta, base)?;
                    println!(
                        "RESTORE ok={} kind={} size={} bundle={} ms={:.1} elapsed_ms={:.1} has_bak={}",
                        r.ok,
                        r.kind,
                        r.size,
                        r.bundle,
                        t0.elapsed().as_secs_f64() * 1000.0,
                        r.elapsed_ms,
                        texture::has_split_backup(base, &meta.uid)
                    );
                    let back = texture::decode_bundle_texture_rgba(w64, &meta.bundle, meta.pid, 2048)?;
                    println!("READBACK dims={:?}", back.dimensions());
                }
                "rebuild" => {
                    let bm = texture::read_split_backup_meta(base, &meta.uid).ok_or("no split backup meta")?;
                    let meshes = vec![rainy_core::scene::SplitRestoreMesh {
                        bundle: bm.mesh_bundle.clone(),
                        cab: bm.mesh_cab.clone(),
                        pids: bm.pids.clone(),
                    }];
                    match rainy_core::scene::rebuild_split_after_restore(w64, &cabs_map, &meta.cab, meta.pid, &meshes) {
                        Some((p2, atlas)) => {
                            let same = plan.map(|p| {
                                p.meshes.len() == p2.meshes.len()
                                    && p.copies.len() == p2.copies.len()
                                    && p.meshes.iter().zip(p2.meshes.iter()).all(|(a, b)| a.new_blob == b.new_blob && a.stream_off == b.stream_off)
                            });
                            println!(
                                "REBUILD ok meshes={} copies={} atlas={:?} same_plan={:?}",
                                p2.meshes.len(),
                                p2.copies.len(),
                                atlas.dimensions(),
                                same
                            );
                        }
                        None => println!("REBUILD None"),
                    }
                }
                _ => return Err(format!("unknown mode {mode}")),
            }
        }
        "meshraw" => {
            let w64 = Path::new(arg(args, 2)?);
            let bundle = arg(args, 3)?;
            let pid: i64 = arg(args, 4)?.parse().map_err(|e| format!("{e}"))?;
            let out = arg(args, 5)?;
            let path = w64.join(bundle);
            let h = rainy_core::unit::CabHandle::open_path(&path, Some(bundle.to_ascii_lowercase()))
                .ok_or_else(|| "bundle open failed".to_string())?;
            let &(fi, oi, cls) = h.by_pid.get(&pid).ok_or("pid not found")?;
            let files = h.studio.collection().serialized_files();
            let lf = &files[fi];
            let o = &lf.file.objects[oi];
            let hd = &lf.file.header;
            println!(
                "FILE path={} unity={} ver={:?} data_off={} meta={} file_size={} obj={} pid={} cls={} start={} size={}",
                lf.path, lf.file.unity_version_string, hd.version, hd.data_offset, hd.metadata_size, hd.file_size, oi, o.path_id, cls, o.byte_start, o.byte_size
            );
            let raw = lf.file.read_object_bytes(oi, 64 * 1024 * 1024).map_err(|e| format!("{e}"))?;
            std::fs::write(out, &raw).map_err(|e| e.to_string())?;
            println!("RAW len={} out={out}", raw.len());
            if let Some(t) = h.tt_of(fi, oi) {
                if args.iter().any(|a| a == "full") {
                    println!("  FULL = {}", serde_json::to_string(&t).unwrap_or_default());
                }
                for k in ["m_Name", "m_VertexCount", "m_IndexFormat", "m_KeepVertices", "m_KeepIndices", "m_SubMeshes", "m_IndexBuffer", "m_MeshCompression", "m_StreamData"] {
                    if let Some(v) = t.get(k) {
                        let s = serde_json::to_string(v).unwrap_or_default();
                        println!("  {k} = {}", s.chars().take(400).collect::<String>());
                    }
                }
                if let Some(vd) = t.get("m_VertexData") {
                    let s = serde_json::to_string(vd).unwrap_or_default();
                    println!("  m_VertexData = {}", s.chars().take(900).collect::<String>());
                    if let Some(d) = vd.get("_typelessdata").and_then(|x| x.as_str()) {
                        println!("  typeless chars={}", d.len());
                    }
                }
                if let Some(cm) = t.get("m_CompressedMesh") {
                    let s = serde_json::to_string(cm).unwrap_or_default();
                    println!("  m_CompressedMesh = {}", s.chars().take(1500).collect::<String>());
                    if let Some(uv) = cm.get("m_UV") {
                        println!("  m_UV = {}", serde_json::to_string(uv).unwrap_or_default().chars().take(600).collect::<String>());
                    }
                }
            }
        }
        "probe" => {
            let w64 = Path::new(arg(args, 2)?);
            let bundle = arg(args, 3)?;
            let path = w64.join(bundle);
            let h = rainy_core::unit::CabHandle::open_path(&path, Some(bundle.to_ascii_lowercase()))
                .ok_or_else(|| "bundle open failed".to_string())?;
            let files = h.studio.collection().serialized_files();
            let mut list: Vec<(usize, usize, i64, i32)> = Vec::new();
            for (fi, lf) in files.iter().enumerate() {
                for (oi, o) in lf.file.objects.iter().enumerate() {
                    list.push((fi, oi, o.path_id, o.class_id));
                }
            }
            let mut classes: std::collections::BTreeMap<i32, usize> = std::collections::BTreeMap::new();
            let mut gos: std::collections::HashMap<i64, (String, Vec<i64>)> = std::collections::HashMap::new();
            let mut inactive: std::collections::HashSet<i64> = std::collections::HashSet::new();
            let mut trs: std::collections::HashMap<i64, (i64, i64, [f32; 3], [f32; 4], [f32; 3])> = std::collections::HashMap::new();
            let mut desc: std::collections::HashMap<i64, String> = std::collections::HashMap::new();
            let f3 = |v: Option<&serde_json::Value>, k: &str, d: f32| -> f32 {
                v.and_then(|x| x.get(k)).and_then(|x| x.as_f64()).map(|x| x as f32).unwrap_or(d)
            };
            let ptr = |v: Option<&serde_json::Value>| -> (i32, i64) {
                match v {
                    Some(v) => (
                        v.get("m_FileID").and_then(|x| x.as_i64()).unwrap_or(0) as i32,
                        v.get("m_PathID").and_then(|x| x.as_i64()).unwrap_or(0),
                    ),
                    None => (0, 0),
                }
            };
            let mut mesh_pids: Vec<(i64, String)> = Vec::new();
            for (fi, oi, pid, cls) in &list {
                *classes.entry(*cls).or_default() += 1;
                let Some(t) = h.tt_of(*fi, *oi) else { continue };
                match *cls {
                    1 => {
                        let name = t.get("m_Name").and_then(|v| v.as_str()).unwrap_or("").to_string();
                        let mut comps = Vec::new();
                        if let Some(arr) = t.get("m_Component").and_then(|v| v.as_array()) {
                            for c in arr {
                                let p = c.get("component").or_else(|| c.get("m_Component")).unwrap_or(c);
                                let (f, pp) = ptr(Some(p));
                                if f == 0 && pp != 0 {
                                    comps.push(pp);
                                }
                            }
                        }
                        let act = match t.get("m_IsActive") {
                            Some(serde_json::Value::Bool(b)) => *b,
                            Some(v) => v.as_i64().unwrap_or(1) != 0,
                            None => true,
                        };
                        if !act { inactive.insert(*pid); }
                        gos.insert(*pid, (name, comps));
                    }
                    4 => {
                        let (_, go) = ptr(t.get("m_GameObject"));
                        let (_, fa) = ptr(t.get("m_Father"));
                        let p = t.get("m_LocalPosition");
                        let q = t.get("m_LocalRotation");
                        let s = t.get("m_LocalScale");
                        trs.insert(
                            *pid,
                            (
                                go,
                                fa,
                                [f3(p, "x", 0.0), f3(p, "y", 0.0), f3(p, "z", 0.0)],
                                [f3(q, "x", 0.0), f3(q, "y", 0.0), f3(q, "z", 0.0), f3(q, "w", 1.0)],
                                [f3(s, "x", 1.0), f3(s, "y", 1.0), f3(s, "z", 1.0)],
                            ),
                        );
                    }
                    23 | 137 => {
                        let en = match t.get("m_Enabled") {
                            Some(serde_json::Value::Bool(b)) => *b,
                            Some(v) => v.as_i64().unwrap_or(1) != 0,
                            None => true,
                        };
                        let mut s = format!("cls{cls} enabled={en}");
                        if let Some(m) = t.get("m_Mesh") {
                            let (f, pp) = ptr(Some(m));
                            s.push_str(&format!(" mesh={f}:{pp}"));
                        }
                        if let Some(arr) = t.get("m_Materials").and_then(|v| v.as_array()) {
                            let ms: Vec<String> = arr.iter().map(|m| { let (f, pp) = ptr(Some(m)); format!("{f}:{pp}") }).collect();
                            s.push_str(&format!(" mats=[{}]", ms.join(",")));
                        }
                        desc.insert(*pid, s);
                    }
                    33 => {
                        let (f, pp) = ptr(t.get("m_Mesh"));
                        desc.insert(*pid, format!("MeshFilter mesh={f}:{pp}"));
                    }
                    21 => {
                        let name = t.get("m_Name").and_then(|v| v.as_str()).unwrap_or("");
                        let lf = &files[*fi];
                        let mut tex = String::new();
                        if let Ok(mat) = unity_rs_core::material::read_material(&lf.file, *oi, unity_rs_core::material::MaterialReadLimits::default()) {
                            for te in &mat.saved_properties.texture_environments {
                                if te.name == "_MainTex" && te.value.texture.path_id != 0 {
                                    tex = format!("_MainTex={}:{} st=({:.4},{:.4},{:.4},{:.4})", te.value.texture.file_id, te.value.texture.path_id, te.value.scale[0], te.value.scale[1], te.value.offset[0], te.value.offset[1]);
                                }
                            }
                        }
                        println!("  MAT pid={pid} name={name} {tex}");
                    }
                    28 => {
                        let name = t.get("m_Name").and_then(|v| v.as_str()).unwrap_or("");
                        let w = t.get("m_Width").and_then(|v| v.as_u64()).unwrap_or(0);
                        let hh = t.get("m_Height").and_then(|v| v.as_u64()).unwrap_or(0);
                        println!("  TEX pid={pid} name={name} {w}x{hh}");
                        let fmt = t.get("m_TextureFormat").and_then(|v| v.as_i64()).unwrap_or(-1);
                        let mips = t.get("m_MipCount").and_then(|v| v.as_i64()).unwrap_or(-1);
                        let sd = t.get("m_StreamData");
                        let sp = sd.and_then(|v| v.get("path")).and_then(|v| v.as_str()).unwrap_or("");
                        let so = sd.and_then(|v| v.get("offset")).and_then(|v| v.as_u64()).unwrap_or(0);
                        let ss = sd.and_then(|v| v.get("size")).and_then(|v| v.as_u64()).unwrap_or(0);
                        println!("  TEXINFO fmt={fmt} mips={mips} stream={sp} off={so} size={ss} writable={}", rainy_core::unit::is_writable_fmt(fmt as i32));
                    }
                    43 => {
                        let name = t.get("m_Name").and_then(|v| v.as_str()).unwrap_or("").to_string();
                        mesh_pids.push((*pid, name));
                    }
                    142 => {
                        if let Some(o) = h.object(*pid) {
                            if let Ok(meta) = o.read_asset_bundle(unity_rs_core::serialized::ContainerMetadataReadLimits::default()) {
                                for c in &meta.container {
                                    println!("  CONT {} -> {} (fid {})", c.key, c.asset.path_id, c.asset.file_id);
                                }
                            }
                        }
                        let s = serde_json::to_string(&t).unwrap_or_default();
                        println!("  ASSETBUNDLE pid={pid} {}", s.chars().take(300).collect::<String>());
                    }
                    _ => {}
                }
            }
            for (mpid, mname) in &mesh_pids {
                if let Some(o) = h.object(*mpid) {
                    if let Ok(geo) = o.read_mesh(unity_rs_core::mesh::MeshReadLimits::default()) {
                        let vs = &geo.mesh.vertices;
                        let mut mn = [f32::INFINITY; 3];
                        let mut mx = [f32::NEG_INFINITY; 3];
                        for v in vs {
                            for k in 0..3 {
                                mn[k] = mn[k].min(v[k]);
                                mx[k] = mx[k].max(v[k]);
                            }
                        }
                        let tris: usize = geo.mesh.sub_meshes.iter().map(|s| s.indices.len() / 3).sum();
                        let has_uv = geo.mesh.uv0.as_ref().map(|u| u.len()).unwrap_or(0);
                        println!("  MESH pid={mpid} name={mname} verts={} tris={} uv0={} bbox=({:.3},{:.3},{:.3})..({:.3},{:.3},{:.3}) skin={}", vs.len(), tris, has_uv, mn[0], mn[1], mn[2], mx[0], mx[1], mx[2], geo.mesh.skin.is_some());
                    }
                }
            }
            for e in h.externals.iter() { println!("  EXTERNS {:?}", e); }
            println!("PROBE {bundle} objects={} classes={:?}", list.len(), classes);
            let mut kids: std::collections::HashMap<i64, Vec<i64>> = std::collections::HashMap::new();
            for (tp, (_, fa, _, _, _)) in &trs {
                kids.entry(*fa).or_default().push(*tp);
            }
            for v in kids.values_mut() {
                v.sort_by_key(|t| gos.get(&trs[t].0).map(|x| x.0.clone()).unwrap_or_default());
            }
            fn dump(
                tp: i64,
                depth: usize,
                trs: &std::collections::HashMap<i64, (i64, i64, [f32; 3], [f32; 4], [f32; 3])>,
                gos: &std::collections::HashMap<i64, (String, Vec<i64>)>,
                desc: &std::collections::HashMap<i64, String>,
                kids: &std::collections::HashMap<i64, Vec<i64>>,
                inactive: &std::collections::HashSet<i64>,
            ) {
                let (go, _, p, q, s) = &trs[&tp];
                let (name, comps) = gos.get(go).cloned().unwrap_or(("?".into(), vec![]));
                let mut extra: Vec<String> = Vec::new();
                for c in &comps {
                    if let Some(d) = desc.get(c) {
                        extra.push(d.clone());
                    }
                }
                let pad = "  ".repeat(depth + 1);
                let mut line = format!("{pad}{}{} t=({:.2},{:.2},{:.2}) r=({:.2},{:.2},{:.2},{:.2}) s=({:.2},{:.2},{:.2})", if inactive.contains(go) { "[OFF] " } else { "" }, name, p[0], p[1], p[2], q[0], q[1], q[2], q[3], s[0], s[1], s[2]);
                if !extra.is_empty() {
                    line.push_str(&format!("  [{}]", extra.join(" | ")));
                }
                println!("{line}");
                if depth < 12 {
                    for k in kids.get(&tp).cloned().unwrap_or_default() {
                        dump(k, depth + 1, trs, gos, desc, kids, inactive);
                    }
                }
            }
            for root in kids.get(&0).cloned().unwrap_or_default() {
                dump(root, 0, &trs, &gos, &desc, &kids, &inactive);
            }
        }
        "classify" => {
            let w64 = Path::new(arg(args, 2)?);
            let listfile = arg(args, 3)?;
            let txt = std::fs::read_to_string(listfile).map_err(|e| e.to_string())?;
            for line in txt.lines() {
                let bundle = line.trim();
                if bundle.is_empty() {
                    continue;
                }
                let path = w64.join(bundle);
                let Some(h) = rainy_core::unit::CabHandle::open_path(&path, Some(bundle.to_ascii_lowercase())) else {
                    println!("{bundle}\tOPEN_FAIL");
                    continue;
                };
                let files = h.studio.collection().serialized_files();
                let mut list: Vec<(usize, usize, i64, i32)> = Vec::new();
                for (fi, lf) in files.iter().enumerate() {
                    for (oi, o) in lf.file.objects.iter().enumerate() {
                        list.push((fi, oi, o.path_id, o.class_id));
                    }
                }
                let ptr = |v: Option<&serde_json::Value>| -> i64 {
                    match v {
                        Some(v) if v.get("m_FileID").and_then(|x| x.as_i64()).unwrap_or(0) == 0 => v.get("m_PathID").and_then(|x| x.as_i64()).unwrap_or(0),
                        _ => 0,
                    }
                };
                let mut gos: std::collections::HashMap<i64, (String, Vec<i64>)> = std::collections::HashMap::new();
                let mut trs: std::collections::HashMap<i64, (i64, i64)> = std::collections::HashMap::new();
                let mut has_geo: std::collections::HashSet<i64> = std::collections::HashSet::new();
                for (fi, oi, pid, cls) in &list {
                    let Some(t) = h.tt_of(*fi, *oi) else { continue };
                    match *cls {
                        1 => {
                            let name = t.get("m_Name").and_then(|v| v.as_str()).unwrap_or("").to_string();
                            let mut comps = Vec::new();
                            if let Some(arr) = t.get("m_Component").and_then(|v| v.as_array()) {
                                for c in arr {
                                    let p = c.get("component").or_else(|| c.get("m_Component")).unwrap_or(c);
                                    let pp = ptr(Some(p));
                                    if pp != 0 {
                                        comps.push(pp);
                                    }
                                }
                            }
                            gos.insert(*pid, (name, comps));
                        }
                        4 => {
                            let go = ptr(t.get("m_GameObject"));
                            let fa = ptr(t.get("m_Father"));
                            trs.insert(*pid, (go, fa));
                        }
                        33 => {
                            let m = t.get("m_Mesh").and_then(|x| x.get("m_PathID")).and_then(|x| x.as_i64()).unwrap_or(0);
                            if m != 0 {
                                has_geo.insert(*pid);
                            }
                        }
                        _ => {}
                    }
                }
                let mut kids: std::collections::HashMap<i64, Vec<i64>> = std::collections::HashMap::new();
                for (tp, (_, fa)) in &trs {
                    kids.entry(*fa).or_default().push(*tp);
                }
                let mut mount: Vec<String> = Vec::new();
                let mut proj: Vec<String> = Vec::new();
                let mut pyl: Vec<String> = Vec::new();
                fn walk2(
                    tp: i64,
                    in_proj: bool,
                    in_pyl: bool,
                    gos: &std::collections::HashMap<i64, (String, Vec<i64>)>,
                    trs: &std::collections::HashMap<i64, (i64, i64)>,
                    has_geo: &std::collections::HashSet<i64>,
                    kids: &std::collections::HashMap<i64, Vec<i64>>,
                    mount: &mut Vec<String>,
                    proj: &mut Vec<String>,
                    pyl: &mut Vec<String>,
                ) {
                    let (go, _) = &trs[&tp];
                    let (name, comps) = match gos.get(go) {
                        Some(x) => x,
                        None => return,
                    };
                    let p = in_proj || name.ends_with("_Projectile");
                    let py = in_pyl || name.to_ascii_lowercase().ends_with("_pylon");
                    if comps.iter().any(|c| has_geo.contains(c)) {
                        if py && pyl.len() < 6 {
                            pyl.push(name.clone());
                        }
                        let v: &mut Vec<String> = if p { &mut *proj } else { &mut *mount };
                        if v.len() < 6 {
                            v.push(name.clone());
                        }
                    }
                    for k in kids.get(&tp).cloned().unwrap_or_default() {
                        walk2(k, p, py, gos, trs, has_geo, kids, mount, proj, pyl);
                    }
                }
                for root in kids.get(&0).cloned().unwrap_or_default() {
                    walk2(root, false, false, &gos, &trs, &has_geo, &kids, &mut mount, &mut proj, &mut pyl);
                }
                println!("{bundle}\tM{}\tP{}\t{}\t{}\tY{}\t{}", mount.len(), proj.len(), mount.join(","), proj.join(","), pyl.len(), pyl.join(","));
            }
        }
        "thumb" => {
            let w64 = Path::new(arg(args, 2)?);
            let base = arg(args, 3)?;
            let id = arg(args, 4)?;
            let thumb_base = arg(args, 5)?;
            let size: u32 = args.get(6).map(|s| s.parse().unwrap_or(256)).unwrap_or(256);
            let idx = load_index(base)?;
            let it = find_item(&idx, id)?;
            let t0 = std::time::Instant::now();
            let p = texture::make_thumb(w64, it, Path::new(thumb_base), size);
            let sz = std::fs::metadata(&p).map(|m| m.len()).unwrap_or(0);
            println!(
                "THUMB id={id} path={p} bytes={sz} ms={:.1}",
                t0.elapsed().as_secs_f64() * 1000.0
            );
        }
        "write" => {
            let w64 = Path::new(arg(args, 2)?);
            let base = Path::new(arg(args, 3)?);
            let id = arg(args, 4)?;
            let png = arg(args, 5)?;
            let q = match args.get(6).map(|s| s.as_str()).unwrap_or("balanced") {
                "fast" => Quality::Fast,
                "quality" => Quality::Quality,
                _ => Quality::Balanced,
            };
            let idx = load_index(arg(args, 3)?)?;
            let it = find_item(&idx, id)?;
            let img = texture::decode_png_rgb(&std::fs::read(png).map_err(|e| e.to_string())?)?;
            let r = texture::write_texture(w64, it, &img, base, q)?;
            println!("WRITE {}", serde_json::to_string(&r).unwrap());
        }
        "restore" => {
            let w64 = Path::new(arg(args, 2)?);
            let base = Path::new(arg(args, 3)?);
            let id = arg(args, 4)?;
            let idx = load_index(arg(args, 3)?)?;
            let it = find_item(&idx, id)?;
            let r = texture::restore_texture(w64, it, base)?;
            println!("RESTORE {}", serde_json::to_string(&r).unwrap());
        }
        "modified" => {
            let base = Path::new(arg(args, 2)?);
            println!("MODIFIED {}", serde_json::to_string(&texture::modified_set(base)).unwrap());
        }
        "meta" => {
            let key = arg(args, 2)?;
            println!("NAMES {} {:?}", rainy_core::meta::name_count(), rainy_core::meta::unit_names(key));
        }
        "rawinfo" => {
            let w64 = Path::new(arg(args, 2)?);
            let base = arg(args, 3)?;
            let id = arg(args, 4)?;
            let idx = load_index(base)?;
            let it = find_item(&idx, id)?;
            let raw = texture::read_raw_slice(w64, it)?;
            let luma: u64 = raw.iter().map(|&v| u64::from(v)).sum();
            println!("RAW id={id} len={} sum={luma}", raw.len());
        }
        "texpng" => {
            let w64 = Path::new(arg(args, 2)?);
            let bundle = arg(args, 3)?;
            let pid: i64 = arg(args, 4)?.parse().map_err(|e| format!("{e}"))?;
            let out = arg(args, 5)?;
            let img = texture::decode_bundle_texture_rgba(w64, bundle, pid, 4096)?;
            let png = texture::rgba_png_bytes(&img)?;
            std::fs::write(out, &png).map_err(|e| e.to_string())?;
            println!("TEXPNG {}x{} bytes={} -> {out}", img.width(), img.height(), png.len());
        }
        "decallist" => {
            let base = Path::new(arg(args, 2)?);
            let list = rainy_core::decal::list(base);
            let modified = list.iter().filter(|d| d.modified).count();
            println!("DECALS total={} modified={modified}", list.len());
            for d in list.iter().take(3) {
                println!("  {} | {} | {} | modified={}", d.name, d.zh, d.en, d.modified);
            }
        }
        "decalwrite" => {
            let w64 = Path::new(arg(args, 2)?);
            let base = Path::new(arg(args, 3)?);
            let name = arg(args, 4)?;
            let png = arg(args, 5)?;
            let def = rainy_core::decal::find(name).ok_or_else(|| format!("unknown decal {name}"))?;
            let img = texture::decode_png_rgba(&std::fs::read(png).map_err(|e| e.to_string())?)?;
            let r = rainy_core::decal::write_decal(w64, &def, &img, base, Quality::Balanced)?;
            println!("DECALWRITE {}", serde_json::to_string(&r).unwrap());
        }
        "decalrestore" => {
            let w64 = Path::new(arg(args, 2)?);
            let base = Path::new(arg(args, 3)?);
            let name = arg(args, 4)?;
            let def = rainy_core::decal::find(name).ok_or_else(|| format!("unknown decal {name}"))?;
            let r = rainy_core::decal::restore_decal(w64, &def, base)?;
            println!("DECALRESTORE {}", serde_json::to_string(&r).unwrap());
        }
        "decalthumb" => {
            let w64 = Path::new(arg(args, 2)?);
            let base = Path::new(arg(args, 3)?);
            let name = arg(args, 4)?;
            let out = arg(args, 5)?;
            let size: u32 = args.get(6).map(|s| s.parse().unwrap_or(128)).unwrap_or(128);
            let def = rainy_core::decal::find(name).ok_or_else(|| format!("unknown decal {name}"))?;
            let bytes = rainy_core::decal::thumb_png(w64, &def, base, size)?;
            std::fs::write(out, &bytes).map_err(|e| e.to_string())?;
            println!("DECALTHUMB {} bytes={} -> {out}", name, bytes.len());
        }
        "avatarlist" => {
            let base = Path::new(arg(args, 2)?);
            let all = rainy_core::avatar::list(base);
            let modified = all.iter().filter(|a| a.modified).count();
            println!("AVATARS total={} modified={modified}", all.len());
            for a in all.iter().filter(|a| a.modified) {
                println!("  {} | {} | {}", a.name, a.zh, a.en);
            }
        }
        "avatarcur" => {
            let w64 = Path::new(arg(args, 2)?);
            let name = arg(args, 3)?;
            let out_dir = arg(args, 4)?;
            let def = rainy_core::avatar::find(name).ok_or_else(|| format!("unknown avatar {name}"))?;
            let t0 = std::time::Instant::now();
            let cur = rainy_core::avatar::current_pngs(w64, &def)?;
            std::fs::write(format!("{out_dir}/avatar_W.png"), &cur.w_png).map_err(|e| e.to_string())?;
            std::fs::write(format!("{out_dir}/avatar_I.png"), &cur.i_png).map_err(|e| e.to_string())?;
            println!("AVATARCUR {name} w={}B i={}B ms={:.1}", cur.w_png.len(), cur.i_png.len(), t0.elapsed().as_secs_f64() * 1000.0);
        }
        "avatarwrite" => {
            let w64 = Path::new(arg(args, 2)?);
            let base = Path::new(arg(args, 3)?);
            let name = arg(args, 4)?;
            let png = arg(args, 5)?;
            let def = rainy_core::avatar::find(name).ok_or_else(|| format!("unknown avatar {name}"))?;
            let img = texture::decode_png_rgba(&std::fs::read(png).map_err(|e| e.to_string())?)?;
            let r = rainy_core::avatar::write_avatar(w64, &def, &img, base, Quality::Balanced)?;
            println!("AVATARWRITE {}", serde_json::to_string(&r).unwrap());
        }
        "avatarrestore" => {
            let w64 = Path::new(arg(args, 2)?);
            let base = Path::new(arg(args, 3)?);
            let name = arg(args, 4)?;
            let def = rainy_core::avatar::find(name).ok_or_else(|| format!("unknown avatar {name}"))?;
            let r = rainy_core::avatar::restore_avatar(w64, &def, base)?;
            println!("AVATARRESTORE {}", serde_json::to_string(&r).unwrap());
        }
        "resraw" => {
            let path = Path::new(arg(args, 2)?);
            let out = arg(args, 3)?;
            let bytes = std::fs::read(path).map_err(|e| e.to_string())?;
            let fs = rainy_core::unityfs::UnityFs::parse(&bytes).map_err(|e| e.to_string())?;
            let stream = fs.uncompressed_stream().map_err(|e| e.to_string())?;
            for e in &fs.entries {
                if e.flags & 4 == 0 {
                    let a = e.offset as usize;
                    let b = a + e.size as usize;
                    std::fs::write(out, &stream[a..b]).map_err(|e| e.to_string())?;
                    println!("RESRAW {} off={} size={} -> {out}", e.path, e.offset, e.size);
                }
            }
        }
        "fsinfo" => {
            let path = Path::new(arg(args, 2)?);
            let bytes = std::fs::read(path).map_err(|e| e.to_string())?;
            let fs = rainy_core::unityfs::UnityFs::parse(&bytes).map_err(|e| e.to_string())?;
            println!(
                "FS ver={} uver={} rev={} flags=0x{:x} blocks={} stream_len={} file_len={}",
                fs.version,
                fs.unity_version,
                fs.unity_revision,
                fs.flags,
                fs.blocks.len(),
                fs.stream_len(),
                bytes.len()
            );
            for (i, b) in fs.blocks.iter().enumerate().take(6) {
                println!("  B[{i}] unc={} comp={} flags=0x{:x}", b.uncompressed_size, b.compressed.len(), b.flags);
            }
            if fs.blocks.len() > 6 {
                let last = fs.blocks.last().unwrap();
                println!("  B[last] unc={} comp={} flags=0x{:x}", last.uncompressed_size, last.compressed.len(), last.flags);
            }
            for e in &fs.entries {
                println!("  E off={} size={} flags={} path={}", e.offset, e.size, e.flags, e.path);
            }
            match unity_rs_core::studio::Studio::open(path) {
                Ok(st) => {
                    for lf in st.collection().serialized_files() {
                        println!(
                            "  SF path={} objs={} externals={}",
                            lf.path,
                            lf.file.objects.len(),
                            lf.file.externals.len()
                        );
                    }
                    for r in st.collection().resources() {
                        println!("  RES path={} len={}", r.path, r.region.len());
                    }
                    for o in st.objects() {
                        if o.class_id() == 83 {
                            println!("  CLIP pid={} size={} name={:?}", o.path_id(), o.byte_size(), o.name());
                        }
                    }
                }
                Err(e) => println!("  STUDIO_ERR {e}"),
            }
        }
        "vlist" => {
            let path = arg(args, 2)?;
            let pack = rainy_core::voice::load_voice_pack(path)?;
            println!(
                "VPACK entries={} resource={}",
                pack.entries.len(),
                pack.resource.len()
            );
            for e in &pack.entries {
                println!(
                    "  {} pid={} name={} off={} size={} len={} ch={} freq={} codec={}",
                    e.index, e.path_id, e.name, e.offset, e.size, e.length, e.channels, e.freq, e.codec
                );
            }
        }
        "vwav" => {
            let path = arg(args, 2)?;
            let name = arg(args, 3)?;
            let out = arg(args, 4)?;
            let pack = rainy_core::voice::load_voice_pack(path)?;
            let entry = pack
                .entry_by_name(name)
                .ok_or_else(|| format!("entry not found: {name}"))?
                .clone();
            let wav = pack.decode_entry_wav(&entry)?;
            std::fs::write(out, &wav).map_err(|e| e.to_string())?;
            let (_, sr, ch) = rainy_core::audio::load_wav_bytes(&wav)?;
            println!(
                "WAV name={} bytes={} sr={} ch={} frames={}",
                name,
                wav.len(),
                sr,
                ch,
                wav.len().saturating_sub(44) / (2 * ch as usize)
            );
        }
        "vbuild" => {
            let path = arg(args, 2)?;
            let mapfile = arg(args, 3)?;
            let out = arg(args, 4)?;
            let keep = args.get(5).map(|s| s != "0").unwrap_or(true);
            let map_txt = std::fs::read_to_string(mapfile).map_err(|e| e.to_string())?;
            let map_val: serde_json::Value = serde_json::from_str(&map_txt).map_err(|e| e.to_string())?;
            let mut reps = std::collections::HashMap::new();
            for (k, v) in map_val.as_object().ok_or("map must be object")? {
                reps.insert(k.clone(), v.as_str().unwrap_or("").to_string());
            }
            let pack = rainy_core::voice::load_voice_pack(path)?;
            let stats = rainy_core::voice::build_voice_bundle(&pack, &reps, out, keep, None)?;
            println!("STATS {}", serde_json::to_string(&stats).map_err(|e| e.to_string())?);
            let p2 = rainy_core::voice::load_voice_pack(out)?;
            let cont = p2.entries.windows(2).all(|w| w[1].offset == w[0].offset + w[0].size);
            let end_ok = p2.entries.last().map(|e| e.offset + e.size == p2.resource_size() as u64).unwrap_or(false);
            println!(
                "VERIFY entries={} resource={} contiguous={} end_ok={}",
                p2.entries.len(),
                p2.resource_size(),
                cont,
                end_ok
            );
            for e in &p2.entries {
                if reps.contains_key(&e.name) {
                    println!("  AFTER {} off={} size={} len={} ch={} freq={} codec={}", e.name, e.offset, e.size, e.length, e.channels, e.freq, e.codec);
                    let wav = p2.decode_entry_wav(e)?;
                    println!("  DECODED {} bytes={}", e.name, wav.len());
                }
            }
        }
        "scmp" => {
            let game_dir = arg(args, 2)?;
            let old_path = arg(args, 3)?;
            let txt = std::fs::read_to_string(old_path).map_err(|e| e.to_string())?;
            let old: serde_json::Value = serde_json::from_str(&txt).map_err(|e| e.to_string())?;
            let old_bundles = old["bundles"].as_array().cloned().unwrap_or_default();
            let t0 = std::time::Instant::now();
            let bundles = rainy_core::sfx::scan(game_dir, true, None)?;
            println!("SCAN bundles={} elapsed_ms={}", bundles.len(), t0.elapsed().as_millis());
            let mut old_map = std::collections::BTreeMap::new();
            for b in &old_bundles {
                old_map.insert(b["file"].as_str().unwrap_or("").to_string(), b.clone());
            }
            let mut diffs = 0usize;
            for b in &bundles {
                let Some(ob) = old_map.remove(&b.file) else {
                    println!("EXTRA {}", b.file);
                    diffs += 1;
                    continue;
                };
                let nb = serde_json::to_value(b).map_err(|e| e.to_string())?;
                if nb["category"] != ob["category"]
                    || nb["pack_type"] != ob["pack_type"]
                    || nb["size"] != ob["size"]
                    || nb["clips"] != ob["clips"]
                {
                    diffs += 1;
                    println!("DIFF {}", b.file);
                    if nb["category"] != ob["category"] {
                        println!("  cat {} != {}", nb["category"], ob["category"]);
                    }
                    if nb["size"] != ob["size"] {
                        println!("  size {} != {}", nb["size"], ob["size"]);
                    }
                    let nc = nb["clips"].as_array().cloned().unwrap_or_default();
                    let oc = ob["clips"].as_array().cloned().unwrap_or_default();
                    if nc.len() != oc.len() {
                        println!("  clip count {} != {}", nc.len(), oc.len());
                    }
                    for (i, (a, c)) in nc.iter().zip(oc.iter()).enumerate() {
                        if a != c {
                            println!("  clip[{i}] {a} != {c}");
                            break;
                        }
                    }
                }
            }
            for f in old_map.keys() {
                println!("MISSING {}", f);
                diffs += 1;
            }
            println!("SCMP diffs={diffs} old={} new={}", old_bundles.len(), bundles.len());
        }
        "blist" => {
            let assets = arg(args, 2)?;
            let pack = rainy_core::builtin::load_builtin_pack(assets, "")?;
            println!("BPACK file={} entries={} res_size={}", pack.file, pack.entries.len(), pack.resource_size());
            for e in pack.entries.iter().take(8) {
                println!("  {} name={} off={} size={} len={} ch={} freq={} src={}", e.index, e.name, e.offset, e.size, e.length, e.channels, e.freq, e.source);
            }
            if let Some(e) = pack.entries.first() {
                let wav = pack.decode_entry_wav(e)?;
                println!("  DECODED {} bytes={}", e.name, wav.len());
            }
        }
        "bcmp" => {
            let game_dir = arg(args, 2)?;
            let old_path = arg(args, 3)?;
            let txt = std::fs::read_to_string(old_path).map_err(|e| e.to_string())?;
            let old: serde_json::Value = serde_json::from_str(&txt).map_err(|e| e.to_string())?;
            let t0 = std::time::Instant::now();
            let files = rainy_core::builtin::scan(game_dir, None)?;
            println!("BSCAN files={} elapsed_ms={}", files.len(), t0.elapsed().as_millis());
            let new_val = serde_json::to_value(&files).map_err(|e| e.to_string())?;
            let old_files = old["files"].as_array().cloned().unwrap_or_default();
            let new_files = new_val.as_array().cloned().unwrap_or_default();
            let mut diffs = 0usize;
            let mut old_map = std::collections::BTreeMap::new();
            for f in &old_files {
                old_map.insert(
                    format!("{}|{}", f["file"].as_str().unwrap_or(""), f["category"].as_str().unwrap_or("")),
                    f.clone(),
                );
            }
            for f in &new_files {
                let key = format!("{}|{}", f["file"].as_str().unwrap_or(""), f["category"].as_str().unwrap_or(""));
                match old_map.remove(&key) {
                    None => {
                        println!("EXTRA {key}");
                        diffs += 1;
                    }
                    Some(of) => {
                        if &of != f {
                            diffs += 1;
                            println!("DIFF {key} old_clips={} new_clips={}", of["clips"].as_array().map(|a| a.len()).unwrap_or(0), f["clips"].as_array().map(|a| a.len()).unwrap_or(0));
                            if of["clips"] != f["clips"] {
                                let oc = of["clips"].as_array().cloned().unwrap_or_default();
                                let nc = f["clips"].as_array().cloned().unwrap_or_default();
                                for (a, c) in nc.iter().zip(oc.iter()) {
                                    if a != c {
                                        println!("  clip {a} != {c}");
                                        break;
                                    }
                                }
                            } else {
                                println!("  size/source differ: old_size={} new_size={} old_src={} new_src={}", of["size"], f["size"], of["source"], f["source"]);
                            }
                        }
                    }
                }
            }
            for k in old_map.keys() {
                println!("MISSING {k}");
                diffs += 1;
            }
            println!("BCMP diffs={diffs} old={} new={}", old_files.len(), new_files.len());
        }
        "bwav" => {
            let assets = arg(args, 2)?;
            let name = arg(args, 3)?;
            let out = arg(args, 4)?;
            let dd = Path::new(assets).parent().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default();
            let pack = rainy_core::builtin::load_builtin_pack(assets, &dd)?;
            let e = pack.entries.iter().find(|e| e.name == name).ok_or_else(|| format!("not found {name}"))?;
            let wav = pack.decode_entry_wav(e)?;
            std::fs::write(out, &wav).map_err(|e| e.to_string())?;
            println!("BWAV {} bytes={}", name, wav.len());
        }
        "dself" => {
            let res = rainy_core::dsp::selfcheck();
            let mut fail = 0usize;
            for (nm, ok, msg) in &res {
                if !ok {
                    fail += 1;
                }
                println!("  [{}] {} {}", if *ok { "OK" } else { "FAIL" }, nm, msg);
            }
            println!("SELFCHECK total={} fail={}", res.len(), fail);
            if fail > 0 {
                return Err(format!("dsp selfcheck failed: {fail}"));
            }
        }
        "dnum" => {
            let outdir = Path::new(arg(args, 2)?);
            std::fs::create_dir_all(outdir).map_err(|e| e.to_string())?;
            run_dnum(outdir)?;
        }
        "amatch" => {
            let folder = arg(args, 2)?;
            let cat_path = arg(args, 3)?;
            let bcat_path = arg(args, 4)?;
            let outdir = Path::new(arg(args, 5)?);
            std::fs::create_dir_all(outdir).map_err(|e| e.to_string())?;
            let cat_val: serde_json::Value =
                serde_json::from_str(&std::fs::read_to_string(cat_path).map_err(|e| e.to_string())?)
                    .map_err(|e| e.to_string())?;
            let bcat_val: serde_json::Value =
                serde_json::from_str(&std::fs::read_to_string(bcat_path).map_err(|e| e.to_string())?)
                    .map_err(|e| e.to_string())?;
            let mut aa: Vec<rainy_core::sfx::BundleInfo> = Vec::new();
            for b in cat_val["bundles"].as_array().cloned().unwrap_or_default() {
                aa.push(serde_json::from_value(b).map_err(|e| e.to_string())?);
            }
            let mut bi: Vec<rainy_core::builtin::BuiltinFile> = Vec::new();
            for f in bcat_val["files"].as_array().cloned().unwrap_or_default() {
                bi.push(serde_json::from_value(f).map_err(|e| e.to_string())?);
            }
            let entries = rainy_core::automatch::entries_from_catalog(&aa, &bi);
            let files = rainy_core::automatch::iter_audio(folder, true);
            let t0 = std::time::Instant::now();
            let (matches, stats) = rainy_core::automatch::match_files(&files, &entries, 0.55, true, None);
            let ms = t0.elapsed().as_millis();
            println!(
                "AMATCH files={} entries={} ms={} stats={}",
                files.len(),
                entries.len(),
                ms,
                stats
            );
            let mj = serde_json::to_string_pretty(&matches).map_err(|e| e.to_string())?;
            std::fs::write(outdir.join("auto_matches.json"), mj).map_err(|e| e.to_string())?;
            let ej = serde_json::to_string_pretty(&entries).map_err(|e| e.to_string())?;
            std::fs::write(outdir.join("auto_entries.json"), ej).map_err(|e| e.to_string())?;
            let n_map = rainy_core::automatch::write_map(&matches, &outdir.join("auto_map.txt").to_string_lossy(), 0.0)?;
            let n_rep = rainy_core::automatch::write_report(&matches, &outdir.join("auto_report.csv").to_string_lossy())?;
            println!("AMATCH map_rows={n_map} report_rows={n_rep}");
        }
        "pk" => {
            let ops_path = arg(args, 2)?;
            run_pk(ops_path)?;
        }
        other => {
            println!("{}", json!({"usage": "nsig|idx|unit|canvas|mesh|thumb|write|restore|modified|meta|rawinfo|fsinfo|vlist|vwav|vbuild|scmp|blist|bcmp|bwav|dself|dnum|amatch|pk", "got": other}));
            return Err(format!("unknown command {other}"));
        }
    }
    Ok(())
}

fn run_dnum(outdir: &Path) -> Result<(), String> {
    use rainy_core::dsp::{self, Buffer, PlaceClip};

    struct Dumper {
        outdir: std::path::PathBuf,
        manifest: Vec<String>,
        notes: Vec<String>,
        errors: Vec<String>,
        extras: Vec<String>,
    }
    impl Dumper {
        fn dump(&mut self, key: &str, b: &Buffer) -> Result<(), String> {
            let mut raw = Vec::with_capacity(b.samples.len() * 4);
            for s in &b.samples {
                raw.extend_from_slice(&s.to_le_bytes());
            }
            std::fs::write(self.outdir.join(format!("{key}.f32")), raw).map_err(|e| e.to_string())?;
            self.manifest.push(format!(
                "buffer\t{}\t{}\t{}\t{}\t{}\t{:.8}\t{:.8}\t{:.8}\t{}",
                key,
                b.name,
                b.frames(),
                b.ch,
                b.sr,
                b.peak_db(),
                b.rms_db(),
                dsp::gated_rms_db(b),
                b.size_bytes()
            ));
            self.extras.push(format!("info\t{}\t{}", key, b.info()));
            Ok(())
        }
        fn note(&mut self, key: &str, v: &serde_json::Value) {
            self.notes.push(format!("{}\t{}", key, v));
        }
        fn error(&mut self, key: &str, e: String) {
            self.errors.push(format!("{}\t{}", key, e));
        }
    }
    let mut d = Dumper {
        outdir: outdir.to_path_buf(),
        manifest: Vec::new(),
        notes: Vec::new(),
        errors: Vec::new(),
        extras: Vec::new(),
    };

    fn sig_mono(sr: u32, secs: f32) -> Buffer {
        let n = (sr as f32 * secs) as usize;
        let mut s = Vec::with_capacity(n);
        for i in 0..n {
            let t = i as f32 / sr as f32;
            s.push((2.0f32 * std::f32::consts::PI * 440.0 * t).sin() * 0.5);
        }
        Buffer::with_name(s, 1, sr, "mono_tone")
    }
    fn sig_stereo(sr: u32, secs: f32) -> Buffer {
        let n = (sr as f32 * secs) as usize;
        let mut s = Vec::with_capacity(n * 2);
        for i in 0..n {
            let t = i as f32 / sr as f32;
            let l = (2.0f32 * std::f32::consts::PI * 220.0 * t).sin() * 0.4
                + (2.0f32 * std::f32::consts::PI * 660.0 * t).sin() * 0.1;
            let r = (2.0f32 * std::f32::consts::PI * 330.0 * t).sin() * 0.3 + 0.05;
            s.push(l);
            s.push(r);
        }
        Buffer::with_name(s, 2, sr, "stereo_mix")
    }
    fn sig_quiet(sr: u32, secs: f32) -> Buffer {
        let n = (sr as f32 * secs) as usize;
        let mut s = Vec::with_capacity(n);
        for i in 0..n {
            let t = i as f32 / sr as f32;
            s.push((2.0f32 * std::f32::consts::PI * 500.0 * t).sin() * 0.05);
        }
        Buffer::with_name(s, 1, sr, "quiet")
    }

    let mono = sig_mono(44100, 1.0);
    let stereo = sig_stereo(48000, 0.85);
    let quiet = sig_quiet(22050, 0.5);
    let lead = {
        let mut s = vec![0f32; 4410];
        s.extend_from_slice(&mono.samples[..13230]);
        s.extend(std::iter::repeat(0f32).take(4410));
        Buffer::with_name(s, 1, 44100, "lead_tail")
    };
    d.dump("base_mono", &mono)?;
    d.dump("base_stereo", &stereo)?;
    d.dump("base_quiet", &quiet)?;
    d.dump("base_lead", &lead)?;

    d.dump("resample_down", &dsp::resample(&stereo, 22050))?;
    d.dump("resample_up", &dsp::resample(&mono, 48000))?;
    d.dump("resample_same", &dsp::resample(&mono, 44100))?;
    d.dump("speed_up", &dsp::change_speed(&mono, 1.5)?)?;
    d.dump("speed_down", &dsp::change_speed(&stereo, 0.8)?)?;
    d.dump("stretch_13", &dsp::time_stretch(&mono, 1.3)?)?;
    d.dump("stretch_075", &dsp::time_stretch(&mono, 0.75)?)?;
    d.dump("stretch_1", &dsp::time_stretch(&mono, 1.0)?)?;
    d.dump("pitch_up5", &dsp::change_pitch(&mono, 5.0)?)?;
    d.dump("pitch_dn3", &dsp::change_pitch(&mono, -3.0)?)?;
    d.dump("trim", &dsp::trim(&stereo, 1000, 9000)?)?;
    d.dump("delete", &dsp::delete_range(&stereo, 500, 2000)?)?;
    d.dump("silrange", &dsp::silence_range(&stereo, 100, 300)?)?;
    d.dump("fadein", &dsp::fade_in(&stereo, 50.0))?;
    d.dump("fadeout", &dsp::fade_out(&stereo, 50.0))?;
    d.dump("declick", &dsp::declick(&stereo, 3.0))?;
    d.dump("trimsil", &dsp::trim_silence(&lead, -50.0, 5.0, 10.0)?)?;
    d.dump("normalize", &dsp::normalize(&stereo, -1.0)?)?;
    d.dump("gain", &dsp::gain(&mono, 3.5))?;
    d.dump("reverse", &dsp::reverse(&stereo))?;
    d.dump("to_ch1", &dsp::to_channels(&stereo, 1))?;
    d.dump("to_ch2", &dsp::to_channels(&mono, 2))?;
    d.dump("to_ch3", &dsp::to_channels(&stereo, 3))?;
    d.dump("silence", &dsp::silence(&stereo, 250.0))?;
    d.dump("concat", &dsp::concat(&[mono.clone(), quiet.clone()], None, None, 100.0)?)?;
    d.dump(
        "mix",
        &dsp::mix(&[mono.clone(), quiet.clone()], Some(&[0.0, -6.0]), None, None, true)?,
    )?;
    let four = [mono.clone(), mono.clone(), mono.clone(), mono.clone()];
    let mx4 = dsp::mix(&four, None, None, None, true)?;
    if let Some(n) = &mx4.note {
        d.note("mix4", n);
    }
    d.dump("mix4", &mx4)?;
    let spec_xf = vec![
        PlaceClip { buf: mono.clone(), start_ms: 0.0, track: 0 },
        PlaceClip { buf: quiet.clone(), start_ms: 800.0, track: 0 },
        PlaceClip { buf: stereo.clone(), start_ms: 500.0, track: 1 },
    ];
    let pxf = dsp::place(&spec_xf, None, None, "crossfade", true)?;
    if let Some(n) = &pxf.note {
        d.note("place_xf", n);
    }
    d.dump("place_xf", &pxf)?;
    let pmx = dsp::place(&spec_xf, None, None, "mix", false)?;
    d.dump("place_mix", &pmx)?;
    let spec_guard = vec![
        PlaceClip { buf: mono.clone(), start_ms: 0.0, track: 0 },
        PlaceClip { buf: mono.clone(), start_ms: 0.0, track: 1 },
        PlaceClip { buf: mono.clone(), start_ms: 0.0, track: 2 },
    ];
    let pguard = dsp::place(&spec_guard, None, None, "crossfade", true)?;
    if let Some(n) = &pguard.note {
        d.note("place_guard", n);
    }
    d.dump("place_guard", &pguard)?;
    let lp = dsp::make_loop(&stereo, 30.0)?;
    d.dump("loop", &lp)?;
    d.extras.push(format!("seam\tseam_stereo\t{:.8}", dsp::seam_error(&stereo)));
    d.extras.push(format!("seam\tseam_loop\t{:.8}", dsp::seam_error(&lp)));

    let (mn, mx) = dsp::envelope(&stereo, 0, stereo.frames() as i64, 120);
    let mut raw = Vec::with_capacity(mn.len() * 4);
    for v in mn.iter().chain(mx.iter()) {
        raw.extend_from_slice(&v.to_le_bytes());
    }
    std::fs::write(outdir.join("env_stereo.f32"), raw).map_err(|e| e.to_string())?;
    d.extras.push(format!("env\tenv_stereo\t{}", mn.len()));

    let (ml, n1) = dsp::match_loudness_simple(&quiet, Some(&mono), None)?;
    d.note("matchloud", &n1);
    d.dump("matchloud", &ml)?;
    {
        let mut hot_s = mono.samples.clone();
        hot_s.extend(std::iter::repeat(0.9f32).take(100));
        let hot = Buffer::with_name(hot_s, 1, 44100, "hot");
        let ref2 = Buffer::with_name(mono.samples.iter().map(|v| *v * 3.0).collect(), 1, 44100, "ref2");
        let (ml2, n2) = dsp::match_loudness_simple(&hot, Some(&ref2), None)?;
        d.note("matchloud_lim", &n2);
        d.dump("matchloud_lim", &ml2)?;
    }
    let (mt, nt) = dsp::match_loudness_simple(&mono, None, Some(-20.0))?;
    d.note("matchloud_target", &nt);
    d.dump("matchloud_target", &mt)?;
    {
        let q = Buffer::new(vec![0.0f32; 1000], 1, 44100);
        match dsp::match_loudness_simple(&q, Some(&mono), None) {
            Ok(_) => d.error("matchloud_silent", "no error".into()),
            Err(e) => d.error("matchloud_silent", e),
        }
        let ref_silent = Buffer::new(vec![0.0f32; 1000], 1, 44100);
        match dsp::match_loudness_simple(&mono, Some(&ref_silent), None) {
            Ok(_) => d.error("matchloud_ref_silent", "no error".into()),
            Err(e) => d.error("matchloud_ref_silent", e),
        }
    }

    let apply_cases: Vec<(&str, &str, &Buffer)> = vec![
        ("apply_trimsil", "trim-silence=-50,5,10", &lead),
        ("apply_loud", "loudness=-20", &lead),
        ("apply_fade", "fade=5", &stereo),
        ("apply_pitch2", "pitch=2", &mono),
        ("apply_speed09", "speed=0.9", &stereo),
        ("apply_stretch12", "stretch=1.2", &mono),
        ("apply_ch1", "channels=1", &stereo),
        ("apply_norm", "normalize=-2.5", &stereo),
        ("apply_gain", "gain=+1.5", &stereo),
        ("apply_rev", "reverse", &stereo),
        ("apply_dc", "dc", &stereo),
        ("apply_sil", "silence=120", &stereo),
        ("apply_rate", "rate=22050", &stereo),
        ("apply_loop", "loop=25", &stereo),
        ("apply_trim", "trim=100,500", &stereo),
        ("apply_delete", "delete=100,500", &stereo),
        ("apply_silrange", "silence-range=100,500", &stereo),
        ("apply_fadein", "fade-in=7", &stereo),
        ("apply_fadeout", "fade-out=7", &stereo),
        ("apply_declick", "declick=4", &stereo),
        ("apply_speed12", "speed=1.2", &mono),
        ("apply_stretch08", "stretch=0.8", &mono),
        ("apply_comment", "  # comment", &stereo),
    ];
    for (key, spec, b) in apply_cases {
        match dsp::apply_op(b, spec) {
            Ok(r) => d.dump(key, &r)?,
            Err(e) => d.error(key, e),
        }
    }
    match dsp::apply_op(&stereo, "bogus=1") {
        Ok(_) => d.error("apply_unknown", "no error".into()),
        Err(e) => d.error("apply_unknown", e),
    }
    match dsp::trim(&stereo, 300, 100) {
        Ok(_) => d.error("trim_empty", "no error".into()),
        Err(e) => d.error("trim_empty", e),
    }
    match dsp::trim_silence(&Buffer::new(vec![0f32; 2000], 1, 44100), -50.0, 5.0, 10.0) {
        Ok(_) => d.error("trimsil_silent", "no error".into()),
        Err(e) => d.error("trimsil_silent", e),
    }
    match dsp::normalize(&Buffer::new(vec![0f32; 2000], 1, 44100), -1.0) {
        Ok(_) => d.error("norm_silent", "no error".into()),
        Err(e) => d.error("norm_silent", e),
    }
    match dsp::change_speed(&mono, 0.0) {
        Ok(_) => d.error("speed_zero", "no error".into()),
        Err(e) => d.error("speed_zero", e),
    }
    match dsp::time_stretch(&mono, -1.101) {
        Ok(_) => d.error("stretch_neg", "no error".into()),
        Err(e) => d.error("stretch_neg", e),
    }
    match dsp::delete_range(&stereo, 0, 99999) {
        Ok(_) => d.error("delete_all", "no error".into()),
        Err(e) => d.error("delete_all", e),
    }
    match dsp::delete_range(&stereo, 100, 100) {
        Ok(_) => d.error("delete_empty", "no error".into()),
        Err(e) => d.error("delete_empty", e),
    }

    let mut out = String::new();
    out.push_str(&d.manifest.join("\n"));
    out.push('\n');
    out.push_str(&d.extras.join("\n"));
    out.push('\n');
    std::fs::write(outdir.join("manifest.tsv"), out).map_err(|e| e.to_string())?;
    std::fs::write(outdir.join("notes.tsv"), format!("{}\n", d.notes.join("\n"))).map_err(|e| e.to_string())?;
    std::fs::write(outdir.join("errors.tsv"), format!("{}\n", d.errors.join("\n"))).map_err(|e| e.to_string())?;
    println!(
        "DNUM buffers={} notes={} errors={} extras={}",
        d.manifest.len(),
        d.notes.len(),
        d.errors.len(),
        d.extras.len()
    );
    for e in &d.errors {
        println!("  ERR {e}");
    }
    Ok(())
}

fn jstr(v: &serde_json::Value, key: &str) -> String {
    v.get(key).and_then(|x| x.as_str()).unwrap_or("").to_string()
}

fn jbool(v: &serde_json::Value, key: &str, default: bool) -> bool {
    v.get(key).and_then(|x| x.as_bool()).unwrap_or(default)
}

fn short_bundle_pk(fn_: &str) -> String {
    let mut s = if fn_.ends_with(".bundle") {
        fn_[..fn_.len() - 7].to_string()
    } else {
        fn_.to_string()
    };
    for p in [
        "contentseparated_assets_assets_addressables_content_",
        "contentseparated_assets_assets_content_",
        "contentseparated_assets_scriptableobjects_",
        "contentseparated_assets_assets_",
        "contentseparated_content_",
        "contentseparated_",
    ] {
        if let Some(rest) = s.strip_prefix(p) {
            s = rest.to_string();
            break;
        }
    }
    s
}

fn run_pk(ops_path: &str) -> Result<(), String> {
    use rainy_core::pack;
    let txt = std::fs::read_to_string(ops_path).map_err(|e| e.to_string())?;
    let doc: serde_json::Value = serde_json::from_str(&txt).map_err(|e| e.to_string())?;
    let ops = doc.get("ops").and_then(|v| v.as_array()).cloned().unwrap_or_default();
    for op in ops {
        let kind = jstr(&op, "op");
        let t0 = std::time::Instant::now();
        let mut out = serde_json::Map::new();
        out.insert("op".into(), json!(kind));
        match kind.as_str() {
            "export_voice" => {
                let path = jstr(&op, "path");
                let name = jstr(&op, "name");
                let author = jstr(&op, "author");
                let lang = jstr(&op, "lang");
                let bundle = jstr(&op, "bundle");
                let mut logs: Vec<String> = Vec::new();
                let mut items: Vec<pack::PackItem> = Vec::new();
                for it in op.get("items").and_then(|v| v.as_array()).cloned().unwrap_or_default() {
                    let slot = jstr(&it, "name");
                    let rep = jstr(&it, "rep");
                    let mut item: Option<pack::PackItem> = None;
                    let mut err: Option<String> = None;
                    if !rep.is_empty() && std::path::Path::new(&rep).is_file() {
                        match rainy_core::dsp::load(&rep, Some(&slot)) {
                            Ok(buf) => item = Some(pack::PackItem::from_buffer(&slot, "", &buf, "replace")),
                            Err(ex) => err = Some(ex),
                        }
                    } else if let Some(pkpath) = it.get("pack").and_then(|v| v.as_str()) {
                        let entn = jstr(&it, "entry");
                        let r = (|| -> Result<Vec<u8>, String> {
                            let pk = rainy_core::voice::load_voice_pack(pkpath)?;
                            let e = pk
                                .entries
                                .iter()
                                .find(|e| e.name == entn)
                                .ok_or_else(|| format!("条目不存在: {entn}"))?
                                .clone();
                            pk.decode_entry_wav(&e)
                        })();
                        match r {
                            Ok(blob) => match rainy_core::dsp::load_bytes(&blob, &slot) {
                                Ok(buf) => {
                                    item = Some(pack::PackItem {
                                        name: slot.clone(),
                                        bundle: String::new(),
                                        blob,
                                        freq: buf.sr,
                                        channels: buf.channels(),
                                        seconds: rainy_core::voice::round3(buf.duration()),
                                        source: "original".into(),
                                    })
                                }
                                Err(ex) => err = Some(ex),
                            },
                            Err(ex) => err = Some(ex),
                        }
                    } else if let Some(assets) = it.get("assets").and_then(|v| v.as_str()) {
                        let entn = jstr(&it, "entry");
                        let dd = std::path::Path::new(assets)
                            .parent()
                            .map(|p| p.to_string_lossy().into_owned())
                            .unwrap_or_default();
                        let r = (|| -> Result<Vec<u8>, String> {
                            let pk = rainy_core::builtin::load_builtin_pack(assets, &dd)?;
                            let e = pk
                                .entries
                                .iter()
                                .find(|e| e.name == entn)
                                .ok_or_else(|| format!("条目不存在: {entn}"))?
                                .clone();
                            pk.decode_entry_wav(&e)
                        })();
                        match r {
                            Ok(blob) => match rainy_core::dsp::load_bytes(&blob, &slot) {
                                Ok(buf) => {
                                    item = Some(pack::PackItem {
                                        name: slot.clone(),
                                        bundle: String::new(),
                                        blob,
                                        freq: buf.sr,
                                        channels: buf.channels(),
                                        seconds: rainy_core::voice::round3(buf.duration()),
                                        source: "original".into(),
                                    })
                                }
                                Err(ex) => err = Some(ex),
                            },
                            Err(ex) => err = Some(ex),
                        }
                    } else if rep.is_empty()
                        || !std::path::Path::new(&rep).is_file()
                    {
                        err = Some("替换文件已丢失".into());
                    }
                    if let Some(pi) = item {
                        items.push(pi);
                    } else if let Some(ex) = err {
                        logs.push(format!("  导出跳过 {slot}：{ex}"));
                    }
                }
                let mut lg = |s: &str| logs.push(s.to_string());
                match pack::voice_pack_export(&path, &name, &author, &lang, &bundle, &items, &mut lg) {
                    Ok(n) => {
                        out.insert("ok".into(), json!(true));
                        out.insert("n".into(), json!(n));
                    }
                    Err(e) => {
                        out.insert("ok".into(), json!(false));
                        out.insert("err".into(), json!(e));
                    }
                }
                out.insert("logs".into(), json!(logs));
            }
            "export_sfx" => {
                let path = jstr(&op, "path");
                let name = jstr(&op, "name");
                let author = jstr(&op, "author");
                let mut logs: Vec<String> = Vec::new();
                let mut items: Vec<pack::PackItem> = Vec::new();
                for it in op.get("items").and_then(|v| v.as_array()).cloned().unwrap_or_default() {
                    let nm = jstr(&it, "name");
                    let bf = jstr(&it, "bundle");
                    let rep = jstr(&it, "rep");
                    let mut item: Option<pack::PackItem> = None;
                    let mut err: Option<String> = None;
                    if !rep.is_empty() && std::path::Path::new(&rep).is_file() {
                        match rainy_core::dsp::load(&rep, Some(&nm)) {
                            Ok(buf) => item = Some(pack::PackItem::from_buffer(&nm, &bf, &buf, "replace")),
                            Err(ex) => err = Some(ex),
                        }
                    } else if let Some(pkpath) = it.get("pack").and_then(|v| v.as_str()) {
                        let entn = jstr(&it, "entry");
                        let r = (|| -> Result<Vec<u8>, String> {
                            let pk = rainy_core::voice::load_voice_pack(pkpath)?;
                            let e = pk
                                .entries
                                .iter()
                                .find(|e| e.name == entn)
                                .ok_or_else(|| format!("条目不存在: {entn}"))?
                                .clone();
                            pk.decode_entry_wav(&e)
                        })();
                        match r {
                            Ok(blob) => match rainy_core::dsp::load_bytes(&blob, &nm) {
                                Ok(buf) => {
                                    item = Some(pack::PackItem {
                                        name: nm.clone(),
                                        bundle: bf.clone(),
                                        blob,
                                        freq: buf.sr,
                                        channels: buf.channels(),
                                        seconds: rainy_core::voice::round3(buf.duration()),
                                        source: "original".into(),
                                    })
                                }
                                Err(ex) => err = Some(ex),
                            },
                            Err(ex) => err = Some(ex),
                        }
                    } else if let Some(assets) = it.get("assets").and_then(|v| v.as_str()) {
                        let entn = jstr(&it, "entry");
                        let dd = it
                            .get("data_dir")
                            .and_then(|v| v.as_str())
                            .map(|s| s.to_string())
                            .unwrap_or_else(|| {
                                std::path::Path::new(assets)
                                    .parent()
                                    .map(|p| p.to_string_lossy().into_owned())
                                    .unwrap_or_default()
                            });
                        let r = (|| -> Result<Vec<u8>, String> {
                            let pk = rainy_core::builtin::load_builtin_pack(assets, &dd)?;
                            let e = pk
                                .entries
                                .iter()
                                .find(|e| e.name == entn)
                                .ok_or_else(|| format!("条目不存在: {entn}"))?
                                .clone();
                            pk.decode_entry_wav(&e)
                        })();
                        match r {
                            Ok(blob) => match rainy_core::dsp::load_bytes(&blob, &nm) {
                                Ok(buf) => {
                                    item = Some(pack::PackItem {
                                        name: nm.clone(),
                                        bundle: bf.clone(),
                                        blob,
                                        freq: buf.sr,
                                        channels: buf.channels(),
                                        seconds: rainy_core::voice::round3(buf.duration()),
                                        source: "original".into(),
                                    })
                                }
                                Err(ex) => err = Some(ex),
                            },
                            Err(ex) => err = Some(ex),
                        }
                    } else {
                        err = Some("替换文件已丢失".into());
                    }
                    if let Some(pi) = item {
                        items.push(pi);
                    } else if let Some(ex) = err {
                        logs.push(format!("  导出跳过 {nm}@{}：{ex}", short_bundle_pk(&bf)));
                    }
                }
                let mut lg = |s: &str| logs.push(s.to_string());
                match pack::sfx_pack_export(&path, &name, &author, &items, &mut lg) {
                    Ok(n) => {
                        out.insert("ok".into(), json!(true));
                        out.insert("n".into(), json!(n));
                    }
                    Err(e) => {
                        out.insert("ok".into(), json!(false));
                        out.insert("err".into(), json!(e));
                    }
                }
                out.insert("logs".into(), json!(logs));
            }
            "import_voice" => {
                let path = jstr(&op, "path");
                let base = jstr(&op, "base_dir");
                let overwrite = jbool(&op, "overwrite", true);
                let existing: std::collections::HashSet<String> = op
                    .get("existing")
                    .and_then(|v| v.as_array())
                    .cloned()
                    .unwrap_or_default()
                    .iter()
                    .filter_map(|x| x.as_str().map(|s| s.to_string()))
                    .collect();
                match pack::voice_pack_import(&path, &base, &existing, overwrite) {
                    Ok(r) => {
                        out.insert("ok".into(), json!(true));
                        out.insert("written".into(), json!(r.written));
                        out.insert("info".into(), json!(r.info));
                        out.insert("out_dir".into(), json!(r.out_dir));
                        out.insert("updates".into(), json!(r.updates));
                        out.insert("skipped_dup".into(), json!(r.skipped_dup));
                        out.insert("bad".into(), json!(r.bad));
                    }
                    Err(e) => {
                        out.insert("ok".into(), json!(false));
                        out.insert("err".into(), json!(e));
                    }
                }
            }
            "import_sfx" => {
                let path = jstr(&op, "path");
                let base = jstr(&op, "base_dir");
                let overwrite = jbool(&op, "overwrite", true);
                let pairs = |key: &str| -> Vec<(String, String)> {
                    op.get(key)
                        .and_then(|v| v.as_array())
                        .cloned()
                        .unwrap_or_default()
                        .iter()
                        .filter_map(|p| {
                            let a = p.as_array()?;
                            Some((a.first()?.as_str()?.to_string(), a.get(1)?.as_str()?.to_string()))
                        })
                        .collect()
                };
                let existing: std::collections::HashSet<(String, String)> = pairs("existing").into_iter().collect();
                let known: std::collections::HashSet<(String, String)> = pairs("known").into_iter().collect();
                let mut by_name: std::collections::HashMap<String, Vec<(String, String)>> = std::collections::HashMap::new();
                if let Some(serde_json::Value::Object(m)) = op.get("by_name") {
                    for (k, v) in m {
                        let mut lst = Vec::new();
                        if let Some(arr) = v.as_array() {
                            for p in arr {
                                if let Some(a) = p.as_array() {
                                    if let (Some(b), Some(n)) = (a.first().and_then(|x| x.as_str()), a.get(1).and_then(|x| x.as_str())) {
                                        lst.push((b.to_string(), n.to_string()));
                                    }
                                }
                            }
                        }
                        by_name.insert(k.clone(), lst);
                    }
                }
                match pack::sfx_pack_import(&path, &base, &existing, overwrite, &known, &by_name) {
                    Ok(r) => {
                        out.insert("ok".into(), json!(true));
                        out.insert("written".into(), json!(r.written));
                        out.insert("info".into(), json!(r.info));
                        out.insert("out_dir".into(), json!(r.out_dir));
                        out.insert("updates".into(), json!(r.updates));
                        out.insert("skipped_dup".into(), json!(r.skipped_dup));
                        out.insert("unknown".into(), json!(r.unknown));
                        out.insert("bad".into(), json!(r.bad));
                    }
                    Err(e) => {
                        out.insert("ok".into(), json!(false));
                        out.insert("err".into(), json!(e));
                    }
                }
            }
            "read_manifest" => {
                let path = jstr(&op, "path");
                match pack::read_manifest(&path) {
                    Ok(m) => {
                        out.insert("ok".into(), json!(true));
                        out.insert("manifest".into(), m);
                    }
                    Err(e) => {
                        out.insert("ok".into(), json!(false));
                        out.insert("err".into(), json!(e));
                    }
                }
            }
            "reps_save" => {
                let base = jstr(&op, "base_dir");
                let mut t = pack::RepTable::default();
                for p in op.get("voice").and_then(|v| v.as_array()).cloned().unwrap_or_default() {
                    if let Some(a) = p.as_array() {
                        let k = a.first().and_then(|x| x.as_str()).unwrap_or("");
                        let v = a.get(1).and_then(|x| x.as_str()).unwrap_or("");
                        t.set_voice(k, v);
                    }
                }
                for row in op.get("sfx").and_then(|v| v.as_array()).cloned().unwrap_or_default() {
                    if let Some(a) = row.as_array() {
                        let b = a.first().and_then(|x| x.as_str()).unwrap_or("");
                        let n = a.get(1).and_then(|x| x.as_str()).unwrap_or("");
                        let w = a.get(2).and_then(|x| x.as_str()).unwrap_or("");
                        t.set_sfx(b, n, w);
                    }
                }
                pack::save_reps(&base, &t);
                out.insert("ok".into(), json!(true));
            }
            "reps_load" => {
                let base = jstr(&op, "base_dir");
                let r = pack::load_reps(&base);
                out.insert("ok".into(), json!(true));
                out.insert("logs".into(), json!(r.logs));
                out.insert("used_backup".into(), json!(r.used_backup));
                out.insert("voice".into(), json!(r.table.voice));
                out.insert("sfx".into(), json!(r.table.sfx));
                out.insert("reps_path".into(), json!(pack::reps_path(&base)));
            }
            "cfg_save" => {
                let base = jstr(&op, "base_dir");
                let mut cfg: Vec<(String, String)> = Vec::new();
                for p in op.get("pairs").and_then(|v| v.as_array()).cloned().unwrap_or_default() {
                    if let Some(a) = p.as_array() {
                        let k = a.first().and_then(|x| x.as_str()).unwrap_or("");
                        let v = a.get(1).and_then(|x| x.as_str()).unwrap_or("");
                        pack::cfg_set(&mut cfg, k, v);
                    }
                }
                pack::save_cfg(&base, &cfg);
                out.insert("ok".into(), json!(true));
            }
            "cfg_load" => {
                let base = jstr(&op, "base_dir");
                let cfg = pack::load_cfg(&base);
                out.insert("ok".into(), json!(true));
                out.insert("cfg".into(), json!(cfg));
            }
            "vpk_safe" => {
                let mut res = Vec::new();
                for n in op.get("names").and_then(|v| v.as_array()).cloned().unwrap_or_default() {
                    res.push(pack::vpk_safe(n.as_str().unwrap_or("")));
                }
                out.insert("ok".into(), json!(true));
                out.insert("results".into(), json!(res));
            }
            other => {
                out.insert("ok".into(), json!(false));
                out.insert("err".into(), json!(format!("unknown op {other}")));
            }
        }
        out.insert("ms".into(), json!(t0.elapsed().as_millis()));
        println!("PK {}", serde_json::Value::Object(out));
    }
    Ok(())
}
