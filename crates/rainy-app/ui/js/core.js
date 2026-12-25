// Rainy 前端核心工具：DOM、invoke、事件总线、日志、状态栏、进度、toast、弹窗、页签、音频播放。

export const $ = (sel, root = document) => root.querySelector(sel);
export const $$ = (sel, root = document) => Array.from(root.querySelectorAll(sel));

export function esc(s) {
  return String(s == null ? '' : s).replace(/[&<>"']/g, (c) => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' }[c]));
}

export function basename(p) {
  const s = String(p == null ? '' : p).replace(/[\\/]+$/, '');
  const i = Math.max(s.lastIndexOf('\\'), s.lastIndexOf('/'));
  return i >= 0 ? s.slice(i + 1) : s;
}

export function clamp(v, lo, hi) {
  return v < lo ? lo : v > hi ? hi : v;
}

export function numVal(el, def) {
  const raw = String((el && el.value) == null ? '' : el.value).trim().replace(/＋/g, '+').replace(/[，,]/g, '.');
  if (raw === '') return def;
  const n = Number(raw);
  return Number.isFinite(n) ? n : def;
}

// ---------------------------------------------------------------- invoke / listen

export async function invoke(cmd, args) {
  try {
    return await window.__TAURI__.core.invoke(cmd, args === undefined ? {} : args);
  } catch (e) {
    const msg = typeof e === 'string' ? e : e && e.message ? e.message : String(e);
    throw new Error(msg);
  }
}

export async function listen(name, cb) {
  try {
    await window.__TAURI__.event.listen(name, (e) => cb(e && e.payload !== undefined ? e.payload : e));
  } catch (e) {
    console.error('listen failed', name, e);
  }
}

// ---------------------------------------------------------------- 事件总线

const bus = new Map();
export function on(ev, fn) {
  if (!bus.has(ev)) bus.set(ev, new Set());
  bus.get(ev).add(fn);
}
export function emit(ev, data) {
  const set = bus.get(ev);
  if (!set) return;
  for (const fn of Array.from(set)) {
    try {
      fn(data);
    } catch (e) {
      console.error(e);
    }
  }
}

// ---------------------------------------------------------------- 文本格式化

export function mdInline(text) {
  return esc(text).replace(/\*\*([^*\n]+)\*\*/g, '<strong>$1</strong>');
}
export function mdLog(text) {
  return esc(text).replace(/\*\*([^*\n]+)\*\*/g, '<b>$1</b>');
}

export function fmtDur(sec) {
  if (!Number.isFinite(sec) || sec < 0) sec = 0;
  if (sec >= 60) {
    const m = Math.floor(sec / 60);
    const s = sec - m * 60;
    return `${m}:${s.toFixed(2).padStart(5, '0')}`;
  }
  return `${sec.toFixed(2)}s`;
}

export function fmtStamp(msOrSec) {
  if (!msOrSec) return '—';
  const n = Number(msOrSec);
  const ms = n > 1e11 ? n : n * 1000;
  const d = new Date(ms);
  if (Number.isNaN(d.getTime())) return '—';
  const p = (x) => String(x).padStart(2, '0');
  return `${d.getFullYear()}-${p(d.getMonth() + 1)}-${p(d.getDate())} ${p(d.getHours())}:${p(d.getMinutes())}`;
}

export function stripExt(name) {
  const b = basename(name);
  const i = b.lastIndexOf('.');
  return i > 0 ? b.slice(0, i) : b;
}

// ---------------------------------------------------------------- 日志坞

let logBody = null;
let logCount = null;

export function initLog() {
  logBody = $('#logBody');
  logCount = $('#logCount');
  const clear = $('#logClear');
  if (clear) clear.addEventListener('click', clearLog);
  onTab('log', () => {
    if (logBody) logBody.scrollTop = logBody.scrollHeight;
  });
}

function autoCls(line) {
  if (line.includes('✔')) return 'ok';
  if (line.includes('✘')) return 'err';
  if (line.includes('⚠')) return 'warn';
  return '';
}

function updateLogCount() {
  if (logCount && logBody) logCount.textContent = `${logBody.childElementCount} 行`;
}

export function clearLog() {
  if (!logBody) return;
  logBody.innerHTML = '';
  updateLogCount();
}

export function logLines(lines, cls) {
  if (!logBody) return;
  const arr = typeof lines === 'string' ? [lines] : Array.isArray(lines) ? lines : [String(lines)];
  for (const raw of arr) {
    const text = String(raw == null ? '' : raw).replace(/\r\n?/g, '\n');
    for (const line of text.split('\n')) {
      const div = document.createElement('div');
      const k = cls === undefined || cls === null ? autoCls(line) : cls;
      div.className = 'log-line' + (k ? ' ' + k : '');
      div.innerHTML = mdLog(line);
      logBody.appendChild(div);
    }
  }
  while (logBody.childElementCount > 2000) logBody.removeChild(logBody.firstChild);
  logBody.scrollTop = logBody.scrollHeight;
  updateLogCount();
}

export function log(msg, cls) {
  logLines([msg], cls);
}

// ---------------------------------------------------------------- 状态栏 / 进度

let stDot = null;
let stText = null;
let stProgress = null;
let stBar = null;
let stPText = null;

export function initStatus() {
  stDot = $('#statusDot');
  stText = $('#statusText');
  stProgress = $('#progress');
  stBar = $('#progressBar');
  stPText = $('#progressText');
  progressHide();
}

export function setStatus(text, state = '') {
  if (stText) stText.textContent = text;
  if (stDot) stDot.className = 'status-dot' + (state ? ' ' + state : '');
}
export function busy(text) {
  setStatus(text, 'busy');
}
export function doneOk(text) {
  setStatus(text, 'ok');
}
export function doneErr(text) {
  setStatus(text, 'err');
}

export function progressShow(pct, text, indet = false) {
  if (!stProgress) return;
  const p = clamp(Number(pct) || 0, 0, 100);
  stProgress.classList.add('on');
  stProgress.classList.toggle('indet', !!indet);
  if (stBar && !indet) stBar.style.width = `${p}%`;
  if (stPText) stPText.textContent = text != null ? text : `${Math.round(p)}%`;
}

export function progressIndet(text) {
  progressShow(0, text != null ? text : '', true);
}

export function progressHide() {
  if (!stProgress) return;
  stProgress.classList.remove('on', 'indet');
  if (stBar) stBar.style.width = '0%';
  if (stPText) stPText.textContent = '';
}
export { progressHide as progressDone };

// ---------------------------------------------------------------- toast

export function toast(msg, kind = '') {
  const host = $('#toastHost');
  if (!host) return;
  const first = String(msg == null ? '' : msg)
    .split('\n')
    .map((s) => s.trim())
    .find((s) => s.length) || '';
  const div = document.createElement('div');
  div.className = 'toast' + (kind === 'ok' ? ' ok' : kind === 'err' ? ' err' : '');
  div.textContent = first.length > 90 ? first.slice(0, 90) + '…' : first;
  host.appendChild(div);
  while (host.childElementCount > 4) host.removeChild(host.firstChild);
  setTimeout(() => {
    try {
      div.remove();
    } catch (_) {
      /* ignore */
    }
  }, 3200);
}

// ---------------------------------------------------------------- 音频播放（单一全局实例）

let currentAudio = null;

export function stopAudio() {
  if (!currentAudio) return;
  const a = currentAudio;
  currentAudio = null;
  try {
    a.pause();
  } catch (_) {
    /* ignore */
  }
  try {
    a.removeAttribute('src');
    a.load();
  } catch (_) {
    /* ignore */
  }
}

export function playWavB64(b64, onEnded) {
  stopAudio();
  if (!b64) return null;
  const body = b64.startsWith('data:') ? b64 : 'data:audio/wav;base64,' + b64;
  const a = new Audio(body);
  currentAudio = a;
  a.addEventListener('ended', () => {
    if (currentAudio === a) currentAudio = null;
    if (onEnded) {
      try {
        onEnded();
      } catch (_) {
        /* ignore */
      }
    }
  });
  a.addEventListener('error', () => {
    if (currentAudio === a) currentAudio = null;
    toast('音频播放失败', 'err');
  });
  const p = a.play();
  if (p && p.catch) p.catch(() => {});
  return a;
}

// ---------------------------------------------------------------- 模态弹窗

const modalStack = [];
let modalKeysBound = false;

function bindModalKeys() {
  if (modalKeysBound) return;
  modalKeysBound = true;
  window.addEventListener('keydown', (e) => {
    if (e.key !== 'Escape' || !modalStack.length) return;
    const top = modalStack[modalStack.length - 1];
    if (top.dismissable) {
      e.preventDefault();
      e.stopPropagation();
      top.close(null);
    }
  }, true);
}

export function topModal() {
  return modalStack.length ? modalStack[modalStack.length - 1] : null;
}
export function hasModal() {
  return modalStack.length > 0;
}

export function openModal(opts = {}) {
  bindModalKeys();
  const {
    title = '提示',
    wide = false,
    text = null,
    bodyHtml = '',
    actions = [],
    dismissable = true,
    plainBody = false,
    onClose = null,
    backdropClose = true,
  } = opts;

  const back = document.createElement('div');
  back.className = 'modal-backdrop';
  const modal = document.createElement('div');
  modal.className = 'modal' + (wide ? ' wide' : '');

  const head = document.createElement('div');
  head.className = 'modal-head';
  const t = document.createElement('span');
  t.className = 'modal-title';
  t.textContent = title;
  const closeBtn = document.createElement('button');
  closeBtn.type = 'button';
  closeBtn.className = 'modal-close';
  closeBtn.setAttribute('aria-label', '关闭');
  closeBtn.textContent = '×';
  head.append(t, closeBtn);

  const body = document.createElement('div');
  body.className = 'modal-body';
  if (text != null) body.innerHTML = mdInline(text);
  else body.innerHTML = bodyHtml || '';
  if (plainBody) {
    body.style.whiteSpace = 'normal';
  }

  modal.append(head, body);

  let resolveResult = null;
  const resultPromise = new Promise((res) => {
    resolveResult = res;
  });

  const api = {
    el: modal,
    back,
    head,
    body,
    titleEl: t,
    dismissable,
    closed: false,
    result: resultPromise,
    close(value) {
      if (api.closed) return;
      api.closed = true;
      const i = modalStack.indexOf(api);
      if (i >= 0) modalStack.splice(i, 1);
      try {
        back.remove();
      } catch (_) {
        /* ignore */
      }
      try {
        if (onClose) onClose(value);
      } catch (e) {
        console.error(e);
      }
      resolveResult(value);
    },
    closeButton() {
      api.close(null);
    },
    setTitle(s) {
      t.textContent = s;
    },
  };

  if (actions && actions.length) {
    const bar = document.createElement('div');
    bar.className = 'modal-actions';
    for (const act of actions) {
      const b = document.createElement('button');
      b.type = 'button';
      const kind = act.kind || '';
      b.className = 'btn' + (kind ? (kind === 'primary' ? ' btn-primary' : kind === 'danger' ? ' danger' : kind === 'ghost' ? ' btn-primary-ghost' : ' ' + kind) : '');
      if (act.id) b.id = act.id;
      b.textContent = act.label;
      if (act.disabled) b.disabled = true;
      b.addEventListener('click', () => {
        if (act.onClick) {
          const keep = act.onClick(api);
          if (keep === true) return;
        }
        api.close(act.value !== undefined ? act.value : act.label);
      });
      bar.appendChild(b);
    }
    modal.append(bar);
    api.actions = bar;
  }

  closeBtn.addEventListener('click', () => api.close(null));
  back.addEventListener('mousedown', (e) => {
    if (e.target === back && backdropClose && dismissable) api.close(null);
  });

  document.body.appendChild(back);
  back.appendChild(modal);
  modalStack.push(api);
  return api;
}

export async function askButtons({ title = '请确认', text = '', buttons = [], dismissable = true, wide = false }) {
  const api = openModal({
    title,
    text,
    wide,
    dismissable,
    actions: buttons.map((b) => ({
      label: b.label,
      kind: b.kind || '',
      value: b.value,
      onClick: b.onClick,
      id: b.id,
    })),
  });
  return api.result;
}

export function infoBox(title, text, okText = '知道了') {
  const api = openModal({
    title,
    text: text == null ? '' : String(text),
    actions: [{ label: okText, kind: 'primary', value: 'ok' }],
  });
  return api.result;
}
export const alertBox = infoBox;
export const warnBox = infoBox;

export async function confirmBox({ title = '请确认', text = '', okText = '确定', cancelText = '取消', danger = false, dismissable = true }) {
  const v = await askButtons({
    title,
    text,
    dismissable,
    buttons: [
      { label: cancelText, value: 'cancel' },
      { label: okText, value: 'ok', kind: danger ? 'danger' : 'primary' },
    ],
  });
  return v === 'ok';
}

// 统一错误呈现：写日志 + toast + 多行时弹窗
export function showErr(title, msg, { modal = true } = {}) {
  const text = typeof msg === 'string' ? msg : msg && msg.message ? msg.message : String(msg);
  const lines = text.replace(/\r\n?/g, '\n').split('\n');
  logLines(lines, 'err');
  const first = lines.map((s) => s.trim()).find((s) => s.length) || '出错了';
  toast(first, 'err');
  if (modal && lines.length > 1) infoBox(title, text);
}

// 后端 {ok:false, msg} 处理：写日志 + toast + 多行弹窗
export function showMsg(msg, title = '提示') {
  const text = msg == null ? '' : String(msg);
  const lines = text.replace(/\r\n?/g, '\n').split('\n');
  logLines(lines, 'warn');
  const first = lines.map((s) => s.trim()).find((s) => s.length) || '';
  if (first) toast(first);
  if (lines.some((s) => s.trim().length)) infoBox(title, text);
  return text;
}

// ---------------------------------------------------------------- 页签

const tabHooks = new Map();
let activeTab = 'tex';

export function initTabs() {
  $$('.nav-item[data-tab]').forEach((btn) => {
    btn.addEventListener('click', () => {
      const tab = btn.dataset.tab;
      if (tab && tab !== activeTab) switchTab(tab);
    });
  });
}

export function activeTabName() {
  return activeTab;
}

export function switchTab(tab) {
  if (!tab) return;
  if (tab !== activeTab) stopAudio();
  activeTab = tab;
  $$('.nav-item[data-tab]').forEach((b) => b.classList.toggle('active', b.dataset.tab === tab));
  $$('.tabpane').forEach((p) => p.classList.toggle('active', p.id === 'pane-' + tab));
  const hooks = tabHooks.get(tab);
  if (hooks) {
    for (const fn of hooks) {
      try {
        fn();
      } catch (e) {
        console.error(e);
      }
    }
  }
}

export function onTab(tab, fn) {
  if (!tabHooks.has(tab)) tabHooks.set(tab, []);
  tabHooks.get(tab).push(fn);
}
