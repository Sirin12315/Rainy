// Rainy 语音包页：加载语言语音包、替换指定、批量匹配、响度对齐、试听、导出/打包、生成/安装/还原。

import {
  $, $$, esc, invoke, on, emit, log, logLines, toast, setStatus, busy, doneOk, doneErr,
  progressShow, progressIndet, progressHide, playWavB64, stopAudio, showErr, showMsg, infoBox, confirmBox,
  askButtons, basename, onTab, switchTab,
} from './core.js';
import { appState, kvRow } from './status.js';

const PAGE = 200;

const st = {
  payload: null,
  entries: [],
  selected: new Set(),
  sortKey: 'idx',
  sortDir: 1,
  shown: PAGE,
  rendering: [],
  busyLoad: false,
  busyAct: false,
};

let elHint, elLang, elLoad, elKv, elGen, elInstall, elRestore, elPackExport, elPackImport;
let elPickRep, elBatch, elEdit, elAlign, elPlay, elExport, elClearSel, elClearAll, elSelAll, elStop, elSearch, elOnly;
let elMeta, elSelInfo, elTable, elChkAll, elBody, elEmpty;

// ---------------------------------------------------------------- 渲染

function renderSidebar() {
  const p = st.payload;
  const loaded = !!(p && p.loaded);
  elHint.textContent = st.busyLoad ? '载入中…' : loaded ? '已加载' : '未加载';
  const rows = [];
  if (loaded) {
    rows.push(kvRow('语言', p.label));
    rows.push(kvRow('资源包', p.file, 'mono'));
    rows.push(kvRow('条目', `${p.count} 条`));
    rows.push(kvRow('资源大小', p.resource_text || '—'));
    rows.push(kvRow('替换', `${p.reps_total} 条`, p.reps_total > 0 ? 'ok' : ''));
    rows.push(kvRow('目标文件', p.target || '（未找到游戏资源包）', p.target ? 'mono' : 'bad'));
    rows.push(kvRow('输出目录', p.out_dir || '—', 'mono'));
    rows.push(kvRow('生成物', p.generated ? basename(p.generated) : '未生成', p.generated ? 'ok' : ''));
  } else {
    rows.push(kvRow('语言', (p && p.label) || '—'));
    rows.push(kvRow('状态', '尚未加载语音包'));
    rows.push(kvRow('目标文件', (p && p.target) || '—', 'mono'));
    rows.push(kvRow('输出目录', (p && p.out_dir) || '—', 'mono'));
    rows.push(kvRow('生成物', p && p.generated ? basename(p.generated) : '未生成'));
  }
  elKv.innerHTML = rows.join('');
}

function syncButtons() {
  const loaded = !!(st.payload && st.payload.loaded);
  elLoad.disabled = st.busyLoad || st.busyAct;
  elLoad.textContent = st.busyLoad ? '正在载入…' : '载入语音包';
  elGen.disabled = !(loaded && st.payload.reps_total > 0 && !st.busyAct && !st.busyLoad);
  elInstall.disabled = !(loaded && !!st.payload.generated && !st.busyAct && !st.busyLoad);
}

function cmpEntries(key, dir) {
  return (a, b) => {
    let d = 0;
    switch (key) {
      case 'name':
        return a.name.localeCompare(b.name) * dir || a.index - b.index;
      case 'codec':
        return String(a.codec || '').localeCompare(String(b.codec || '')) * dir || a.index - b.index;
      case 'rep':
        return (a.rep_name || '').localeCompare(b.rep_name || '') * dir || a.index - b.index;
      case 'dur':
        d = a.length - b.length;
        break;
      case 'ch':
        d = a.channels - b.channels;
        break;
      case 'freq':
        d = a.freq - b.freq;
        break;
      case 'idx':
      default:
        d = a.index - b.index;
    }
    return d * dir || a.index - b.index;
  };
}

function computeRendering() {
  const p = st.payload;
  if (!p || !p.loaded) return [];
  const q = (elSearch.value || '').trim().toLowerCase();
  const only = elOnly.checked;
  const arr = st.entries.filter((e) => {
    if (only && !e.rep) return false;
    if (q) {
      const hay = `${e.name}\n${e.rep_name || ''}\n${e.rep || ''}`.toLowerCase();
      if (!hay.includes(q)) return false;
    }
    return true;
  });
  arr.sort(cmpEntries(st.sortKey, st.sortDir));
  return arr;
}

function rowHtml(e) {
  const sel = st.selected.has(e.name);
  const cls = [e.rep ? 'has-rep' : '', sel ? 'sel' : ''].filter(Boolean).join(' ');
  return `<tr data-name="${esc(e.name)}"${cls ? ` class="${cls}"` : ''}>
  <td class="col-chk"><input type="checkbox"${sel ? ' checked' : ''}></td>
  <td class="col-idx">${e.index}</td>
  <td class="col-name" title="${esc(e.name)}">${esc(e.name)}</td>
  <td class="col-dur c">${esc(e.duration_text)}</td>
  <td class="col-ch c">${e.channels}</td>
  <td class="col-freq c">${e.freq}</td>
  <td class="col-codec c">${esc(e.codec)}</td>
  <td class="col-rep" title="${esc(e.rep || '')}">${e.rep ? esc(e.rep_name || e.rep) : ''}</td>
</tr>`;
}

function updateSortArrows() {
  for (const th of $$('#vTable thead th.sortable')) {
    const arrow = th.querySelector('.arrow');
    if (arrow) arrow.textContent = th.dataset.key === st.sortKey ? (st.sortDir > 0 ? '▲' : '▼') : '';
  }
}

function updateSelInfo() {
  const n = st.selected.size;
  if (!n) {
    elSelInfo.textContent = '';
    return;
  }
  let k = 0;
  for (const e of st.entries) if (st.selected.has(e.name) && e.rep) k++;
  elSelInfo.textContent = `已选 ${n} 条 · 其中已替换 ${k} 条`;
}

function syncChkAll() {
  const list = st.rendering;
  const checked = list.length > 0 && list.every((e) => st.selected.has(e.name));
  const some = list.some((e) => st.selected.has(e.name));
  elChkAll.checked = checked;
  elChkAll.indeterminate = !checked && some;
  elChkAll.disabled = list.length === 0;
}

function applySelectionToDom() {
  for (const tr of $$('tr[data-name]', elBody)) {
    const name = tr.dataset.name;
    const sel = st.selected.has(name);
    tr.classList.toggle('sel', sel);
    const cb = tr.querySelector('input[type=checkbox]');
    if (cb) cb.checked = sel;
  }
  updateSelInfo();
  syncChkAll();
}

function renderTable() {
  const p = st.payload;
  st.rendering = computeRendering();
  const total = st.entries.length;
  const filtered = st.rendering.length;

  if (!p) {
    elMeta.textContent = '尚未加载语音包';
  } else if (!p.loaded) {
    elMeta.textContent = `尚未加载语音包 · ${p.label || ''}`;
  } else {
    let t = `${p.label} · ${p.count} 条语音 · 资源 ${p.resource_text || '—'} · 替换 ${p.reps_total} 条`;
    if (filtered !== total) t += ` · 当前显示 ${filtered} 条`;
    elMeta.textContent = t;
  }

  if (!p || !p.loaded) {
    elEmpty.hidden = false;
    elEmpty.innerHTML = '<b>尚未加载语音包</b><br>在左侧选择语言后点「载入语音包」';
    elBody.innerHTML = '';
    updateSelInfo();
    syncChkAll();
    return;
  }
  if (!filtered) {
    elEmpty.hidden = false;
    elEmpty.innerHTML = total
      ? '<b>没有匹配的语音</b><br>试试清空搜索，或取消「只看已替换」'
      : '<b>这个语音包里没有语音条目</b>';
    elBody.innerHTML = '';
    updateSelInfo();
    syncChkAll();
    return;
  }
  elEmpty.hidden = true;
  const slice = st.rendering.slice(0, st.shown);
  let html = slice.map(rowHtml).join('');
  if (filtered > slice.length) {
    html += `<tr class="more"><td colspan="8" style="cursor:pointer">还有 ${filtered - slice.length} 条，点击这里显示更多…</td></tr>`;
  }
  elBody.innerHTML = html;
  updateSelInfo();
  syncChkAll();
}

function scrollTableTop() {
  const wrap = elTable ? elTable.parentElement : null;
  if (wrap) wrap.scrollTop = 0;
}

function renderAll() {
  renderSidebar();
  renderTable();
  syncButtons();
}

function applyPayload(p, { resetSelection = false } = {}) {
  const prevCount = st.entries.length;
  st.payload = p || null;
  st.entries = p && p.entries ? p.entries : [];
  if (resetSelection) {
    st.selected.clear();
    st.shown = PAGE;
  } else if (st.selected.size) {
    const names = new Set(st.entries.map((e) => e.name));
    for (const n of Array.from(st.selected)) if (!names.has(n)) st.selected.delete(n);
  }
  if (st.entries.length !== prevCount) st.shown = PAGE;
  renderAll();
}

// ---------------------------------------------------------------- 辅助

function ensureLoaded() {
  if (st.payload && st.payload.loaded) return true;
  toast('请先加载语音包。', 'err');
  return false;
}

function idle() {
  setStatus('就绪');
}

function selectedNames() {
  return st.entries.filter((e) => st.selected.has(e.name)).map((e) => e.name);
}

function firstSelectedEntry() {
  for (const e of st.rendering) if (st.selected.has(e.name)) return e;
  for (const e of st.entries) if (st.selected.has(e.name)) return e;
  return null;
}

// ---------------------------------------------------------------- 加载

async function doLoad(langIdx, { silent = false } = {}) {
  if (st.busyLoad || st.busyAct) return;
  st.busyLoad = true;
  syncButtons();
  if (!silent) {
    busy('正在载入语音包…');
    progressIndet('加载');
  }
  try {
    const args = { lang: langIdx === undefined || langIdx === null ? null : langIdx };
    const r = await invoke('voice_load', args);
    st.busyLoad = false;
    if (!silent) {
      progressHide();
      toast(r.stat || '语音包已加载', 'ok');
      doneOk(r.stat || '语音包已加载');
    }
    applyPayload(r.payload, { resetSelection: true });
    logLines(r.logs || []);
  } catch (e) {
    st.busyLoad = false;
    if (!silent) progressHide();
    syncButtons();
    if (silent) {
      log('语音包未自动加载：' + String(e.message || e).split('\n')[0], 'dim');
    } else {
      doneErr('载入语音包失败');
      showErr('载入语音包失败', e.message);
    }
  }
}

export function autoLoadVoice() {
  if (!(st.payload && st.payload.loaded)) doLoad(null, { silent: true });
}

export function onVoiceProgress(p) {
  if (!p) return;
  if (p.stage === 'generate') {
    progressShow(p.pct || 0, `生成语音 ${p.i}/${p.n}`);
    setStatus(`正在生成语音 Mod 包… ${p.i}/${p.n}`, 'busy');
  } else if (p.stage === 'done') {
    progressHide();
  }
}

// ---------------------------------------------------------------- 操作

async function onGenerate() {
  if (st.busyAct || st.busyLoad) return;
  if (!ensureLoaded()) return;
  if (!st.payload.reps_total) {
    showMsg('还没有指定任何替换音频。\n\n请先选择语音条目并指定 WAV 文件。', '生成 Mod 包');
    return;
  }
  st.busyAct = true;
  syncButtons();
  busy('正在生成语音 Mod 包…');
  progressShow(0, '准备生成…');
  try {
    const r = await invoke('voice_generate');
    st.busyAct = false;
    progressHide();
    syncButtons();
    if (!r.ok) {
      doneErr('生成失败');
      showMsg(r.msg || '生成失败。', '生成 Mod 包');
      return;
    }
    logLines(r.logs || []);
    applyPayload(r.payload, { resetSelection: false });
    log(
      `✔ 生成完成：${r.replaced} 条替换 → ${r.out}（${(Number(r.out_size) / 1048576).toFixed(2)} MB，${Math.round(r.elapsed_ms)} ms）`,
      'ok'
    );
    doneOk('生成完成');
    toast('生成完成', 'ok');
  } catch (e) {
    st.busyAct = false;
    progressHide();
    syncButtons();
    doneErr('生成失败');
    showErr('生成失败', e.message);
  }
}

async function onInstall() {
  if (st.busyAct || st.busyLoad) return;
  if (!ensureLoaded()) return;
  const target = st.payload.target || '（未知目标文件）';
  const ok = await confirmBox({
    title: '安装到游戏',
    text: `即将覆盖游戏文件（原文件会先自动备份）：\n\n${target}\n\n请确认游戏已完全退出（含启动器）。\n\n继续安装？`,
    okText: '安装',
  });
  if (!ok) return;
  st.busyAct = true;
  syncButtons();
  busy('正在安装语音 Mod 包…');
  progressIndet('安装');
  try {
    const r = await invoke('voice_install_do');
    st.busyAct = false;
    progressHide();
    syncButtons();
    if (r.logs) logLines(r.logs);
    if (!r.ok) {
      doneErr('安装未完成');
      showMsg(r.msg || '安装未完成。', '安装到游戏');
      return;
    }
    if (r.payload) applyPayload(r.payload, { resetSelection: false });
    log('✔ 语音 Mod 包已安装到游戏', 'ok');
    doneOk('安装完成');
    toast('安装完成', 'ok');
    infoBox('安装完成', r.msg || '');
  } catch (e) {
    st.busyAct = false;
    progressHide();
    syncButtons();
    doneErr('安装失败');
    showErr('安装失败', e.message);
  }
}

async function onRestore() {
  if (st.busyAct || st.busyLoad) return;
  try {
    st.busyAct = true;
    busy('正在检查语音备份…');
    const plan = await invoke('voice_restore_plan');
    st.busyAct = false;
    if (!plan.ok) {
      idle();
      infoBox('还原备份', plan.info || '没有可还原的备份。');
      return;
    }
    const ok = await confirmBox({ title: '还原备份', text: plan.info, okText: '还原', danger: true });
    if (!ok) {
      idle();
      return;
    }
    st.busyAct = true;
    busy('正在还原语音备份…');
    progressIndet('还原');
    const r = await invoke('voice_restore_do');
    st.busyAct = false;
    progressHide();
    syncButtons();
    if (r.logs) logLines(r.logs);
    if (r.payload) applyPayload(r.payload, { resetSelection: false });
    if (!r.ok) {
      doneErr('还原未完成');
      infoBox('还原备份', r.msg || '没有可还原的备份。');
      return;
    }
    log('✔ ' + (r.msg || '已还原'), 'ok');
    doneOk(r.msg || '已还原');
    toast(r.msg || '已还原', 'ok');
    infoBox('还原完成', r.msg || '');
  } catch (e) {
    st.busyAct = false;
    progressHide();
    syncButtons();
    doneErr('还原失败');
    showErr('还原备份失败', e.message);
  }
}

async function runSimple(title, fn, okToast) {
  if (st.busyAct || st.busyLoad) return null;
  st.busyAct = true;
  syncButtons();
  busy(title + '…');
  try {
    const r = await fn();
    st.busyAct = false;
    syncButtons();
    if (r && r.logs) logLines(r.logs);
    if (r && r.cancelled) {
      idle();
      return r;
    }
    if (!r || !r.ok) {
      idle();
      if (r && r.msg) showMsg(r.msg, title);
      return r;
    }
    if (r.payload) applyPayload(r.payload, { resetSelection: false });
    if (r.stat) {
      log('✔ ' + r.stat, 'ok');
      doneOk(r.stat);
      toast(r.stat, 'ok');
    } else {
      const msg = typeof okToast === 'function' ? okToast(r) : okToast;
      if (msg) {
        toast(msg, 'ok');
        doneOk(msg);
      } else {
        idle();
      }
    }
    return r;
  } catch (e) {
    st.busyAct = false;
    syncButtons();
    doneErr(title + '失败');
    showErr(title + '失败', e.message);
    return null;
  }
}

async function onPickRep() {
  if (!ensureLoaded()) return;
  const names = selectedNames();
  if (!names.length) {
    toast('请先在列表中选择要替换的语音（可多选）。', 'err');
    return;
  }
  const r = await runSimple('指定替换音频', () => invoke('voice_pick_rep', { names }), `已指定 ${names.length} 条替换音频`);
  if (r && r.ok && r.payload && r.payload.entries) {
    // 保持选中，便于继续操作
  }
}

function onBatch() {
  if (!ensureLoaded()) return;
  runSimple('批量匹配', () => invoke('voice_batch'), '批量匹配完成');
}

function onAlign() {
  if (!ensureLoaded()) return;
  const names = selectedNames();
  if (!names.length) {
    toast('请先在语音列表里选中要处理的语音（可多选）。', 'err');
    return;
  }
  runSimple('对齐响度', () => invoke('voice_align', { names }), '响度对齐完成');
}

function onClearSel() {
  if (!ensureLoaded()) return;
  const names = selectedNames();
  if (!names.length) {
    toast('请先在列表中选择要还原的语音。', 'err');
    return;
  }
  runSimple('还原为游戏原声', () => invoke('voice_clear', { names, all: false }), '已还原为游戏原声');
}

async function onClearAll() {
  if (!ensureLoaded()) return;
  const n = st.payload.reps_total || 0;
  if (!n) {
    toast('当前没有任何替换指定。', '');
    return;
  }
  const ok = await confirmBox({
    title: '全部还原',
    text: `确定把全部语音还原为游戏原声？\n\n（会撤掉全部 ${n} 条替换指定）`,
    okText: '全部还原',
    danger: true,
  });
  if (!ok) return;
  runSimple('全部还原', () => invoke('voice_clear', { names: [], all: true }), '已全部还原为游戏原声');
}

function onExport() {
  if (!ensureLoaded()) return;
  const names = selectedNames();
  if (!names.length) {
    toast('请先选择要导出的语音。', 'err');
    return;
  }
  runSimple('导出语音', () => invoke('voice_export', { names }), (r) => `已导出 ${r.n} 条语音`);
}

async function previewName(name) {
  try {
    const r = await invoke('voice_preview', { name });
    if (!r.ok) {
      toast(r.msg || '试听失败', 'err');
      return;
    }
    if (r.log) log(r.log, r.source === 'rep' ? '' : 'dim');
    playWavB64(r.wav_b64);
    setStatus(r.source === 'rep' ? `正在试听替换音频：${name}` : `正在试听原声：${name}`);
  } catch (e) {
    showErr('试听失败', e.message, { modal: false });
    doneErr('试听失败');
  }
}

function onPlay() {
  if (!ensureLoaded()) return;
  const e = firstSelectedEntry();
  if (!e) {
    toast('请先在列表中选择要试听的语音。', 'err');
    return;
  }
  previewName(e.name);
}

async function onEdit() {
  if (!ensureLoaded()) return;
  const e = firstSelectedEntry();
  if (!e) {
    toast('请先在列表中选择一条语音。', 'err');
    return;
  }
  st.busyAct = true;
  syncButtons();
  busy('正在载入语音…');
  try {
    const r = await invoke('ed_open_clip', {
      src: 'voice',
      file: st.payload.file,
      name: e.name,
      cat: '',
      freq: e.freq,
      channels: e.channels,
      length: e.length,
    });
    st.busyAct = false;
    syncButtons();
    if (r.logs) logLines(r.logs);
    if (r.payload) emit('ed:payload', r.payload);
    if (!r.ok) {
      idle();
      if (r.info) infoBox('载入失败', r.info);
      return;
    }
    switchTab('edit');
    idle();
    toast(`已载入到编辑器：${e.name}`, 'ok');
  } catch (err) {
    st.busyAct = false;
    syncButtons();
    doneErr('载入失败');
    showErr('载入到编辑器失败', err.message);
  }
}

async function onPackExport() {
  if (st.busyAct || st.busyLoad) return;
  if (!ensureLoaded()) return;
  const names = selectedNames();
  const sel = names.length ? names : null;
  if (!sel && !st.payload.reps_total) {
    showMsg('没有内容可以导出。\n\n当前列表没有选中任何条目，也还没有指定任何替换音频。', '导出语音包');
    return;
  }
  const meta = appState.meta || {};
  const vpkExt = meta.vpk_ext || '.mwvpk';
  const ext = String(vpkExt).replace(/^\./, '') || 'mwvpk';
  const name = `MW语音包_${meta.today || ''}${vpkExt}`;
  let path;
  try {
    path = await invoke('save_file', { title: '导出语音包（可分享给其他玩家）', name, ext });
  } catch (e) {
    showErr('导出语音包', e.message);
    return;
  }
  if (!path) return;
  let text;
  if (sel) {
    let repN = 0;
    for (const n of sel) {
      const e = st.entries.find((x) => x.name === n);
      if (e && e.rep) repN++;
    }
    text = `导出选中的 ${sel.length} 条语音到语音包？\n\n· ${repN} 条 = 你指定的替换音频\n· ${sel.length - repN} 条 = 游戏原声（该条你还没指定替换）\n\n保存到：\n${path}`;
  } else {
    text = `导出全部 ${st.payload.reps_total} 条替换音频到语音包？\n\n（当前列表没有选中任何条目，按「全部替换」导出）\n\n保存到：\n${path}`;
  }
  const ok = await confirmBox({ title: '导出语音包', text, okText: '导出' });
  if (!ok) return;
  st.busyAct = true;
  syncButtons();
  busy('正在导出语音包…');
  progressIndet('导出');
  try {
    const r = await invoke('voice_pack_export', { path, sel });
    st.busyAct = false;
    progressHide();
    syncButtons();
    if (r.logs) logLines(r.logs);
    if (!r.ok) {
      doneErr('导出失败');
      if (r.msg) showMsg(r.msg, '导出语音包');
      return;
    }
    if (r.payload) applyPayload(r.payload, { resetSelection: false });
    log('✔ ' + (r.stat || '语音包导出完成'), 'ok');
    doneOk(r.stat || '语音包导出完成');
    toast(r.stat || '语音包导出完成', 'ok');
    infoBox('导出完成', r.msg || '');
  } catch (e) {
    st.busyAct = false;
    progressHide();
    syncButtons();
    doneErr('导出失败');
    showErr('导出语音包失败', e.message);
  }
}

async function doPackImportExec(path, overwrite) {
  st.busyAct = true;
  syncButtons();
  busy('正在导入语音包…');
  progressIndet('导入');
  try {
    const r = await invoke('voice_pack_import_exec', { path, overwrite });
    st.busyAct = false;
    progressHide();
    syncButtons();
    if (r.logs) logLines(r.logs);
    if (!r.ok) {
      doneErr('导入失败');
      showMsg(r.msg || '导入语音包失败。', '导入语音包');
      return;
    }
    if (r.payload) applyPayload(r.payload, { resetSelection: false });
    log('✔ ' + String(r.msg || '').split('\n')[0], 'ok');
    doneOk('导入完成');
    toast('导入完成', 'ok');
    infoBox('导入完成', r.msg || '');
  } catch (e) {
    st.busyAct = false;
    progressHide();
    syncButtons();
    doneErr('导入失败');
    showErr('导入语音包失败', e.message);
  }
}

async function onPackImport() {
  if (st.busyAct || st.busyLoad) return;
  const meta = appState.meta || {};
  const ext = String(meta.vpk_ext || '.mwvpk').replace(/^\./, '') || 'mwvpk';
  let path;
  try {
    path = await invoke('pick_file', { title: '选择语音包文件', exts: [ext] });
  } catch (e) {
    showErr('选择语音包文件', e.message);
    return;
  }
  if (!path) return;
  let plan;
  try {
    plan = await invoke('voice_pack_import_plan', { path });
  } catch (e) {
    showErr('读取语音包失败', e.message);
    return;
  }
  if (!plan.ok) {
    infoBox('导入语音包', plan.err || '无法读取语音包文件。');
    return;
  }
  const head = `语音包：${plan.display || basename(path)}${plan.author ? ' · ' + plan.author : ''} · ${plan.count} 条\n\n`;
  if (plan.dup && plan.dup.length) {
    const v = await askButtons({
      title: '导入语音包',
      text: head + (plan.dup_text || plan.confirm || ''),
      buttons: [
        { label: '取消', value: 'cancel' },
        { label: '否', value: 'no' },
        { label: '是', value: 'yes', kind: 'primary' },
      ],
    });
    if (v === 'cancel' || v === null) return;
    await doPackImportExec(path, v === 'yes');
    return;
  }
  const ok = await confirmBox({ title: '导入语音包', text: head + (plan.confirm || ''), okText: '继续' });
  if (!ok) return;
  await doPackImportExec(path, true);
}

// ---------------------------------------------------------------- 初始化

export function initVoice() {
  elHint = $('#voicePackHint');
  elLang = $('#voiceLang');
  elLoad = $('#voiceLoad');
  elKv = $('#voiceKv');
  elGen = $('#voiceGen');
  elInstall = $('#voiceInstall');
  elRestore = $('#voiceRestore');
  elPackExport = $('#voicePackExport');
  elPackImport = $('#voicePackImport');

  elPickRep = $('#vPickRep');
  elBatch = $('#vBatch');
  elEdit = $('#vEdit');
  elAlign = $('#vAlign');
  elPlay = $('#vPlay');
  elExport = $('#vExport');
  elClearSel = $('#vClearSel');
  elClearAll = $('#vClearAll');
  elSelAll = $('#vSelAll');
  elStop = $('#vStop');
  elSearch = $('#vSearch');
  elOnly = $('#vOnly');

  elMeta = $('#vMeta');
  elSelInfo = $('#vSelInfo');
  elTable = $('#vTable');
  elChkAll = $('#vChkAll');
  elBody = $('#vBody');
  elEmpty = $('#vEmpty');

  elLang.addEventListener('change', () => {
    appState.langPicked = true;
  });
  elLoad.addEventListener('click', () => {
    const idx = parseInt(elLang.value, 10);
    doLoad(Number.isFinite(idx) ? idx : null);
  });
  elGen.addEventListener('click', onGenerate);
  elInstall.addEventListener('click', onInstall);
  elRestore.addEventListener('click', onRestore);
  elPackExport.addEventListener('click', onPackExport);
  elPackImport.addEventListener('click', onPackImport);

  elPickRep.addEventListener('click', onPickRep);
  elBatch.addEventListener('click', onBatch);
  elEdit.addEventListener('click', onEdit);
  elAlign.addEventListener('click', onAlign);
  elPlay.addEventListener('click', onPlay);
  elExport.addEventListener('click', onExport);
  elClearSel.addEventListener('click', onClearSel);
  elClearAll.addEventListener('click', onClearAll);
  elStop.addEventListener('click', () => {
    stopAudio();
    idle();
  });

  elSelAll.addEventListener('click', () => {
    for (const e of st.rendering) st.selected.add(e.name);
    applySelectionToDom();
  });

  elChkAll.addEventListener('change', () => {
    const on = elChkAll.checked;
    for (const e of st.rendering) {
      if (on) st.selected.add(e.name);
      else st.selected.delete(e.name);
    }
    applySelectionToDom();
  });

  elSearch.addEventListener('input', () => {
    st.shown = PAGE;
    renderTable();
  });
  elOnly.addEventListener('change', () => {
    st.shown = PAGE;
    renderTable();
  });

  // 排序
  elTable.addEventListener('click', (e) => {
    const th = e.target.closest('th.sortable');
    if (!th) return;
    const key = th.dataset.key;
    if (st.sortKey === key) st.sortDir = -st.sortDir;
    else {
      st.sortKey = key;
      st.sortDir = 1;
    }
    updateSortArrows();
    st.shown = PAGE;
    renderTable();
  });

  // 表体：行点击切换勾选 / 加载更多 / 双击试听
  elBody.addEventListener('click', (e) => {
    const more = e.target.closest('tr.more');
    if (more) {
      st.shown += 300;
      renderTable();
      return;
    }
    const tr = e.target.closest('tr[data-name]');
    if (!tr) return;
    const name = tr.dataset.name;
    const isChk = e.target.tagName === 'INPUT';
    const want = isChk ? e.target.checked : !st.selected.has(name);
    if (want) st.selected.add(name);
    else st.selected.delete(name);
    applySelectionToDom();
  });
  elBody.addEventListener('dblclick', (e) => {
    if (e.target.tagName === 'INPUT') return;
    const tr = e.target.closest('tr[data-name]');
    if (!tr) return;
    if (!ensureLoaded()) return;
    const e0 = st.entries.find((x) => x.name === tr.dataset.name);
    if (e0) previewName(e0.name);
  });

  // Ctrl+F 聚焦搜索
  window.addEventListener('keydown', (e) => {
    if (!e.ctrlKey || e.altKey || e.metaKey) return;
    if (String(e.key).toLowerCase() !== 'f') return;
    if (!$('#pane-voice').classList.contains('active')) return;
    e.preventDefault();
    elSearch.focus();
    elSearch.select();
  });

  on('payload:voice', (p) => applyPayload(p, { resetSelection: false }));
  onTab('voice', () => {});

  updateSortArrows();
  renderAll();
}
