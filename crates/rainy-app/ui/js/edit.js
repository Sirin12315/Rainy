// Rainy 音频编辑页：波形视图（缩放/选区/包络）、试听、撤销重做、各类编辑操作、目标槽位、
// 分轨拼接时间轴窗口（多轨摆放 / 试听 / 输出到编辑器）与混音叠加。

import {
  $, $$, basename, clamp, numVal, invoke, on, emit, log, logLines, toast, setStatus, busy, doneOk, doneErr,
  playWavB64, stopAudio, showErr, infoBox, openModal, topModal, hasModal, onTab, activeTabName, fmtDur,
} from './core.js';
import { cssVar, onThemeChange } from './theme.js';

const TGT_NONE = '（未指定 —— 到「语音包」或「音效 / 特效」页签选中一条，点「编辑此语音…」/「编辑此音效…」）';

const st = {
  payload: null,
  has: false,
  name: '',
  frames: 0,
  sr: 0,
  channels: 0,
  undo: 0,
  redo: 0,
  sel: null, // {a, c} 帧
  view: { a: 0, c: 1 }, // 可视帧范围
  env: null, // {a, b, n, min, max}
  envToken: 0,
  envTimer: 0,
  busy: false,
  drag: null,
  pan: null,
  stateFetched: false,
};

let elSrc, elSaveAs, elLoadRep, elLoadOrig, elOpenWav, elTgt, elClearTgt, elMatchTgt, elAssign;
let waveEl, waveCtx, waveWrap, waveReadout, waveEmpty, edStat, edUndo, edRedo;
let edPlayAll, edPlaySel, edStop;
let opFade, opDeclk, opNorm, opGain, opTsil, opSpeed, opPitch, opStretch, opGap, opLoop, opSr, opCh;
let waveW = 1;
let waveH = 1;

// ---------------------------------------------------------------- 结果处理

function idle() {
  setStatus('就绪');
}

function showInfo(info, title = '提示') {
  if (!info) return;
  const text = String(info).replace(/\r\n?/g, '\n');
  const lines = text.split('\n');
  logLines(lines, 'warn');
  const first = lines.map((s) => s.trim()).find((s) => s.length) || '';
  if (lines.length > 1) infoBox(title, text);
  else if (first) toast(first);
}

function handleEditResult(r, { title = '操作', okMsg = '' } = {}) {
  if (!r) {
    idle();
    return false;
  }
  if (r.logs) logLines(r.logs);
  if (r.payload) renderPayload(r.payload);
  if (!r.ok) {
    const info = r.info || r.msg || '';
    if (info) showInfo(info, title);
    else idle();
    return false;
  }
  if (r.stat) {
    setStatus(r.stat);
    toast(r.stat);
    doneOk(r.stat);
  } else if (okMsg) {
    toast(okMsg, 'ok');
    doneOk(okMsg);
  } else {
    doneOk(title + '完成');
  }
  if (r.warn) infoBox(title, r.warn);
  return true;
}

async function runEdit(title, fn, okMsg = '') {
  if (st.busy) return null;
  st.busy = true;
  busy(title + '…');
  try {
    const r = await fn();
    st.busy = false;
    if (r && r.cancelled) {
      if (r.payload) renderPayload(r.payload);
      idle();
      return r;
    }
    handleEditResult(r, { title, okMsg });
    return r;
  } catch (e) {
    st.busy = false;
    doneErr(title + '失败');
    showErr(title + '失败', (e && e.message) || String(e));
    return null;
  }
}

// ---------------------------------------------------------------- 载荷渲染

function clampView(a, c) {
  const n = Math.max(1, st.frames);
  let lo = clamp(Math.round(a), 0, n - 1);
  let hi = clamp(Math.round(c), lo + 1, n);
  if (hi - lo < 1) {
    lo = Math.max(0, n - 1);
    hi = n;
  }
  return { a: lo, c: hi };
}

function renderPayload(p) {
  p = p || {};
  const has = !!p.has;
  const prev = { has: st.has, frames: st.frames, view: st.view, sel: st.sel };

  st.payload = p;
  st.has = has;
  st.name = has ? p.name || '' : '';
  st.frames = has ? Math.max(0, Math.round(Number(p.frames) || 0)) : 0;
  st.sr = has ? Math.max(0, Math.round(Number(p.sr) || 0)) : 0;
  st.channels = has ? Math.max(0, Math.round(Number(p.channels) || 0)) : 0;
  st.undo = Math.max(0, Math.round(Number(p.undo) || 0));
  st.redo = Math.max(0, Math.round(Number(p.redo) || 0));

  const srcLine = p.src_line || '（未载入）';
  elSrc.textContent = srcLine;
  elSrc.title = srcLine;

  const tgt = p.target || null;
  if (tgt && tgt.text) {
    elTgt.textContent = tgt.text;
    elTgt.title = tgt.rep || '';
    elTgt.classList.remove('none');
  } else {
    elTgt.textContent = TGT_NONE;
    elTgt.title = '';
    elTgt.classList.add('none');
  }

  edStat.textContent = p.stat || `撤销 ${st.undo} / 重做 ${st.redo}`;
  edUndo.disabled = !has || st.undo <= 0;
  edRedo.disabled = !has || st.redo <= 0;

  waveEmpty.classList.toggle('hidden', has);

  if (!has || !st.frames || !st.sr) {
    st.sel = null;
    st.view = { a: 0, c: 1 };
    st.env = null;
    st.envToken++;
    drawWave();
    updateReadout();
    return;
  }

  const fresh = st.undo === 0 && st.redo === 0;
  const wasFull = prev.has && prev.frames > 0 && prev.view.a <= 0 && prev.view.c >= prev.frames;

  if (!prev.has || fresh) {
    st.view = { a: 0, c: st.frames };
    st.sel = null;
    st.env = null;
  } else {
    if (wasFull || prev.frames !== st.frames) {
      st.view = { a: 0, c: st.frames };
      st.env = null;
    } else {
      st.view = clampView(prev.view.a, prev.view.c);
    }
    if (prev.sel) {
      const a = clamp(Math.round(prev.sel.a), 0, st.frames);
      const c = clamp(Math.round(prev.sel.c), a, st.frames);
      st.sel = c > a ? { a, c } : null;
    } else {
      st.sel = null;
    }
  }

  drawWave();
  updateReadout();
  refreshEnv();
}

// ---------------------------------------------------------------- 波形绘制

function sizeWave() {
  if (!waveEl || !waveWrap) return false;
  const rect = waveWrap.getBoundingClientRect();
  const w = Math.round(rect.width);
  const h = Math.round(rect.height);
  if (w < 4 || h < 4) return false;
  const dpr = window.devicePixelRatio || 1;
  waveW = w;
  waveH = h;
  const pw = Math.round(w * dpr);
  const ph = Math.round(h * dpr);
  if (waveEl.width !== pw || waveEl.height !== ph) {
    waveEl.width = pw;
    waveEl.height = ph;
  }
  waveCtx.setTransform(dpr, 0, 0, dpr, 0, 0);
  return true;
}

function frameToX(f) {
  const span = st.view.c - st.view.a || 1;
  return ((f - st.view.a) / span) * waveW;
}

function xToFrame(x) {
  const span = st.view.c - st.view.a || 1;
  const f = Math.round(st.view.a + (clamp(x, 0, waveW) / Math.max(1, waveW)) * span);
  return clamp(f, 0, st.frames);
}

function niceTimeStep(secPerPx) {
  const target = secPerPx * 110;
  if (!(target > 0) || !Number.isFinite(target)) return 1;
  const pw = Math.pow(10, Math.floor(Math.log10(target)));
  for (const c of [1, 2, 5, 10]) {
    if (target <= c * pw) return c * pw;
  }
  return 10 * pw;
}

function drawWaveGrid(ctx, w, h) {
  if (!st.sr) return;
  const span = st.view.c - st.view.a || 1;
  const secA = st.view.a / st.sr;
  const secC = st.view.c / st.sr;
  const endSec = secC;
  if (endSec - secA <= 0) return;
  const step = niceTimeStep((endSec - secA) / Math.max(1, w));
  if (!(step > 0)) return;
  ctx.strokeStyle = cssVar('--c-grid', 'rgba(237, 237, 237, 0.06)');
  ctx.lineWidth = 1;
  ctx.beginPath();
  let t = Math.ceil(secA / step - 1e-9) * step;
  let guard = 0;
  while (t <= endSec + step * 0.001 && guard++ < 400) {
    const x = Math.round(((t - secA) / (endSec - secA)) * w) + 0.5;
    if (x >= 0 && x <= w) {
      ctx.moveTo(x, 0);
      ctx.lineTo(x, h);
    }
    t += step;
  }
  ctx.stroke();
}

function drawEnvelope(ctx, w, h) {
  const env = st.env;
  if (!env || !env.min || !env.max || !env.max.length) return;
  const n = env.max.length;
  const amp = h / 2 - 6;
  const yMid = h / 2;
  const xAt = (i) => ((i + 0.5) / n) * w;
  ctx.fillStyle = cssVar('--c-accent', 'rgba(107, 217, 190, 0.84)');
  ctx.beginPath();
  ctx.moveTo(xAt(0), yMid - clamp(Number(env.max[0]) || 0, -1, 1) * amp);
  for (let i = 1; i < n; i++) ctx.lineTo(xAt(i), yMid - clamp(Number(env.max[i]) || 0, -1, 1) * amp);
  for (let i = n - 1; i >= 0; i--) ctx.lineTo(xAt(i), yMid - clamp(Number(env.min[i]) || 0, -1, 1) * amp);
  ctx.closePath();
  ctx.fill();
}

function drawWave() {
  if (!waveEl) return;
  if (!sizeWave()) return;
  const w = waveW;
  const h = waveH;
  const ctx = waveCtx;
  ctx.clearRect(0, 0, w, h);
  if (!st.has || !st.sr) return;

  drawWaveGrid(ctx, w, h);

  const yMid = Math.round(h / 2) + 0.5;
  ctx.strokeStyle = cssVar('--c-axis', 'rgba(237, 237, 237, 0.16)');
  ctx.lineWidth = 1;
  ctx.beginPath();
  ctx.moveTo(0, yMid);
  ctx.lineTo(w, yMid);
  ctx.stroke();

  const viewA = Math.round(st.view.a);
  const viewC = Math.round(st.view.c);
  if (st.env && st.env.a === viewA && st.env.b === viewC) drawEnvelope(ctx, w, h);

  if (st.sel && st.sel.c > st.sel.a) {
    const x1 = clamp(frameToX(st.sel.a), 0, w);
    const x2 = clamp(frameToX(st.sel.c), 0, w);
    if (x2 > x1 + 0.5) {
      ctx.fillStyle = cssVar('--c-mask', 'rgba(11, 12, 16, 0.58)');
      ctx.fillRect(0, 0, x1, h);
      ctx.fillRect(x2, 0, w - x2, h);
      ctx.fillStyle = cssVar('--c-accent-soft', 'rgba(107, 217, 190, 0.10)');
      ctx.fillRect(x1, 0, x2 - x1, h);
      ctx.fillStyle = cssVar('--c-accent', 'rgba(107, 217, 190, 0.84)');
      const lx = Math.round(x1);
      const rx = Math.round(x2);
      ctx.fillRect(lx, 0, 1, h);
      ctx.fillRect(rx > lx ? rx : lx + 1, 0, 1, h);
    }
  }
}

function updateReadout() {
  if (!waveReadout) return;
  if (!st.has || !st.sr) {
    waveReadout.textContent = '—';
    return;
  }
  const parts = [];
  if (st.sel && st.sel.c > st.sel.a) {
    parts.push(`选区 ${fmtDur(st.sel.a / st.sr)} ~ ${fmtDur(st.sel.c / st.sr)}（${fmtDur((st.sel.c - st.sel.a) / st.sr)}）`);
  }
  parts.push(`视图 ${fmtDur(st.view.a / st.sr)} ~ ${fmtDur(st.view.c / st.sr)}`);
  parts.push(`全长 ${fmtDur(st.frames / st.sr)}`);
  waveReadout.textContent = parts.join(' · ');
}

// ---------------------------------------------------------------- 包络获取

function refreshEnv() {
  clearTimeout(st.envTimer);
  if (!st.has || !st.sr || !st.frames) {
    st.env = null;
    return;
  }
  st.envTimer = setTimeout(() => {
    doRefreshEnv();
  }, 20);
}

async function doRefreshEnv() {
  if (!st.has || !st.sr || !st.frames) {
    st.env = null;
    return;
  }
  if (waveW < 4) return;
  const a = Math.max(0, Math.round(st.view.a));
  const b = Math.min(st.frames, Math.round(st.view.c));
  if (b <= a) return;
  const cols = Math.max(1, Math.min(2000, Math.floor(waveW)));
  const token = ++st.envToken;
  try {
    const r = await invoke('ed_env', { a, b, cols });
    if (token !== st.envToken) return;
    if (r && r.ok && Array.isArray(r.min) && Array.isArray(r.max) && r.max.length && r.max.length === r.min.length) {
      st.env = { a, b, n: r.max.length, min: r.min, max: r.max };
    } else {
      st.env = null;
    }
  } catch (_) {
    if (token === st.envToken) st.env = null;
  }
  if (token === st.envToken) drawWave();
}

function setView(a, c) {
  st.view = clampView(a, c);
  st.env = null;
  drawWave();
  updateReadout();
  refreshEnv();
}

function zoomAt(x, factor) {
  if (!st.has || !st.frames) return;
  const span = st.view.c - st.view.a;
  const minSpan = Math.min(st.frames, Math.max(64, Math.round((st.sr || 1) * 0.002)));
  const nspan = clamp(Math.round(span * factor), Math.min(minSpan, span), st.frames);
  if (nspan === span) return;
  const frac = clamp(x / Math.max(1, waveW), 0, 1);
  const center = st.view.a + span * frac;
  const a = clamp(Math.round(center - nspan * frac), 0, Math.max(0, st.frames - nspan));
  setView(a, a + nspan);
}

// ---------------------------------------------------------------- 波形交互

function canvasX(ev) {
  const rect = waveEl.getBoundingClientRect();
  return clamp(ev.clientX - rect.left, 0, waveW);
}

function onWaveDown(ev) {
  if (!st.has || !st.frames) return;
  const x = canvasX(ev);
  if (ev.button === 0) {
    const f = xToFrame(x);
    st.drag = { id: ev.pointerId, anchor: f, startX: x, moved: false };
    try {
      waveEl.setPointerCapture(ev.pointerId);
    } catch (_) {
      /* ignore */
    }
    ev.preventDefault();
  } else if (ev.button === 1) {
    st.pan = { id: ev.pointerId, startX: x, a: st.view.a, span: st.view.c - st.view.a };
    try {
      waveEl.setPointerCapture(ev.pointerId);
    } catch (_) {
      /* ignore */
    }
    ev.preventDefault();
  }
}

function onWaveMove(ev) {
  if (!st.has) return;
  const x = canvasX(ev);
  if (st.pan && st.pan.id === ev.pointerId) {
    const span = st.pan.span;
    const shift = ((st.pan.startX - x) / Math.max(1, waveW)) * span;
    const a = clamp(st.pan.a + shift, 0, Math.max(0, st.frames - span));
    st.view = { a: Math.round(a), c: Math.round(a + span) };
    st.env = null;
    drawWave();
    updateReadout();
    return;
  }
  const d = st.drag;
  if (!d || d.id !== ev.pointerId) return;
  if (!d.moved && Math.abs(x - d.startX) < 2) return;
  d.moved = true;
  const cur = xToFrame(x);
  let a = Math.min(d.anchor, cur);
  let c = Math.max(d.anchor, cur);
  if (c - a < 1) {
    if (a >= st.frames) a = Math.max(0, st.frames - 1);
    c = Math.min(st.frames, a + 1);
  }
  st.sel = { a, c };
  drawWave();
  updateReadout();
}

function onWaveUp(ev) {
  if (st.drag && st.drag.id === ev.pointerId) {
    st.drag = null;
    try {
      waveEl.releasePointerCapture(ev.pointerId);
    } catch (_) {
      /* ignore */
    }
  }
  if (st.pan && st.pan.id === ev.pointerId) {
    st.pan = null;
    try {
      waveEl.releasePointerCapture(ev.pointerId);
    } catch (_) {
      /* ignore */
    }
    refreshEnv();
  }
}

function onWaveWheel(ev) {
  if (!st.has || !st.frames) return;
  ev.preventDefault();
  if (ev.shiftKey || Math.abs(ev.deltaX) > Math.abs(ev.deltaY)) {
    // 横向平移（Shift + 滚轮）
    const span = st.view.c - st.view.a;
    const dx = Math.abs(ev.deltaX) > Math.abs(ev.deltaY) ? ev.deltaX : ev.deltaY;
    const shift = (dx / Math.max(1, waveW)) * span;
    const a = clamp(st.view.a + shift, 0, Math.max(0, st.frames - span));
    setView(a, a + span);
    return;
  }
  const x = canvasX(ev);
  zoomAt(x, ev.deltaY > 0 ? 1.25 : 0.8);
}

function clearSel() {
  if (!st.sel) return;
  st.sel = null;
  drawWave();
  updateReadout();
}

// ---------------------------------------------------------------- 播放 / 操作

function hasSel() {
  return !!(st.has && st.sel && st.sel.c > st.sel.a);
}

async function doPlay(selOnly) {
  if (st.busy) return;
  if (selOnly && !hasSel()) {
    showInfo('请先在波形上拖拽选出一段区间。');
    return;
  }
  try {
    const args = selOnly ? { selOnly: true, sel: [st.sel.a, st.sel.c] } : { selOnly: false, sel: null };
    const r = await invoke('ed_play', args);
    if (r.logs && r.logs.length) logLines(r.logs, 'dim');
    if (!r.ok) {
      if (r.info) showInfo(r.info, '播放');
      return;
    }
    playWavB64(r.wav_b64, () => {
      if (!tl) idle();
    });
    setStatus(selOnly ? '正在试听选区…' : '正在试听…');
  } catch (e) {
    showErr('播放失败', (e && e.message) || String(e), { modal: false });
    doneErr('播放失败');
  }
}

function doUndo() {
  if (!st.has || st.undo <= 0 || st.busy) return;
  runEdit('撤销', () => invoke('ed_op', { op: 'undo', args: {} }), null);
}

function doRedo() {
  if (!st.has || st.redo <= 0 || st.busy) return;
  runEdit('重做', () => invoke('ed_op', { op: 'redo', args: {} }), null);
}

function opTitle(btn, op) {
  const map = {
    align_loudness: '对齐原音效响度',
    rmdc: '去直流',
    tsil: '掐首尾静音',
    loop: '无缝循环',
  };
  return map[op] || (btn && btn.textContent ? btn.textContent.trim() : op);
}

function buildOpArgs(op) {
  switch (op) {
    case 'trim_sel':
    case 'del_sel':
    case 'silence_sel':
      if (!hasSel()) {
        showInfo('请先在波形上拖拽选出一段区间。');
        return null;
      }
      return { sel: [st.sel.a, st.sel.c] };
    case 'fade_in':
    case 'fade_out':
      return { ms: numVal(opFade, 10) };
    case 'declick':
      return { ms: numVal(opDeclk, 3) };
    case 'norm':
      return { db: numVal(opNorm, -1) };
    case 'gain':
      return { db: numVal(opGain, 3) };
    case 'rmdc':
      return {};
    case 'tsil':
      return { db: numVal(opTsil, -50) };
    case 'reverse':
      return {};
    case 'align_loudness':
      return {};
    case 'speed':
      return { factor: numVal(opSpeed, 1) };
    case 'pitch':
      return { semi: numVal(opPitch, 0) };
    case 'stretch':
      return { factor: numVal(opStretch, 1) };
    case 'loop':
      return { ms: numVal(opLoop, 30) };
    default:
      return {};
  }
}

async function onAssign() {
  if (st.busy) return;
  st.busy = true;
  busy('正在指定到目标槽位…');
  try {
    const r = await invoke('ed_assign');
    st.busy = false;
    if (r.logs) logLines(r.logs);
    if (r.payload) renderPayload(r.payload);
    if (!r.ok) {
      idle();
      if (r.info || r.msg) showInfo(r.info || r.msg, '指定到目标槽位');
      return;
    }
    if (r.voice) emit('payload:voice', r.voice);
    if (r.sfx) emit('payload:sfx', r.sfx);
    doneOk('已指定到目标槽位');
    toast('已指定到目标槽位', 'ok');
    infoBox('已指定到目标槽位', r.logs && r.logs.length ? r.logs.join('\n') : '已把当前音频写为该槽位的替换素材。');
  } catch (e) {
    st.busy = false;
    doneErr('指定失败');
    showErr('指定到目标槽位失败', (e && e.message) || String(e));
  }
}

// ================================================================
// 分轨拼接（时间轴窗口）
// ================================================================

const TL_RULER_H = 22;
const TL_TRACK_H = 34;

let tl = null;
let uidSeq = 1;

function nextUid() {
  return uidSeq++;
}

function tlTimeLabel(ms, step) {
  const s = ms / 1000;
  if (Math.abs(s) >= 60) {
    const mm = Math.floor(s / 60);
    const ss = s - mm * 60;
    return `${mm}:${ss.toFixed(2).padStart(5, '0')}`;
  }
  const dec = step < 10 ? 3 : step < 1000 ? 2 : 1;
  return `${s.toFixed(dec)}s`;
}

function tlRoundRect(ctx, x, y, w, h, r) {
  r = Math.min(r, w / 2, h / 2);
  ctx.beginPath();
  ctx.moveTo(x + r, y);
  ctx.lineTo(x + w - r, y);
  ctx.quadraticCurveTo(x + w, y, x + w, y + r);
  ctx.lineTo(x + w, y + h - r);
  ctx.quadraticCurveTo(x + w, y + h, x + w - r, y + h);
  ctx.lineTo(x + r, y + h);
  ctx.quadraticCurveTo(x, y + h, x, y + h - r);
  ctx.lineTo(x, y + r);
  ctx.quadraticCurveTo(x, y, x + r, y);
  ctx.closePath();
}

function tlSize() {
  if (!tl || !tl.canvas) return false;
  const wrapEl = tl.canvas.parentElement;
  if (!wrapEl) return false;
  const w = Math.round(tl.canvas.clientWidth || wrapEl.clientWidth || 0);
  const h = Math.round(tl.canvas.clientHeight || wrapEl.clientHeight || 0);
  if (w < 4 || h < 4) return false;
  const dpr = window.devicePixelRatio || 1;
  const pw = Math.round(w * dpr);
  const ph = Math.round(h * dpr);
  tl.w = w;
  tl.h = h;
  if (tl.canvas.width !== pw || tl.canvas.height !== ph) {
    tl.canvas.width = pw;
    tl.canvas.height = ph;
  }
  tl.ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
  return true;
}

function tlTrackCount() {
  if (!tl) return 1;
  const h = tl.h || 300;
  return Math.max(1, Math.floor((h - TL_RULER_H) / TL_TRACK_H));
}

function tlTotalMs() {
  if (!tl) return 0;
  let end = 0;
  for (const c of tl.clips) end = Math.max(end, c.start + c.dur * 1000);
  return Math.round(end);
}

function tlTrackEnd(track) {
  if (!tl) return 0;
  let end = 0;
  for (const c of tl.clips) if (c.track === track) end = Math.max(end, c.start + c.dur * 1000);
  return Math.round(end);
}

function tlMinPx() {
  if (!tl) return 0.002;
  const w = Math.max(200, tl.w || 800);
  const total = Math.max(1000, tlTotalMs());
  return clamp((w - 24) / total, 0.002, 0.1);
}

function tlFit() {
  if (!tl) return;
  tl.viewStart = 0;
  const w = Math.max(200, tl.w || 800);
  const total = Math.max(1000, tlTotalMs());
  const fit = (w - 24) / total;
  tl.pxPerMs = clamp(fit, 0.002, 0.2);
}

function tlEnsureVisible(endMs) {
  if (!tl || tl.w <= 1) return;
  const right = (endMs - tl.viewStart) * tl.pxPerMs;
  if (right > tl.w - 12 || (tl.viewStart > 0 && endMs < tl.viewStart)) tlFit();
}

function tlClipsPayload() {
  if (!tl) return [];
  return tl.clips.map((c) => ({ path: c.path, start_ms: Math.round(c.start), track: c.track }));
}

function tlDraw() {
  if (!tl) return;
  if (!tlSize()) return;
  const ctx = tl.ctx;
  const w = tl.w;
  const h = tl.h;
  ctx.clearRect(0, 0, w, h);
  const tracks = tlTrackCount();

  // 轨道
  for (let i = 0; i < tracks; i++) {
    const y = TL_RULER_H + i * TL_TRACK_H;
    ctx.fillStyle = i % 2
      ? cssVar('--c-track-a', 'rgba(255, 255, 255, 0.018)')
      : cssVar('--c-track-b', 'rgba(255, 255, 255, 0.04)');
    ctx.fillRect(0, y, w, TL_TRACK_H);
    ctx.strokeStyle = cssVar('--c-grid', 'rgba(237, 237, 237, 0.06)');
    ctx.lineWidth = 1;
    ctx.beginPath();
    ctx.moveTo(0, y + TL_TRACK_H + 0.5);
    ctx.lineTo(w, y + TL_TRACK_H + 0.5);
    ctx.stroke();
    ctx.fillStyle = cssVar('--c-dim', 'rgba(163, 163, 163, 0.55)');
    ctx.font = '10px "Microsoft YaHei UI", "Segoe UI", sans-serif';
    ctx.textAlign = 'left';
    ctx.textBaseline = 'top';
    ctx.fillText(`轨 ${i + 1}`, 6, y + 3);
  }

  // 刻度尺
  ctx.fillStyle = cssVar('--c-ruler', '#17181c');
  ctx.fillRect(0, 0, w, TL_RULER_H);
  ctx.strokeStyle = cssVar('--c-grid-strong', 'rgba(237, 237, 237, 0.14)');
  ctx.beginPath();
  ctx.moveTo(0, TL_RULER_H + 0.5);
  ctx.lineTo(w, TL_RULER_H + 0.5);
  ctx.stroke();

  const steps = [1, 2, 5, 10, 20, 50, 100, 200, 500, 1000, 2000, 5000, 10000, 15000, 30000, 60000, 120000, 300000];
  let step = steps[steps.length - 1];
  for (const s of steps) {
    if (s * tl.pxPerMs >= 72) {
      step = s;
      break;
    }
  }
  const t0 = tl.viewStart;
  const t1 = tl.viewStart + w / tl.pxPerMs;
  const first = Math.floor(t0 / step) * step;
  ctx.font = '10px "Segoe UI", "Microsoft YaHei UI", sans-serif';
  ctx.textAlign = 'left';
  ctx.textBaseline = 'top';
  let guard = 0;
  for (let t = first; t <= t1 + step && guard++ < 400; t += step) {
    const x = Math.round((t - t0) * tl.pxPerMs) + 0.5;
    if (x < -1 || x > w + 1) continue;
    ctx.strokeStyle = cssVar('--c-axis', 'rgba(237, 237, 237, 0.16)');
    ctx.beginPath();
    ctx.moveTo(x, TL_RULER_H - 7);
    ctx.lineTo(x, TL_RULER_H);
    ctx.stroke();
    ctx.strokeStyle = cssVar('--c-grid', 'rgba(237, 237, 237, 0.06)');
    ctx.beginPath();
    ctx.moveTo(x, TL_RULER_H);
    ctx.lineTo(x, h);
    ctx.stroke();
    ctx.fillStyle = cssVar('--c-text', 'rgba(237, 237, 237, 0.82)');
    ctx.fillText(tlTimeLabel(t, step), Math.round(x) + 4, 4);
  }

  // 素材块
  for (const c of tl.clips) {
    const x1 = (c.start - tl.viewStart) * tl.pxPerMs;
    const cw = Math.max(2, c.dur * 1000 * tl.pxPerMs);
    const x2 = x1 + cw;
    if (x2 < 0 || x1 > w) continue;
    const y = TL_RULER_H + c.track * TL_TRACK_H + 3;
    const ch = TL_TRACK_H - 6;
    const on = tl.sel.has(c.uid);
    tlRoundRect(ctx, x1, y, cw, ch, 4);
    ctx.fillStyle = on
      ? cssVar('--c-accent', 'rgba(107, 217, 190, 0.84)')
      : cssVar('--c-clip', 'rgba(143, 180, 224, 0.2)');
    ctx.fill();
    ctx.strokeStyle = on
      ? cssVar('--c-accent', 'rgba(107, 217, 190, 0.84)')
      : cssVar('--c-clip-line', 'rgba(143, 180, 224, 0.78)');
    ctx.lineWidth = 1;
    ctx.stroke();
    if (cw > 26) {
      ctx.save();
      tlRoundRect(ctx, x1, y, cw, ch, 4);
      ctx.clip();
      ctx.font = '11px "Microsoft YaHei UI", "Segoe UI", sans-serif';
      ctx.textAlign = 'left';
      ctx.textBaseline = 'middle';
      ctx.fillStyle = on
        ? cssVar('--c-sel-text', '#0e1620')
        : cssVar('--c-text', 'rgba(237, 237, 237, 0.82)');
      ctx.fillText(`${c.name}  ${fmtDur(c.dur)}`, x1 + 6, y + ch / 2 + 0.5);
      ctx.restore();
    }
  }

  // 框选
  if (tl.marquee && tl.marquee.active) {
    const m = tl.marquee;
    const x = Math.min(m.x0, m.x1);
    const y = Math.min(m.y0, m.y1);
    const ww = Math.abs(m.x1 - m.x0);
    const hh = Math.abs(m.y1 - m.y0);
    ctx.fillStyle = cssVar('--c-accent-soft', 'rgba(107, 217, 190, 0.10)');
    ctx.fillRect(x, y, ww, hh);
    ctx.strokeStyle = cssVar('--c-accent-line', 'rgba(107, 217, 190, 0.62)');
    ctx.strokeRect(Math.round(x) + 0.5, Math.round(y) + 0.5, Math.round(ww), Math.round(hh));
  }

  // 空提示
  if (!tl.clips.length) {
    ctx.fillStyle = cssVar('--c-dim', 'rgba(163, 163, 163, 0.55)');
    ctx.font = '12px "Microsoft YaHei UI", "Segoe UI", sans-serif';
    ctx.textAlign = 'center';
    ctx.textBaseline = 'middle';
    ctx.fillText('时间轴为空：点「添加素材…」或「添加当前音频」，或把 WAV 文件拖进本窗口', w / 2, TL_RULER_H + (h - TL_RULER_H) / 2);
    ctx.textAlign = 'left';
  }
}

function tlUpdateInfo() {
  if (!tl) return;
  const el = tl.api.body.querySelector('[data-tl-info]');
  if (!el) return;
  if (tl.status) {
    el.textContent = tl.status;
    return;
  }
  const parts = [`素材 ${tl.clips.length} 段`, `选中 ${tl.sel.size} 段`, `总长 ${fmtDur(tlTotalMs() / 1000)}`];
  if (tl.hoverT != null && Number.isFinite(tl.hoverT)) parts.push(`光标 ${fmtDur(Math.max(0, tl.hoverT) / 1000)}`);
  el.textContent = parts.join(' · ');
}

function tlSetStatus(text, autoClear = 0) {
  if (!tl) return;
  tl.status = text || '';
  tlUpdateInfo();
  if (autoClear > 0) {
    const cur = tl;
    setTimeout(() => {
      if (tl === cur && tl.status === text) {
        tl.status = '';
        tlUpdateInfo();
      }
    }, autoClear);
  }
}

function tlSyncModeRadios() {
  if (!tl) return;
  for (const r of $$('input[name="tlMode"]', tl.api.body)) r.checked = r.value === tl.mode;
}

function tlHit(x, y) {
  if (y < TL_RULER_H) return { ruler: true };
  const t = tl.viewStart + x / tl.pxPerMs;
  const track = Math.floor((y - TL_RULER_H) / TL_TRACK_H);
  for (let i = tl.clips.length - 1; i >= 0; i--) {
    const c = tl.clips[i];
    if (c.track === track && t >= c.start && t <= c.start + c.dur * 1000) return { clip: c, t };
  }
  return { t, track };
}

function tlRectHits(x1, y1, x2, y2) {
  const hits = [];
  if (!tl) return hits;
  const tA = tl.viewStart + x1 / tl.pxPerMs;
  const tB = tl.viewStart + x2 / tl.pxPerMs;
  const trA = Math.max(0, Math.floor((y1 - TL_RULER_H) / TL_TRACK_H));
  const trB = Math.max(0, Math.floor((y2 - TL_RULER_H) / TL_TRACK_H));
  for (const c of tl.clips) {
    if (c.track < trA || c.track > trB) continue;
    const cs = c.start;
    const ce = c.start + c.dur * 1000;
    if (ce < tA || cs > tB) continue;
    hits.push(c.uid);
  }
  return hits;
}

function tlEvPos(ev) {
  const rect = tl.canvas.getBoundingClientRect();
  return { x: ev.clientX - rect.left, y: ev.clientY - rect.top };
}

function tlAppend(clips) {
  if (!tl || !clips || !clips.length) return;
  let end = tlTrackEnd(0);
  for (const c of clips) {
    c.uid = nextUid();
    c.start = end;
    c.track = 0;
    c.dur = Number(c.dur) || 0;
    tl.clips.push(c);
    end += Math.round(c.dur * 1000);
  }
  tlEnsureVisible(end);
  tlUpdateInfo();
  tlDraw();
}

function tlDel() {
  if (!tl) return;
  if (!tl.sel.size) return;
  tl.clips = tl.clips.filter((c) => !tl.sel.has(c.uid));
  tl.sel.clear();
  tlUpdateInfo();
  tlDraw();
}

function tlClear() {
  if (!tl) return;
  tl.clips = [];
  tl.sel.clear();
  tl.viewStart = 0;
  tl.pxPerMs = 0.05;
  tlUpdateInfo();
  tlDraw();
}

function tlDup() {
  if (!tl) return;
  const picked = tl.clips.filter((c) => tl.sel.has(c.uid)).sort((a, b) => a.start - b.start);
  if (!picked.length) {
    toast('请先在时间轴上选中要复制的素材。', 'err');
    return;
  }
  tl.sel.clear();
  for (const c of picked) {
    const n = {
      uid: nextUid(),
      path: c.path,
      name: c.name,
      dur: c.dur,
      start: Math.round(c.start + c.dur * 1000),
      track: c.track,
    };
    tl.clips.push(n);
    tl.sel.add(n.uid);
  }
  tlUpdateInfo();
  tlDraw();
}

function tlPack() {
  if (!tl || !tl.clips.length) return;
  const byTrack = new Map();
  for (const c of tl.clips) {
    if (!byTrack.has(c.track)) byTrack.set(c.track, []);
    byTrack.get(c.track).push(c);
  }
  for (const arr of byTrack.values()) {
    arr.sort((a, b) => a.start - b.start || a.uid - b.uid);
    let t = 0;
    for (const c of arr) {
      c.start = Math.round(t);
      t += Math.round(c.dur * 1000);
    }
  }
  tlUpdateInfo();
  tlDraw();
  toast('已按轨首尾相接', 'ok');
}

function tlAddCurrent() {
  if (!tl) return;
  if (!st.has || !st.sr || !(st.frames > 0)) {
    toast('当前没有载入音频。', 'err');
    return;
  }
  const dur = st.frames / st.sr;
  if (!(dur > 0)) {
    toast('当前音频是空的。', 'err');
    return;
  }
  tlAppend([{ path: '__buf__', name: st.name || '当前音频', dur }]);
}

async function tlAddPick() {
  if (!tl || tl.busy) return;
  tl.busy = true;
  try {
    const paths = await invoke('pick_files', { title: '选择要加入时间轴的素材（可多选）', exts: ['wav'] });
    tl.busy = false;
    if (!tl || !paths || !paths.length) return;
    const clips = await probeToClips(paths);
    if (clips.length) tlAppend(clips);
  } catch (e) {
    tl.busy = false;
    showErr('添加素材失败', (e && e.message) || String(e));
  }
}

async function probeToClips(paths) {
  const clips = [];
  if (!paths || !paths.length) return clips;
  const res = await invoke('ed_probe', { paths });
  for (const it of res || []) {
    if (!it || !it.ok) {
      log(`跳过 ${basename((it && it.path) || '')}：${(it && it.err) || '无法读取'}`, 'warn');
      continue;
    }
    clips.push({
      uid: 0,
      path: it.path,
      name: it.name || basename(it.path),
      dur: Math.max(0, Number(it.duration) || 0),
      start: 0,
      track: 0,
    });
  }
  return clips;
}

async function tlAudition() {
  if (!tl || tl.busy) return;
  if (!tl.clips.length) {
    toast('时间轴上还没有素材。', 'err');
    return;
  }
  tl.busy = true;
  busy('正在生成试听…');
  try {
    const cur = tl;
    const r = await invoke('ed_place_audition', { clips: tlClipsPayload(), mode: cur.mode });
    cur.busy = false;
    if (tl !== cur) return;
    if (r && r.logs && r.logs.length) logLines(r.logs, 'dim');
    if (!r || !r.ok) {
      idle();
      showInfo((r && (r.info || r.msg)) || '试听失败。', '试听');
      return;
    }
    cur.auditioning = true;
    tlSetStatus('正在试听…');
    playWavB64(r.wav_b64, () => {
      if (tl === cur) {
        cur.auditioning = false;
        if (cur.status === '正在试听…') tlSetStatus('试听结束', 1200);
        setStatus('就绪');
      }
    });
    setStatus('正在试听分轨拼接…');
  } catch (e) {
    if (tl) tl.busy = false;
    doneErr('试听失败');
    showErr('试听失败', (e && e.message) || String(e), { modal: false });
  }
}

async function tlApply() {
  if (!tl || tl.busy) return;
  if (!tl.clips.length) {
    toast('时间轴上还没有素材。', 'err');
    return;
  }
  const cur = tl;
  cur.busy = true;
  busy('正在分轨拼接…');
  try {
    const r = await invoke('ed_place_apply', { clips: tlClipsPayload(), mode: cur.mode });
    cur.busy = false;
    if (tl !== cur) {
      if (r && r.payload) renderPayload(r.payload);
      return;
    }
    if (r && r.logs) logLines(r.logs);
    if (r && r.payload) renderPayload(r.payload);
    if (!r || !r.ok) {
      idle();
      const info = (r && (r.info || r.msg)) || '';
      if (info) showInfo(info, '分轨拼接');
      return;
    }
    if (r.stat) {
      setStatus(r.stat);
      toast(r.stat);
      doneOk(r.stat);
    } else {
      doneOk('分轨拼接完成');
      toast('分轨拼接完成', 'ok');
    }
    const warn = r.warn || '';
    closeTl();
    if (warn) infoBox('分轨拼接', warn);
  } catch (e) {
    cur.busy = false;
    doneErr('分轨拼接失败');
    showErr('分轨拼接失败', (e && e.message) || String(e));
  }
}

function closeTl() {
  if (!tl) return;
  const api = tl.api;
  if (api && !api.closed) api.close(null);
  // onClose 回调会清理 tl
}

function openSplice(initialClips) {
  if (tl) return;
  const bodyHtml = `<div class="tl-toolbar">
  <button type="button" class="btn btn-sm" data-tl="add">添加素材…</button>
  <button type="button" class="btn btn-sm" data-tl="addcur">添加当前音频</button>
  <button type="button" class="btn btn-sm" data-tl="dup">复制选中</button>
  <button type="button" class="btn btn-sm" data-tl="del">删除选中</button>
  <button type="button" class="btn btn-sm" data-tl="clear">清空</button>
  <button type="button" class="btn btn-sm" data-tl="pack">自动首尾相接</button>
</div>
<div class="tl-mode">
  <label><input type="radio" name="tlMode" value="crossfade" checked>交叉淡化（接缝平滑，不鼓包）</label>
  <label><input type="radio" name="tlMode" value="mix">直接叠加（两段一起响）</label>
  <span class="dim">（不同轨之间永远叠加）</span>
</div>
<div class="tl-canvas-wrap"><canvas id="tlCanvas"></canvas></div>
<div class="tl-foot">
  <button type="button" class="btn btn-sm" data-tl="audition">▶ 试听</button>
  <button type="button" class="btn btn-sm" data-tl="close">关闭</button>
  <button type="button" class="btn btn-sm btn-primary" data-tl="apply">确定 → 输出到编辑器</button>
  <span class="tl-info" data-tl-info></span>
</div>
<div class="tl-note">拖色块=改位置/换轨 · 滚轮=缩放 · Shift+滚轮或拖刻度尺=平移 · ←→微调(Shift 1ms) · ↑↓换轨 · Delete 删除<br>也可以把 WAV 文件直接从资源管理器拖进本窗口，会自动排到轨 1 末尾。</div>`;

  let api = null;
  api = openModal({
    title: '分轨拼接',
    wide: true,
    plainBody: true,
    bodyHtml,
    onClose: () => {
      if (tl && tl.api === api) {
        if (tl.auditioning) stopAudio();
        tl = null;
        idle();
      }
    },
  });

  const canvas = api.body.querySelector('#tlCanvas');
  const ctx = canvas.getContext('2d');
  tl = {
    api,
    canvas,
    ctx,
    clips: [],
    sel: new Set(),
    mode: 'crossfade',
    viewStart: 0,
    pxPerMs: 0.05,
    w: 0,
    h: 0,
    pan: null,
    drag: null,
    marquee: null,
    marqueeBase: null,
    busy: false,
    status: '',
    hoverT: null,
    auditioning: false,
  };

  // 工具栏与按钮
  api.body.addEventListener('click', (ev) => {
    if (!tl) return;
    const b = ev.target && ev.target.closest ? ev.target.closest('[data-tl]') : null;
    if (!b) return;
    const act = b.dataset.tl;
    if (act === 'add') tlAddPick();
    else if (act === 'addcur') tlAddCurrent();
    else if (act === 'dup') tlDup();
    else if (act === 'del') tlDel();
    else if (act === 'clear') tlClear();
    else if (act === 'pack') tlPack();
    else if (act === 'audition') tlAudition();
    else if (act === 'close') closeTl();
    else if (act === 'apply') tlApply();
  });
  api.body.addEventListener('change', (ev) => {
    const t = ev.target;
    if (!tl || !t || t.name !== 'tlMode') return;
    tl.mode = t.value === 'mix' ? 'mix' : 'crossfade';
    try {
      t.blur();
    } catch (_) {
      /* ignore */
    }
    tlUpdateInfo();
  });

  // 画布交互
  canvas.addEventListener('pointerdown', (ev) => {
    if (!tl) return;
    const { x, y } = tlEvPos(ev);
    try {
      canvas.setPointerCapture(ev.pointerId);
    } catch (_) {
      /* ignore */
    }
    if (y < TL_RULER_H) {
      tl.pan = { id: ev.pointerId, x0: x, view0: tl.viewStart };
      canvas.style.cursor = 'ew-resize';
      ev.preventDefault();
      return;
    }
    const hit = tlHit(x, y);
    if (hit.clip) {
      const c = hit.clip;
      const multi = ev.shiftKey || ev.ctrlKey || ev.metaKey;
      if (multi) {
        if (tl.sel.has(c.uid)) tl.sel.delete(c.uid);
        else tl.sel.add(c.uid);
      } else if (!tl.sel.has(c.uid)) {
        tl.sel.clear();
        tl.sel.add(c.uid);
      }
      const orig = tl.clips.filter((k) => tl.sel.has(k.uid)).map((k) => ({ uid: k.uid, start: k.start, track: k.track }));
      tl.drag = { id: ev.pointerId, x0: x, y0: y, t0: hit.t, orig, moved: false };
      canvas.style.cursor = 'grabbing';
    } else {
      const add = ev.shiftKey || ev.ctrlKey || ev.metaKey;
      if (!add) tl.sel.clear();
      tl.marqueeBase = new Set(tl.sel);
      tl.marquee = { id: ev.pointerId, x0: x, y0: y, x1: x, y1: y, active: false };
    }
    tlUpdateInfo();
    tlDraw();
    ev.preventDefault();
  });

  canvas.addEventListener('pointermove', (ev) => {
    if (!tl) return;
    const { x, y } = tlEvPos(ev);
    tl.hoverT = tl.viewStart + x / tl.pxPerMs;
    if (tl.pan && tl.pan.id === ev.pointerId) {
      const dx = x - tl.pan.x0;
      tl.viewStart = Math.max(0, tl.pan.view0 - dx / tl.pxPerMs);
      tlDraw();
      tlUpdateInfo();
      return;
    }
    if (tl.drag && tl.drag.id === ev.pointerId) {
      const d = tl.drag;
      if (!d.moved && Math.abs(x - d.x0) < 3 && Math.abs(y - d.y0) < 3) return;
      d.moved = true;
      const dt = Math.round(tl.viewStart + x / tl.pxPerMs - d.t0);
      const dtr = Math.round((y - d.y0) / TL_TRACK_H);
      const maxTr = Math.max(0, tlTrackCount() - 1);
      for (const o of d.orig) {
        const c = tl.clips.find((k) => k.uid === o.uid);
        if (!c) continue;
        c.start = Math.max(0, o.start + dt);
        c.track = clamp(o.track + dtr, 0, maxTr);
      }
      tlDraw();
      tlUpdateInfo();
      return;
    }
    if (tl.marquee && tl.marquee.id === ev.pointerId) {
      const m = tl.marquee;
      m.x1 = x;
      m.y1 = y;
      if (!m.active && (Math.abs(m.x1 - m.x0) > 3 || Math.abs(m.y1 - m.y0) > 3)) m.active = true;
      if (m.active) {
        const next = new Set(tl.marqueeBase || []);
        for (const u of tlRectHits(Math.min(m.x0, m.x1), Math.min(m.y0, m.y1), Math.max(m.x0, m.x1), Math.max(m.y0, m.y1))) next.add(u);
        tl.sel = next;
      }
      tlDraw();
      tlUpdateInfo();
      return;
    }
    // 悬停光标
    if (tl.drag) canvas.style.cursor = 'grabbing';
    else if (y < TL_RULER_H) canvas.style.cursor = 'ew-resize';
    else {
      const hit = tlHit(x, y);
      canvas.style.cursor = hit.clip ? 'grab' : 'default';
    }
    tlUpdateInfo();
  });

  const endPointer = (ev) => {
    if (!tl) return;
    if (tl.pan && tl.pan.id === ev.pointerId) tl.pan = null;
    if (tl.drag && tl.drag.id === ev.pointerId) tl.drag = null;
    if (tl.marquee && tl.marquee.id === ev.pointerId) {
      tl.marquee = null;
      tl.marqueeBase = null;
    }
    try {
      canvas.releasePointerCapture(ev.pointerId);
    } catch (_) {
      /* ignore */
    }
    tlUpdateInfo();
    tlDraw();
  };
  canvas.addEventListener('pointerup', endPointer);
  canvas.addEventListener('pointercancel', endPointer);
  canvas.addEventListener('pointerleave', () => {
    if (!tl) return;
    if (!tl.drag && !tl.pan) {
      tl.hoverT = null;
      tlUpdateInfo();
    }
  });

  canvas.addEventListener(
    'wheel',
    (ev) => {
      if (!tl) return;
      ev.preventDefault();
      if (ev.shiftKey) {
        const dx = Math.abs(ev.deltaX) > Math.abs(ev.deltaY) ? ev.deltaX : ev.deltaY;
        tl.viewStart = Math.max(0, tl.viewStart + dx / tl.pxPerMs);
      } else {
        const { x } = tlEvPos(ev);
        const t = tl.viewStart + x / tl.pxPerMs;
        const factor = ev.deltaY > 0 ? 0.85 : 1 / 0.85;
        const px = clamp(tl.pxPerMs * factor, tlMinPx(), 1.5);
        tl.pxPerMs = px;
        tl.viewStart = Math.max(0, t - x / px);
      }
      tlDraw();
      tlUpdateInfo();
    },
    { passive: false }
  );

  canvas.addEventListener('contextmenu', (ev) => ev.preventDefault());

  if (initialClips && initialClips.length) tlAppend(initialClips);
  requestAnimationFrame(() => {
    if (!tl) return;
    tlSize();
    if (tl.clips.length) tlFit();
    tlSyncModeRadios();
    tlUpdateInfo();
    tlDraw();
  });
  tlUpdateInfo();
}

// ---------------------------------------------------------------- 拖入 WAV

export function isSpliceOpen() {
  return !!tl;
}

export async function handleWavDrop(paths) {
  const list = (paths || []).filter(Boolean);
  if (!list.length) return;
  const wavs = list.filter((p) => /\.wav$/i.test(p));
  const skipped = list.length - wavs.length;
  if (!wavs.length) {
    toast('仅支持 WAV 文件', 'err');
    return;
  }
  if (skipped > 0) toast(`已忽略 ${skipped} 个非 WAV 文件`);
  if (tl) {
    const clips = await probeToClips(wavs);
    if (clips.length && tl) {
      tlAppend(clips);
      toast(`已添加 ${clips.length} 段到时间轴`, 'ok');
    }
    return;
  }
  if (wavs.length === 1) {
    await runEdit('打开音频', () => invoke('ed_open_wav', { paths: [wavs[0]], gapMs: 0 }), '已载入音频');
    return;
  }
  let clips = [];
  try {
    clips = await probeToClips(wavs);
  } catch (e) {
    showErr('读取素材失败', (e && e.message) || String(e));
    return;
  }
  if (!clips.length) {
    toast('这些文件都无法读取为音频。', 'err');
    return;
  }
  openSplice(clips);
}

// ---------------------------------------------------------------- 初始化

async function loadState() {
  try {
    const p = await invoke('ed_state');
    renderPayload(p);
  } catch (e) {
    console.error('ed_state failed', e);
  }
}

export function initEdit() {
  elSrc = $('#edSrc');
  elSaveAs = $('#edSaveAs');
  elLoadRep = $('#edLoadRep');
  elLoadOrig = $('#edLoadOrig');
  elOpenWav = $('#edOpenWav');
  elTgt = $('#edTgt');
  elClearTgt = $('#edClearTgt');
  elMatchTgt = $('#edMatchTgt');
  elAssign = $('#edAssign');

  waveEl = $('#wave');
  waveWrap = waveEl ? waveEl.parentElement : null;
  waveReadout = $('#waveReadout');
  waveEmpty = $('#waveEmpty');
  waveCtx = waveEl.getContext('2d');

  edPlayAll = $('#edPlayAll');
  edPlaySel = $('#edPlaySel');
  edStop = $('#edStop');
  edUndo = $('#edUndo');
  edRedo = $('#edRedo');
  edStat = $('#edStat');

  opFade = $('#opFade');
  opDeclk = $('#opDeclk');
  opNorm = $('#opNorm');
  opGain = $('#opGain');
  opTsil = $('#opTsil');
  opSpeed = $('#opSpeed');
  opPitch = $('#opPitch');
  opStretch = $('#opStretch');
  opGap = $('#opGap');
  opLoop = $('#opLoop');
  opSr = $('#opSr');
  opCh = $('#opCh');

  // 顶部按钮
  elSaveAs.addEventListener('click', () => {
    runEdit('另存 WAV', () => invoke('ed_save_as', { path: null }), '已另存为 WAV');
  });
  elLoadRep.addEventListener('click', () => {
    runEdit('载入替换音频', () => invoke('ed_load_rep'), '已载入替换音频');
  });
  elLoadOrig.addEventListener('click', () => {
    runEdit('载入游戏原音', () => invoke('ed_load_orig'), '已载入游戏原音');
  });
  elOpenWav.addEventListener('click', () => {
    runEdit('打开音频', () => invoke('ed_open_wav', { paths: [], gapMs: numVal(opGap, 0) }), '已载入音频');
  });
  elClearTgt.addEventListener('click', () => {
    runEdit('清除目标', () => invoke('ed_clear_target'), '已清除目标槽位');
  });
  elMatchTgt.addEventListener('click', () => {
    runEdit('匹配目标格式', () => invoke('ed_op', { op: 'match_target', args: {} }), null);
  });
  elAssign.addEventListener('click', onAssign);

  // 波形
  waveEl.addEventListener('pointerdown', onWaveDown);
  waveEl.addEventListener('pointermove', onWaveMove);
  waveEl.addEventListener('pointerup', onWaveUp);
  waveEl.addEventListener('pointercancel', onWaveUp);
  waveEl.addEventListener('dblclick', clearSel);
  waveEl.addEventListener('wheel', onWaveWheel, { passive: false });
  waveEl.addEventListener('contextmenu', (ev) => ev.preventDefault());
  if (typeof ResizeObserver !== 'undefined' && waveWrap) {
    try {
      const ro = new ResizeObserver(() => {
        if (sizeWave()) {
          drawWave();
          if (st.has && waveW > 4) refreshEnv();
        }
      });
      ro.observe(waveWrap);
    } catch (_) {
      /* ignore */
    }
  }

  // 播放 / 撤销
  edPlayAll.addEventListener('click', () => doPlay(false));
  edPlaySel.addEventListener('click', () => doPlay(true));
  edStop.addEventListener('click', () => {
    stopAudio();
    idle();
  });
  edUndo.addEventListener('click', doUndo);
  edRedo.addEventListener('click', doRedo);

  // 视图按钮
  $('#edZoomAll').addEventListener('click', () => {
    if (!st.has) return;
    setView(0, st.frames);
  });
  $('#edZoomIn').addEventListener('click', () => {
    if (!st.has) return;
    zoomAt(waveW / 2, 0.5);
  });
  $('#edZoomOut').addEventListener('click', () => {
    if (!st.has) return;
    zoomAt(waveW / 2, 2);
  });
  $('#edZoomSel').addEventListener('click', () => {
    if (!hasSel()) {
      showInfo('请先在波形上拖拽选出一段区间。');
      return;
    }
    setView(st.sel.a, st.sel.c);
  });
  $('#edSelAll').addEventListener('click', () => {
    if (!st.has || !st.frames) return;
    st.sel = { a: 0, c: st.frames };
    drawWave();
    updateReadout();
  });
  $('#edSelClear').addEventListener('click', clearSel);

  // 编辑操作按钮
  for (const btn of $$('button[data-op]')) {
    btn.addEventListener('click', () => {
      const op = btn.dataset.op;
      const args = buildOpArgs(op);
      if (args === null) return;
      runEdit(opTitle(btn, op), () => invoke('ed_op', { op, args }), null);
    });
  }
  $('#opFormat').addEventListener('click', () => {
    runEdit(
      '应用输出格式',
      () => invoke('ed_op', { op: 'format', args: { sr: opSr.value, ch: opCh.value } }),
      null
    );
  });
  $('#opMix').addEventListener('click', () => {
    runEdit('混音叠加', () => invoke('ed_mix', { paths: [] }), '混音完成');
  });
  $('#opSplice').addEventListener('click', () => openSplice(null));

  // 载荷事件
  on('ed:payload', (p) => {
    st.stateFetched = true;
    renderPayload(p);
  });

  // 页签钩子
  onTab('edit', () => {
    if (!st.stateFetched) {
      st.stateFetched = true;
      loadState();
    }
    // 页签刚显示，等布局稳定后重新量尺寸、重画并取包络
    setTimeout(() => {
      if (sizeWave()) {
        drawWave();
        updateReadout();
        if (st.has && waveW > 4) refreshEnv();
      }
    }, 0);
  });

  // 键盘：分轨窗口的编辑键 + 编辑页 Ctrl+Z / Ctrl+Y
  window.addEventListener('keydown', (ev) => {
    if (tl) {
      const top = topModal();
      if (top !== tl.api) return;
      const tag = (ev.target && ev.target.tagName) || '';
      if (tag === 'INPUT' || tag === 'TEXTAREA' || tag === 'SELECT') return;
      const k = ev.key;
      if (k === 'Delete' || k === 'Backspace') {
        if (!tl.sel.size) return;
        ev.preventDefault();
        tlDel();
      } else if (k === 'ArrowLeft' || k === 'ArrowRight') {
        if (!tl.sel.size) return;
        ev.preventDefault();
        const step = ev.shiftKey ? 1 : 10;
        const d = k === 'ArrowLeft' ? -step : step;
        let minStart = Infinity;
        for (const c of tl.clips) if (tl.sel.has(c.uid)) minStart = Math.min(minStart, c.start);
        if (!Number.isFinite(minStart)) return;
        const dd = minStart + d < 0 ? -minStart : d;
        for (const c of tl.clips) if (tl.sel.has(c.uid)) c.start = Math.max(0, c.start + dd);
        tlUpdateInfo();
        tlDraw();
      } else if (k === 'ArrowUp' || k === 'ArrowDown') {
        if (!tl.sel.size) return;
        ev.preventDefault();
        const maxTr = Math.max(0, tlTrackCount() - 1);
        const d = k === 'ArrowUp' ? -1 : 1;
        for (const c of tl.clips) if (tl.sel.has(c.uid)) c.track = clamp(c.track + d, 0, maxTr);
        tlUpdateInfo();
        tlDraw();
      }
      return;
    }
    if (activeTabName() !== 'edit') return;
    if (hasModal()) return;
    if (!(ev.ctrlKey || ev.metaKey) || ev.altKey) return;
    const tag = (ev.target && ev.target.tagName) || '';
    if (tag === 'INPUT' || tag === 'TEXTAREA' || tag === 'SELECT') return;
    const k = String(ev.key).toLowerCase();
    if (k === 'z') {
      ev.preventDefault();
      if (ev.shiftKey) doRedo();
      else doUndo();
    } else if (k === 'y') {
      ev.preventDefault();
      doRedo();
    }
  });

  waveEmpty.classList.remove('hidden');
  drawWave();
  updateReadout();

  // 切换主题 / 强调色后，波形与时间轴画布按新令牌重绘
  onThemeChange(() => {
    if (waveCtx) drawWave();
    if (tl) tlDraw();
  });
}
