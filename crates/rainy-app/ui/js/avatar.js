// Rainy 头像页：指定一个游戏头像，用一张图片同时替换 512×512 大头像与圆角列表小图标，可还原原版。

import {
  $, esc, invoke, log, toast, showErr, confirmBox, onTab, activeTabName, hasModal,
} from './core.js';

const SIZE = 512;
const ICON_PX = 136;
const ZOOM_MIN = 1;
const ZOOM_MAX = 6;

const st = {
  loaded: false,
  gameDirOk: false,
  items: [],
  byName: new Map(),
  sel: '',
  query: '',
  curSeq: 0,
  curIcon: null,
  userImg: null,
  userName: '',
  base: null,
  baseW: 0,
  baseH: 0,
  zoom: 1,
  ox: 0,
  oy: 0,
  pan: null,
  busy: false,
};

let elList, elCount, elSearch, elSearchBox, elSearchClear;
let elCurName, elCurId, elModBadge, elPick, elWrite, elRestore;
let elEmpty, elPair, elCurW, elCurI, elCurNote, elNewCv, elNewNote, elNewI, elNewEmpty, elNewZoom, elFoot;

export function initAvatar() {
  elList = $('#avatarList');
  if (!elList) return;
  elCount = $('#avatarCount');
  elSearch = $('#avatarSearch');
  elSearchBox = $('#avatarSearchBox');
  elSearchClear = $('#avatarSearchClear');
  elCurName = $('#avatarCurName');
  elCurId = $('#avatarCurId');
  elModBadge = $('#avatarModBadge');
  elPick = $('#avatarPick');
  elWrite = $('#avatarWrite');
  elRestore = $('#avatarRestore');
  elEmpty = $('#avatarEmpty');
  elPair = $('#avatarPair');
  elCurW = $('#avatarCurW');
  elCurI = $('#avatarCurI');
  elCurNote = $('#avatarCurNote');
  elNewCv = $('#avatarNewCv');
  elNewNote = $('#avatarNewNote');
  elNewI = $('#avatarNewI');
  elNewEmpty = $('#avatarNewEmpty');
  elNewZoom = $('#avatarZoom');
  elFoot = $('#avatarFoot');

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
    const card = e.target.closest('.avatar-card');
    if (!card) return;
    const name = card.dataset.name;
    if (name && name !== st.sel) select(name);
  });
  elPick.addEventListener('click', pickImage);
  elWrite.addEventListener('click', writeAvatar);
  elRestore.addEventListener('click', restoreAvatar);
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
    if (activeTabName() !== 'avatar' || hasModal()) return;
    if (String(e.key || '').toLowerCase() === 'f') {
      e.preventDefault();
      elSearch.focus();
      elSearch.select();
    }
  });

  onTab('avatar', () => {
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

function rowHtml(d) {
  return `<button type="button" class="unit-card avatar-card${d.name === st.sel ? ' active' : ''}" data-name="${esc(d.name)}" title="${esc(d.name)}">
  <div class="uc-text"><div class="uc-label">${esc(d.zh || d.en || d.name)}</div><div class="uc-sub">${esc(d.name)}</div></div>
  ${d.modified ? '<span class="uc-dot" title="已修改"></span>' : ''}
</button>`;
}

function renderList() {
  const list = st.items.filter((d) => match(d, st.query));
  elCount.textContent = list.length === st.items.length ? `${st.items.length}` : `${list.length}/${st.items.length}`;
  if (!st.items.length) {
    elList.innerHTML = `<div class="empty">${st.loaded ? '没有头像' : '正在读取…'}</div>`;
    return;
  }
  const tip = !st.gameDirOk ? '<div class="decal-note">先在「设置」里指定游戏目录，才能读取与写入头像</div>' : '';
  if (!list.length) {
    elList.innerHTML = `${tip}<div class="empty">没有匹配的头像</div>`;
    return;
  }
  elList.innerHTML = tip + list.map(rowHtml).join('');
}

function updateRow(d) {
  const card = elList.querySelector(`.avatar-card[data-name="${CSS.escape(d.name)}"]`);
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
    const r = await invoke('avatar_list');
    const prev = st.items.map((d) => `${d.name}:${d.modified ? 1 : 0}`).join(',');
    st.items = r.items || [];
    st.gameDirOk = !!r.game_dir_ok;
    st.byName = new Map(st.items.map((d) => [d.name, d]));
    const next = st.items.map((d) => `${d.name}:${d.modified ? 1 : 0}`).join(',');
    const first = !st.loaded;
    st.loaded = true;
    if (first || prev !== next) renderList();
    if (st.sel) {
      const d = st.byName.get(st.sel);
      if (d) {
        elModBadge.classList.toggle('hidden', !d.modified);
        syncButtons();
      }
    }
  } catch (e) {
    st.loaded = true;
    showErr('读取头像列表失败', e);
  }
}

// ---------------------------------------------------------------- 选中与当前图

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
  st.curIcon = null;
  st.base = null;
  st.baseW = 0;
  st.baseH = 0;
  elList.querySelectorAll('.avatar-card').forEach((c) => c.classList.toggle('active', c.dataset.name === name));
  elCurName.textContent = d.zh || d.en || name;
  elCurId.textContent = name;
  elModBadge.classList.toggle('hidden', !d.modified);
  elEmpty.classList.add('hidden');
  elPair.classList.remove('hidden');
  elFoot.classList.remove('hidden');
  elCurNote.textContent = d.modified ? '已替换' : '原版';
  elNewNote.textContent = '';
  elCurW.removeAttribute('src');
  elCurI.removeAttribute('src');
  resetView();
  elNewEmpty.textContent = '选一张图片，或把图片拖到这里';
  elNewEmpty.classList.remove('hidden');
  elNewCv.getContext('2d').clearRect(0, 0, SIZE, SIZE);
  clearIconPreview();
  syncButtons();
  await loadCur();
}

async function loadCur() {
  const name = st.sel;
  if (!name) return;
  const seq = ++st.curSeq;
  try {
    const r = await invoke('avatar_current', { name });
    if (seq !== st.curSeq || st.sel !== name) return;
    if (!r || !r.w_png || !r.i_png) throw new Error('返回数据为空');
    const iUrl = 'data:image/png;base64,' + r.i_png;
    elCurW.src = 'data:image/png;base64,' + r.w_png;
    elCurI.src = iUrl;
    const img = new Image();
    img.decoding = 'async';
    img.src = iUrl;
    try {
      await img.decode();
    } catch (_) {
      /* 遮罩图解码失败时只是没有图标预览 */
    }
    if (seq !== st.curSeq || st.sel !== name) return;
    st.curIcon = img;
    const d = st.byName.get(name);
    elCurNote.textContent = d && d.modified ? '已替换' : '原版';
    renderIconPreview();
  } catch (e) {
    if (seq === st.curSeq && st.sel === name) {
      elCurNote.textContent = '读取失败';
      log(`✘ 读取头像当前图失败：${name} · ${(e && e.message) || e}`, 'err');
    }
  }
}

async function pickImage() {
  if (!st.sel || st.busy) return;
  let path = null;
  try {
    path = await invoke('pick_file', {
      title: '选择头像图片',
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
export async function handleAvatarDrop(path) {
  if (!path) return;
  if (!st.sel) {
    toast('先在左侧选一个头像，再把图片拖进来');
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

// 把用户图片按 cover 方式铺满 512×512 底图（居中裁切）：画框总是被填满，框外由画布裁掉。
function buildBase() {
  const src = document.createElement('canvas');
  src.width = SIZE;
  src.height = SIZE;
  const ctx = src.getContext('2d');
  const iw = st.userImg.naturalWidth;
  const ih = st.userImg.naturalHeight;
  const s = Math.max(SIZE / iw, SIZE / ih);
  const dw = iw * s;
  const dh = ih * s;
  ctx.imageSmoothingEnabled = true;
  ctx.imageSmoothingQuality = 'high';
  ctx.drawImage(st.userImg, (SIZE - dw) / 2, (SIZE - dh) / 2, dw, dh);
  st.base = src;
  st.baseW = dw;
  st.baseH = dh;
  elNewEmpty.classList.add('hidden');
  elNewNote.textContent = st.userName;
  resetView();
  syncButtons();
}

// ---------------------------------------------------------------- 缩放 / 拖动裁剪

function panLimit() {
  return {
    mx: Math.max(0, (st.baseW * st.zoom - SIZE) / 2),
    my: Math.max(0, (st.baseH * st.zoom - SIZE) / 2),
  };
}

function clampPan() {
  const { mx, my } = panLimit();
  st.ox = Math.max(-mx, Math.min(mx, st.ox));
  st.oy = Math.max(-my, Math.min(my, st.oy));
}

function resetView() {
  st.zoom = ZOOM_MIN;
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
  if (st.base) {
    ctx.imageSmoothingEnabled = true;
    ctx.imageSmoothingQuality = 'high';
    ctx.save();
    ctx.translate(SIZE / 2 + st.ox, SIZE / 2 + st.oy);
    ctx.scale(st.zoom, st.zoom);
    ctx.drawImage(st.base, -SIZE / 2, -SIZE / 2);
    ctx.restore();
  }
  renderIconPreview();
}

function clearIconPreview() {
  const c = elNewI.getContext('2d');
  c.clearRect(0, 0, ICON_PX, ICON_PX);
}

// 列表图标预览：当前画布缩到图标大小，再套用原图标的 alpha 轮廓（圆角与透明沿用原图标）。
function renderIconPreview() {
  const c = elNewI.getContext('2d');
  c.clearRect(0, 0, ICON_PX, ICON_PX);
  if (!st.base || !st.curIcon) return;
  c.imageSmoothingEnabled = true;
  c.imageSmoothingQuality = 'high';
  c.drawImage(elNewCv, 0, 0, ICON_PX, ICON_PX);
  c.globalCompositeOperation = 'destination-in';
  c.drawImage(st.curIcon, 0, 0, ICON_PX, ICON_PX);
  c.globalCompositeOperation = 'source-over';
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
  clampPan();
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
  clampPan();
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

async function writeAvatar() {
  const d = st.byName.get(st.sel);
  if (!d || !st.userImg || st.busy) return;
  const label = d.zh || d.en || d.name;
  const ok = await confirmBox({
    title: '写入游戏',
    text: `即将用这张图片替换游戏里的头像：\n\n${label}（${d.name}）\n${st.userName}\n\n会同时写入两张图集：\n· 大头像 512×512（大厅 / 资料，DXT1）\n· 列表小图标（BC7，沿用原图标圆角与透明）\n\n图集页会整页重编码，同页里的其他头像也会被重新压缩（画面可能有极细微变化）；原页会先自动备份，之后可点「还原为原版」恢复。\n请确认游戏已完全退出。\n\n继续写入？`,
    okText: '写入游戏',
  });
  if (!ok) return;
  const b64 = elNewCv.toDataURL('image/png').split(',')[1] || '';
  setBusy(true);
  try {
    const r = await invoke('avatar_apply', { name: d.name, pngB64: b64 });
    if (r && r.ok) {
      d.modified = true;
      updateRow(d);
      elModBadge.classList.remove('hidden');
      elCurNote.textContent = '已替换';
      log(`✔ 已写入头像：${label}（${d.name}）· 大头像 ${r.w_bytes || 0} 字节 ${Math.round(r.w_ms || 0)} ms + 列表图标 ${r.i_bytes || 0} 字节 ${Math.round(r.i_ms || 0)} ms · 合计 ${Math.round(r.elapsed_ms || 0)} ms`, 'ok');
      toast(`已写入头像「${label}」`, 'ok');
      await loadCur();
    } else {
      log(`⚠ 头像写入完成但回读校验未通过：${label}`, 'warn');
      toast('写入完成但回读校验未通过', 'err');
    }
  } catch (e) {
    showErr('写入头像失败', e);
  } finally {
    setBusy(false);
  }
}

async function restoreAvatar() {
  const d = st.byName.get(st.sel);
  if (!d || !d.modified || st.busy) return;
  const label = d.zh || d.en || d.name;
  const ok = await confirmBox({
    title: '还原为原版',
    text: `将把头像「${label}」（${d.name}）恢复为游戏原版：整页还原它的大头像页与列表图标页。\n\n同页的其他头像（大头像页 9 个 / 列表图标页 25 个）共用这两页，若也替换过，会一并恢复为原版。\n\n继续还原？`,
    okText: '还原为原版',
    danger: true,
  });
  if (!ok) return;
  setBusy(true);
  try {
    const r = await invoke('avatar_restore', { name: d.name });
    if (r && r.ok) {
      const cleared = Array.isArray(r.cleared) ? r.cleared : [];
      let mates = 0;
      for (const n of cleared) {
        const it = st.byName.get(n);
        if (it && it.modified) {
          it.modified = false;
          updateRow(it);
          if (n !== d.name) mates++;
        }
      }
      d.modified = false;
      updateRow(d);
      elModBadge.classList.add('hidden');
      elCurNote.textContent = '原版';
      const which = [r.w_restored ? '大头像' : '', r.i_restored ? '列表图标' : ''].filter(Boolean).join(' + ') || '图集页';
      const extra = mates ? `，同时还原同页另 ${mates} 个头像` : '';
      log(`✔ 已还原头像：${label}（${d.name}）· 还原 ${which}${extra} · ${Math.round(r.elapsed_ms || 0)} ms`, 'ok');
      toast(mates ? `已还原头像「${label}」及同页 ${mates} 个头像` : `已还原头像「${label}」`, 'ok');
      await loadCur();
    } else {
      toast('还原完成但回读校验未通过', 'err');
    }
  } catch (e) {
    showErr('还原头像失败', e);
  } finally {
    setBusy(false);
  }
}
