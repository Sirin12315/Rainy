// Rainy 渲染层入口：初始化各页签、窗口按钮、进度事件与启动数据。

import {
  $, listen, log, toast, initLog, initStatus, initTabs, setStatus, doneOk,
  showErr, activeTabName, progressIndet,
} from './core.js';
import { appState, refreshStatus, refreshMeta, refreshCfg } from './status.js';
import { refreshUnits, initTex, handleImagePaths, isImagePath } from './tex.js';
import { initDecal, handleDecalDrop } from './decal.js';
import { initAvatar, handleAvatarDrop } from './avatar.js';
import { autoLoadVoice, initVoice, onVoiceProgress } from './voice.js';
import { initSfx, onSfxProgress } from './sfx.js';
import { initEdit, handleWavDrop } from './edit.js';
import { initSettings } from './settings.js';
import { initTheme } from './theme.js';

// ---------------------------------------------------------------- 窗口按钮

function uiLog(msg) {
  try {
    const core = window.__TAURI__ && window.__TAURI__.core;
    if (!core || typeof core.invoke !== 'function') return;
    const p = core.invoke('ui_log', { msg: String(msg) });
    if (p && typeof p.catch === 'function') p.catch(() => {});
  } catch (_) {
    /* 日志写盘失败不影响界面 */
  }
}

function initWindow() {
  const t = window.__TAURI__;
  const w = t && t.window && typeof t.window.getCurrentWindow === 'function' ? t.window.getCurrentWindow() : null;
  if (!w) return;
  const bind = (id, fn) => {
    const el = document.getElementById(id);
    if (!el) return;
    el.addEventListener('click', () => {
      try {
        const p = fn();
        if (p && typeof p.catch === 'function') p.catch((e) => console.error(e));
      } catch (e) {
        console.error(e);
      }
    });
  };
  bind('winMin', () => w.minimize());
  bind('winMax', () => w.toggleMaximize());
  bind('winClose', () => w.close());
}

// ---------------------------------------------------------------- 拖入 WAV

let dropBusy = false;

async function onWavDrop(paths) {
  if (dropBusy) return;
  dropBusy = true;
  try {
    await handleWavDrop(paths);
  } catch (e) {
    showErr('载入拖入的音频失败', (e && e.message) || String(e));
  } finally {
    dropBusy = false;
  }
}

let imgDropBusy = false;

async function onImageDrop(paths) {
  if (imgDropBusy) return;
  imgDropBusy = true;
  try {
    await handleImagePaths(paths);
  } catch (e) {
    showErr('导入图片失败', (e && e.message) || String(e));
  } finally {
    imgDropBusy = false;
  }
}

function initDragDrop() {
  const veil = document.getElementById('dropVeil');
  const veilSmall = veil ? veil.querySelector('small') : null;
  const showVeil = () => {
    if (veil) veil.classList.remove('hidden');
    if (veilSmall) {
      const tab = activeTabName();
      veilSmall.textContent = tab === 'decal'
        ? '松开即用这张图片替换当前选中的贴花 · 滚轮可调整大小'
        : tab === 'avatar'
          ? '松开即用这张图片替换当前选中的头像 · 滚轮缩放 / 拖动裁剪'
          : '图片会导入「贴图」页并贴上当前船只 · WAV 请拖到「音频编辑」页';
    }
  };
  const hideVeil = () => {
    if (veil) veil.classList.add('hidden');
  };
  listen('tauri://drag-enter', showVeil);
  listen('tauri://drag-over', showVeil);
  listen('tauri://drag-leave', hideVeil);
  listen('tauri://drag-drop', (payload) => {
    hideVeil();
    const paths = payload && Array.isArray(payload.paths) ? payload.paths.filter(Boolean) : [];
    if (!paths.length) return;
    const imgPaths = paths.filter(isImagePath);
    const wavPaths = paths.filter((p) => /\.wav$/i.test(String(p)));
    if (activeTabName() === 'avatar') {
      if (imgPaths.length) {
        if (imgPaths.length > 1) toast('一次替换一个头像，已取第一张图片');
        handleAvatarDrop(imgPaths[0]);
      } else {
        toast('头像页只能拖入图片（PNG / JPG / WebP / BMP / GIF）');
      }
      return;
    }
    if (activeTabName() === 'decal') {
      if (imgPaths.length) {
        if (imgPaths.length > 1) toast('一次替换一个贴花，已取第一张图片');
        handleDecalDrop(imgPaths[0]);
      } else {
        toast('贴花页只能拖入图片（PNG / JPG / WebP / BMP / GIF）');
      }
      return;
    }
    if (activeTabName() === 'edit' && wavPaths.length && !imgPaths.length) {
      onWavDrop(paths);
      return;
    }
    if (imgPaths.length) {
      onImageDrop(imgPaths);
      return;
    }
    if (wavPaths.length) {
      toast('WAV 文件请拖到「音频编辑」页');
      return;
    }
    toast('仅支持拖入图片（PNG / JPG / WebP / BMP / GIF）或音频编辑页的 WAV 文件');
  });
}

// ---------------------------------------------------------------- 后端事件

function initBackendEvents() {
  listen('index-progress', (payload) => {
    const msg = typeof payload === 'string' ? payload : String(payload == null ? '' : payload);
    if (!msg) return;
    log(msg);
    if (appState._building) progressIndet(msg);
  });
  listen('voice-progress', (p) => onVoiceProgress(p));
  listen('sfx-progress', (p) => onSfxProgress(p));
}

// ---------------------------------------------------------------- 启动

async function boot() {
  initLog();
  initStatus();
  initTabs();
  initTheme();
  initWindow();
  initSettings();
  initTex();
  initDecal();
  initAvatar();
  initVoice();
  initSfx();
  initEdit();

  window.addEventListener('error', (ev) => {
    const msg = (ev && (ev.message || (ev.error && ev.error.message))) || '未知错误';
    log(`✘ 脚本错误：${msg}`, 'err');
    uiLog(`脚本错误：${msg}`);
  });
  window.addEventListener('unhandledrejection', (ev) => {
    const r = ev && ev.reason;
    const msg = (r && (r.message || r)) || '未知错误';
    log(`✘ 未处理的错误：${msg}`, 'err');
    uiLog(`未处理的错误：${msg}`);
  });
  document.addEventListener('contextmenu', (e) => {
    const t = e.target;
    if (t && t.closest && t.closest('input, textarea')) return;
    e.preventDefault();
  });

  initDragDrop();
  initBackendEvents();

  setStatus('正在读取状态…', 'busy');
  await refreshStatus();
  await refreshMeta();
  await refreshCfg();
  await refreshUnits();
  autoLoadVoice();
  const ok = !!(appState.status && appState.status.game_dir_ok);
  if (ok) doneOk('就绪');
  else setStatus('就绪（请先在「设置」里指定游戏目录）', '');
  uiLog(`前端启动完成 · 游戏目录${ok ? '可用' : '未设置'}`);
}

boot().catch((e) => {
  console.error(e);
  const msg = (e && e.message) || String(e);
  log(`✘ 启动失败：${msg}`, 'err');
  setStatus('启动失败', 'err');
  uiLog(`启动失败：${msg}`);
  showErr('启动失败', msg);
});
