// Rainy 贴花页：浏览游戏内贴花，用一张图片替换任意一个（512×512 DXT5，保留颜色与透明），可还原原版。

import {
  $, esc, invoke, log, toast, showErr, confirmBox, onTab, activeTabName, hasModal,
} from './core.js';

const SIZE = 512;
const SIDE_THUMB = 96;
const CUR_THUMB = 512;
const ZOOM_MIN = 0.15;
const ZOOM_MAX = 4;

const st = {
  loaded: false,
  gameDirOk: false,
  items: [],
  byName: new Map(),
  sel: '',
  query: '',
  thumbs: new Map(),
  thumbFail: new Set(),
  thumbQueue: [],
  thumbActive: 0,
  thumbObs: null,
  curSeq: 0,
  userImg: null,
  userName: '',
  base: null,
  zoom: 1,
  ox: 0,
  oy: 0,
  pan: null,
  busy: false,
};

let elList, elCount, elSearch, elSearchBox, elSearchClear;
let elCurName, elCurId, elModBadge, elPick, elWrite, elRestore;
let elEmpty, elPair, elCurImg, elCurNote, elNewCv, elNewNote, elNewEmpty, elNewZoom, elFoot;

export function initDecal() {
  elList = $('#decalList');
  if (!elList) return;
  elCount = $('#decalCount');
  elSearch = $('#decalSearch');
  elSearchBox = $('#decalSearchBox');
  elSearchClear = $('#decalSearchClear');
  elCurName = $('#decalCurName');
  elCurId = $('#decalCurId');
  elModBadge = $('#decalModBadge');
  elPick = $('#decalPick');
  elWrite = $('#decalWrite');
  elRestore = $('#decalRestore');
  elEmpty = $('#decalEmpty');
  elPair = $('#decalPair');
  elCurImg = $('#decalCurImg');
  elCurNote = $('#decalCurNote');
  elNewCv = $('#decalNewCv');
  elNewNote = $('#decalNewNote');
  elNewEmpty = $('#decalNewEmpty');
  elNewZoom = $('#decalZoom');
  elFoot = $('#decalFoot');

  elSearch.addEventListener('input', () => {
    st.query = elSearch.value.trim().toLowerCase();
    syncSearchUi();
    renderList();
  });
  elSearchClear.addEventListener('click', () => {
    elSearch.value = '';
    st.query = '';
    syncSearchUi();
    renderList();
    elSearch.focus();
  });
  elList.addEventListener('click', (e) => {
    const card = e.target.closest('.decal-card');
    if (!card) return;
    const name = card.dataset.name;
    if (name && name !== st.sel) select(name);
  });
  elPick.addEventListener('click', pickImage);
  elWrite.addEventListener('click', writeDecal);
  elRestore.addEventListener('click', restoreDecal);
  elNewCv.addEventListener('wheel', onWheel, { passive: false });
  elNewCv.addEventListener('pointerdown', onPanDown);
  elNewCv.addEventListener('pointermove', onPanMove);
  elNewCv.addEventListener('pointerup', onPanUp);
  elNewCv.addEventListener('pointercancel', onPanUp);
  elNewCv.addEventListener('dblclick', () => {
    if (st.base) resetView();
  });
  elNewZoom.addEventListener('click', () => {
    if (st.base) resetView();
  });

  window.addEventListener('keydown', (e) => {
    if (!e.ctrlKey || e.altKey || e.metaKey) return;
    if (activeTabName() !== 'decal' || hasModal()) return;
    const k = String(e.key || '').toLowerCase();
    if (k === 'f') {
      e.preventDefault();
      elSearch.focus();
      elSearch.select();
    }
  });

  onTab('decal', () => {
    refreshList();
  });
  syncButtons();
}

// ---------------------------------------------------------------- 列表

function syncSearchUi() {
  const has = !!elSearch.value;
  elSearchBox.classList.toggle('has-value', has);
  elSearchClear.classList.toggle('hidden', !has);
}

function match(d, q) {
  if (!q) return true;
  const hay = `${d.zh || ''} ${d.en || ''} ${d.name || ''}`.toLowerCase();
  return q.split(/\s+/).every((w) => !w || hay.includes(w));
}

function cardHtml(d) {
  const url = st.thumbs.get(d.name) || '';
  const thumb = url ? `<img alt="" src="${url}" draggable="false">` : '<span class="decal-thumb-ph"></span>';
  return `<button type="button" class="unit-card decal-card${d.name === st.sel ? ' active' : ''}" data-name="${esc(d.name)}" title="${esc(d.name)}">
  <span class="unit-thumb decal-thumb">${thumb}</span>
  <div class="uc-text"><div class="uc-label">${esc(d.zh || d.en || d.name)}</div><div class="uc-sub">${esc(d.en || d.name)}</div></div>
  ${d.modified ? '<span class="uc-dot" title="已修改"></span>' : ''}
</button>`;
}

function renderList() {
  const list = st.items.filter((d) => match(d, st.query));
  elCount.textContent = list.length === st.items.length ? `${st.items.length}` : `${list.length}/${st.items.length}`;
  if (!st.items.length) {
    elList.innerHTML = `<div class="empty">${st.loaded ? '没有贴花' : '正在读取…'}</div>`;
    return;
  }
  const tip = !st.gameDirOk ? '<div class="decal-note">先在「设置」里指定游戏目录，才能读取与写入贴花</div>' : '';
  if (!list.length) {
    elList.innerHTML = `${tip}<div class="empty">没有匹配的贴花</div>`;
    if (!st.gameDirOk) observeThumbs();
    return;
  }
  elList.innerHTML = tip + list.map(cardHtml).join('');
  observeThumbs();
}

function observeThumbs() {
  if (st.thumbObs) {
    st.thumbObs.disconnect();
    st.thumbObs = null;
  }
  st.thumbObs = new IntersectionObserver(
    (entries) => {
      for (const en of entries) {
        if (!en.isIntersecting) continue;
        const name = en.target.dataset.name;
        if (st.thumbObs) st.thumbObs.unobserve(en.target);
        if (name) queueThumb(name);
      }
    },
    { root: elList, rootMargin: '120px 0px' },
  );
  elList.querySelectorAll('.decal-card').forEach((c) => st.thumbObs.observe(c));
}

function queueThumb(name) {
  if (!name || st.thumbs.has(name) || st.thumbFail.has(name) || st.thumbQueue.includes(name)) return;
  st.thumbQueue.push(name);
  pumpThumbs();
}

async function pumpThumbs() {
  while (st.thumbActive < 3 && st.thumbQueue.length) {
    const name = st.thumbQueue.shift();
    if (st.thumbs.has(name) || st.thumbFail.has(name)) continue;
    st.thumbActive++;
    try {
      const r = await invoke('decal_thumb', { name, size: SIDE_THUMB });
      if (r && r.png) {
        st.thumbs.set(name, 'data:image/png;base64,' + r.png);
        applyThumb(name);
      } else {
        st.thumbFail.add(name);
      }
    } catch (e) {
      st.thumbFail.add(name);
    } finally {
      st.thumbActive--;
    }
  }
}

function applyThumb(name) {
  const url = st.thumbs.get(name);
  if (!url) return;
  const card = elList.querySelector(`.decal-card[data-name="${CSS.escape(name)}"]`);
  if (!card) return;
  const box = card.querySelector('.decal-thumb');
  if (box) box.innerHTML = `<img alt="" src="${url}" draggable="false">`;
}

function refreshThumb(name) {
  if (!name) return;
  st.thumbs.delete(name);
  st.thumbFail.delete(name);
  const card = elList.querySelector(`.decal-card[data-name="${CSS.escape(name)}"]`);
  const box = card && card.querySelector('.decal-thumb');
  if (box) box.innerHTML = '<span class="decal-thumb-ph"></span>';
  queueThumb(name);
}

function updateRow(d) {
  const card = elList.querySelector(`.decal-card[data-name="${CSS.escape(d.name)}"]`);
  if (!card) return;
  const dot = card.querySelector('.uc-dot');
  if (d.modified && !dot) {
    const s = document.createElement('span');
    s.className = 'uc-dot';
    s.title = '已修改';
    card.appendChild(s);
  } else if (!d.modified && dot) {
    dot.remove();
  }
}

async function refreshList() {
  try {
    const r = await invoke('decal_list');
    const prev = st.items.map((d) => `${d.name}:${d.modified ? 1 : 0}`).join(',');
    const wasOk = st.gameDirOk;
    st.items = r.items || [];
    st.gameDirOk = !!r.game_dir_ok;
    st.byName = new Map(st.items.map((d) => [d.name, d]));
    const next = st.items.map((d) => `${d.name}:${d.modified ? 1 : 0}`).join(',');
    const first = !st.loaded;
    st.loaded = true;
    if (st.gameDirOk && !wasOk) {
      st.thumbFail.clear();
      st.thumbs.clear();
    }
    if (first || prev !== next || (st.gameDirOk && !wasOk)) renderList();
    if (st.sel) {
      const d = st.byName.get(st.sel);
      if (d) {
        elModBadge.classList.toggle('hidden', !d.modified);
        syncButtons();
      }
    }
  } catch (e) {
    st.loaded = true;
    showErr('读取贴花列表失败', e);
  }
}

// ---------------------------------------------------------------- 选中与预览

function syncButtons() {
  const d = st.byName.get(st.sel);
  elPick.disabled = !d || st.busy;
  elWrite.disabled = !(d && st.userImg) || st.busy;
  elRestore.disabled = !(d && d.modified) || st.busy;
}

function setBusy(b) {
  st.busy = b;
  syncButtons();
}

async function select(name) {
  const d = st.byName.get(name);
  if (!d) return;
  st.sel = name;
  st.userImg = null;
  st.userName = '';
  elList.querySelectorAll('.decal-card').forEach((c) => c.classList.toggle('active', c.dataset.name === name));
  elCurName.textContent = d.zh || d.en || name;
  elCurId.textContent = name;
  elModBadge.classList.toggle('hidden', !d.modified);
  elEmpty.classList.add('hidden');
  elPair.classList.remove('hidden');
  elFoot.classList.remove('hidden');
  elCurNote.textContent = d.modified ? '已替换' : '原版';
  elNewNote.textContent = '';
  st.base = null;
  resetView();
  elNewEmpty.textContent = '选一张图片，或把图片拖到这里';
  elNewEmpty.classList.remove('hidden');
  elNewCv.classList.add('is-empty');
  elNewCv.getContext('2d').clearRect(0, 0, SIZE, SIZE);
  syncButtons();
  await loadCur();
}

async function loadCur() {
  const name = st.sel;
  if (!name) return;
  const seq = ++st.curSeq;
  try {
    const r = await invoke('decal_thumb', { name, size: CUR_THUMB });
    if (seq !== st.curSeq || st.sel !== name) return;
    if (r && r.png) elCurImg.src = 'data:image/png;base64,' + r.png;
  } catch (e) {
    if (seq === st.curSeq) log(`✘ 读取贴花缩略图失败：${name} · ${(e && e.message) || e}`, 'err');
  }
}

async function pickImage() {
  if (!st.sel || st.busy) return;
  let path = null;
  try {
    path = await invoke('pick_file', {
      title: '选择贴花图片',
      exts: ['png', 'jpg', 'jpeg', 'webp', 'bmp', 'gif'],
    });
  } catch (e) {
    showErr('选择图片失败', e);
    return;
  }
  if (!path) return;
  await loadUserImage(path);
}

// 主窗口拖入图片时由 app.js 调过来（文件拖放走 Tauri 全局事件，不走 DOM drop）。
export async function handleDecalDrop(path) {
  if (!path) return;
  if (!st.sel) {
    toast('先在左侧选一个贴花，再把图片拖进来');
    return;
  }
  if (st.busy) return;
  await loadUserImage(path);
}

async function loadUserImage(path) {
  try {
    const f = await invoke('read_image_file', { path });
    const img = new Image();
    img.decoding = 'async';
    img.src = `data:${f.mime || 'image/png'};base64,${f.b64}`;
    await img.decode();
    if (!img.naturalWidth || !img.naturalHeight) throw new Error('图片尺寸异常');
    st.userImg = img;
    st.userName = f.name || '';
    buildBase();
  } catch (e) {
    showErr('载入图片失败', e);
  }
}

// 把用户图片按比例居中放进 512×512 底图：颜色与透明通道原样保留，图片外留透明。
// 底图只画一次；之后缩放 / 移位都只是重画这张底图。
function buildBase() {
  const src = document.createElement('canvas');
  src.width = SIZE;
  src.height = SIZE;
  const ctx = src.getContext('2d');
  const iw = st.userImg.naturalWidth;
  const ih = st.userImg.naturalHeight;
  const s = Math.min(SIZE / iw, SIZE / ih);
  const dw = Math.max(1, Math.round(iw * s));
  const dh = Math.max(1, Math.round(ih * s));
  const dx = Math.round((SIZE - dw) / 2);
  const dy = Math.round((SIZE - dh) / 2);
  ctx.imageSmoothingEnabled = true;
  ctx.imageSmoothingQuality = 'high';
  ctx.drawImage(st.userImg, dx, dy, dw, dh);
  st.base = src;
  elNewEmpty.classList.add('hidden');
  elNewCv.classList.remove('is-empty');
  elNewNote.textContent = st.userName;
  resetView();
  syncButtons();
}

function resetView() {
  st.zoom = 1;
  st.ox = 0;
  st.oy = 0;
  st.pan = null;
  elNewCv.classList.remove('can-pan', 'panning');
  syncZoom();
  renderPreview();
}

function syncZoom() {
  const on = !!st.base;
  elNewZoom.classList.toggle('hidden', !on);
  if (!on) return;
  const pct = `${Math.round(st.zoom * 100)}%`;
  elNewZoom.textContent = pct;
  elNewZoom.title = `${pct} · 滚轮缩放 / 拖动移位 / 点击或双击复位`;
  elNewCv.classList.toggle('can-pan', on);
}

function renderPreview() {
  const ctx = elNewCv.getContext('2d');
  ctx.clearRect(0, 0, SIZE, SIZE);
  if (!st.base) return;
  ctx.imageSmoothingEnabled = true;
  ctx.imageSmoothingQuality = 'high';
  ctx.save();
  ctx.translate(SIZE / 2 + st.ox, SIZE / 2 + st.oy);
  ctx.scale(st.zoom, st.zoom);
  ctx.drawImage(st.base, -SIZE / 2, -SIZE / 2);
  ctx.restore();
}

// 以鼠标位置为中心缩放：光标下的那一点缩放后仍在原处。
function zoomAt(clientX, clientY, k) {
  k = Math.min(ZOOM_MAX, Math.max(ZOOM_MIN, k));
  if (!st.base || k === st.zoom) return;
  const r = elNewCv.getBoundingClientRect();
  const cx = (clientX - r.left) * (SIZE / r.width) - SIZE / 2;
  const cy = (clientY - r.top) * (SIZE / r.height) - SIZE / 2;
  const f = k / st.zoom;
  st.ox = cx - (cx - st.ox) * f;
  st.oy = cy - (cy - st.oy) * f;
  st.zoom = k;
  syncZoom();
  renderPreview();
}

function onWheel(e) {
  if (!st.base) return;
  e.preventDefault();
  const unit = e.deltaMode === 1 ? 16 : e.deltaMode === 2 ? 400 : 1;
  const dy = Math.max(-240, Math.min(240, e.deltaY * unit));
  zoomAt(e.clientX, e.clientY, st.zoom * Math.exp(-dy * 0.0015));
}

function onPanDown(e) {
  if (!st.base || e.button !== 0) return;
  st.pan = { id: e.pointerId, x: e.clientX, y: e.clientY, ox: st.ox, oy: st.oy };
  elNewCv.setPointerCapture(e.pointerId);
  elNewCv.classList.add('panning');
  e.preventDefault();
}

function onPanMove(e) {
  if (!st.pan || st.pan.id !== e.pointerId) return;
  const r = elNewCv.getBoundingClientRect();
  const k = SIZE / r.width;
  st.ox = st.pan.ox + (e.clientX - st.pan.x) * k;
  st.oy = st.pan.oy + (e.clientY - st.pan.y) * k;
  renderPreview();
}

function onPanUp(e) {
  if (!st.pan || st.pan.id !== e.pointerId) return;
  st.pan = null;
  elNewCv.classList.remove('panning');
  try {
    elNewCv.releasePointerCapture(e.pointerId);
  } catch (_) {
    /* 指针已释放 */
  }
}

// ---------------------------------------------------------------- 写入 / 还原

async function writeDecal() {
  const d = st.byName.get(st.sel);
  if (!d || !st.userImg || st.busy) return;
  const label = d.zh || d.en || d.name;
  const ok = await confirmBox({
    title: '写入游戏',
    text: `即将用这张图片替换游戏里的贴花：\n\n${label}（${d.name}）\n${st.userName} → 512×512 DXT5 贴图（全 mip 链）\n\n原版会先自动备份，之后可点「还原为原版」恢复。\n请确认游戏已完全退出。\n\n继续写入？`,
    okText: '写入游戏',
  });
  if (!ok) return;
  const b64 = elNewCv.toDataURL('image/png').split(',')[1] || '';
  setBusy(true);
  try {
    const r = await invoke('decal_apply', { name: d.name, pngB64: b64 });
    if (r && r.ok) {
      d.modified = true;
      updateRow(d);
      elModBadge.classList.remove('hidden');
      elCurNote.textContent = '已替换';
      log(`✔ 已写入贴花：${label}（${d.name}）→ ${r.bundle || ''} · ${r.bytes || 0} 字节 · ${Math.round(r.elapsed_ms || 0)} ms`, 'ok');
      toast(`已写入贴花「${label}」`, 'ok');
      refreshThumb(d.name);
      await loadCur();
    } else {
      log(`⚠ 贴花写入完成但回读校验未通过：${label}`, 'warn');
      toast('写入完成但回读校验未通过', 'err');
    }
  } catch (e) {
    showErr('写入贴花失败', e);
  } finally {
    setBusy(false);
  }
}

async function restoreDecal() {
  const d = st.byName.get(st.sel);
  if (!d || !d.modified || st.busy) return;
  const label = d.zh || d.en || d.name;
  const ok = await confirmBox({
    title: '还原为原版',
    text: `将把贴花「${label}」（${d.name}）恢复为游戏原版贴图。\n\n继续还原？`,
    okText: '还原为原版',
    danger: true,
  });
  if (!ok) return;
  setBusy(true);
  try {
    const r = await invoke('decal_restore', { name: d.name });
    if (r && r.ok) {
      d.modified = false;
      updateRow(d);
      elModBadge.classList.add('hidden');
      elCurNote.textContent = '原版';
      log(`✔ 已还原贴花：${label}（${d.name}）· ${Math.round(r.elapsed_ms || 0)} ms`, 'ok');
      toast(`已还原贴花「${label}」`, 'ok');
      refreshThumb(d.name);
      await loadCur();
    } else {
      toast('还原完成但回读校验未通过', 'err');
    }
  } catch (e) {
    showErr('还原贴花失败', e);
  } finally {
    setBusy(false);
  }
}
