// Rainy 应用状态：游戏目录 / 输出目录 / 贴图索引 / 元信息。

import { $, esc, invoke, log, toast, emit, fmtStamp, progressIndet, progressHide, busy, doneErr, showErr } from './core.js';

export const appState = {
  status: null,
  meta: null,
  cfg: {},
  outDir: '',
  sfxOutRoot: '',
  langPicked: false,
};

export function kvRow(label, text, cls = '') {
  return `<div class="kv-row"><b>${esc(label)}</b><span${cls ? ` class="${cls}"` : ''}>${esc(text == null ? '' : text)}</span></div>`;
}

function indexSummaryText(idx) {
  if (!idx) return '尚未建立';
  const parts = [`${idx.count} 个单位`, `建于 ${fmtStamp(idx.built)}`];
  if (idx.failed > 0) parts.push(`${idx.failed} 个失败`);
  if (idx.stale) parts.push('已过期，建议重建');
  return parts.join(' · ');
}

// ---------------------------------------------------------------- 状态（get_status / set_game_dir）

export async function refreshStatus() {
  try {
    const s = await invoke('get_status');
    applyStatus(s);
    return s;
  } catch (e) {
    showErr('读取状态失败', e.message, { modal: false });
    return null;
  }
}

export function applyStatus(s) {
  if (!s) return;
  appState.status = s;

  const chip = $('#gameDirChip');
  const txt = $('#gameDirText');
  if (chip) {
    chip.classList.toggle('ok', !!s.game_dir_ok);
    chip.title = s.game_dir_ok ? `游戏目录：${s.game_dir}\n点击更换` : `游戏目录不可用：${s.game_error || '未设置'}\n点击选择`;
  }
  if (txt) txt.textContent = s.game_dir || '未设置游戏目录';

  const gp = $('#setGamePath');
  if (gp && document.activeElement !== gp) gp.value = s.game_dir || '';

  renderGameKv(s);
  renderDetected(s);
  renderIdxKv(s);
  emit('status', s);
}

function renderGameKv(s) {
  const kv = $('#setGameKv');
  if (!kv) return;
  kv.innerHTML = [
    kvRow('状态', s.game_dir_ok ? '可用' : s.game_error || '不可用', s.game_dir_ok ? 'ok' : 'bad'),
    kvRow('目录', s.game_dir || '（未设置）', s.game_dir ? 'mono' : 'bad'),
    kvRow('程序', s.base_dir || '—', 'mono'),
    kvRow('索引', indexSummaryText(s.index), s.index && s.index.stale ? 'bad' : ''),
  ].join('');
}

function renderDetected(s) {
  const box = $('#setDetectList');
  if (!box) return;
  const list = (s && s.detected) || [];
  if (!list.length) {
    box.innerHTML = '<div class="opnote">没有自动检测到游戏目录，请手动选择。</div>';
    return;
  }
  box.innerHTML = list
    .map(
      (p) =>
        `<button type="button" class="detect-item${s.game_dir && p.toLowerCase() === s.game_dir.toLowerCase() ? ' on' : ''}" data-path="${esc(p)}" title="点击应用这个目录">${esc(p)}</button>`
    )
    .join('');
}

function renderIdxKv(s) {
  const kv = $('#setIdxKv');
  if (!kv) return;
  const idx = s.index;
  const rows = [];
  if (!idx) {
    rows.push(kvRow('状态', '尚未建立贴图索引', 'bad'));
  } else {
    rows.push(kvRow('状态', idx.stale ? '已过期（游戏文件有变动，建议重建）' : '最新', idx.stale ? 'bad' : 'ok'));
    rows.push(kvRow('单位数', `${idx.count} 个`));
    rows.push(kvRow('构建于', fmtStamp(idx.built)));
    if (idx.failed > 0) rows.push(kvRow('失败', `${idx.failed} 个`, 'bad'));
    rows.push(kvRow('签名', idx.sig || '—', 'mono'));
  }
  kv.innerHTML = rows.join('');
  const rb = $('#setIdxRebuild');
  if (rb) rb.disabled = !(s.game_dir_ok) || appState._building;
}

// ---------------------------------------------------------------- 元信息（app_meta）

export async function refreshMeta() {
  try {
    const m = await invoke('app_meta');
    appState.meta = m;
    appState.cfg = Object.assign({}, appState.cfg || {}, m.cfg || {});
    appState.outDir = m.out_dir || m.base || '';
    appState.sfxOutRoot = m.sfx_out_root || '';
    fillLangSelect(m);
    fillAbout(m);
    renderOutKv();
    emit('meta', m);
    return m;
  } catch (e) {
    showErr('读取程序信息失败', e.message, { modal: false });
    return null;
  }
}

function fillLangSelect(m) {
  const sel = $('#voiceLang');
  if (!sel) return;
  const langs = (m && m.langs) || [];
  if (!langs.length) return;
  const prev = sel.value;
  sel.innerHTML = langs.map((l, i) => `<option value="${i}">${esc(l.label)}</option>`).join('');
  if (appState.langPicked && prev !== '' && Number(prev) < langs.length) {
    sel.value = prev;
  } else {
    const cfgLang = parseInt((m.cfg && m.cfg.lang) || '0', 10);
    sel.value = String(Number.isFinite(cfgLang) && cfgLang >= 0 && cfgLang < langs.length ? cfgLang : 0);
  }
}

function fillAbout(m) {
  const dl = $('#setAbout');
  if (!dl) return;
  const rows = [
    ['名称', m.title || 'Rainy'],
    ['版本', m.ver || '—'],
    ['作者', m.author || '—'],
    ['特别鸣谢', 'ArtCraft 团队'],
    ['程序目录', m.base || '—'],
    ['资源包', m.w64 || '（未就绪）'],
    ['转码格式', `.mwvpk 语音包 / .mwspk 音效包`],
  ];
  dl.innerHTML = rows.map(([k, v]) => `<dt>${esc(k)}</dt><dd title="${esc(v)}">${esc(v)}</dd>`).join('');
}

// ---------------------------------------------------------------- 输出目录（cfg_get / cfg_set）

export async function refreshCfg() {
  try {
    const c = await invoke('cfg_get');
    appState.cfg = Object.assign({}, appState.cfg || {}, c.cfg || {});
    appState.outDir = c.out_dir || '';
    appState.sfxOutRoot = c.sfx_out_root || '';
    const inp = $('#setOutPath');
    if (inp && document.activeElement !== inp) inp.value = (c.cfg && c.cfg.out_dir) || '';
    renderOutKv();
    emit('cfg', appState.cfg);
    return c;
  } catch (e) {
    return null;
  }
}

function renderOutKv() {
  const kv = $('#setOutKv');
  if (!kv) return;
  const raw = (appState.cfg && appState.cfg.out_dir) || '';
  kv.innerHTML = [
    kvRow('设定', raw || '（留空，跟随程序目录）', raw ? 'mono' : ''),
    kvRow('生效', appState.outDir || '—', 'mono'),
    kvRow('音效产物', appState.sfxOutRoot || '—', 'mono'),
  ].join('');
}

export async function saveCfg(key, value) {
  const r = await invoke('cfg_set', { key, value });
  if (r && r.cfg) appState.cfg = Object.assign({}, appState.cfg, r.cfg);
  if (r && r.out_dir !== undefined) appState.outDir = r.out_dir;
  emit('cfg', appState.cfg);
  return r;
}

export async function applyOutDir(path) {
  const value = String(path == null ? '' : path).trim();
  try {
    await saveCfg('out_dir', value);
    await refreshCfg();
    log(`输出目录已更新：${appState.outDir || ''}`);
    toast('输出目录已更新', 'ok');
    return true;
  } catch (e) {
    showErr('设置输出目录失败', e.message);
    return false;
  }
}

export async function browseOutDir() {
  try {
    const p = await invoke('pick_folder', { title: '选择输出目录（Mod 包与中间产物）' });
    if (!p) return;
    const inp = $('#setOutPath');
    if (inp) inp.value = p;
    await applyOutDir(p);
  } catch (e) {
    showErr('选择文件夹失败', e.message);
  }
}

// ---------------------------------------------------------------- 游戏目录

export async function applyGameDir(raw, { silent = false } = {}) {
  const path = String(raw == null ? '' : raw).trim();
  if (!path) {
    toast('请先填写或选择游戏目录', 'err');
    return false;
  }
  try {
    busy('正在校验游戏目录…');
    const s = await invoke('set_game_dir', { path });
    applyStatus(s);
    await refreshMeta();
    await refreshCfg();
    emit('gamedir', s.game_dir);
    if (!silent) {
      log(`游戏目录已更新：${s.game_dir}`);
      toast('游戏目录已更新', 'ok');
    }
    return true;
  } catch (e) {
    showErr('游戏目录不可用', e.message);
    return false;
  }
}

export async function chooseGameDir() {
  try {
    const before = appState.status ? appState.status.game_dir : '';
    const s = await invoke('choose_game_dir');
    if (!s) return;
    const changed = before !== s.game_dir;
    applyStatus(s);
    if (changed) {
      await refreshMeta();
      await refreshCfg();
      emit('gamedir', s.game_dir);
      log(`游戏目录已更新：${s.game_dir}`);
      toast('游戏目录已更新', 'ok');
    }
  } catch (e) {
    showErr('游戏目录不可用', e.message);
  }
}

// ---------------------------------------------------------------- 贴图索引

export async function buildIndex(force) {
  if (appState._building) return;
  appState._building = true;
  const rb = $('#setIdxRebuild');
  const tb = $('#texRebuildBtn');
  if (rb) rb.disabled = true;
  if (tb) tb.disabled = true;
  busy('正在建立贴图索引…');
  progressIndet('索引');
  try {
    log(force ? '开始重建贴图索引（强制）…' : '开始建立贴图索引…', 'step');
    const s = await invoke('build_index', { force: !!force });
    appState._building = false;
    progressHide();
    applyStatus(s);
    emit('units:reload', true);
    const n = s.index ? s.index.count : 0;
    log(`✔ 贴图索引就绪：${n} 个单位`, 'ok');
    toast(`贴图索引就绪：${n} 个单位`, 'ok');
    return s;
  } catch (e) {
    appState._building = false;
    progressHide();
    doneErr('建立索引失败');
    showErr('建立贴图索引失败', e.message);
    return null;
  }
}
