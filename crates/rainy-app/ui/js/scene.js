// Rainy 三维贴图视口：Three.js 场景层级/蒙皮/动画 + 直接在 UV 画布上涂抹/擦除/取色/填充。

import * as THREE from 'three';
import { OrbitControls } from '../vendor/OrbitControls.js';
import { computeBoundsTree, disposeBoundsTree, acceleratedRaycast } from 'three-mesh-bvh';

THREE.BufferGeometry.prototype.computeBoundsTree = computeBoundsTree;
THREE.BufferGeometry.prototype.disposeBoundsTree = disposeBoundsTree;
THREE.Mesh.prototype.raycast = acceleratedRaycast;

const DEG = Math.PI / 180;
const IDENTITY = new THREE.Matrix4();
const ATTR_W = { 1: 3, 2: 4, 3: 3, 4: 3 };

function num(v, d) {
  return Number.isFinite(v) ? v : d;
}

function b64Buf(b64) {
  let bin;
  try {
    bin = atob(b64 || '');
  } catch (_) {
    throw new Error('模型数据解码失败（base64 无效）');
  }
  const n = bin.length;
  const u8 = new Uint8Array(n);
  for (let i = 0; i < n; i++) u8[i] = bin.charCodeAt(i);
  return u8.buffer;
}

function loadImage(b64) {
  return new Promise((resolve, reject) => {
    if (!b64) {
      reject(new Error('贴图数据为空'));
      return;
    }
    const img = new Image();
    img.onload = () => resolve(img);
    img.onerror = () => reject(new Error('贴图 PNG 解码失败'));
    img.src = 'data:image/png;base64,' + b64;
  });
}

function parseParts(buf, model) {
  const dv = new DataView(buf);
  let off = 0;
  const parts = [];
  const need = (n) => {
    if (off + n > buf.byteLength) throw new Error('模型数据长度不足');
  };
  const count = model && Array.isArray(model.parts) ? model.parts.length : 1;
  for (let pi = 0; pi < count; pi++) {
    need(8);
    const vc = dv.getUint32(off, true);
    off += 4;
    const tc = dv.getUint32(off, true);
    off += 4;
    need(vc * 12 + vc * 8 + tc * 12 + 4);
    const pos = new Float32Array(buf, off, vc * 3);
    off += vc * 12;
    const uv = new Float32Array(buf, off, vc * 2);
    off += vc * 8;
    const idx = new Uint32Array(buf, off, tc * 3);
    off += tc * 12;
    const hasSkin = dv.getUint32(off, true) === 1;
    off += 4;
    let skin = null;
    if (hasSkin) {
      need(4);
      const nb = dv.getUint32(off, true);
      off += 4;
      need(nb * 4 + nb * 64 + vc * 16 + vc * 16);
      const boneNodes = new Int32Array(buf, off, nb);
      off += nb * 4;
      const bind = new Float32Array(buf, off, nb * 16);
      off += nb * 64;
      const sIdx = new Uint32Array(buf, off, vc * 4);
      off += vc * 16;
      const sW = new Float32Array(buf, off, vc * 4);
      off += vc * 16;
      skin = { nb, boneNodes, bind, sIdx, sW };
    }
    parts.push({ vc, tc, pos, uv, idx, skin });
  }
  return parts;
}

export function createViewer(canvas, hooks = {}) {
  const hint = hooks.onHint || (() => {});
  const onError = hooks.onError || (() => {});

  const uvCanvas = document.createElement('canvas');
  uvCanvas.width = 4;
  uvCanvas.height = 4;
  const ctx = uvCanvas.getContext('2d', { willReadFrequently: true });

  const renderer = new THREE.WebGLRenderer({ canvas, antialias: true, alpha: true });
  renderer.setPixelRatio(Math.min(window.devicePixelRatio || 1, 2));
  renderer.outputColorSpace = THREE.SRGBColorSpace;
  renderer.toneMapping = THREE.ACESFilmicToneMapping;
  renderer.toneMappingExposure = 1.15;

  const scene = new THREE.Scene();
  const camera = new THREE.PerspectiveCamera(36, 1, 0.001, 100000);

  const controls = new OrbitControls(camera, canvas);
  controls.mouseButtons = { LEFT: -1, MIDDLE: THREE.MOUSE.DOLLY, RIGHT: THREE.MOUSE.ROTATE };
  controls.enableDamping = true;
  controls.dampingFactor = 0.09;

  scene.add(new THREE.HemisphereLight(0xdbe6ff, 0x514334, 2.4));
  const sun = new THREE.DirectionalLight(0xffedda, 3.1);
  sun.position.set(1, 2, 1);
  scene.add(sun);
  const fillLight = new THREE.DirectionalLight(0x8aaaff, 1.5);
  fillLight.position.set(-1, 0.4, -1);
  scene.add(fillLight);

  function makeUvTexture() {
    const t = new THREE.CanvasTexture(uvCanvas);
    t.colorSpace = THREE.SRGBColorSpace;
    t.flipY = true;
    t.wrapS = THREE.RepeatWrapping;
    t.wrapT = THREE.RepeatWrapping;
    t.anisotropy = Math.min(8, renderer.capabilities.getMaxAnisotropy());
    return t;
  }

  let texture = makeUvTexture();

  const material = new THREE.MeshStandardMaterial({
    map: texture,
    roughness: 0.72,
    metalness: 0.1,
    side: THREE.DoubleSide,
  });

  // three.js r187 对 CanvasTexture 走 texStorage2D 不可变存储，尺寸在首次上传时写死；
  // 复用同一个纹理对象再改 uvCanvas 尺寸会让 texSubImage2D 越界（GL INVALID_VALUE 1281），
  // 纹理退回旧尺寸/旧内容（甚至整帧不再更新），表现为几乎所有单位贴图错乱。
  // 换单位时重建纹理（新 Source → 重新 texStorage2D 分配当前尺寸）。
  function resetUvTexture() {
    const old = texture;
    const next = makeUvTexture();
    texture = next;
    material.map = next;
    material.needsUpdate = true;
    try {
      old.dispose();
    } catch (_) {
      /* ignore */
    }
  }

  const glassMaterial = new THREE.MeshStandardMaterial({
    color: 0x9fc4e8,
    roughness: 0.08,
    metalness: 0.2,
    transparent: true,
    opacity: 0.24,
    depthWrite: false,
    side: THREE.DoubleSide,
  });

  const raycaster = new THREE.Raycaster();
  raycaster.firstHitOnly = true;
  const pointer = new THREE.Vector2();

  let root = null;
  let paintables = [];
  let skinned = [];
  let ownedGeos = [];
  let ownedMats = [];
  let ownedTexs = [];
  let nodeObjs = [];
  let restPos = [];
  let restQuat = [];
  let restScale = [];
  let dummyBone = null;
  let anim = null;
  let shipRig = null;
  let modelCenter = new THREE.Vector3(0, 0, 0);
  let modelRadius = 1;
  let tool = 0;
  let color = [255, 70, 70];
  let brushSize = 12;
  let editable = false;
  let painting = false;
  let lastScreen = null;
  let strokeTouched = false;
  let strokeCount = 0;
  let changed = 0;
  let loadToken = 0;
  let pngToken = 0;
  // 船模上摆放图片（startPlacement 进入）：实时预览 + 视口叠加选框/手柄，不改动 uvCanvas。
  let place = null;
  let placeSvg = null;
  let placeFrameEl = null;
  let placeHandleEls = null;
  let placeRotEl = null;
  let equipToken = 0;
  let equipGroups = [];
  let equipPaint = null;
  let decalLayers = [];
  let decalLayerDefs = [];

  const HANDLE_KEYS = ['nw', 'n', 'ne', 'e', 'se', 's', 'sw', 'w'];
  const HANDLE_CURSOR = {
    nw: 'nwse-resize', se: 'nwse-resize', ne: 'nesw-resize', sw: 'nesw-resize',
    n: 'ns-resize', s: 'ns-resize', e: 'ew-resize', w: 'ew-resize',
  };
  const PLACE_HS = 5; // 手柄半边长（CSS px）
  const PLACE_HIT = 9; // 手柄命中半径（CSS px）
  const _v4 = new THREE.Vector4();
  const _m3 = new THREE.Matrix3();

  const _qA = new THREE.Quaternion();
  const _qB = new THREE.Quaternion();
  const _eu = new THREE.Euler();
  const _sph = new THREE.Sphere();
  const _box = new THREE.Box3();
  const _box2 = new THREE.Box3();
  const _v3 = new THREE.Vector3();
  const _qTmp = new THREE.Quaternion();
  const EMPTY = {};

  // 贴在模型上的图片（贴纸）区域：单击先延迟落笔，若紧接着第二下则视为双击贴纸，进入调整而不落笔
  let stickerClick = null;
  let suppressClickPaint = false;

  function cancelStickerPending() {
    if (stickerClick) {
      clearTimeout(stickerClick.timer);
      stickerClick = null;
    }
  }

  function firePendingStickerClick() {
    const pc = stickerClick;
    if (!pc || pc.consumed) return;
    stickerClick = null;
    if (place || !root || !editable) return;
    if (pc.tool === 3) {
      fillAt(pc.x, pc.y);
      return;
    }
    strokeCount++;
    strokeTouched = false;
    paintAt(pc.x, pc.y);
    if (strokeTouched) {
      strokeTouched = false;
      sendStroke();
    }
  }

  function syncCursor() {
    if (place) return; // 摆放模式自行管理光标
    if (tool === 4) {
      canvas.style.cursor = 'grab';
      return;
    }
    canvas.style.cursor = !editable ? 'default' : tool === 2 ? 'copy' : tool === 5 ? 'text' : 'crosshair';
  }

  function paintStyle() {
    return tool === 1 ? '#000000' : `rgb(${color[0]},${color[1]},${color[2]})`;
  }

  function resize() {
    const w = canvas.clientWidth;
    const h = canvas.clientHeight;
    if (!w || !h) return;
    renderer.setSize(w, h, false);
    camera.aspect = w / h;
    camera.updateProjectionMatrix();
  }
  new ResizeObserver(resize).observe(canvas);

  function fit() {
    const half = THREE.MathUtils.degToRad(camera.fov * 0.5);
    const distance = (modelRadius / Math.sin(half)) * 1.12;
    camera.position.copy(modelCenter).add(_v3.set(1.0, 0.55, 1.35).normalize().multiplyScalar(distance));
    controls.target.copy(modelCenter);
    controls.minDistance = modelRadius * 0.03;
    controls.maxDistance = modelRadius * 12;
    camera.near = Math.max(modelRadius * 0.002, 0.001);
    camera.far = Math.max(modelRadius * 20, 100);
    camera.updateProjectionMatrix();
    controls.update();
  }

  canvas.addEventListener('dblclick', (event) => {
    if (place) return;
    if (hooks.onStickerDblClick) {
      try {
        if (hooks.onStickerDblClick(event) === true) return;
      } catch (_) {
        /* ignore */
      }
    }
    if (root) fit();
  });
  canvas.addEventListener('contextmenu', (e) => e.preventDefault());

  function disposeUnit() {
    dropEquipPaint();
    if (root) {
      scene.remove(root);
      root = null;
    }
    for (const sk of skinned) {
      scene.remove(sk.mesh);
      try {
        sk.skeleton.dispose();
      } catch (_) {
        /* ignore */
      }
    }
    skinned = [];
    for (const g of ownedGeos) {
      try {
        if (g.disposeBoundsTree) g.disposeBoundsTree();
      } catch (_) {
        /* ignore */
      }
      try {
        g.dispose();
      } catch (_) {
        /* ignore */
      }
    }
    ownedGeos = [];
    for (const m of ownedMats) {
      try {
        m.dispose();
      } catch (_) {
        /* ignore */
      }
    }
    ownedMats = [];
    for (const t of ownedTexs) {
      try {
        t.dispose();
      } catch (_) {
        /* ignore */
      }
    }
    ownedTexs = [];
    paintables = [];
    nodeObjs = [];
    restPos = [];
    restQuat = [];
    restScale = [];
    dummyBone = null;
    anim = null;
    shipRig = null;
    equipToken++;
    equipGroups = [];
    clearDecalLayers();
    decalLayerDefs = [];
  }

  function clear() {
    loadToken++;
    pngToken++;
    cancelStickerPending();
    stopPlacement();
    disposeUnit();
    painting = false;
    lastScreen = null;
    strokeTouched = false;
    editable = false;
    syncCursor();
  }

  // ---- 动画采样与播放 ----

  function prepareAnim(raw) {
    if (!raw || !Array.isArray(raw.layers) || !raw.layers.length) return null;
    const clips = (raw.clips || []).map((c) => {
      const frames = Math.max(1, c.frames | 0);
      const dur = num(c.dur, 0) > 0 ? c.dur : 1 / 30;
      const tracks = [];
      for (const t of c.tracks || []) {
        const w = ATTR_W[t.a];
        if (!w || t.node == null || t.node < 0 || !Array.isArray(t.v)) continue;
        if (t.v.length < frames * w) continue;
        tracks.push({ node: t.node | 0, a: t.a | 0, w, v: Float32Array.from(t.v) });
      }
      return { name: c.name || '', dur, frames, tracks };
    });
    const layers = [];
    for (const L of raw.layers) {
      const states = (L.states || []).map((s) => ({
        name: s.name || '',
        clip: Number.isInteger(s.clip) ? s.clip : -1,
        lp: !!s.lp,
        sp: num(s.sp, 1),
      }));
      const def = Math.max(0, Math.min(Math.max(0, states.length - 1), (L.default | 0) || 0));
      const trans = (L.trans || []).map((t) => ({
        from: t.from | 0,
        to: t.to | 0,
        dur: Math.max(0, num(t.dur, 0)),
      }));
      layers.push({
        states,
        trans,
        cur: def,
        prev: -1,
        t: 0,
        pt: 0,
        transT: 0,
        transDur: 0,
        curMap: new Map(),
        prevMap: new Map(),
      });
    }
    if (!layers.length) return null;
    return { clips, layers };
  }

  function sampleClip(clip, t, out) {
    out.clear();
    if (!clip || !clip.tracks.length) return out;
    const tc = Math.max(0, Math.min(clip.dur, t));
    const fi = clip.dur > 0 ? (tc / clip.dur) * (clip.frames - 1) : 0;
    const i0 = Math.min(clip.frames - 1, Math.max(0, Math.floor(fi)));
    const i1 = Math.min(clip.frames - 1, i0 + 1);
    const fr = fi - i0;
    for (const tr of clip.tracks) {
      const v = tr.v;
      const o0 = i0 * tr.w;
      const o1 = i1 * tr.w;
      const node = tr.node;
      let e = out.get(node);
      if (tr.a === 4) {
        _eu.set(num(v[o0], 0) * DEG, num(v[o0 + 1], 0) * DEG, num(v[o0 + 2], 0) * DEG, 'YXZ');
        _qA.setFromEuler(_eu);
        if (i1 === i0 || fr <= 0) {
          _qTmp.copy(_qA);
        } else {
          _eu.set(num(v[o1], 0) * DEG, num(v[o1 + 1], 0) * DEG, num(v[o1 + 2], 0) * DEG, 'YXZ');
          _qB.setFromEuler(_eu);
          _qTmp.slerpQuaternions(_qA, _qB, fr);
        }
        if (!e) {
          e = {};
          out.set(node, e);
        }
        e.q = [_qTmp.x, -_qTmp.y, -_qTmp.z, _qTmp.w];
        continue;
      }
      if (tr.w === 4) {
        const x = num(v[o0], 0) + (num(v[o1], 0) - num(v[o0], 0)) * fr;
        const y = num(v[o0 + 1], 0) + (num(v[o1 + 1], 0) - num(v[o0 + 1], 0)) * fr;
        const z = num(v[o0 + 2], 0) + (num(v[o1 + 2], 0) - num(v[o0 + 2], 0)) * fr;
        const w = num(v[o0 + 3], 1) + (num(v[o1 + 3], 1) - num(v[o0 + 3], 1)) * fr;
        _qTmp.set(x, -y, -z, w);
        if (_qTmp.lengthSq() < 1e-12) _qTmp.set(0, 0, 0, 1);
        else _qTmp.normalize();
        if (!e) {
          e = {};
          out.set(node, e);
        }
        e.q = [_qTmp.x, _qTmp.y, _qTmp.z, _qTmp.w];
        continue;
      }
      const a0 = num(v[o0], 0);
      const a1 = num(v[o0 + 1], 0);
      const a2 = num(v[o0 + 2], 0);
      const b0 = num(v[o1], a0);
      const b1 = num(v[o1 + 1], a1);
      const b2 = num(v[o1 + 2], a2);
      if (!e) {
        e = {};
        out.set(node, e);
      }
      if (tr.a === 1) e.p = [-(a0 + (b0 - a0) * fr), a1 + (b1 - a1) * fr, a2 + (b2 - a2) * fr];
      else if (tr.a === 3) e.s = [a0 + (b0 - a0) * fr, a1 + (b1 - a1) * fr, a2 + (b2 - a2) * fr];
    }
    return out;
  }

  function stateClip(a, layer, idx) {
    if (idx < 0 || idx >= layer.states.length) return null;
    const st = layer.states[idx];
    return st.clip >= 0 && st.clip < a.clips.length ? a.clips[st.clip] : null;
  }

  function applyLayerPose(rig, layer, curMap, prevMap, alpha) {
    const keys = new Set(curMap.keys());
    if (prevMap) for (const k of prevMap.keys()) keys.add(k);
    for (const ni of keys) {
      const obj = rig.objs[ni];
      if (!obj) continue;
      const cur = curMap.get(ni) || EMPTY;
      const prev = prevMap ? prevMap.get(ni) || EMPTY : EMPTY;
      if (cur.p || prev.p) {
        const a = prev.p || rig.restPos[ni];
        const b = cur.p || rig.restPos[ni];
        obj.position.set(a[0] + (b[0] - a[0]) * alpha, a[1] + (b[1] - a[1]) * alpha, a[2] + (b[2] - a[2]) * alpha);
      }
      if (cur.q || prev.q) {
        const qa = prev.q || rig.restQuat[ni];
        const qb = cur.q || rig.restQuat[ni];
        _qA.set(qa[0], qa[1], qa[2], qa[3]);
        _qB.set(qb[0], qb[1], qb[2], qb[3]);
        if (alpha >= 1) obj.quaternion.copy(_qB);
        else obj.quaternion.slerpQuaternions(_qA, _qB, alpha);
      }
      if (cur.s || prev.s) {
        const a = prev.s || rig.restScale[ni];
        const b = cur.s || rig.restScale[ni];
        obj.scale.set(a[0] + (b[0] - a[0]) * alpha, a[1] + (b[1] - a[1]) * alpha, a[2] + (b[2] - a[2]) * alpha);
      }
    }
  }

  function updateRigPose(rig, dt) {
    if (!rig || !rig.anim) return;
    const a = rig.anim;
    for (let i = 0; i < rig.objs.length; i++) {
      const p = rig.restPos[i];
      const q = rig.restQuat[i];
      const s = rig.restScale[i];
      const o = rig.objs[i];
      if (!o || !p || !q || !s) continue;
      o.position.set(p[0], p[1], p[2]);
      o.quaternion.set(q[0], q[1], q[2], q[3]);
      o.scale.set(s[0], s[1], s[2]);
    }
    if (dt > 0) {
      for (const L of a.layers) {
        const st = L.states[L.cur];
        const clip = stateClip(a, L, L.cur);
        const sp = Math.abs(st.sp) > 1e-6 ? Math.abs(st.sp) : 1;
        L.t += dt * sp;
        if (clip) {
          if (st.lp) L.t = clip.dur > 0 ? L.t % clip.dur : 0;
          else L.t = Math.min(L.t, clip.dur);
        }
        if (L.prev >= 0) {
          const ps = L.states[L.prev];
          const pc = stateClip(a, L, L.prev);
          const psp = Math.abs(ps.sp) > 1e-6 ? Math.abs(ps.sp) : 1;
          L.pt += dt * psp;
          if (pc) {
            if (ps.lp) L.pt = pc.dur > 0 ? L.pt % pc.dur : 0;
            else L.pt = Math.min(L.pt, pc.dur);
          }
          L.transT += dt;
          if (L.transT >= L.transDur) {
            L.prev = -1;
            L.transDur = 0;
          }
        }
      }
    }
    for (const L of a.layers) {
      const curClip = stateClip(a, L, L.cur);
      const curMap = sampleClip(curClip, L.t, L.curMap);
      if (L.prev >= 0 && L.transDur > 0) {
        const prevClip = stateClip(a, L, L.prev);
        const prevMap = sampleClip(prevClip, L.pt, L.prevMap);
        let k = L.transDur > 0 ? L.transT / L.transDur : 1;
        k = Math.max(0, Math.min(1, k));
        k = k * k * (3 - 2 * k);
        applyLayerPose(rig, L, curMap, prevMap, k);
      } else {
        applyLayerPose(rig, L, curMap, null, 1);
      }
    }
  }

  function setRigState(rig, layerIdx, stateIdx) {
    const a = rig && rig.anim;
    if (!a) return false;
    const L = a.layers[layerIdx];
    if (!L || stateIdx < 0 || stateIdx >= L.states.length || stateIdx === L.cur) return false;
    if (L.states[stateIdx].clip < 0) return false;
    const tr = L.trans.find((t) => t.from === L.cur && t.to === stateIdx);
    const dur = tr ? Math.max(0, tr.dur) : 0;
    if (dur > 0) {
      L.prev = L.cur;
      L.pt = L.t;
      L.transT = 0;
      L.transDur = dur;
    } else {
      L.prev = -1;
      L.transDur = 0;
    }
    L.cur = stateIdx;
    L.t = 0;
    return true;
  }

  function getRigState(rig) {
    return rig && rig.anim ? rig.anim.layers.map((L) => L.cur) : null;
  }

  function updatePose(dt) {
    if (shipRig) updateRigPose(shipRig, dt);
  }

  function setAnimState(layerIdx, stateIdx) {
    if (!shipRig || !shipRig.anim || place) return false;
    return setRigState(shipRig, layerIdx, stateIdx);
  }

  function getAnimState() {
    return getRigState(shipRig);
  }

  function syncSkeletons() {
    if (!root) return;
    root.updateMatrixWorld(true);
    for (const sk of skinned) sk.skeleton.update();
  }

  function buildSceneUnit(model, rawParts, extraImgs) {
    const g = new THREE.Group();
    root = g;
    scene.add(g);
    dummyBone = new THREE.Bone();
    g.add(dummyBone);
    const nodes = Array.isArray(model.nodes) ? model.nodes : [];
    nodeObjs = nodes.map(() => new THREE.Bone());
    restPos = [];
    restQuat = [];
    restScale = [];
    for (let i = 0; i < nodes.length; i++) {
      const nd = nodes[i] || {};
      const t = nd.t || [0, 0, 0];
      const r = nd.r || [0, 0, 0, 1];
      const s = nd.s || [1, 1, 1];
      const obj = nodeObjs[i];
      obj.position.set(-num(t[0], 0), num(t[1], 0), num(t[2], 0));
      obj.quaternion.set(num(r[0], 0), -num(r[1], 0), -num(r[2], 0), num(r[3], 1)).normalize();
      obj.scale.set(num(s[0], 1), num(s[1], 1), num(s[2], 1));
      restPos.push([obj.position.x, obj.position.y, obj.position.z]);
      restQuat.push([obj.quaternion.x, obj.quaternion.y, obj.quaternion.z, obj.quaternion.w]);
      restScale.push([obj.scale.x, obj.scale.y, obj.scale.z]);
      const p = Number.isInteger(nd.p) ? nd.p : -1;
      if (p >= 0 && p < nodeObjs.length && p !== i) nodeObjs[p].add(obj);
      else g.add(obj);
    }
    const texMeta = Array.isArray(model.textures) ? model.textures : [];
    const loadedTex = new Map();
    function getTex(texIdx) {
      if (loadedTex.has(texIdx)) return loadedTex.get(texIdx);
      const img = texIdx > 0 ? extraImgs[texIdx - 1] : null;
      if (!img) {
        loadedTex.set(texIdx, null);
        return null;
      }
      const t = new THREE.Texture(img);
      t.colorSpace = THREE.SRGBColorSpace;
      t.flipY = true;
      t.wrapS = THREE.RepeatWrapping;
      t.wrapT = THREE.RepeatWrapping;
      t.anisotropy = Math.min(8, renderer.capabilities.getMaxAnisotropy());
      t.needsUpdate = true;
      ownedTexs.push(t);
      loadedTex.set(texIdx, t);
      return t;
    }
    const extraMat = new Map();
    function extraMaterial(texIdx, alpha) {
      const key = `${texIdx}:${alpha ? 1 : 0}`;
      if (extraMat.has(key)) return extraMat.get(key);
      const tx = getTex(texIdx);
      let m;
      if (tx) {
        m = new THREE.MeshStandardMaterial({
          map: tx,
          roughness: 0.72,
          metalness: 0.1,
          side: THREE.DoubleSide,
          transparent: alpha,
          alphaTest: alpha ? 0.02 : 0,
          depthWrite: !alpha,
        });
      } else {
        m = new THREE.MeshStandardMaterial({ color: 0x6b7785, roughness: 0.8, metalness: 0.1, side: THREE.DoubleSide });
      }
      ownedMats.push(m);
      extraMat.set(key, m);
      return m;
    }
    const partsMeta = Array.isArray(model.parts) ? model.parts : [];
    for (let pi = 0; pi < rawParts.length; pi++) {
      const rp = rawParts[pi];
      const pm = partsMeta[pi] || { node: 0, tex: 0, glass: false, alpha: false, skin: false };
      const geometry = new THREE.BufferGeometry();
      geometry.setAttribute('position', new THREE.BufferAttribute(rp.pos, 3));
      geometry.setAttribute('uv', new THREE.BufferAttribute(rp.uv, 2));
      geometry.setIndex(new THREE.BufferAttribute(rp.idx, 1));
      geometry.computeVertexNormals();
      ownedGeos.push(geometry);
      const isGlass = !!pm.glass || pm.tex === -1 || (pm.tex == null && !pm.skin);
      const isSkin = !!rp.skin && !isGlass;
      const paintable = !isGlass && pm.tex === 0;
      let partMat;
      if (isGlass) partMat = glassMaterial;
      else if (pm.tex === 0) partMat = material;
      else partMat = extraMaterial(pm.tex, !!pm.alpha);
      geometry.computeBoundingSphere();
      let mesh;
      if (isSkin) {
        const sk = rp.skin;
        const bones = [];
        const inverses = [];
        for (let k = 0; k < sk.nb; k++) {
          const bn = sk.boneNodes[k];
          bones.push(bn >= 0 && bn < nodeObjs.length ? nodeObjs[bn] : dummyBone);
          const m = new THREE.Matrix4().fromArray(sk.bind, k * 16).transpose();
          const el = m.elements;
          for (const idx of [1, 2, 3, 4, 8, 12]) el[idx] = -el[idx];
          inverses.push(m);
        }
        const si = new Uint16Array(rp.vc * 4);
        const sw = new Float32Array(rp.vc * 4);
        for (let v = 0; v < rp.vc; v++) {
          let sum = 0;
          for (let k = 0; k < 4; k++) {
            const idx = sk.sIdx[v * 4 + k];
            si[v * 4 + k] = idx < sk.nb ? idx : 0;
            const w = sk.sW[v * 4 + k];
            const fw = Number.isFinite(w) && w > 0 ? w : 0;
            sw[v * 4 + k] = fw;
            sum += fw;
          }
          if (sum <= 1e-8) {
            sw[v * 4] = 1;
          } else if (Math.abs(sum - 1) > 1e-4) {
            for (let k = 0; k < 4; k++) sw[v * 4 + k] /= sum;
          }
        }
        geometry.setAttribute('skinIndex', new THREE.Uint16BufferAttribute(si, 4));
        geometry.setAttribute('skinWeight', new THREE.BufferAttribute(sw, 4));
        const skeleton = new THREE.Skeleton(bones, inverses);
        mesh = new THREE.SkinnedMesh(geometry, partMat);
        mesh.frustumCulled = false;
        mesh.bind(skeleton, IDENTITY);
        scene.add(mesh);
        skinned.push({ mesh, skeleton });
        if (paintable) paintables.push(mesh);
      } else {
        mesh = new THREE.Mesh(geometry, partMat);
        if (paintable) {
          geometry.computeBoundsTree({ targetLeafSize: 12 });
          paintables.push(mesh);
        }
        const host = nodeObjs[pm.node] || nodeObjs[0] || g;
        host.add(mesh);
      }
    }
    anim = prepareAnim(model.anim);
    shipRig = { objs: nodeObjs, restPos, restQuat, restScale, anim };
    updatePose(0);
    syncSkeletons();
    const union = new THREE.Box3();
    union.makeEmpty();
    let any = false;
    for (const p of paintables.concat(skinned.map((s) => s.mesh))) {
      if (p.isSkinnedMesh) {
        try {
          p.computeBoundingBox();
          if (p.boundingBox && !p.boundingBox.isEmpty()) {
            _box.copy(p.boundingBox).applyMatrix4(p.matrixWorld);
            union.union(_box);
            any = true;
          }
        } catch (_) {
          /* ignore */
        }
        continue;
      }
      const geo = p.geometry;
      if (!geo.boundingBox) geo.computeBoundingBox();
      if (geo.boundingBox && !geo.boundingBox.isEmpty()) {
        _box.copy(geo.boundingBox).applyMatrix4(p.matrixWorld);
        union.union(_box);
        any = true;
      }
    }
    if (!any || union.isEmpty()) {
      union.set(new THREE.Vector3(-1, -1, -1), new THREE.Vector3(1, 1, 1));
    }
    union.getCenter(modelCenter);
    _box2.copy(union);
    _box2.getBoundingSphere(_sph);
    modelRadius = _sph.radius > 0 ? _sph.radius : 1;
    return {
      parts: rawParts.length,
      textures: Math.max(1, texMeta.length),
      anim: model.anim ? { layers: anim ? anim.layers.length : 0, clips: (model.anim.clips || []).length } : null,
    };
  }

  function buildLegacyUnit(buf) {
    if (buf.byteLength < 16) throw new Error('模型数据过短');
    const dv = new DataView(buf);
    const vc = dv.getUint32(0, true);
    const tc = dv.getUint32(4, true);
    const uw = dv.getUint32(8, true);
    const uh = dv.getUint32(12, true);
    if (uw < 1 || uh < 1) throw new Error('模型数据缺少 UV 画布尺寸');
    if (buf.byteLength < 16 + vc * 20 + tc * 12) throw new Error('模型数据长度不足');
    const positions = new Float32Array(buf, 16, vc * 3);
    const uvs = new Float32Array(buf, 16 + vc * 12, vc * 2);
    const indices = new Uint32Array(buf, 16 + vc * 20, tc * 3);
    const geometry = new THREE.BufferGeometry();
    geometry.setAttribute('position', new THREE.BufferAttribute(positions, 3));
    geometry.setAttribute('uv', new THREE.BufferAttribute(uvs, 2));
    geometry.setIndex(new THREE.BufferAttribute(indices, 1));
    geometry.computeVertexNormals();
    geometry.computeBoundingSphere();
    geometry.computeBoundsTree({ targetLeafSize: 12 });
    ownedGeos.push(geometry);
    const g = new THREE.Group();
    root = g;
    scene.add(g);
    const mesh = new THREE.Mesh(geometry, material);
    g.add(mesh);
    paintables = [mesh];
    geometry.computeBoundingBox();
    geometry.boundingBox.getCenter(modelCenter);
    _box2.copy(geometry.boundingBox);
    _box2.getBoundingSphere(_sph);
    modelRadius = _sph.radius > 0 ? _sph.radius : 1;
    return { uvW: uw, uvH: uh, legacy: true };
  }

  async function setUnit(meshB64, pngB64, extraPngs, model) {
    const token = ++loadToken;
    const pngT = ++pngToken;
    stopPlacement();
    disposeUnit();
    painting = false;
    lastScreen = null;
    strokeTouched = false;

    const buf = b64Buf(meshB64);
    const useScene = !!(model && Array.isArray(model.nodes) && Array.isArray(model.parts));
    let rawParts = null;
    let legacyMeta = null;
    if (useScene) {
      rawParts = parseParts(buf, model);
    } else {
      const legacy = buildLegacyUnit(buf);
      legacyMeta = legacy;
      if (token === loadToken) {
        disposeUnit();
      }
    }
    const extras = useScene && Array.isArray(extraPngs) ? extraPngs : [];
    const imgP = loadImage(pngB64);
    const extraP = useScene ? extras.map((b) => (b ? loadImage(b).catch(() => null) : Promise.resolve(null))) : [];
    let img;
    let extraImgs;
    try {
      [img, extraImgs] = await Promise.all([imgP, Promise.all(extraP)]);
    } catch (e) {
      if (token === loadToken) disposeUnit();
      throw e;
    }
    if (token !== loadToken || pngT !== pngToken) {
      if (token === loadToken) disposeUnit();
      return null;
    }
    const uw = useScene ? Math.max(1, (model.textures && model.textures[0] && model.textures[0].w) | 0) : legacyMeta.uvW;
    const uh = useScene ? Math.max(1, (model.textures && model.textures[0] && model.textures[0].h) | 0) : legacyMeta.uvH;
    uvCanvas.width = uw;
    uvCanvas.height = uh;
    ctx.clearRect(0, 0, uw, uh);
    if (img.width === uw && img.height === uh) ctx.drawImage(img, 0, 0);
    else ctx.drawImage(img, 0, 0, uw, uh);
    resetUvTexture();

    disposeUnit();
    if (!useScene) {
      buildLegacyUnit(buf);
    }
    let info = { parts: 1, textures: 1, anim: null };
    if (useScene) info = buildSceneUnit(model, rawParts, extraImgs);
    fit();
    let vc = 0;
    let tc = 0;
    if (useScene) {
      for (const p of rawParts) {
        vc += p.vc;
        tc += p.tc;
      }
    } else {
      const dv = new DataView(buf);
      vc = dv.getUint32(0, true);
      tc = dv.getUint32(4, true);
    }
    return {
      vertexCount: vc,
      triangleCount: tc,
      uvW: uw,
      uvH: uh,
      parts: info.parts,
      textures: info.textures,
      anim: info.anim,
    };
  }

  // 锁定装备 / 挂载模型：按每个摆放点克隆一份挂到船体根节点下；贴图索引从 0 开始（与船体 0=可涂装主贴图不同）
  async function setEquips(list) {
    const token = ++equipToken;
    equipGroups = [];
    if (!root || !Array.isArray(list) || !list.length) return 0;
    const built = [];
    for (const eq of list) {
      if (!eq || !eq.model || !eq.mesh || !Array.isArray(eq.placements) || !eq.placements.length) continue;
      const md = eq.model;
      const nodes = Array.isArray(md.nodes) ? md.nodes : [];
      const partsMeta = Array.isArray(md.parts) ? md.parts : [];
      let rawParts;
      try {
        rawParts = parseParts(b64Buf(eq.mesh), md);
      } catch (_) {
        continue;
      }
      const texSrc = Array.isArray(eq.tex_pngs) ? eq.tex_pngs : [];
      const texImgs = await Promise.all(texSrc.map((b) => (b ? loadImage(b).catch(() => null) : Promise.resolve(null))));
      if (token !== equipToken || !root) return 0;
      const tmpl = new THREE.Group();
      const objs = nodes.map(() => new THREE.Bone());
      for (let i = 0; i < nodes.length; i++) {
        const nd = nodes[i] || {};
        const t = nd.t || [0, 0, 0];
        const r = nd.r || [0, 0, 0, 1];
        const s = nd.s || [1, 1, 1];
        const o = objs[i];
        o.userData.eqNode = i;
        o.position.set(-num(t[0], 0), num(t[1], 0), num(t[2], 0));
        o.quaternion.set(num(r[0], 0), -num(r[1], 0), -num(r[2], 0), num(r[3], 1)).normalize();
        o.scale.set(num(s[0], 1), num(s[1], 1), num(s[2], 1));
        const p = Number.isInteger(nd.p) ? nd.p : -1;
        if (p >= 0 && p < objs.length && p !== i) objs[p].add(o);
        else tmpl.add(o);
      }
      const texMap = new Map();
      const matMap = new Map();
      const eqTex = (texIdx) => {
        if (texMap.has(texIdx)) return texMap.get(texIdx);
        const img = texIdx >= 0 ? texImgs[texIdx] : null;
        let tx = null;
        if (img) {
          tx = new THREE.Texture(img);
          tx.colorSpace = THREE.SRGBColorSpace;
          tx.flipY = true;
          tx.wrapS = THREE.RepeatWrapping;
          tx.wrapT = THREE.RepeatWrapping;
          tx.anisotropy = Math.min(8, renderer.capabilities.getMaxAnisotropy());
          tx.needsUpdate = true;
          ownedTexs.push(tx);
        }
        texMap.set(texIdx, tx);
        return tx;
      };
      const eqMaterial = (texIdx, alpha) => {
        const key = `${texIdx}:${alpha ? 1 : 0}`;
        if (matMap.has(key)) return matMap.get(key);
        const tx = eqTex(texIdx);
        let m;
        if (tx) {
          m = new THREE.MeshStandardMaterial({
            map: tx,
            roughness: 0.72,
            metalness: 0.1,
            side: THREE.DoubleSide,
            transparent: alpha,
            alphaTest: alpha ? 0.02 : 0,
            depthWrite: !alpha,
          });
        } else {
          m = new THREE.MeshStandardMaterial({ color: 0x6b7785, roughness: 0.8, metalness: 0.1, side: THREE.DoubleSide });
        }
        ownedMats.push(m);
        m.userData.texIdx = texIdx;
        matMap.set(key, m);
        return m;
      };
      for (let pi = 0; pi < rawParts.length && pi < partsMeta.length; pi++) {
        const rp = rawParts[pi];
        const pm = partsMeta[pi] || { node: 0, tex: 0, glass: false, alpha: false };
        const geometry = new THREE.BufferGeometry();
        geometry.setAttribute('position', new THREE.BufferAttribute(rp.pos, 3));
        geometry.setAttribute('uv', new THREE.BufferAttribute(rp.uv, 2));
        geometry.setIndex(new THREE.BufferAttribute(rp.idx, 1));
        geometry.computeVertexNormals();
        geometry.computeBoundingSphere();
        ownedGeos.push(geometry);
        const isGlass = !!pm.glass || pm.tex == null || pm.tex < 0;
        const partMat = isGlass ? glassMaterial : eqMaterial(pm.tex | 0, !!pm.alpha);
        const mesh = new THREE.Mesh(geometry, partMat);
        const host = objs[pm.node] || objs[0] || tmpl;
        host.add(mesh);
      }
      const groups = [];
      const rigs = [];
      for (const pl of eq.placements) {
        if (!pl) continue;
        const inst = tmpl.clone(true);
        const t = pl.t || [0, 0, 0];
        const r = pl.r || [0, 0, 0, 1];
        const s = pl.s || [1, 1, 1];
        inst.position.set(-num(t[0], 0), num(t[1], 0), num(t[2], 0));
        inst.quaternion.set(num(r[0], 0), -num(r[1], 0), -num(r[2], 0), num(r[3], 1)).normalize();
        inst.scale.set(num(s[0], 1), num(s[1], 1), num(s[2], 1));
        root.add(inst);
        groups.push(inst);
        if (md.anim) {
          const rig = buildEquipRig(inst, nodes.length, md.anim);
          if (rig) {
            updateRigPose(rig, 0);
            rigs.push(rig);
          }
        }
      }
      if (groups.length) built.push({ key: String(eq.key || ''), groups, rigs, visible: true });
    }
    if (token !== equipToken) return 0;
    equipGroups = built;
    return built.length;
  }

  // 装备自带的 Animator（弹仓/发射架展开收起）：每个摆放实例克隆一份骨架与播放状态
  function buildEquipRig(inst, count, animRaw) {
    const a = prepareAnim(animRaw);
    if (!a) return null;
    const objs = new Array(count);
    inst.traverse((o) => {
      const ni = o.userData ? o.userData.eqNode : undefined;
      if (Number.isInteger(ni) && ni >= 0 && ni < count) objs[ni] = o;
    });
    for (let i = 0; i < count; i++) if (!objs[i]) return null;
    return {
      objs,
      restPos: objs.map((o) => [o.position.x, o.position.y, o.position.z]),
      restQuat: objs.map((o) => [o.quaternion.x, o.quaternion.y, o.quaternion.z, o.quaternion.w]),
      restScale: objs.map((o) => [o.scale.x, o.scale.y, o.scale.z]),
      anim: a,
    };
  }

  function setEquipAnimState(key, layerIdx, stateIdx) {
    const k = String(key || '');
    let hit = false;
    for (const g of equipGroups) {
      if (g.key !== k) continue;
      for (const r of g.rigs || []) {
        if (setRigState(r, layerIdx, stateIdx)) hit = true;
      }
    }
    return hit;
  }

  function getEquipAnimState(key) {
    const k = String(key || '');
    for (const g of equipGroups) {
      if (g.key !== k) continue;
      for (const r of g.rigs || []) {
        if (r.anim) return getRigState(r);
      }
    }
    return null;
  }

  function setEquipVisible(key, on) {
    const k = String(key || '');
    let hit = false;
    for (const g of equipGroups) {
      if (g.key !== k) continue;
      g.visible = !!on;
      // 正在单独涂装的那件保持显示，退出时再按 g.visible 应用
      if (!(equipPaint && equipPaint.key === k)) {
        for (const o of g.groups) o.visible = g.visible;
      }
      hit = true;
    }
    applyLayerVisibility();
    return hit;
  }

  // ---- 单件装备贴图涂装：只显示该装备的一个摆放实例，隐藏船体与其他装备，画布临时切到这件装备的贴图 ----

  function markPaintTex() {
    if (equipPaint && equipPaint.made) equipPaint.made.needsUpdate = true;
    else texture.needsUpdate = true;
  }

  function equipMatsOf(targets, tex) {
    const out = [];
    const seen = new Set();
    for (const m of targets) {
      const mat = m.material;
      if (!mat || seen.has(mat)) continue;
      if (mat.userData && mat.userData.texIdx === tex && mat.map) {
        seen.add(mat);
        out.push(mat);
      }
    }
    return out;
  }

  // 当前贴图对应的网格：贴花摆放/烘焙只拿这张贴图的面（多贴图装备不混入别张贴图的 UV）
  function equipMeshesOfTex(targets, tex) {
    return targets.filter((m) => {
      const mat = m && m.material;
      return !!(mat && mat.userData && mat.userData.texIdx === tex);
    });
  }

  // 把当前装备画布快照成普通纹理换到材质上（退出/切换贴图后装备仍显示画过的内容），释放临时 CanvasTexture
  function bakeEquipCurrent(p) {
    if (!p.savedMats.length) return;
    const snap = document.createElement('canvas');
    snap.width = uvCanvas.width;
    snap.height = uvCanvas.height;
    snap.getContext('2d').drawImage(uvCanvas, 0, 0);
    const cache = new Map();
    for (const s of p.savedMats) {
      const old = s.map;
      let nt = cache.get(old);
      if (!nt) {
        nt = new THREE.CanvasTexture(snap);
        nt.colorSpace = THREE.SRGBColorSpace;
        nt.flipY = true;
        nt.wrapS = THREE.RepeatWrapping;
        nt.wrapT = THREE.RepeatWrapping;
        nt.anisotropy = Math.min(8, renderer.capabilities.getMaxAnisotropy());
        nt.needsUpdate = true;
        ownedTexs.push(nt);
        cache.set(old, nt);
      }
      s.mat.map = nt;
      s.mat.needsUpdate = true;
    }
    p.savedMats = [];
    if (p.made) {
      try {
        p.made.dispose();
      } catch (_) {
        /* ignore */
      }
      p.made = null;
    }
  }

  // 销毁单位时直接丢弃涂装状态（不还原船体贴图与相机，随整单位一起销毁）
  function dropEquipPaint() {
    const p = equipPaint;
    if (!p) return;
    if (place) stopPlacement();
    clearDecalLayers();
    equipPaint = null;
    cancelStickerPending();
    painting = false;
    lastScreen = null;
    strokeTouched = false;
    for (const s of p.savedMats) {
      try {
        s.mat.map = s.map;
        s.mat.needsUpdate = true;
      } catch (_) {
        /* ignore */
      }
    }
    if (p.made) {
      try {
        p.made.dispose();
      } catch (_) {
        /* ignore */
      }
    }
    for (const inst of p.insts) {
      if (inst.parent === scene) scene.remove(inst);
    }
  }

  async function enterEquipPaint(key, tex, pngB64) {
    if (equipPaint) exitEquipPaint();
    clearDecalLayers();
    const k = String(key || '');
    const t = Number(tex) | 0;
    const token = equipToken;
    const g = equipGroups.find((x) => x.key === k);
    if (!g || !g.groups.length || !root) {
      rebuildDecalLayers();
      return null;
    }
    const img = await loadImage(pngB64);
    if (token !== equipToken || !root || equipGroups.indexOf(g) < 0) {
      if (token === equipToken) rebuildDecalLayers();
      return null;
    }

    const insts = [g.groups[0]];
    const targets = [];
    for (const inst of insts) inst.traverse((o) => { if (o.isMesh && o.material) targets.push(o); });
    const mats = equipMatsOf(targets, t);
    if (!mats.length) {
      rebuildDecalLayers();
      return null;
    }
    const savedMats = mats.map((mat) => ({ mat, map: mat.map }));

    cancelStickerPending();
    suppressClickPaint = false;
    painting = false;
    lastScreen = null;
    strokeTouched = false;

    // 船体贴图备份：uvCanvas 要临时改成装备贴图的尺寸与内容
    const prevUv = document.createElement('canvas');
    prevUv.width = uvCanvas.width;
    prevUv.height = uvCanvas.height;
    prevUv.getContext('2d').drawImage(uvCanvas, 0, 0);

    // 目标装备实例移出 root 直接挂到 scene（root 无变换，位置不变），隐藏船体与其他装备
    for (const inst of insts) scene.add(inst);
    const prevRootVisible = root.visible;
    root.visible = false;
    const prevSkinned = skinned.map((s) => ({ mesh: s.mesh, vis: s.mesh.visible }));
    for (const s of prevSkinned) s.mesh.visible = false;
    for (const inst of insts) inst.visible = true;

    pngToken++;
    uvCanvas.width = img.width;
    uvCanvas.height = img.height;
    ctx.clearRect(0, 0, img.width, img.height);
    ctx.drawImage(img, 0, 0);
    const made = makeUvTexture();
    for (const s of savedMats) {
      s.mat.map = made;
      s.mat.needsUpdate = true;
    }

    scene.updateMatrixWorld(true);
    const box = new THREE.Box3();
    box.makeEmpty();
    for (const m of targets) {
      const geo = m.geometry;
      if (!geo) continue;
      if (!geo.boundingBox) geo.computeBoundingBox();
      if (geo.boundingBox && !geo.boundingBox.isEmpty()) {
        _box.copy(geo.boundingBox).applyMatrix4(m.matrixWorld);
        box.union(_box);
      }
    }
    const prevCenter = modelCenter.clone();
    const prevRadius = modelRadius;
    if (!box.isEmpty()) {
      box.getCenter(modelCenter);
      box.getBoundingSphere(_sph);
      modelRadius = _sph.radius > 0 ? _sph.radius : 1;
    }

    equipPaint = {
      key: k,
      tex: t,
      group: g,
      insts,
      targets,
      made,
      savedMats,
      prevRootVisible,
      prevSkinned,
      prevPaintables: paintables,
      prevCenter,
      prevRadius,
      prevUv,
      mask: null,
    };
    paintables = equipMeshesOfTex(targets, t);
    fit();
    syncCursor();
    rebuildDecalLayers();
    return { w: img.width, h: img.height, tex: t, meshes: targets.length, layer: equipUvOverlap() };
  }

  async function setEquipPaintTex(tex, pngB64) {
    const p = equipPaint;
    if (!p) return null;
    if (place) stopPlacement();
    clearDecalLayers();
    const t = Number(tex) | 0;
    const token = equipToken;
    const img = await loadImage(pngB64);
    if (equipPaint !== p || token !== equipToken) return null;
    const mats = equipMatsOf(p.targets, t);
    if (!mats.length) {
      rebuildDecalLayers();
      return null;
    }
    bakeEquipCurrent(p);
    pngToken++;
    uvCanvas.width = img.width;
    uvCanvas.height = img.height;
    ctx.clearRect(0, 0, img.width, img.height);
    ctx.drawImage(img, 0, 0);
    const made = makeUvTexture();
    p.made = made;
    p.tex = t;
    p.mask = null;
    paintables = equipMeshesOfTex(p.targets, t);
    p.savedMats = mats.map((mat) => {
      const rec = { mat, map: mat.map };
      mat.map = made;
      mat.needsUpdate = true;
      return rec;
    });
    rebuildDecalLayers();
    return { w: img.width, h: img.height, tex: t, layer: equipUvOverlap() };
  }

  function exitEquipPaint() {
    const p = equipPaint;
    if (!p) return false;
    if (place) stopPlacement();
    clearDecalLayers();
    cancelStickerPending();
    suppressClickPaint = false;
    painting = false;
    lastScreen = null;
    strokeTouched = false;
    bakeEquipCurrent(p);
    for (const inst of p.insts) {
      if (inst.parent === scene) scene.remove(inst);
      root.add(inst);
    }
    for (const o of p.group.groups) o.visible = !!p.group.visible;
    root.visible = p.prevRootVisible;
    for (const s of p.prevSkinned) s.mesh.visible = s.vis;
    paintables = p.prevPaintables;
    modelCenter.copy(p.prevCenter);
    modelRadius = p.prevRadius;
    // 还原船体贴图画布并重建 CanvasTexture（uvCanvas 尺寸变过，旧纹理不能复用）
    pngToken++;
    uvCanvas.width = p.prevUv.width;
    uvCanvas.height = p.prevUv.height;
    ctx.clearRect(0, 0, uvCanvas.width, uvCanvas.height);
    ctx.drawImage(p.prevUv, 0, 0);
    resetUvTexture();
    equipPaint = null;
    fit();
    syncCursor();
    rebuildDecalLayers();
    return true;
  }

  async function syncEquipPng(pngB64) {
    const p = equipPaint;
    if (!p) return false;
    const token = ++pngToken;
    const img = await loadImage(pngB64);
    if (token !== pngToken || equipPaint !== p) return false;
    const W = uvCanvas.width;
    const H = uvCanvas.height;
    ctx.clearRect(0, 0, W, H);
    if (img.width === W && img.height === H) ctx.drawImage(img, 0, 0);
    else ctx.drawImage(img, 0, 0, W, H);
    if (p.made) p.made.needsUpdate = true;
    return true;
  }

  async function syncFromPng(pngB64) {
    const token = ++pngToken;
    const img = await loadImage(pngB64);
    if (token !== pngToken) return false;
    const W = uvCanvas.width;
    const H = uvCanvas.height;
    ctx.clearRect(0, 0, W, H);
    if (img.width === W && img.height === H) ctx.drawImage(img, 0, 0);
    else ctx.drawImage(img, 0, 0, W, H);
    texture.needsUpdate = true;
    return true;
  }

  function hitAt(clientX, clientY, anyTex) {
    if (!root || !paintables.length) return null;
    const rect = canvas.getBoundingClientRect();
    pointer.set(((clientX - rect.left) / rect.width) * 2 - 1, -((clientY - rect.top) / rect.height) * 2 + 1);
    raycaster.setFromCamera(pointer, camera);
    if (skinned.length) syncSkeletons();
    const hit = raycaster.intersectObjects(paintables, false)[0] || null;
    // 装备涂装：只允许落笔在当前贴图对应的网格上（多贴图装备，命中别的贴图就当没点到）
    if (hit && !anyTex && equipPaint) {
      const mat = hit.object.material;
      if (!mat || !mat.userData || mat.userData.texIdx !== equipPaint.tex) return null;
    }
    return hit;
  }

  // 屏幕坐标命中的模型表面：贴图 UV 像素 (x,y) + 世界坐标点；未命中返回 null
  function pickAtClient(clientX, clientY) {
    const hit = hitAt(clientX, clientY);
    if (!hit || !hit.uv) return null;
    const u = ((hit.uv.x % 1) + 1) % 1;
    const v = ((hit.uv.y % 1) + 1) % 1;
    return {
      x: u * uvCanvas.width,
      y: (1 - v) * uvCanvas.height,
      u, v,
      wx: hit.point.x, wy: hit.point.y, wz: hit.point.z,
    };
  }

  function uvAt(clientX, clientY) {
    const hit = hitAt(clientX, clientY);
    if (!hit || !hit.uv) return null;
    const u = ((hit.uv.x % 1) + 1) % 1;
    const v = ((hit.uv.y % 1) + 1) % 1;
    return { x: u * uvCanvas.width, y: (1 - v) * uvCanvas.height, u, v };
  }

  function drawDot(x, y, radius) {
    ctx.fillStyle = paintStyle();
    ctx.beginPath();
    ctx.arc(x, y, radius, 0, Math.PI * 2);
    ctx.fill();
    changed++;
    strokeTouched = true;
  }

  function paintAt(clientX, clientY) {
    const p = uvAt(clientX, clientY);
    if (!p) return null;
    drawDot(p.x, p.y, brushSize);
    markPaintTex();
    hint('stroke', `笔迹 ${strokeCount} · UV ${p.u.toFixed(4)}, ${p.v.toFixed(4)}`);
    return p;
  }

  function paintSegment(x0, y0, x1, y1) {
    const distance = Math.hypot(x1 - x0, y1 - y0);
    const steps = Math.max(1, Math.ceil(distance / 2));
    for (let i = 1; i <= steps; i++) {
      const p = uvAt(x0 + ((x1 - x0) * i) / steps, y0 + ((y1 - y0) * i) / steps);
      if (p) drawDot(p.x, p.y, brushSize);
    }
    markPaintTex();
  }

  function pickAt(clientX, clientY) {
    const p = uvAt(clientX, clientY);
    if (!p) return;
    const x = Math.min(uvCanvas.width - 1, Math.max(0, Math.floor(p.x)));
    const y = Math.min(uvCanvas.height - 1, Math.max(0, Math.floor(p.y)));
    const d = ctx.getImageData(x, y, 1, 1).data;
    color = [d[0], d[1], d[2]];
    if (hooks.onPick) hooks.onPick([d[0], d[1], d[2]]);
    hint('pick', `取色 · rgb(${d[0]}, ${d[1]}, ${d[2]})`);
  }

  function sendStroke() {
    let b64 = '';
    try {
      b64 = uvCanvas.toDataURL('image/png').split(',')[1];
    } catch (e) {
      onError(new Error('导出笔迹 PNG 失败：' + (e && e.message ? e.message : e)));
      return;
    }
    if (!b64) return;
    if (hooks.onCommit) {
      Promise.resolve(hooks.onCommit(b64)).catch((e) => onError(e));
    }
  }

  function endStroke() {
    if (!painting) return;
    painting = false;
    lastScreen = null;
    if (strokeTouched) sendStroke();
    strokeTouched = false;
  }

  function fillAt(clientX, clientY) {
    const p = uvAt(clientX, clientY);
    if (!p) return;
    const W = uvCanvas.width;
    const H = uvCanvas.height;
    const sx = Math.min(W - 1, Math.max(0, Math.floor(p.x)));
    const sy = Math.min(H - 1, Math.max(0, Math.floor(p.y)));
    const rgb = tool === 1 ? [0, 0, 0] : color;
    const img = ctx.getImageData(0, 0, W, H);
    const data = img.data;
    const start = (sy * W + sx) * 4;
    const target = [data[start], data[start + 1], data[start + 2]];
    if (target[0] === rgb[0] && target[1] === rgb[1] && target[2] === rgb[2]) return;
    const match = (i) => data[i] === target[0] && data[i + 1] === target[1] && data[i + 2] === target[2];
    const stack = [sx, sy];
    while (stack.length) {
      const cy = stack.pop();
      const cx = stack.pop();
      if (cx < 0 || cy < 0 || cx >= W || cy >= H || !match((cy * W + cx) * 4)) continue;
      let left = cx;
      let right = cx;
      while (left > 0 && match((cy * W + left - 1) * 4)) left--;
      while (right < W - 1 && match((cy * W + right + 1) * 4)) right++;
      for (let x = left; x <= right; x++) {
        const si = (cy * W + x) * 4;
        data[si] = rgb[0];
        data[si + 1] = rgb[1];
        data[si + 2] = rgb[2];
        data[si + 3] = 255;
        if (cy > 0 && match(si - W * 4)) stack.push(x, cy - 1);
        if (cy < H - 1 && match(si + W * 4)) stack.push(x, cy + 1);
      }
    }
    ctx.putImageData(img, 0, 0);
    markPaintTex();
    strokeCount++;
    changed++;
    hint('fill', `填充 · UV ${p.u.toFixed(4)}, ${p.v.toFixed(4)}`);
    sendStroke();
  }

  // 文字工具：把一段文字画进当前贴图的 UV 画布 (x, y) 处，颜色取当前颜色，走同一条提交/撤销链
  function drawText(text, x, y, size) {
    const s = String(text == null ? '' : text);
    if (!s || !uvCanvas.width || !uvCanvas.height) return false;
    const px = Math.max(8, Math.min(300, Math.round(Number(size) || 48)));
    ctx.save();
    ctx.font = `700 ${px}px "Microsoft YaHei UI", "Microsoft YaHei", "Segoe UI", sans-serif`;
    ctx.textBaseline = 'top';
    ctx.textAlign = 'left';
    ctx.fillStyle = paintStyle();
    const w = ctx.measureText(s).width;
    const tx = Math.max(0, Math.min(uvCanvas.width - w, Number(x) || 0));
    const ty = Math.max(0, Math.min(uvCanvas.height - px, Number(y) || 0));
    ctx.fillText(s, tx, ty);
    ctx.restore();
    markPaintTex();
    strokeCount++;
    changed++;
    hint('text', `文字「${s.length > 10 ? s.slice(0, 10) + '…' : s}」· ${px} px`);
    sendStroke();
    return true;
  }

  // ---- 船模上摆放图片：图片作为贴在船体表面的贴花，锚定在命中处并沿该处表面法线投影 ----

  const HANDLE_LOCAL = {
    nw: [-1, 1], n: [0, 1], ne: [1, 1], e: [1, 0],
    se: [1, -1], s: [0, -1], sw: [-1, -1], w: [-1, 0],
  };
  const ROT_OFF = 26; // 旋转手柄离上边中点的距离（CSS px）

  function ensurePlaceSvg() {
    if (placeSvg) return placeSvg;
    const host = canvas.parentElement || document.body;
    const ns = 'http://www.w3.org/2000/svg';
    const svg = document.createElementNS(ns, 'svg');
    svg.setAttribute('class', 'place-svg');
    svg.setAttribute('aria-hidden', 'true');
    const frame = document.createElementNS(ns, 'polygon');
    frame.setAttribute('class', 'place-frame');
    svg.appendChild(frame);
    const els = {};
    for (const k of HANDLE_KEYS) {
      const h = document.createElementNS(ns, 'rect');
      h.setAttribute('class', 'place-handle');
      svg.appendChild(h);
      els[k] = h;
    }
    const rot = document.createElementNS(ns, 'rect');
    rot.setAttribute('class', 'place-handle place-rot');
    svg.appendChild(rot);
    host.appendChild(svg);
    placeSvg = svg;
    placeFrameEl = frame;
    placeHandleEls = els;
    placeRotEl = rot;
    return svg;
  }

  // 把网格三角面快照到世界空间（含蒙皮后的顶点），预览网格与烘焙共用
  function snapshotMeshes(meshes) {
    let triTotal = 0;
    for (const m of meshes) {
      const g = m.geometry;
      const idx = g.index;
      triTotal += Math.floor((idx ? idx.count : g.getAttribute('position').count) / 3);
    }
    if (!triTotal) return null;
    const pos = new Float32Array(triTotal * 9);
    const uv = new Float32Array(triTotal * 6);
    const v = new THREE.Vector3();
    let t = 0;
    for (const m of meshes) {
      const g = m.geometry;
      const pa = g.getAttribute('position');
      const ua = g.getAttribute('uv');
      const idx = g.index;
      const mw = m.matrixWorld;
      const sk = m.isSkinnedMesh && typeof m.applyBoneTransform === 'function';
      const triCount = Math.floor((idx ? idx.count : pa.count) / 3);
      for (let k = 0; k < triCount; k++, t++) {
        const po = t * 9, uo = t * 6;
        for (let c = 0; c < 3; c++) {
          const vi = idx ? idx.getX(k * 3 + c) : k * 3 + c;
          const ux = ua.getX(vi), uy = ua.getY(vi);
          uv[uo + c * 2] = Number.isFinite(ux) ? ux : 0;
          uv[uo + c * 2 + 1] = Number.isFinite(uy) ? uy : 0;
          v.set(pa.getX(vi), pa.getY(vi), pa.getZ(vi));
          if (sk) {
            try {
              m.applyBoneTransform(vi, v);
            } catch (_) {
              /* 蒙皮变形失败时退回原始顶点 */
            }
          }
          v.applyMatrix4(mw);
          pos[po + c * 3] = v.x;
          pos[po + c * 3 + 1] = v.y;
          pos[po + c * 3 + 2] = v.z;
        }
      }
    }
    return { n: triTotal, pos, uv };
  }

  function snapshotSurface() {
    if (!root) return null;
    // 装备涂装时该实例挂在 scene 下而不在 root 子树里，要刷新整棵场景的矩阵
    if (equipPaint) scene.updateMatrixWorld(true);
    else root.updateMatrixWorld(true);
    if (skinned.length) syncSkeletons();
    const meshes = paintables.filter((m) => m && m.geometry && m.geometry.getAttribute('position') && m.geometry.getAttribute('uv'));
    return snapshotMeshes(meshes);
  }

  // 从当前相机取正交基：R 右、U 上、N 指向相机
  function cameraAxes() {
    camera.updateMatrixWorld(true);
    const e = camera.matrixWorld.elements;
    const R = new THREE.Vector3(e[0], e[1], e[2]).normalize();
    const U = new THREE.Vector3(e[4], e[5], e[6]).normalize();
    const N = new THREE.Vector3().crossVectors(R, U).normalize();
    return { R, U, N };
  }

  // 命中三角面的世界法线（取朝相机一侧）
  function hitNormal(hit) {
    if (!hit || !hit.face) return null;
    const n = hit.face.normal.clone();
    if (hit.object && hit.object.matrixWorld) n.applyMatrix3(new THREE.Matrix3().getNormalMatrix(hit.object.matrixWorld));
    if (!(n.lengthSq() > 1e-12)) return null;
    n.normalize();
    const ax = cameraAxes();
    if (n.dot(ax.N) < 0) n.negate();
    return n;
  }

  // 以表面法线为投影方向、按当前相机定“正立”朝向，再叠加绕法线的旋转角 spin
  function frameFromNormal(n, spin) {
    const ax = cameraAxes();
    const N = n ? n.clone().normalize() : ax.N.clone();
    if (N.dot(ax.N) < 0) N.negate();
    let R0 = ax.R.clone().addScaledVector(N, -ax.R.dot(N));
    if (R0.lengthSq() < 1e-8) R0 = ax.U.clone().addScaledVector(N, -ax.U.dot(N));
    R0.normalize();
    const U0 = new THREE.Vector3().crossVectors(N, R0).normalize();
    const c = Math.cos(spin || 0), s = Math.sin(spin || 0);
    const R = R0.clone().multiplyScalar(c).addScaledVector(U0, s).normalize();
    const U = U0.clone().multiplyScalar(c).addScaledVector(R0, -s).normalize();
    return { R, U, N };
  }

  // 贴花沿法线可投影的深度：够包住曲面弯曲，又不会穿到远处别的部件
  function decalTolFor(w, h) {
    return Math.max(w, h) * 0.35 + modelRadius * 0.004;
  }

  // 装备贴图 UV 冲突掩码：同一纹素被映射到不同 3D 位置的三角面共用（镜像/复制/重叠 UV 岛），在这些纹素烘贴花会串到别的面上
  function uvConflictMask(snap, W, H) {
    if (!snap || !snap.n || !(W > 0) || !(H > 0)) return null;
    const sc = Math.min(1, 512 / Math.max(W, H));
    const mw = Math.max(1, Math.round(W * sc)), mh = Math.max(1, Math.round(H * sc));
    const owner = new Int32Array(mw * mh);
    const ox = new Float32Array(mw * mh), oy = new Float32Array(mw * mh), oz = new Float32Array(mw * mh);
    const bad = new Uint8Array(mw * mh);
    const eps = Math.max(1e-9, modelRadius * 0.002);
    const eps2 = eps * eps;
    const uv = snap.uv, pos = snap.pos;
    let count = 0, covered = 0;
    for (let i = 0; i < snap.n; i++) {
      const uo = i * 6;
      const u0 = uv[uo], v0 = uv[uo + 1], u1 = uv[uo + 2], v1 = uv[uo + 3], u2 = uv[uo + 4], v2 = uv[uo + 5];
      const bu = Math.floor(Math.min(u0, u1, u2)), bv = Math.floor(Math.min(v0, v1, v2));
      const ax = (u0 - bu) * mw, ay = (1 - (v0 - bv)) * mh;
      const bx = (u1 - bu) * mw, by = (1 - (v1 - bv)) * mh;
      const cx = (u2 - bu) * mw, cy = (1 - (v2 - bv)) * mh;
      const area = (bx - ax) * (cy - ay) - (cx - ax) * (by - ay);
      if (!(Math.abs(area) > 1e-9)) continue;
      const po = i * 9;
      const px0 = pos[po], py0 = pos[po + 1], pz0 = pos[po + 2];
      const px1 = pos[po + 3], py1 = pos[po + 4], pz1 = pos[po + 5];
      const px2 = pos[po + 6], py2 = pos[po + 7], pz2 = pos[po + 8];
      const xMin = Math.max(0, Math.floor(Math.min(ax, bx, cx) - 0.5));
      const xMax = Math.min(mw - 1, Math.ceil(Math.max(ax, bx, cx) - 0.5));
      const yMin = Math.max(0, Math.floor(Math.min(ay, by, cy) - 0.5));
      const yMax = Math.min(mh - 1, Math.ceil(Math.max(ay, by, cy) - 0.5));
      for (let y = yMin; y <= yMax; y++) {
        const qy = y + 0.5;
        for (let x = xMin; x <= xMax; x++) {
          const qx = x + 0.5;
          const l0 = ((bx - qx) * (cy - qy) - (cx - qx) * (by - qy)) / area;
          const l1 = ((cx - qx) * (ay - qy) - (ax - qx) * (cy - qy)) / area;
          const l2 = 1 - l0 - l1;
          if (l0 < 0 || l1 < 0 || l2 < 0) continue;
          const k = y * mw + x;
          const qx3 = l0 * px0 + l1 * px1 + l2 * px2;
          const qy3 = l0 * py0 + l1 * py1 + l2 * py2;
          const qz3 = l0 * pz0 + l1 * pz1 + l2 * pz2;
          if (!owner[k]) {
            owner[k] = i + 1;
            ox[k] = qx3; oy[k] = qy3; oz[k] = qz3;
            covered++;
          } else if (!bad[k]) {
            const dx = qx3 - ox[k], dy = qy3 - oy[k], dz = qz3 - oz[k];
            if (dx * dx + dy * dy + dz * dz > eps2) {
              bad[k] = 1;
              count++;
            }
          }
        }
      }
    }
    return { mw, mh, bad, count, covered };
  }

  // 当前装备贴图的 UV 冲突掩码（按贴图缓存，切贴图/退出单件涂装时清空）
  function equipUvMask() {
    const p = equipPaint;
    if (!p) return null;
    if (!p.mask) {
      const snap = snapshotSurface();
      p.mask = snap ? uvConflictMask(snap, uvCanvas.width, uvCanvas.height) : null;
    }
    return p.mask;
  }

  // 当前装备贴图是否存在 UV 冲突（贴花可能要用投影贴花层）
  function equipUvOverlap() {
    const m = equipUvMask();
    return !!(m && m.count > Math.max(24, Math.round(m.covered * 0.002)));
  }

  // 把贴花锚定到命中的表面点（保留当前旋转角）
  function anchorToHit(hit) {
    const p = place;
    if (!p || !hit || !hit.point) return false;
    const fr = frameFromNormal(hitNormal(hit), p.spin);
    p.C.copy(hit.point);
    p.R.copy(fr.R);
    p.U.copy(fr.U);
    p.N.copy(fr.N);
    return true;
  }

  // 视口里离中心最近的模型表面命中（贴着船体出现，而不是飘在贴图空白处）
  function findHitNearCenter() {
    const tryAt = (nx, ny) => {
      pointer.set(nx, ny);
      raycaster.setFromCamera(pointer, camera);
      if (skinned.length) syncSkeletons();
      return raycaster.intersectObjects(paintables, false)[0] || null;
    };
    let hit = tryAt(0, 0);
    if (hit && hit.point) return hit;
    const pts = [];
    for (let iy = -6; iy <= 6; iy++) {
      for (let ix = -6; ix <= 6; ix++) {
        if (!ix && !iy) continue;
        const nx = ix / 7, ny = iy / 7;
        pts.push([nx * nx + ny * ny, nx, ny]);
      }
    }
    pts.sort((a, b) => a[0] - b[0]);
    for (const q of pts) {
      hit = tryAt(q[1], q[2]);
      if (hit && hit.point) return hit;
    }
    return null;
  }

  function defaultDecalFor(iw, ih) {
    const hit = findHitNearCenter();
    const fr = frameFromNormal(hit ? hitNormal(hit) : null, 0);
    const C = hit && hit.point ? hit.point.clone() : modelCenter.clone();
    const maxSide = Math.max(modelRadius * 0.5, 1e-4);
    const s = maxSide / Math.max(iw, ih, 1);
    return { C, R: fr.R, U: fr.U, N: fr.N, w: iw * s, h: ih * s, spin: 0 };
  }

  function parseSavedDecal(dec) {
    if (!dec) return null;
    const vals = [dec.cx, dec.cy, dec.cz, dec.rx, dec.ry, dec.rz, dec.ux, dec.uy, dec.uz, dec.w, dec.h];
    for (const v of vals) {
      if (!Number.isFinite(v)) return null;
    }
    if (!(dec.w > 1e-6 && dec.h > 1e-6)) return null;
    const R = new THREE.Vector3(dec.rx, dec.ry, dec.rz);
    const U = new THREE.Vector3(dec.ux, dec.uy, dec.uz);
    if (!(R.lengthSq() > 1e-9) || !(U.lengthSq() > 1e-9)) return null;
    R.normalize();
    U.addScaledVector(R, -U.dot(R));
    if (!(U.lengthSq() > 1e-9)) return null;
    U.normalize();
    const N = new THREE.Vector3().crossVectors(R, U).normalize();
    // 继续调整已贴图片：按记录里的锚点与朝向恢复到船体上（任意视角都在原处）
    return { C: new THREE.Vector3(dec.cx, dec.cy, dec.cz), R, U, N, w: dec.w, h: dec.h, spin: 0 };
  }

  // 预览：在快照三角面上按“锚点 + 朝向 + 大小”做贴花投影（只落在深度范围内的表面，随视角自然遮挡）
  function makeDecalMesh(snapshot, img, iw, ih, C, R, U, N, w, h, tol) {
    const g = new THREE.BufferGeometry();
    g.setAttribute('position', new THREE.BufferAttribute(snapshot.pos, 3));
    g.computeVertexNormals();
    const c = document.createElement('canvas');
    c.width = iw + 2;
    c.height = ih + 2;
    c.getContext('2d').drawImage(img, 1, 1);
    const tex = new THREE.CanvasTexture(c);
    tex.colorSpace = THREE.SRGBColorSpace;
    tex.flipY = true;
    tex.anisotropy = Math.min(8, renderer.capabilities.getMaxAnisotropy());
    const uni = {
      uDecalTex: { value: tex },
      uC: { value: C },
      uR: { value: R },
      uU: { value: U },
      uN: { value: N },
      uWH: { value: new THREE.Vector2(w, h) },
      uTol: { value: tol },
      uNFace: { value: 0.25 },
      uImg: { value: new THREE.Vector4(1 / (iw + 2), iw / (iw + 2), 1 / (ih + 2), ih / (ih + 2)) },
    };
    const mat = new THREE.MeshStandardMaterial({
      color: 0xffffff,
      roughness: 0.72,
      metalness: 0.1,
      side: THREE.DoubleSide,
      polygonOffset: true,
      polygonOffsetFactor: -2,
      polygonOffsetUnits: -2,
    });
    mat.onBeforeCompile = (shader) => {
      Object.assign(shader.uniforms, uni);
      shader.vertexShader = 'varying vec3 vDecalW;\nvarying vec3 vDecalN;\n' + shader.vertexShader.replace(
        '#include <begin_vertex>',
        '#include <begin_vertex>\n  vDecalW = position;'
      ).replace(
        '#include <beginnormal_vertex>',
        '#include <beginnormal_vertex>\n  vDecalN = objectNormal;'
      );
      shader.fragmentShader = 'varying vec3 vDecalW;\nvarying vec3 vDecalN;\nuniform sampler2D uDecalTex;\nuniform vec3 uC;\nuniform vec3 uR;\nuniform vec3 uU;\nuniform vec3 uN;\nuniform vec2 uWH;\nuniform float uTol;\nuniform float uNFace;\nuniform vec4 uImg;\n' +
        shader.fragmentShader.replace(
          '#include <map_fragment>',
          [
            'vec3 dD = vDecalW - uC;',
            'float dS = dot(dD, uR) / uWH.x + 0.5;',
            'float dT = 0.5 - dot(dD, uU) / uWH.y;',
            'float dP = dot(dD, uN);',
            'if (dS < 0.0 || dS > 1.0 || dT < 0.0 || dT > 1.0 || abs(dP) > uTol) discard;',
            'if (abs(dot(normalize(vDecalN), uN)) < uNFace) discard;',
            'vec4 decalCol = texture2D(uDecalTex, vec2(uImg.x + dS * uImg.y, 1.0 - (uImg.z + dT * uImg.w)));',
            'if (decalCol.a < 0.02) discard;',
            'diffuseColor *= decalCol;',
          ].join('\n')
        );
    };
    mat.customProgramCacheKey = () => 'rainyDecalOverlay';
    const mesh = new THREE.Mesh(g, mat);
    mesh.frustumCulled = false;
    mesh.renderOrder = 10;
    return { mesh, geo: g, mat, uni, tex };
  }

  function disposeDecalMesh(o) {
    if (!o) return;
    try {
      if (o.mesh && o.mesh.parent) o.mesh.parent.remove(o.mesh);
    } catch (_) {
      /* ignore */
    }
    try {
      if (o.geo) o.geo.dispose();
    } catch (_) {
      /* ignore */
    }
    try {
      if (o.mat) o.mat.dispose();
    } catch (_) {
      /* ignore */
    }
    try {
      if (o.tex) o.tex.dispose();
    } catch (_) {
      /* ignore */
    }
  }

  // 投影贴花层：UV 冲突的装备贴花不烘进贴图，按已贴记录里的 decal 做投影层（与摆放预览一致）。
  // 整船视图铺到该装备全部摆放实例；单件涂装只铺当前显示的那一个实例、当前贴图。
  function layerEquipVisible(k) {
    if (equipPaint) return equipPaint.key === k;
    for (const g of equipGroups) if (g.key === k) return !!g.visible;
    return false;
  }

  function applyLayerVisibility() {
    const hide = place && place.hideLayerKey ? place.hideLayerKey : null;
    for (const l of decalLayers) l.mesh.visible = l.key !== hide && layerEquipVisible(l.equipKey);
  }

  function clearDecalLayers() {
    for (const l of decalLayers) disposeDecalMesh(l);
    decalLayers = [];
  }

  // 装备某张贴图的三角面快照（取该装备第一个摆放实例，其余实例按相对矩阵复用）
  function equipLayerSnap(g, tex) {
    const base = g && g.groups && g.groups[0];
    if (!base) return null;
    const targets = [];
    base.traverse((o) => { if (o.isMesh && o.material && o.geometry) targets.push(o); });
    const meshes = equipMeshesOfTex(targets, tex).filter((m) => m.geometry.getAttribute('position') && m.geometry.getAttribute('uv'));
    return snapshotMeshes(meshes);
  }

  // 快照按第一个摆放实例世界坐标生成；其余实例只给网格套相对矩阵，贴花参数在快照坐标系里不变、随实例一起变换
  function pushDecalLayer(def, snap, matrix) {
    const d = parseSavedDecal(def.decal);
    if (!d || !snap) return false;
    const w = Math.max(1e-4, Math.min(modelRadius * 8, d.w));
    const h = Math.max(1e-4, Math.min(modelRadius * 8, d.h));
    let o = null;
    try {
      o = makeDecalMesh(snap, def.img, def.img.naturalWidth || def.img.width || 1, def.img.naturalHeight || def.img.height || 1, d.C, d.R, d.U, d.N, w, h, decalTolFor(w, h));
    } catch (_) {
      o = null;
    }
    if (!o) return false;
    if (matrix) {
      o.mesh.matrixAutoUpdate = false;
      o.mesh.matrix.copy(matrix);
      o.mesh.updateMatrixWorld(true);
    }
    o.key = String(def.key || '');
    o.equipKey = String(def.equipKey || '');
    scene.add(o.mesh);
    decalLayers.push(o);
    return true;
  }

  function rebuildDecalLayers() {
    clearDecalLayers();
    if (!decalLayerDefs.length || !root) return 0;
    const defs = decalLayerDefs.filter((d) => d && d.img && d.decal);
    if (equipPaint) {
      const p = equipPaint;
      const snap = snapshotSurface();
      if (!snap) return 0;
      for (const def of defs) {
        if (def.equipKey !== p.key || (def.tex != null && def.tex !== p.tex)) continue;
        pushDecalLayer(def, snap, null);
      }
    } else {
      root.updateMatrixWorld(true);
      const cache = new Map();
      for (const def of defs) {
        const g = equipGroups.find((x) => x.key === def.equipKey);
        if (!g || !g.groups.length) continue;
        const ck = `${def.equipKey}|${def.tex}`;
        let rec = cache.get(ck);
        if (rec === undefined) {
          const snap = equipLayerSnap(g, def.tex);
          rec = snap ? { snap, m0inv: new THREE.Matrix4().copy(g.groups[0].matrixWorld).invert() } : null;
          cache.set(ck, rec);
        }
        if (!rec) continue;
        for (let k = 0; k < g.groups.length; k++) {
          const mat = k === 0 ? null : new THREE.Matrix4().multiplyMatrices(g.groups[k].matrixWorld, rec.m0inv);
          pushDecalLayer(def, rec.snap, mat);
        }
      }
    }
    applyLayerVisibility();
    return decalLayers.length;
  }

  function setDecalLayers(list) {
    decalLayerDefs = Array.isArray(list) ? list.filter((it) => it && it.img && it.decal) : [];
    return rebuildDecalLayers();
  }

  function buildOverlay() {
    const p = place;
    const o = makeDecalMesh(p.snapshot, p.img, p.imgW, p.imgH, p.C, p.R, p.U, p.N, p.w, p.h, p.tol);
    scene.add(o.mesh);
    p.ovGeo = o.geo;
    p.ovMat = o.mat;
    p.ovUni = o.uni;
    p.ovTex = o.tex;
    p.ovMesh = o.mesh;
  }

  function disposeOverlay(p) {
    if (!p) return;
    if (p.ovMesh) scene.remove(p.ovMesh);
    try {
      if (p.ovGeo) p.ovGeo.dispose();
    } catch (_) {
      /* ignore */
    }
    try {
      if (p.ovMat) p.ovMat.dispose();
    } catch (_) {
      /* ignore */
    }
    try {
      if (p.ovTex) p.ovTex.dispose();
    } catch (_) {
      /* ignore */
    }
    p.ovGeo = null;
    p.ovMat = null;
    p.ovUni = null;
    p.ovTex = null;
    p.ovMesh = null;
  }

  function updateOverlayFrame() {
    const p = place;
    if (!p || !p.ovUni) return;
    p.ovUni.uWH.value.set(p.w, p.h);
    p.ovUni.uTol.value = p.tol;
  }

  function placeChanged() {
    if (!place) return;
    place.tol = decalTolFor(place.w, place.h);
    updateOverlayFrame();
    if (place.onChange) {
      try {
        place.onChange({ w: place.w, h: place.h, scale: place.defW > 0 ? place.w / place.defW : 1, spin: place.spin });
      } catch (_) {
        /* ignore */
      }
    }
  }

  // 贴花框四角 + 四边中点的屏幕位置（拖动镜头时每帧重算）
  function updatePlaceGizmo() {
    if (!place) return;
    const p = place;
    const svg = p.svg;
    const cr = canvas.getBoundingClientRect();
    const vw = cr.width, vh = cr.height;
    if (!vw || !vh) {
      svg.style.display = 'none';
      p.handlePos = null;
      p.rotPos = null;
      p.cenPos = null;
      return;
    }
    if (svg.parentElement) {
      const hr = svg.parentElement.getBoundingClientRect();
      svg.style.left = cr.left - hr.left + 'px';
      svg.style.top = cr.top - hr.top + 'px';
      svg.style.width = vw + 'px';
      svg.style.height = vh + 'px';
    }
    camera.updateMatrixWorld();
    const hw = p.w / 2, hh = p.h / 2;
    const nearZ = -camera.near;
    const pts = {};
    let behind = false;
    for (const k of HANDLE_KEYS) {
      const sd = HANDLE_LOCAL[k];
      _v3.copy(p.C).addScaledVector(p.R, sd[0] * hw).addScaledVector(p.U, sd[1] * hh);
      _v4.set(_v3.x, _v3.y, _v3.z, 1).applyMatrix4(camera.matrixWorldInverse);
      if (_v4.z >= nearZ) {
        behind = true;
        break;
      }
      _v3.project(camera);
      pts[k] = [(_v3.x * 0.5 + 0.5) * vw, (-_v3.y * 0.5 + 0.5) * vh];
    }
    if (behind) {
      svg.style.display = 'none';
      p.handlePos = null;
      p.rotPos = null;
      p.cenPos = null;
      return;
    }
    p.handlePos = pts;
    const quad = [pts.nw, pts.ne, pts.se, pts.sw];
    placeFrameEl.setAttribute('points', quad.map((q) => `${q[0].toFixed(1)},${q[1].toFixed(1)}`).join(' '));
    svg.style.display = 'block';
    const hs = PLACE_HS;
    for (const k of HANDLE_KEYS) {
      const el = placeHandleEls[k];
      const hp = pts[k];
      el.setAttribute('x', hp[0] - hs);
      el.setAttribute('y', hp[1] - hs);
      el.setAttribute('width', hs * 2);
      el.setAttribute('height', hs * 2);
    }
    const cen = [0, 0];
    for (const q of quad) {
      cen[0] += q[0] * 0.25;
      cen[1] += q[1] * 0.25;
    }
    p.cenPos = cen;
    const rdx = pts.n[0] - cen[0], rdy = pts.n[1] - cen[1];
    const rl = Math.hypot(rdx, rdy) || 1;
    const rp = [pts.n[0] + (rdx / rl) * ROT_OFF, pts.n[1] + (rdy / rl) * ROT_OFF];
    p.rotPos = rp;
    if (placeRotEl) {
      placeRotEl.setAttribute('x', rp[0] - hs);
      placeRotEl.setAttribute('y', rp[1] - hs);
      placeRotEl.setAttribute('width', hs * 2);
      placeRotEl.setAttribute('height', hs * 2);
    }
  }

  // 点是否落在贴纸框内（用四角屏幕坐标做点在多边形内判断，外扩 PLACE_HIT 容差）
  function inPlaceFrame(cx, cy) {
    const p = place;
    if (!p || !p.handlePos) return false;
    const quad = [p.handlePos.nw, p.handlePos.ne, p.handlePos.se, p.handlePos.sw];
    if (!quad[0] || !quad[1] || !quad[2] || !quad[3]) return false;
    let inside = false;
    for (let i = 0, j = 3; i < 4; j = i++) {
      const xi = quad[i][0], yi = quad[i][1], xj = quad[j][0], yj = quad[j][1];
      if ((yi > cy) !== (yj > cy) && cx < ((xj - xi) * (cy - yi)) / (yj - yi) + xi) inside = !inside;
    }
    if (inside) return true;
    // 容差：离任意一条边 <= PLACE_HIT
    for (let i = 0, j = 3; i < 4; j = i++) {
      const ax = quad[j][0], ay = quad[j][1], bx = quad[i][0], by = quad[i][1];
      const vx = bx - ax, vy = by - ay;
      const len2 = vx * vx + vy * vy;
      const t = len2 > 1e-9 ? Math.max(0, Math.min(1, ((cx - ax) * vx + (cy - ay) * vy) / len2)) : 0;
      const dx = cx - (ax + vx * t), dy = cy - (ay + vy * t);
      if (dx * dx + dy * dy <= PLACE_HIT * PLACE_HIT) return true;
    }
    return false;
  }

  // 鼠标射线与某平面的交点（沿视线拖到哪，贴花中心就到哪）
  function rayPlanePoint(ev, C, N) {
    const cr = canvas.getBoundingClientRect();
    if (!cr.width || !cr.height) return null;
    pointer.set(((ev.clientX - cr.left) / cr.width) * 2 - 1, -((ev.clientY - cr.top) / cr.height) * 2 + 1);
    raycaster.setFromCamera(pointer, camera);
    const ray = raycaster.ray;
    const den = ray.direction.dot(N);
    if (Math.abs(den) < 1e-6) return null;
    const t = _v3.copy(C).sub(ray.origin).dot(N) / den;
    if (!Number.isFinite(t)) return null;
    return new THREE.Vector3().copy(ray.origin).addScaledVector(ray.direction, t);
  }

  function hitPlaceHandle(cx, cy) {
    const p = place;
    if (!p || !p.handlePos) return null;
    if (p.rotPos) {
      const rx = cx - p.rotPos[0], ry = cy - p.rotPos[1];
      if (rx * rx + ry * ry <= PLACE_HIT * PLACE_HIT) return 'rot';
    }
    let best = null, bestD = PLACE_HIT * PLACE_HIT;
    for (const k of HANDLE_KEYS) {
      const hp = p.handlePos[k];
      const dx = cx - hp[0], dy = cy - hp[1];
      const d = dx * dx + dy * dy;
      if (d <= bestD) {
        bestD = d;
        best = k;
      }
    }
    return best;
  }

  // 鼠标射线与贴花平面的交点（缩放时把手柄拉到哪，贴花边就到哪）
  function placeRayPoint(ev) {
    const p = place;
    if (!p) return null;
    return rayPlanePoint(ev, p.C, p.N);
  }

  function startPlacement(opts) {
    stopPlacement();
    cancelStickerPending();
    if (!root || !opts || !opts.img) return false;
    const W = uvCanvas.width, H = uvCanvas.height;
    if (!W || !H) return false;
    const img = opts.img;
    const iw = img.naturalWidth || img.width || 1;
    const ih = img.naturalHeight || img.height || 1;
    const snapshot = snapshotSurface();
    if (!snapshot) return false;
    const svg = ensurePlaceSvg();
    const def = defaultDecalFor(iw, ih);
    const saved = parseSavedDecal(opts.decal);
    const cur = saved || def;
    // 已贴图片恢复：记录只有 R/U，按当前相机正立帧反算旋转角，供滑块显示
    let savedSpin = 0;
    if (saved) {
      const fr0 = frameFromNormal(saved.N, 0);
      savedSpin = Math.atan2(saved.R.dot(fr0.U), saved.R.dot(fr0.R));
    }
    place = {
      img,
      imgW: iw,
      imgH: ih,
      W,
      H,
      C: cur.C.clone(),
      R: cur.R.clone(),
      U: cur.U.clone(),
      N: cur.N.clone(),
      w: saved ? Math.max(1e-4, Math.min(modelRadius * 8, saved.w)) : def.w,
      h: saved ? Math.max(1e-4, Math.min(modelRadius * 8, saved.h)) : def.h,
      spin: cur.spin || savedSpin,
      tol: 1,
      def: { C: def.C.clone(), R: def.R.clone(), U: def.U.clone(), N: def.N.clone(), w: def.w, h: def.h },
      defW: def.w,
      defH: def.h,
      baseCanvas: opts.baseCanvas || null,
      previewBaseTex: null,
      hideLayerKey: opts.hideLayerKey || null,
      snapshot,
      svg,
      ovGeo: null,
      ovMat: null,
      ovUni: null,
      ovMesh: null,
      ovTex: null,
      handlePos: null,
      rotPos: null,
      cenPos: null,
      drag: null,
      busy: false,
      onChange: opts.onChange || null,
      onCommit: opts.onCommit || null,
      onCancel: opts.onCancel || null,
    };
    place.tol = decalTolFor(place.w, place.h);
    buildOverlay();
    applyLayerVisibility();
    if (place.baseCanvas) {
      const bt = new THREE.CanvasTexture(place.baseCanvas);
      bt.colorSpace = THREE.SRGBColorSpace;
      bt.flipY = true;
      bt.wrapS = THREE.RepeatWrapping;
      bt.wrapT = THREE.RepeatWrapping;
      bt.anisotropy = Math.min(8, renderer.capabilities.getMaxAnisotropy());
      place.previewBaseTex = bt;
      if (equipPaint) {
        for (const s of equipPaint.savedMats) {
          s.mat.map = bt;
          s.mat.needsUpdate = true;
        }
      } else {
        material.map = bt;
        material.needsUpdate = true;
      }
    }
    controls.mouseButtons.LEFT = -1;
    updateOverlayFrame();
    updatePlaceGizmo();
    canvas.style.cursor = 'grab';
    if (place.onChange) {
      try {
        place.onChange({ w: place.w, h: place.h, scale: place.defW > 0 ? place.w / place.defW : 1, spin: place.spin });
      } catch (_) {
        /* ignore */
      }
    }
    return true;
  }

  function stopPlacement() {
    if (!place) return;
    const p = place;
    disposeOverlay(p);
    place = null;
    applyLayerVisibility();
    if (p.previewBaseTex) {
      if (equipPaint && equipPaint.savedMats.some((s) => s.mat.map === p.previewBaseTex)) {
        for (const s of equipPaint.savedMats) {
          if (s.mat.map === p.previewBaseTex) {
            s.mat.map = equipPaint.made;
            s.mat.needsUpdate = true;
          }
        }
      } else if (material.map === p.previewBaseTex) {
        material.map = texture;
        material.needsUpdate = true;
      }
      try {
        p.previewBaseTex.dispose();
      } catch (_) {
        /* ignore */
      }
    }
    if (p.svg) p.svg.style.display = 'none';
    controls.mouseButtons.LEFT = tool === 4 ? THREE.MOUSE.PAN : -1;
    syncCursor();
  }

  // 撤销/重做/外部改动了贴图后刷新预览底图
  function refreshPlacement() {
    if (!place) return;
    if (place.previewBaseTex) place.previewBaseTex.needsUpdate = true;
    if (equipPaint && equipPaint.made) equipPaint.made.needsUpdate = true;
    else texture.needsUpdate = true;
  }

  // 恢复默认位置与大小（默认落在当前视角中心最近的船体表面，按贴图比例自动定大小）
  function resetPlacement() {
    const p = place;
    if (!p) return;
    const def = defaultDecalFor(p.imgW, p.imgH);
    p.C.copy(def.C);
    p.R.copy(def.R);
    p.U.copy(def.U);
    p.N.copy(def.N);
    p.w = def.w;
    p.h = def.h;
    p.spin = 0;
    p.def = { C: def.C.clone(), R: def.R.clone(), U: def.U.clone(), N: def.N.clone(), w: def.w, h: def.h };
    p.defW = def.w;
    p.defH = def.h;
    placeChanged();
  }

  // 侧栏滑块：按默认大小的比例设置贴纸宽高（保持图片比例）
  function setPlacementScale(scale) {
    const p = place;
    if (!p) return;
    const s = Math.max(0.02, Math.min(20, Number(scale) || 1));
    const minH = Math.max(1e-4, modelRadius * 0.004);
    const maxH = Math.max(1e-3, modelRadius * 8) / 2;
    p.w = Math.max(minH * 2, Math.min(maxH * 2, p.defW * s));
    p.h = Math.max(minH * 2, Math.min(maxH * 2, p.defH * s));
    placeChanged();
  }

  // 侧栏滑块：按角度（度）绕法线旋转贴纸（0° = 按当前视角正立）
  function setPlacementSpin(deg) {
    const p = place;
    if (!p) return;
    const rad = ((Number(deg) || 0) * Math.PI) / 180;
    const fr = frameFromNormal(p.N, rad);
    p.R.copy(fr.R);
    p.U.copy(fr.U);
    p.N.copy(fr.N);
    p.spin = rad;
    placeChanged();
  }

  // 把贴花框内的船体表面烘焙成贴图上的像素覆盖层（只写命中的 UV 区域，不铺满整张贴图）
  function bakeDecal() {
    const p = place;
    if (!p) return null;
    const W = p.W, H = p.H, iw = p.imgW, ih = p.imgH;
    const snap = snapshotSurface() || p.snapshot;
    const n = snap.n;
    const C = p.C, R = p.R, U = p.U, N = p.N;
    const kw = 1 / p.w, kh = 1 / p.h;
    // 1) 找出与贴花框相交的三角面，算好每个顶点的贴花坐标 (u, t) 与深度 d
    const candT = [];
    const candU = [];
    const candV = [];
    const candD = [];
    let maxDepth = -Infinity, minDepth = Infinity;
    const tu = [0, 0, 0], tt = [0, 0, 0], td = [0, 0, 0];
    for (let i = 0; i < n; i++) {
      const o = i * 9;
      let uMin = Infinity, uMax = -Infinity, tMin = Infinity, tMax = -Infinity;
      for (let c = 0; c < 3; c++) {
        const dx = snap.pos[o + c * 3] - C.x;
        const dy = snap.pos[o + c * 3 + 1] - C.y;
        const dz = snap.pos[o + c * 3 + 2] - C.z;
        const u = (dx * R.x + dy * R.y + dz * R.z) * kw + 0.5;
        const t = 0.5 - (dx * U.x + dy * U.y + dz * U.z) * kh;
        const d = dx * N.x + dy * N.y + dz * N.z;
        tu[c] = u;
        tt[c] = t;
        td[c] = d;
        if (u < uMin) uMin = u;
        if (u > uMax) uMax = u;
        if (t < tMin) tMin = t;
        if (t > tMax) tMax = t;
        if (d < minDepth) minDepth = d;
        if (d > maxDepth) maxDepth = d;
      }
      if (uMax < 0 || uMin > 1 || tMax < 0 || tMin > 1) continue;
      // 只贴朝向与贴花法线大致一致的面（薄板背面也算），避免糊到旁边垂直的部件上
      const px0 = snap.pos[o], py0 = snap.pos[o + 1], pz0 = snap.pos[o + 2];
      const e1x = snap.pos[o + 3] - px0, e1y = snap.pos[o + 4] - py0, e1z = snap.pos[o + 5] - pz0;
      const e2x = snap.pos[o + 6] - px0, e2y = snap.pos[o + 7] - py0, e2z = snap.pos[o + 8] - pz0;
      const fnx = e1y * e2z - e1z * e2y, fny = e1z * e2x - e1x * e2z, fnz = e1x * e2y - e1y * e2x;
      const fl = Math.hypot(fnx, fny, fnz);
      if (!(fl > 1e-12)) continue;
      if (Math.abs((fnx * N.x + fny * N.y + fnz * N.z) / fl) < 0.25) continue;
      candT.push(i);
      candU.push(tu[0], tu[1], tu[2]);
      candV.push(tt[0], tt[1], tt[2]);
      candD.push(td[0], td[1], td[2]);
    }
    const cn = candT.length;
    if (!cn) return null;
    const decalRec = {
      cx: C.x, cy: C.y, cz: C.z,
      rx: R.x, ry: R.y, rz: R.z,
      ux: U.x, uy: U.y, uz: U.z,
      w: p.w, h: p.h,
    };
    // 2) 逐三角面遍历它在贴图 UV 上覆盖的像素：只保留落在贴花深度范围内的表面，取离贴花平面最近的一层
    const sc = document.createElement('canvas');
    sc.width = iw;
    sc.height = ih;
    const sctx = sc.getContext('2d', { willReadFrequently: true });
    sctx.drawImage(p.img, 0, 0);
    const src = sctx.getImageData(0, 0, iw, ih).data;
    const overlay = document.createElement('canvas');
    overlay.width = W;
    overlay.height = H;
    const octx = overlay.getContext('2d');
    const out = octx.createImageData(W, H);
    const od = out.data;
    const best = new Float32Array(W * H).fill(Infinity);
    const tolMax = decalTolFor(p.w, p.h);
    const snapUv = snap.uv;
    let bxMin = W, byMin = H, bxMax = -1, byMax = -1;
    for (let k = 0; k < cn; k++) {
      const uo = candT[k] * 6;
      // 贴图可平铺：装备/船体的 UV 可能落在 [1,2] 等重复段，按三角面整体减去整数偏移折回 [0,1]
      const u0r = snapUv[uo], v0r = snapUv[uo + 1];
      const u1r = snapUv[uo + 2], v1r = snapUv[uo + 3];
      const u2r = snapUv[uo + 4], v2r = snapUv[uo + 5];
      const bu = Math.floor(Math.min(u0r, u1r, u2r));
      const bv = Math.floor(Math.min(v0r, v1r, v2r));
      const ax = (u0r - bu) * W, ay = (1 - (v0r - bv)) * H;
      const bx = (u1r - bu) * W, by = (1 - (v1r - bv)) * H;
      const cx = (u2r - bu) * W, cy = (1 - (v2r - bv)) * H;
      const area = (bx - ax) * (cy - ay) - (cx - ax) * (by - ay);
      if (!(Math.abs(area) > 1e-6)) continue;
      const u0 = candU[k * 3], u1 = candU[k * 3 + 1], u2 = candU[k * 3 + 2];
      const t0 = candV[k * 3], t1 = candV[k * 3 + 1], t2 = candV[k * 3 + 2];
      const d0 = candD[k * 3], d1 = candD[k * 3 + 1], d2 = candD[k * 3 + 2];
      const xMin = Math.max(0, Math.floor(Math.min(ax, bx, cx) - 0.5));
      const xMax = Math.min(W - 1, Math.ceil(Math.max(ax, bx, cx) - 0.5));
      const yMin = Math.max(0, Math.floor(Math.min(ay, by, cy) - 0.5));
      const yMax = Math.min(H - 1, Math.ceil(Math.max(ay, by, cy) - 0.5));
      for (let y = yMin; y <= yMax; y++) {
        const py = y + 0.5;
        for (let x = xMin; x <= xMax; x++) {
          const px = x + 0.5;
          const l0 = ((bx - px) * (cy - py) - (cx - px) * (by - py)) / area;
          const l1 = ((cx - px) * (ay - py) - (ax - px) * (cy - py)) / area;
          const l2 = 1 - l0 - l1;
          if (l0 < -0.02 || l1 < -0.02 || l2 < -0.02) continue;
          const u = l0 * u0 + l1 * u1 + l2 * u2;
          if (u < 0 || u > 1) continue;
          const t = l0 * t0 + l1 * t1 + l2 * t2;
          if (t < 0 || t > 1) continue;
          const d = l0 * d0 + l1 * d1 + l2 * d2;
          const ad = Math.abs(d);
          if (ad > tolMax) continue;
          const pidx = y * W + x;
          if (ad >= best[pidx]) continue;
          // 双线性采样图片
          const fx = u * iw - 0.5, fy = t * ih - 0.5;
          const x0 = Math.floor(fx), y0 = Math.floor(fy);
          const tx = fx - x0, ty = fy - y0;
          const xa = Math.min(iw - 1, Math.max(0, x0)), xb = Math.min(iw - 1, Math.max(0, x0 + 1));
          const ya = Math.min(ih - 1, Math.max(0, y0)), yb = Math.min(ih - 1, Math.max(0, y0 + 1));
          const i00 = (ya * iw + xa) * 4, i10 = (ya * iw + xb) * 4;
          const i01 = (yb * iw + xa) * 4, i11 = (yb * iw + xb) * 4;
          const w00 = (1 - tx) * (1 - ty), w10 = tx * (1 - ty), w01 = (1 - tx) * ty, w11 = tx * ty;
          const a = src[i00 + 3] * w00 + src[i10 + 3] * w10 + src[i01 + 3] * w01 + src[i11 + 3] * w11;
          if (a < 1) continue;
          const po = pidx * 4;
          od[po] = Math.round(src[i00] * w00 + src[i10] * w10 + src[i01] * w01 + src[i11] * w11);
          od[po + 1] = Math.round(src[i00 + 1] * w00 + src[i10 + 1] * w10 + src[i01 + 1] * w01 + src[i11 + 1] * w11);
          od[po + 2] = Math.round(src[i00 + 2] * w00 + src[i10 + 2] * w10 + src[i01 + 2] * w01 + src[i11 + 2] * w11);
          od[po + 3] = Math.round(a);
          best[pidx] = ad;
          if (x < bxMin) bxMin = x;
          if (x > bxMax) bxMax = x;
          if (y < byMin) byMin = y;
          if (y > byMax) byMax = y;
        }
      }
    }
    if (bxMax < bxMin) return null;
    octx.putImageData(out, 0, 0);
    return {
      overlay,
      bbox: { x: bxMin, y: byMin, w: bxMax - bxMin + 1, h: byMax - byMin + 1 },
      decal: decalRec,
    };
  }

  function commitPlacement() {
    const p = place;
    if (!p || p.busy) return;
    p.busy = true;
    p.drag = null;
    const where = equipPaint ? '装备' : '船体';
    hint('place', `正在把图片贴到${where}上…`);
    let res = null;
    try {
      res = bakeDecal();
    } catch (e) {
      p.busy = false;
      onError(e);
      return;
    }
    if (!res) {
      p.busy = false;
      hint('place', `当前角度下图片没有落到${where}表面，请把图片移到${where}上再完成`);
      return;
    }
    if (!p.onCommit) {
      stopPlacement();
      return;
    }
    try {
      p.onCommit(res);
    } catch (e) {
      p.busy = false;
      onError(e);
    }
  }

  function placeDown(ev) {
    const p = place;
    if (!p || p.busy) return;
    const cr = canvas.getBoundingClientRect();
    const cx = ev.clientX - cr.left, cy = ev.clientY - cr.top;
    const hk = hitPlaceHandle(cx, cy);
    if (hk && p.handlePos) {
      ev.preventDefault();
      try {
        canvas.setPointerCapture(ev.pointerId);
      } catch (_) {
        /* ignore */
      }
      if (hk === 'rot') {
        const cen = p.cenPos || [cx, cy];
        p.drag = { mode: 'rot', a0: Math.atan2(cy - cen[1], cx - cen[0]), spin0: p.spin, R0: p.R.clone(), U0: p.U.clone() };
        canvas.style.cursor = 'grabbing';
      } else {
        p.drag = { mode: hk, w0: p.w, h0: p.h, C0: p.C.clone() };
        canvas.style.cursor = HANDLE_CURSOR[hk] || 'default';
      }
      return;
    }
    const inFrame = inPlaceFrame(cx, cy);
    const hit = hitAt(ev.clientX, ev.clientY);
    const hp = hit && hit.point ? hit.point : null;
    if (!inFrame && !hp) {
      // 点击贴纸框外、也没点到船体：完成粘贴
      ev.preventDefault();
      commitPlacement();
      return;
    }
    ev.preventDefault();
    try {
      canvas.setPointerCapture(ev.pointerId);
    } catch (_) {
      /* ignore */
    }
    const C0 = p.C.clone();
    let off = new THREE.Vector3();
    if (inFrame) {
      // 框内按下：保持抓取点与贴纸中心的相对位置，拖动时贴着鼠标下的船体表面走
      if (hp) off = C0.clone().sub(hp);
    } else if (hp) {
      // 点在船体其他部位（框外）：直接把贴纸贴到这个部位
      anchorToHit(hit);
      placeChanged();
    }
    p.drag = { mode: 'move', off };
    canvas.style.cursor = 'grabbing';
  }

  function placeMove(ev) {
    const p = place;
    if (!p) return;
    const d = p.drag;
    if (!d) {
      if (p.busy) return;
      const cr = canvas.getBoundingClientRect();
      const cx = ev.clientX - cr.left, cy = ev.clientY - cr.top;
      const hk = hitPlaceHandle(cx, cy);
      if (hk) canvas.style.cursor = hk === 'rot' ? 'grab' : HANDLE_CURSOR[hk] || 'default';
      else canvas.style.cursor = inPlaceFrame(cx, cy) || hitAt(ev.clientX, ev.clientY) ? 'grab' : 'default';
      return;
    }
    if (d.mode === 'move') {
      const hit = hitAt(ev.clientX, ev.clientY);
      if (hit && hit.point) {
        // 锚定到鼠标下的船体表面，贴花朝向跟随该处表面法线（保留旋转角）
        const fr = frameFromNormal(hitNormal(hit), p.spin);
        p.C.copy(hit.point).add(d.off);
        p.R.copy(fr.R);
        p.U.copy(fr.U);
        p.N.copy(fr.N);
      } else {
        // 划过船体空隙时贴着当前投影面继续跟随鼠标
        const q = rayPlanePoint(ev, p.C, p.N);
        if (!q) return;
        p.C.copy(q);
      }
      placeChanged();
      return;
    }
    if (d.mode === 'rot') {
      const cen = p.cenPos;
      if (!cen) return;
      const cr = canvas.getBoundingClientRect();
      const cx = ev.clientX - cr.left, cy = ev.clientY - cr.top;
      let delta = Math.atan2(cy - cen[1], cx - cen[0]) - d.a0;
      const snap = Math.PI / 12;
      if (ev.shiftKey) delta = Math.round(delta / snap) * snap;
      const c = Math.cos(delta), s = Math.sin(delta);
      p.R.copy(d.R0).multiplyScalar(c).addScaledVector(d.U0, s).normalize();
      p.U.copy(d.U0).multiplyScalar(c).addScaledVector(d.R0, -s).normalize();
      p.spin = d.spin0 + delta;
      placeChanged();
      return;
    }
    const hk = d.mode;
    const q = placeRayPoint(ev);
    if (!q) return;
    const sx = hk.indexOf('e') >= 0 ? 1 : hk.indexOf('w') >= 0 ? -1 : 0;
    const sy = hk.indexOf('n') >= 0 ? 1 : hk.indexOf('s') >= 0 ? -1 : 0;
    const dx = _v3.copy(q).sub(d.C0);
    const u = dx.dot(p.R), v = dx.dot(p.U);
    const hw0 = d.w0 / 2, hh0 = d.h0 / 2;
    const minH = Math.max(1e-4, modelRadius * 0.004);
    const maxH = Math.max(1e-3, modelRadius * 8) / 2;
    const uFixed = -sx * hw0, vFixed = -sy * hh0;
    let hw = hw0, hh = hh0;
    if (sx && sy && ev.shiftKey) {
      const kx = Math.abs(u - uFixed) / (2 * hw0);
      const ky = Math.abs(v - vFixed) / (2 * hh0);
      const k = Math.abs(kx - 1) >= Math.abs(ky - 1) ? kx : ky;
      hw = Math.max(minH, Math.min(maxH, hw0 * k));
      hh = Math.max(minH, Math.min(maxH, hh0 * k));
    } else {
      if (sx) hw = Math.max(minH, Math.min(maxH, Math.abs(u - uFixed) / 2));
      if (sy) hh = Math.max(minH, Math.min(maxH, Math.abs(v - vFixed) / 2));
    }
    const cu = sx ? uFixed + sx * hw : 0;
    const cv = sy ? vFixed + sy * hh : 0;
    p.w = hw * 2;
    p.h = hh * 2;
    p.C.copy(d.C0).addScaledVector(p.R, cu).addScaledVector(p.U, cv);
    placeChanged();
  }

  function placeUp(ev) {
    const p = place;
    if (!p || !p.drag) return;
    p.drag = null;
    try {
      canvas.releasePointerCapture(ev.pointerId);
    } catch (_) {
      /* ignore */
    }
    if (p.busy) return;
    const cr = canvas.getBoundingClientRect();
    const cx = ev.clientX - cr.left, cy = ev.clientY - cr.top;
    const hk = hitPlaceHandle(cx, cy);
    canvas.style.cursor = hk ? HANDLE_CURSOR[hk] || 'default' : inPlaceFrame(cx, cy) || hitAt(ev.clientX, ev.clientY) ? 'grab' : 'default';
  }

  window.addEventListener('keydown', (event) => {
    const p = place;
    if (!p) return;
    const t = event.target;
    const tag = t && t.tagName ? String(t.tagName).toLowerCase() : '';
    const typing =
      tag === 'textarea' ||
      tag === 'select' ||
      (t && t.isContentEditable) ||
      (tag === 'input' && !/^(checkbox|radio|range|color|button|file)$/i.test(t.type || ''));
    if (event.key === 'Escape' && !typing && !document.querySelector('.modal-backdrop')) {
      event.preventDefault();
      // 只取消摆放：不让这次 Esc 继续冒泡到贴图页的「返回整船」快捷键
      event.stopImmediatePropagation();
      const cb = p.onCancel;
      stopPlacement();
      if (cb) {
        try {
          cb();
        } catch (_) {
          /* ignore */
        }
      }
      return;
    }
    if (tag === 'input' || tag === 'textarea' || tag === 'select' || (t && t.isContentEditable)) return;
    if (event.key === 'Enter') {
      event.preventDefault();
      event.stopPropagation();
      commitPlacement();
      return;
    }
    if (p.busy) return;
    if (event.key === '[' || event.key === ']') {
      event.preventDefault();
      const a = (event.key === ']' ? 1 : -1) * (event.shiftKey ? Math.PI / 180 : Math.PI / 12);
      const c = Math.cos(a), s = Math.sin(a);
      const R0 = p.R.clone(), U0 = p.U.clone();
      p.R.copy(R0).multiplyScalar(c).addScaledVector(U0, s).normalize();
      p.U.copy(U0).multiplyScalar(c).addScaledVector(R0, -s).normalize();
      p.spin += a;
      placeChanged();
      return;
    }
    const step = (event.shiftKey ? 5 : 1) * Math.max(1e-4, modelRadius * 0.01);
    let dx = 0, dy = 0;
    if (event.key === 'ArrowLeft') dx = -1;
    else if (event.key === 'ArrowRight') dx = 1;
    else if (event.key === 'ArrowUp') dy = 1;
    else if (event.key === 'ArrowDown') dy = -1;
    else return;
    event.preventDefault();
    const tx = p.C.x + (p.R.x * dx + p.U.x * dy) * step;
    const ty = p.C.y + (p.R.y * dx + p.U.y * dy) * step;
    const tz = p.C.z + (p.R.z * dx + p.U.z * dy) * step;
    _v3.set(tx, ty, tz).project(camera);
    const cr = canvas.getBoundingClientRect();
    const hit = hitAt(cr.left + (_v3.x * 0.5 + 0.5) * cr.width, cr.top + (-_v3.y * 0.5 + 0.5) * cr.height);
    if (hit && hit.point) anchorToHit(hit);
    else p.C.set(tx, ty, tz);
    placeChanged();
  }, true);

  // Alt + 滚轮绕贴纸法线旋转（Shift 再细调）；Shift + 滚轮等比缩放
  (canvas.parentElement || canvas).addEventListener('wheel', (ev) => {
    const p = place;
    if (!p || p.busy) return;
    if (!ev.altKey && !ev.shiftKey) return;
    ev.preventDefault();
    ev.stopPropagation();
    const down = ev.deltaY > 0;
    if (ev.altKey) {
      const a = (down ? -1 : 1) * (ev.shiftKey ? Math.PI / 180 : Math.PI / 12);
      const c = Math.cos(a), s = Math.sin(a);
      const R0 = p.R.clone(), U0 = p.U.clone();
      p.R.copy(R0).multiplyScalar(c).addScaledVector(U0, s).normalize();
      p.U.copy(U0).multiplyScalar(c).addScaledVector(R0, -s).normalize();
      p.spin += a;
    } else {
      const f = down ? 0.9 : 1.1;
      const minH = Math.max(1e-4, modelRadius * 0.004);
      const maxH = Math.max(1e-3, modelRadius * 8) / 2;
      p.w = Math.max(minH * 2, Math.min(maxH * 2, p.w * f));
      p.h = Math.max(minH * 2, Math.min(maxH * 2, p.h * f));
    }
    placeChanged();
  }, { capture: true, passive: false });

  canvas.addEventListener('pointerdown', (event) => {
    if (event.button !== 0 || !root) return;
    if (place) {
      placeDown(event);
      return;
    }
    if (tool === 4) {
      canvas.style.cursor = 'grabbing';
      return;
    }
    if (!editable) return;
    if (equipPaint && (tool <= 3 || tool === 5)) {
      const raw = hitAt(event.clientX, event.clientY, true);
      const mat = raw && raw.object.material;
      if (raw && !(mat && mat.userData && mat.userData.texIdx === equipPaint.tex)) {
        hint('stroke', '这块部位属于另一张贴图，先在上方切换到那张贴图再画');
      }
    }
    if (tool === 5) {
      const tp = uvAt(event.clientX, event.clientY);
      if (tp) {
        hint('text', `文字落点 · UV ${tp.u.toFixed(4)}, ${tp.v.toFixed(4)}`);
        if (hooks.onTextClick) {
          try {
            hooks.onTextClick(tp);
          } catch (e) {
            onError(e);
          }
        }
      }
      return;
    }
    event.preventDefault();
    try {
      canvas.setPointerCapture(event.pointerId);
    } catch (_) {
      /* ignore */
    }
    // 贴在模型上的贴纸区域：延迟 300ms 落笔，等待确认是否为双击贴纸（双击进入调整、不落笔）
    if (hooks.isStickerArea && (tool === 0 || tool === 1 || tool === 3)) {
      const spick = pickAtClient(event.clientX, event.clientY);
      const onSticker = !!(spick && hooks.isStickerArea(spick));
      if (stickerClick && !stickerClick.consumed && onSticker &&
        Math.hypot(event.clientX - stickerClick.x, event.clientY - stickerClick.y) < 8) {
        clearTimeout(stickerClick.timer);
        stickerClick.consumed = true;
        suppressClickPaint = true;
        return;
      }
      if (stickerClick && !stickerClick.consumed) firePendingStickerClick();
      else if (stickerClick) stickerClick = null;
      if (onSticker) {
        stickerClick = { x: event.clientX, y: event.clientY, tool, consumed: false, timer: 0 };
        stickerClick.timer = setTimeout(firePendingStickerClick, 300);
        return;
      }
    }
    if (tool === 2) {
      pickAt(event.clientX, event.clientY);
      return;
    }
    if (tool === 3) {
      fillAt(event.clientX, event.clientY);
      return;
    }
    painting = true;
    lastScreen = null;
    strokeTouched = false;
    strokeCount++;
    paintAt(event.clientX, event.clientY);
    lastScreen = { x: event.clientX, y: event.clientY };
  });

  canvas.addEventListener('pointermove', (event) => {
    if (place) {
      placeMove(event);
      return;
    }
    if (!painting) {
      if (!stickerClick || stickerClick.consumed) return;
      if (Math.hypot(event.clientX - stickerClick.x, event.clientY - stickerClick.y) <= 4) return;
      // 在贴纸上按下后拖动：取消延迟，立刻按普通涂抹处理
      const pc = stickerClick;
      clearTimeout(pc.timer);
      stickerClick = null;
      if (!editable || pc.tool !== tool || (tool !== 0 && tool !== 1)) return;
      painting = true;
      strokeTouched = false;
      strokeCount++;
      paintAt(pc.x, pc.y);
      lastScreen = { x: pc.x, y: pc.y };
    }
    const coalesced = event.getCoalescedEvents ? event.getCoalescedEvents() : null;
    const samples = coalesced && coalesced.length ? coalesced : [event];
    for (const sample of samples) {
      if (lastScreen) paintSegment(lastScreen.x, lastScreen.y, sample.clientX, sample.clientY);
      else paintAt(sample.clientX, sample.clientY);
      lastScreen = { x: sample.clientX, y: sample.clientY };
    }
  });
  canvas.addEventListener('pointerup', (event) => {
    if (place) {
      placeUp(event);
      return;
    }
    if (suppressClickPaint) {
      suppressClickPaint = false;
      return;
    }
    endStroke();
  });
  canvas.addEventListener('pointercancel', (event) => {
    if (place) {
      placeUp(event);
      return;
    }
    if (suppressClickPaint) {
      suppressClickPaint = false;
      return;
    }
    endStroke();
  });
  canvas.addEventListener('pointerup', () => {
    if (!place && tool === 4) syncCursor();
  });
  canvas.addEventListener('pointercancel', () => {
    if (!place && tool === 4) syncCursor();
  });

  let prevT = performance.now();
  function animate(now) {
    requestAnimationFrame(animate);
    const t = typeof now === 'number' ? now : performance.now();
    const dt = Math.min(0.1, Math.max(0, (t - prevT) / 1000));
    prevT = t;
    if (anim && root) updatePose(dt);
    if (dt > 0) {
      for (const g of equipGroups) {
        if (!g.rigs) continue;
        for (const r of g.rigs) updateRigPose(r, dt);
      }
    }
    controls.update();
    if (place) updatePlaceGizmo();
    renderer.render(scene, camera);
  }
  resize();
  animate(prevT);

  return {
    canvas,
    setUnit,
    setEquips,
    setEquipVisible,
    setEquipAnimState,
    getEquipAnimState,
    enterEquipPaint,
    exitEquipPaint,
    setEquipPaintTex,
    syncEquipPng,
    setDecalLayers,
    equipIsLayer: () => (equipPaint ? equipUvOverlap() : false),
    isEquipPainting: () => !!equipPaint,
    syncFromPng,
    clear,
    fit,
    resize,
    setAnimState,
    getAnimState,
    hasMesh: () => !!root,
    uvSize() {
      return { w: uvCanvas.width, h: uvCanvas.height };
    },
    // 当前贴图（底图）的独立副本：贴上图片时以它为底合成，预览与提交保持一致
    uvSnapshot() {
      const c = document.createElement('canvas');
      c.width = uvCanvas.width;
      c.height = uvCanvas.height;
      c.getContext('2d').drawImage(uvCanvas, 0, 0);
      return c;
    },
    // 屏幕坐标命中的模型表面信息：贴图 UV 像素 (x,y) + 世界坐标点 (wx,wy,wz)；未命中返回 null
    pickAtClient,
    // 文字工具：在 UV 画布 (x, y) 处写入文字（字号 size px，颜色为当前颜色），提交一笔修改
    drawText,
    // 图片贴花：opts = { img, decal?, baseCanvas?, onChange(info), onCommit(result), onCancel() }
    startPlacement,
    stopPlacement,
    refreshPlacement,
    resetPlacement,
    setPlacementScale,
    setPlacementSpin,
    commitPlacement,
    setPlacementBusy(b) {
      if (place) place.busy = !!b;
    },
    isPlacing: () => !!place,
    setEditable(b) {
      editable = !!b;
      if (!editable) {
        cancelStickerPending();
        painting = false;
        lastScreen = null;
      }
      syncCursor();
    },
    setTool(i) {
      cancelStickerPending();
      suppressClickPaint = false;
      tool = Math.max(0, Math.min(5, Number(i) | 0));
      if (tool === 4) {
        painting = false;
        lastScreen = null;
        strokeTouched = false;
      }
      controls.mouseButtons.LEFT = tool === 4 ? THREE.MOUSE.PAN : -1;
      syncCursor();
    },
    setBrush(n) {
      brushSize = Math.max(1, Math.min(200, Math.round(Number(n) || 12)));
    },
    setColor(rgb) {
      if (!Array.isArray(rgb) || rgb.length < 3) return;
      color = rgb.slice(0, 3).map((v) => Math.max(0, Math.min(255, Number(v) | 0)));
    },
  };
}
