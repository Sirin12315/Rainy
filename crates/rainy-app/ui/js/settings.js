// Rainy 设置页与全局目录入口：游戏目录 / 输出目录 / 贴图索引的交互绑定。

import { $, toast, doneOk, doneErr } from './core.js';
import {
  appState,
  applyGameDir,
  applyOutDir,
  browseOutDir,
  buildIndex,
  chooseGameDir,
} from './status.js';

let dirBusy = false;

async function onApplyGame(raw) {
  if (dirBusy) return;
  const path = String(raw == null ? '' : raw).trim();
  if (!path) {
    toast('请先填写或选择游戏目录', 'err');
    return;
  }
  dirBusy = true;
  try {
    const ok = await applyGameDir(path);
    if (ok) doneOk('就绪');
    else doneErr('游戏目录不可用');
  } finally {
    dirBusy = false;
  }
}

async function onChooseGame() {
  if (dirBusy) return;
  dirBusy = true;
  try {
    await chooseGameDir();
    if (appState.status && appState.status.game_dir_ok) doneOk('就绪');
    else doneErr('游戏目录不可用');
  } finally {
    dirBusy = false;
  }
}

async function onApplyOut(raw) {
  if (dirBusy) return;
  dirBusy = true;
  try {
    await applyOutDir(raw);
  } finally {
    dirBusy = false;
  }
}

async function onBrowseOut() {
  if (dirBusy) return;
  dirBusy = true;
  try {
    await browseOutDir();
  } finally {
    dirBusy = false;
  }
}

export function initSettings() {
  const gameInp = $('#setGamePath');
  const outInp = $('#setOutPath');

  const browse = $('#setGameBrowse');
  if (browse) browse.addEventListener('click', () => onChooseGame());

  const applyBtn = $('#setGameApply');
  if (applyBtn) applyBtn.addEventListener('click', () => onApplyGame(gameInp ? gameInp.value : ''));

  if (gameInp) {
    gameInp.addEventListener('keydown', (e) => {
      if (e.key === 'Enter' && !e.isComposing) {
        e.preventDefault();
        onApplyGame(gameInp.value);
      }
    });
  }

  const chip = $('#gameDirChip');
  if (chip) chip.addEventListener('click', () => onChooseGame());

  const detect = $('#setDetectList');
  if (detect) {
    detect.addEventListener('click', (e) => {
      const item = e.target && e.target.closest ? e.target.closest('.detect-item') : null;
      if (!item) return;
      const path = item.dataset.path || '';
      if (!path) return;
      if (gameInp) gameInp.value = path;
      onApplyGame(path);
    });
  }

  const outBrowse = $('#setOutBrowse');
  if (outBrowse) outBrowse.addEventListener('click', () => onBrowseOut());

  const outApply = $('#setOutApply');
  if (outApply) outApply.addEventListener('click', () => onApplyOut(outInp ? outInp.value : ''));

  if (outInp) {
    outInp.addEventListener('keydown', (e) => {
      if (e.key === 'Enter' && !e.isComposing) {
        e.preventDefault();
        onApplyOut(outInp.value);
      }
    });
  }

  const idx = $('#setIdxRebuild');
  if (idx) idx.addEventListener('click', () => buildIndex(true));
}
