// Rainy 音效 / 特效页：扫描音效库、分类/来源/搜索/排序、试听、指定替换、按文件夹批量匹配、
// 智能匹配（阈值 + 复核表）、响度对齐、导出/音效包、生成/安装/还原。

import {
  $, $$, esc, basename, invoke, on, emit, log, logLines, toast, setStatus, busy, doneOk, doneErr,
  progressShow, progressIndet, progressHide, playWavB64, stopAudio, showErr, showMsg, infoBox,
  confirmBox, askButtons, openModal, onTab, switchTab,
} from './core.js';
import { appState, kvRow, saveCfg } from './status.js';

const PAGE = 200;

const st = {
  payload: null,
  rows: [],
  selected: new Set(), // key = file + '\n' + name
  cat: '全部',
  source: 'all',
  sortKey: 'idx',
  sortDir: 1,
  shown: PAGE,
  rendering: [],
  busyLoad: false,
  busyAct: false,
};

let autoTried = false;

let elHint, elScan, elForce, elKv, elCats, elSrc, elGen, elInstall, elRestore, elPackExport, elPackImport;
let elPickRep, elBatch, elAutoMatch, elEdit, elAlign, elPlay, elExport, elExportFiltered, elClearSel, elClearAll;
let elSelAll, elStop, elSearch, elOnly;
let elMeta, elSelInfo, elTable, elChkAll, elBody, elEmpty;

// ---------------------------------------------------------------- 行工具

function rowKey(r) {
  return r.file + '\n' + r.name;
}

function keysOf(rows) {
  return rows.map((r) => [r.file, r.name]);
}

function parseDur(r) {
  const n = parseFloat(r.dur_text);
  return Number.isFinite(n) ? n : 0;
}

function parseFreq(r) {
  const n = parseInt(r.freq_text, 10);
  return Number.isFinite(n) ? n : 0;
}

function rowFromTr(tr) {
  if (!tr) return null;
  const k = tr.dataset.file + '\n' + tr.dataset.name;
  return st.rows.find((r) => rowKey(r) === k) || null;
}

// ---------------------------------------------------------------- 渲染

function renderSidebar() {
  const p = st.payload;
  const scanned = !!(p && p.scanned);
  elHint.textContent = st.busyLoad ? '扫描中…' : scanned ? '已就绪' : '未扫描';
  const stats = (p && p.stats) || {};
  const rows = [];
  if (scanned) {
    rows.push(kvRow('来源', `${stats.files || 0} 个（包 ${stats.aa_bundles || 0} / 内置 ${stats.bi_files || 0}）`));
    rows.push(kvRow('音频', `${stats.clips || 0} 条`));
    rows.push(kvRow('大小', `${((Number(stats.size) || 0) / 1048576).toFixed(1)} MB`));
    rows.push(kvRow('替换', `${p.reps_count || 0} 条`, p.reps_count > 0 ? 'ok' : ''));
    rows.push(kvRow('输出目录', p.out_root || '—', 'mono'));
    const gen = Array.isArray(p.generated) ? p.generated : [];
    rows.push(
      kvRow(
        'Mod 包',
        gen.length ? `已生成（${gen.length} 个来源${p.manifest_items ? ' / 清单 ' + p.manifest_items + ' 条' : ''}）` : '未生成',
        gen.length ? 'ok' : ''
      )
    );
  } else {
    rows.push(kvRow('状态', '尚未扫描音效库'));
    rows.push(kvRow('输出目录', (p && p.out_root) || appState.sfxOutRoot || '—', 'mono'));
    rows.push(kvRow('Mod 包', '未生成'));
  }
  elKv.innerHTML = rows.join('');
}

function renderCats() {
  const p = st.payload;
  const scanned = !!(p && p.scanned);
  if (!scanned) {
    elCats.innerHTML = '';
    return;
  }
  const counts = new Map();
  for (const c of (p.stats && p.stats.by_cat) || []) counts.set(c.cat, c.clips || 0);
  const cats = Array.isArray(p.cats) && p.cats.length ? p.cats : ['全部'];
  const total = (p.stats && p.stats.clips) || 0;
  elCats.innerHTML = cats
    .map((c) => {
      const n = c === '全部' ? total : counts.get(c) || 0;
      return `<button type="button" class="cat-item${c === st.cat ? ' on' : ''}" data-cat="${esc(c)}"><span>${esc(c)}</span><span class="mono">${n}</span></button>`;
    })
    .join('');
}

function syncButtons() {
  const p = st.payload;
  const scanned = !!(p && p.scanned);
  const busyNow = st.busyLoad || st.busyAct;
  const gen = p && Array.isArray(p.generated) ? p.generated : [];
  if (elScan) elScan.disabled = busyNow;
  if (elForce) elForce.disabled = busyNow;
  if (elGen) elGen.disabled = !(scanned && (p.reps_count || 0) > 0 && !busyNow);
  if (elInstall) elInstall.disabled = !(scanned && gen.length > 0 && !busyNow);
  if (elRestore) elRestore.disabled = busyNow;
  if (elPackExport) elPackExport.disabled = busyNow;
  if (elPackImport) elPackImport.disabled = busyNow;
}

function cmpRows(key, dir) {
  return (a, b) => {
    let d = 0;
    switch (key) {
      case 'name':
        return String(a.name || '').localeCompare(String(b.name || '')) * dir || a.i - b.i;
      case 'codec':
        return String(a.codec || '').localeCompare(String(b.codec || '')) * dir || a.i - b.i;
      case 'cat':
        return String(a.category || '').localeCompare(String(b.category || '')) * dir || a.i - b.i;
      case 'type':
        return String(a.type_text || '').localeCompare(String(b.type_text || '')) * dir || a.i - b.i;
      case 'short':
        return String(a.short || '').localeCompare(String(b.short || '')) * dir || a.i - b.i;
      case 'rep':
        return String(a.rep_name || '').localeCompare(String(b.rep_name || '')) * dir || a.i - b.i;
      case 'dur':
        d = parseDur(a) - parseDur(b);
        break;
      case 'ch':
        d = (a.channels || 0) - (b.channels || 0);
        break;
      case 'freq':
        d = parseFreq(a) - parseFreq(b);
        break;
      case 'idx':
      default:
        d = a.i - b.i;
    }
    return d * dir || a.i - b.i;
  };
}

function computeRendering() {
  const p = st.payload;
  if (!p || !p.scanned) return [];
  const q = (elSearch.value || '').trim().toLowerCase();
  const only = elOnly.checked;
  const arr = st.rows.filter((r) => {
    if (st.cat !== '全部' && r.category !== st.cat) return false;
    if (st.source === 'bi' && !r.is_builtin) return false;
    if (st.source === 'aa' && r.is_builtin) return false;
    if (only && !r.rep) return false;
    if (q) {
      const hay = `${r.name}\n${r.short || ''}\n${r.file || ''}\n${r.rep_name || ''}\n${r.rep || ''}`.toLowerCase();
      if (!hay.includes(q)) return false;
    }
    return true;
  });
  arr.sort(cmpRows(st.sortKey, st.sortDir));
  return arr;
}

function rowHtml(r) {
  const sel = st.selected.has(rowKey(r));
  const cls = [r.rep ? 'has-rep' : '', sel ? 'sel' : ''].filter(Boolean).join(' ');
  return `<tr data-file="${esc(r.file)}" data-name="${esc(r.name)}"${cls ? ` class="${cls}"` : ''}>
  <td class="col-chk"><input type="checkbox"${sel ? ' checked' : ''}></td>
  <td class="col-idx">${r.i}</td>
  <td class="col-name" title="${esc(r.name)}">${esc(r.name)}</td>
  <td class="col-dur c">${esc(r.dur_text)}</td>
  <td class="col-ch c">${r.channels}</td>
  <td class="col-freq c">${esc(r.freq_text)}</td>
  <td class="col-codec c">${esc(r.codec)}</td>
  <td class="col-cat c">${esc(r.category)}</td>
  <td class="col-type c" title="${esc(r.type_text)}">${esc(r.type_text)}</td>
  <td class="col-meta" title="${esc(r.file)}">${esc(r.short || r.file)}</td>
  <td class="col-rep" title="${esc(r.rep || '')}">${r.rep ? esc(r.rep_name || r.rep) : ''}</td>
</tr>`;
}

function updateSortArrows() {
  for (const th of $$('#sTable thead th.sortable')) {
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
  for (const r of st.rows) if (st.selected.has(rowKey(r)) && r.rep) k++;
  elSelInfo.textContent = `已选 ${n} 条 · 其中已替换 ${k} 条`;
}

function syncChkAll() {
  const list = st.rendering;
  const checked = list.length > 0 && list.every((r) => st.selected.has(rowKey(r)));
  const some = list.some((r) => st.selected.has(rowKey(r)));
  elChkAll.checked = checked;
  elChkAll.indeterminate = !checked && some;
  elChkAll.disabled = list.length === 0;
}

function applySelectionToDom() {
  for (const tr of $$('tr[data-file]', elBody)) {
    const sel = st.selected.has(tr.dataset.file + '\n' + tr.dataset.name);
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
  const total = st.rows.length;
  const filtered = st.rendering.length;
  const scanned = !!(p && p.scanned);

  if (!scanned) {
    elMeta.textContent = '尚未扫描音效库';
  } else {
    const stats = p.stats || {};
    let t = `共 ${stats.clips || 0} 条音频 · ${stats.files || 0} 个来源 · ${((Number(stats.size) || 0) / 1048576).toFixed(1)} MB · 替换 ${p.reps_count || 0} 条`;
    if (filtered !== total) t += ` · 当前显示 ${filtered} 条`;
    elMeta.textContent = t;
  }

  if (!scanned) {
    elEmpty.hidden = false;
    elEmpty.innerHTML = '<b>尚未扫描音效库</b><br>点左侧「扫描 / 刷新」开始建立音效清单';
    elBody.innerHTML = '';
    updateSelInfo();
    syncChkAll();
    return;
  }
  if (!filtered) {
    elEmpty.hidden = false;
    elEmpty.innerHTML = total
      ? '<b>没有匹配的音效</b><br>试试清空搜索、切换类别 / 来源，或取消「只看已替换」'
      : '<b>这个音效库里没有音频条目</b>';
    elBody.innerHTML = '';
    updateSelInfo();
    syncChkAll();
    return;
  }
  elEmpty.hidden = true;
  const slice = st.rendering.slice(0, st.shown);
  let html = slice.map(rowHtml).join('');
  if (filtered > slice.length) {
    html += `<tr class="more"><td colspan="11" style="cursor:pointer">还有 ${filtered - slice.length} 条，点击这里显示更多…</td></tr>`;
  }
  elBody.innerHTML = html;
  updateSelInfo();
  syncChkAll();
}

function renderAll() {
  renderSidebar();
  renderCats();
  renderTable();
  syncButtons();
}

function applyPayload(p, { resetSelection = false } = {}) {
  const prevLen = st.rows.length;
  st.payload = p || null;
  st.rows = p && Array.isArray(p.rows) ? p.rows : [];
  if (resetSelection) {
    st.selected.clear();
    st.shown = PAGE;
  } else if (st.selected.size) {
    const keys = new Set(st.rows.map(rowKey));
    for (const k of Array.from(st.selected)) if (!keys.has(k)) st.selected.delete(k);
  }
  const cats = p && Array.isArray(p.cats) ? p.cats : [];
  if (st.cat !== '全部' && !cats.includes(st.cat)) st.cat = '全部';
  if (st.rows.length !== prevLen) st.shown = PAGE;
  renderAll();
}

// ---------------------------------------------------------------- 辅助

function idle() {
  setStatus('就绪');
}

function ensureScanned() {
  if (st.payload && st.payload.scanned) return true;
  toast('请先扫描音效库。', 'err');
  return false;
}

function selectedRows() {
  return st.rows.filter((r) => st.selected.has(rowKey(r)));
}

function firstSelectedRow() {
  for (const r of st.rendering) if (st.selected.has(rowKey(r))) return r;
  for (const r of st.rows) if (st.selected.has(rowKey(r))) return r;
  return null;
}

// ---------------------------------------------------------------- 扫描

async function scanLibrary(force = false, { silentFail = false } = {}) {
  if (st.busyLoad || st.busyAct) return;
  st.busyLoad = true;
  syncButtons();
  busy(force ? '正在强制重扫音效库…' : '正在扫描音效库…');
  progressShow(0, force ? '强制重扫…' : '准备扫描…');
  try {
    const r = await invoke('sfx_scan', { force: !!force });
    st.busyLoad = false;
    progressHide();
    syncButtons();
    if (!r || !r.ok) {
      idle();
      if (!silentFail) showMsg((r && r.msg) || '扫描音效库失败。', '扫描音效库');
      return;
    }
    applyPayload(r.payload, { resetSelection: false });
    if (r.logs) logLines(r.logs);
    const stat = r.stat || '音效库就绪';
    log(`✔ ${stat}（${Math.round(Number(r.elapsed_ms) || 0)} ms）`, 'ok');
    doneOk(stat);
    toast(stat, 'ok');
  } catch (e) {
    st.busyLoad = false;
    progressHide();
    syncButtons();
    if (silentFail) {
      log('音效库未自动扫描：' + String((e && e.message) || e).split('\n')[0], 'dim');
      idle();
    } else {
      doneErr('扫描失败');
      showErr('扫描音效库失败', (e && e.message) || String(e));
    }
  }
}

export function onSfxProgress(p) {
  if (!p) return;
  if (p.stage === 'scan') {
    progressShow(p.pct || 0, `扫描资源包 ${p.i}/${p.n}${p.name ? ' · ' + p.name : ''}`);
    setStatus(`正在扫描音效库（资源包 ${p.i}/${p.n}）…`, 'busy');
  } else if (p.stage === 'builtin') {
    progressShow(p.pct || 0, `扫描内置资源 ${p.i}/${p.n}${p.name ? ' · ' + p.name : ''}`);
    setStatus(`正在扫描音效库（内置资源 ${p.i}/${p.n}）…`, 'busy');
  } else if (p.stage === 'gen') {
    progressShow(p.pct || 0, `生成音效 ${p.i}/${p.n}${p.name ? ' · ' + p.name : ''}`);
    setStatus(`正在生成音效 Mod 包… ${p.i}/${p.n}`, 'busy');
  } else if (p.stage === 'genbin') {
    progressShow(p.pct || 0, `生成内置音效 ${p.i}/${p.n}${p.name ? ' · ' + p.name : ''}`);
    setStatus(`正在生成音效 Mod 包… ${p.i}/${p.n}`, 'busy');
  } else if (p.stage === 'done') {
    progressHide();
  }
}

function autoScanOnce() {
  if (autoTried) return;
  autoTried = true;
  if (!(appState.status && appState.status.game_dir_ok)) return;
  if (st.payload && st.payload.scanned) return;
  if (st.busyLoad || st.busyAct) return;
  scanLibrary(false, { silentFail: true });
}

// ---------------------------------------------------------------- 通用操作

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
    showErr(title + '失败', (e && e.message) || String(e));
    return null;
  }
}

// ---------------------------------------------------------------- 试听 / 替换 / 清理

async function previewRow(row) {
  if (!row) return;
  try {
    const r = await invoke('sfx_preview', { file: row.file, name: row.name });
    if (!r.ok) {
      toast(r.msg || '试听失败', 'err');
      return;
    }
    if (r.log) log(r.log, r.source === 'rep' ? '' : 'dim');
    playWavB64(r.wav_b64);
    setStatus(r.source === 'rep' ? `正在试听替换音频：${row.name}` : `正在试听原音：${row.name}`);
  } catch (e) {
    showErr('试听失败', (e && e.message) || String(e), { modal: false });
    doneErr('试听失败');
  }
}

function onPickRep() {
  if (!ensureScanned()) return;
  const keys = keysOf(selectedRows());
  if (!keys.length) {
    toast('请先在列表中选择要替换的音频（可多选）。', 'err');
    return;
  }
  runSimple('指定替换音频', () => invoke('sfx_pick_rep', { keys }), `已指定 ${keys.length} 条替换音频`);
}

function onBatch() {
  if (!ensureScanned()) return;
  runSimple('按文件夹批量匹配', () => invoke('sfx_batch'), '批量匹配完成');
}

function onAlign() {
  if (!ensureScanned()) return;
  const keys = keysOf(selectedRows());
  if (!keys.length) {
    toast('请先在音效列表里选中要处理的音频（可多选）。', 'err');
    return;
  }
  runSimple('对齐响度', () => invoke('sfx_align', { keys }), '响度对齐完成');
}

function onClearSel() {
  if (!ensureScanned()) return;
  const keys = keysOf(selectedRows());
  if (!keys.length) {
    toast('请先在列表中选择要还原的音效。', 'err');
    return;
  }
  runSimple('还原为游戏原声', () => invoke('sfx_clear', { keys, all: false }), '已还原为游戏原声');
}

async function onClearAll() {
  if (!ensureScanned()) return;
  const n = st.payload.reps_count || 0;
  if (!n) {
    toast('当前没有任何替换指定。', '');
    return;
  }
  const ok = await confirmBox({
    title: '全部还原',
    text: `确定把全部音效还原为游戏原声？\n\n（会撤掉全部 ${n} 条替换指定）`,
    okText: '全部还原',
    danger: true,
  });
  if (!ok) return;
  runSimple('全部还原', () => invoke('sfx_clear', { keys: [], all: true }), '已全部还原为游戏原声');
}

function onExport() {
  if (!ensureScanned()) return;
  const rows = selectedRows();
  if (!rows.length) {
    toast('请先选择要导出的音效。', 'err');
    return;
  }
  runSimple(
    '导出选中为 WAV',
    () => invoke('sfx_export', { sel: keysOf(rows), all: false }),
    (r) => `已导出 ${r.n} 条音频${r.fail ? `（失败 ${r.fail} 条）` : ''}`
  );
}

function onExportFiltered() {
  if (!ensureScanned()) return;
  if (!st.rendering.length) {
    toast('当前筛选结果为空，没有可导出的音频。', 'err');
    return;
  }
  runSimple(
    '导出筛选结果',
    () => invoke('sfx_export', { sel: keysOf(st.rendering), all: false }),
    (r) => `已导出 ${r.n} 条音频${r.fail ? `（失败 ${r.fail} 条）` : ''}`
  );
}

// ---------------------------------------------------------------- 编辑 / 生成 / 安装 / 还原

async function onEdit() {
  if (!ensureScanned()) return;
  const row = firstSelectedRow();
  if (!row) {
    toast('请先在列表中选择一条音效。', 'err');
    return;
  }
  st.busyAct = true;
  syncButtons();
  busy('正在载入音效…');
  try {
    const r = await invoke('ed_open_clip', {
      src: 'sfx',
      file: row.file,
      name: row.name,
      cat: row.category || '',
      freq: parseFreq(row),
      channels: Number(row.channels) || 0,
      length: parseDur(row),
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
    toast(`已载入到编辑器：${row.name}`, 'ok');
  } catch (err) {
    st.busyAct = false;
    syncButtons();
    doneErr('载入失败');
    showErr('载入到编辑器失败', (err && err.message) || String(err));
  }
}

async function onGen() {
  if (st.busyAct || st.busyLoad) return;
  if (!ensureScanned()) return;
  if (!(st.payload.reps_count > 0)) {
    showMsg('还没有指定任何替换音频。\n\n请先选择音频条目并指定 WAV 文件。', '生成 Mod 包');
    return;
  }
  st.busyAct = true;
  syncButtons();
  busy('正在生成音效 Mod 包…');
  progressShow(0, '准备生成…');
  try {
    const r = await invoke('sfx_generate');
    st.busyAct = false;
    progressHide();
    syncButtons();
    if (!r || !r.ok) {
      idle();
      showMsg((r && r.msg) || '生成失败。', '生成 Mod 包');
      return;
    }
    if (r.logs) logLines(r.logs);
    if (r.payload) applyPayload(r.payload, { resetSelection: false });
    const good = Array.isArray(r.good) ? r.good : [];
    log(`✔ 生成完成：${good.length} 个来源 → ${r.out_root || ''}（${Math.round(Number(r.elapsed_ms) || 0)} ms）`, 'ok');
    doneOk('生成完成');
    toast('生成完成', 'ok');
  } catch (e) {
    st.busyAct = false;
    progressHide();
    syncButtons();
    doneErr('生成失败');
    showErr('生成失败', (e && e.message) || String(e));
  }
}

async function onInstall() {
  if (st.busyAct || st.busyLoad) return;
  st.busyAct = true;
  syncButtons();
  busy('正在检查安装环境…');
  try {
    const plan = await invoke('sfx_install_plan');
    if (!plan.ok) {
      st.busyAct = false;
      syncButtons();
      idle();
      showMsg(plan.msg || '还没生成 Mod 包。', '安装到游戏');
      return;
    }
    if (plan.other_dir) {
      const go = await confirmBox({
        title: '安装到游戏',
        text: plan.other_msg || `Mod 包是用另一个游戏目录生成的：\n${plan.game_dir || ''}\n\n仍要安装吗？`,
        okText: '仍要安装',
        danger: true,
      });
      if (!go) {
        st.busyAct = false;
        syncButtons();
        idle();
        return;
      }
    }
    const ok = await confirmBox({
      title: '安装到游戏',
      text: plan.info || '即将覆盖游戏里的音效文件（原文件会自动备份）。\n\n继续？',
      okText: '安装',
      danger: true,
    });
    if (!ok) {
      st.busyAct = false;
      syncButtons();
      idle();
      return;
    }
    busy('正在安装音效 Mod 包到游戏…');
    progressIndet('安装');
    let r = await invoke('sfx_install_do', { accept: true });
    if (r && !r.ok && r.need_other) {
      const go2 = await confirmBox({
        title: '安装到游戏',
        text: r.msg || 'Mod 包是用另一个游戏目录生成的。\n\n仍要安装吗？',
        okText: '仍要安装',
        danger: true,
      });
      if (!go2) {
        st.busyAct = false;
        progressHide();
        syncButtons();
        idle();
        return;
      }
      busy('正在安装音效 Mod 包到游戏…');
      r = await invoke('sfx_install_do', { accept: true });
    }
    st.busyAct = false;
    progressHide();
    syncButtons();
    if (r && r.logs) logLines(r.logs);
    if (!r || !r.ok) {
      doneErr('安装未完成');
      showMsg((r && r.msg) || '安装未完成。', '安装到游戏');
      return;
    }
    if (r.payload) applyPayload(r.payload, { resetSelection: false });
    log('✔ 音效 Mod 包已安装到游戏', 'ok');
    doneOk('安装完成');
    toast('安装完成', 'ok');
    infoBox('安装完成', r.msg || '');
  } catch (e) {
    st.busyAct = false;
    progressHide();
    syncButtons();
    doneErr('安装失败');
    showErr('安装失败', (e && e.message) || String(e));
  }
}

async function onRestore() {
  if (st.busyAct || st.busyLoad) return;
  try {
    st.busyAct = true;
    syncButtons();
    busy('正在检查音效备份…');
    const plan = await invoke('sfx_restore_plan');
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
    syncButtons();
    busy('正在还原音效备份…');
    progressIndet('还原');
    const r = await invoke('sfx_restore_do');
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
    showErr('还原备份失败', (e && e.message) || String(e));
  }
}

// ---------------------------------------------------------------- 音效包

async function onPackExport() {
  if (st.busyAct || st.busyLoad) return;
  if (!ensureScanned()) return;
  const rows = selectedRows();
  const sel = rows.length ? keysOf(rows) : null;
  if (!sel && !st.payload.reps_count) {
    showMsg('没有内容可以导出。\n\n当前列表没有选中任何条目，也还没有指定任何替换音频。', '导出音效包');
    return;
  }
  const meta = appState.meta || {};
  const spkExt = meta.spk_ext || '.mwspk';
  const ext = String(spkExt).replace(/^\./, '') || 'mwspk';
  const name = `MW音效包_${meta.today || ''}${spkExt}`;
  let path;
  try {
    path = await invoke('save_file', { title: '导出音效包（可分享给其他玩家）', name, ext });
  } catch (e) {
    showErr('导出音效包', (e && e.message) || String(e));
    return;
  }
  if (!path) return;
  let text;
  if (sel) {
    let repN = 0;
    for (const r of rows) if (r.rep) repN++;
    text = `导出选中的 ${rows.length} 条音效到音效包？\n\n· ${repN} 条 = 你指定的替换音频\n· ${rows.length - repN} 条 = 游戏原声（该条你还没指定替换）\n\n保存到：\n${path}`;
  } else {
    text = `导出全部 ${st.payload.reps_count} 条替换音频到音效包？\n\n（当前列表没有选中任何条目，按「全部替换」导出）\n\n保存到：\n${path}`;
  }
  const ok = await confirmBox({ title: '导出音效包', text, okText: '导出' });
  if (!ok) return;
  st.busyAct = true;
  syncButtons();
  busy('正在导出音效包…');
  progressIndet('导出');
  try {
    const r = await invoke('sfx_pack_export', { path, sel });
    st.busyAct = false;
    progressHide();
    syncButtons();
    if (r.logs) logLines(r.logs);
    if (!r.ok) {
      doneErr('导出失败');
      if (r.msg) showMsg(r.msg, '导出音效包');
      else idle();
      return;
    }
    if (r.payload) applyPayload(r.payload, { resetSelection: false });
    log('✔ ' + (r.stat || '音效包导出完成'), 'ok');
    doneOk(r.stat || '音效包导出完成');
    toast(r.stat || '音效包导出完成', 'ok');
    infoBox('导出完成', r.msg || '');
  } catch (e) {
    st.busyAct = false;
    progressHide();
    syncButtons();
    doneErr('导出失败');
    showErr('导出音效包失败', (e && e.message) || String(e));
  }
}

async function doPackImportExec(path, overwrite) {
  st.busyAct = true;
  syncButtons();
  busy('正在导入音效包…');
  progressIndet('导入');
  try {
    const r = await invoke('sfx_pack_import_exec', { path, overwrite });
    st.busyAct = false;
    progressHide();
    syncButtons();
    if (r.logs) logLines(r.logs);
    if (!r.ok) {
      doneErr('导入失败');
      showMsg(r.msg || '导入音效包失败。', '导入音效包');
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
    showErr('导入音效包失败', (e && e.message) || String(e));
  }
}

async function onPackImport() {
  if (st.busyAct || st.busyLoad) return;
  const meta = appState.meta || {};
  const ext = String(meta.spk_ext || '.mwspk').replace(/^\./, '') || 'mwspk';
  let path;
  try {
    path = await invoke('pick_file', { title: '选择音效包文件', exts: [ext] });
  } catch (e) {
    showErr('选择音效包文件', (e && e.message) || String(e));
    return;
  }
  if (!path) return;
  let plan;
  try {
    plan = await invoke('sfx_pack_import_plan', { path });
  } catch (e) {
    showErr('读取音效包失败', (e && e.message) || String(e));
    return;
  }
  if (!plan.ok) {
    infoBox('导入音效包', plan.err || '无法读取音效包文件。');
    return;
  }
  const head = `音效包：${plan.display || basename(path)}${plan.author ? ' · ' + plan.author : ''} · ${plan.count} 条\n\n`;
  if (plan.dup && plan.dup.length) {
    const v = await askButtons({
      title: '导入音效包',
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
  const ok = await confirmBox({ title: '导入音效包', text: head + (plan.confirm || ''), okText: '继续' });
  if (!ok) return;
  await doPackImportExec(path, true);
}

// ---------------------------------------------------------------- 智能匹配

function askThreshold(folder) {
  const rawDef = Number(appState.cfg && appState.cfg.auto_match_min);
  const init = Number.isFinite(rawDef) && rawDef >= 0.1 && rawDef <= 1 ? rawDef : 0.55;
  const api = openModal({
    title: '智能匹配素材',
    plainBody: true,
    bodyHtml: `<div class="field"><label>相似度阈值</label><input class="input" id="amThr" type="text" value="${init.toFixed(2)}" autocomplete="off" spellcheck="false" style="max-width:120px;flex:none"><span class="dim">0.10 ~ 1.00（建议 0.55 ~ 0.70）</span></div>
<div class="opnote" style="margin-top:10px">素材文件夹：${esc(folder)}</div>
<div class="opnote">文件名会自动模糊匹配到 MW 音频名；阈值越低命中越多，也越容易误配。</div>
<label class="checkline" style="margin-top:10px"><input type="checkbox" id="amSave" checked>记住这个阈值</label>`,
    actions: [
      { label: '取消', value: null },
      {
        label: '开始匹配',
        kind: 'primary',
        onClick: (a) => {
          const el = a.body.querySelector('#amThr');
          const n = Number(String((el && el.value) || '').trim().replace(/[，,]/g, '.'));
          if (!Number.isFinite(n) || n < 0.1 || n > 1) {
            toast('阈值要在 0.10 ~ 1.00 之间。', 'err');
            try {
              if (el) {
                el.focus();
                el.select();
              }
            } catch (_) {
              /* ignore */
            }
            return true;
          }
          const v = Math.round(n * 100) / 100;
          const save = a.body.querySelector('#amSave');
          a.close(v);
          if (save && save.checked) {
            try {
              saveCfg('auto_match_min', String(v)).catch(() => {});
            } catch (_) {
              /* ignore */
            }
          }
          return true;
        },
      },
    ],
  });
  // 自动聚焦并选中输入框
  setTimeout(() => {
    try {
      const el = api.body.querySelector('#amThr');
      if (el && !api.closed) {
        el.focus();
        el.select();
      }
    } catch (_) {
      /* ignore */
    }
  }, 30);
  return api.result;
}

function reviewMatches(folder, thr, res) {
  const rows = (res.matches || []).map((m) => {
    const name = m.name || '';
    const cont = m.cont || '';
    const pickable = !!name && !!cont;
    return {
      src: m.src || '',
      name,
      score: Number(m.score) || 0,
      alt: m.alt || '',
      alt_score: Number(m.alt_score) || 0,
      conflict: !!m.conflict,
      reason: m.reason || '',
      kind: m.kind || '',
      cont,
      ok: !!m.ok,
      pickable,
      _on: !!m.ok && pickable,
    };
  });
  rows.sort(
    (a, b) =>
      Number(a.ok) - Number(b.ok) ||
      b.score - a.score ||
      String(a.src).localeCompare(String(b.src)) ||
      String(a.name).localeCompare(String(b.name))
  );

  const okN = rows.filter((m) => m.ok).length;
  const confN = rows.filter((m) => m.conflict).length;
  const stats = res.stats || {};
  const filesN = stats.files != null ? stats.files : res.files != null ? res.files : 0;
  const unmatchedN = stats.unmatched != null ? stats.unmatched : rows.filter((m) => !m.ok).length;

  const trHtml = rows.map((m, i) => {
    const stTxt = m.ok ? '命中' : m.conflict ? '冲突' : '未匹配';
    const cls = [!m.ok ? 'bad' : '', m.conflict ? 'dup' : ''].filter(Boolean).join(' ');
    const altTxt = m.alt ? `${m.alt}${m.alt_score ? '（' + m.alt_score.toFixed(3) + '）' : ''}` : '';
    return `<tr data-i="${i}"${cls ? ` class="${cls}"` : ''}>
<td><input type="checkbox"${m._on && m.pickable ? ' checked' : ''}${m.pickable ? '' : ' disabled'}></td>
<td>${stTxt}</td>
<td title="${esc(m.src)}">${esc(basename(m.src) || '—')}</td>
<td title="${esc(m.name)}">${esc(m.name || '—')}</td>
<td>${m.score.toFixed(3)}</td>
<td title="${esc(m.alt)}">${esc(altTxt)}</td>
<td title="${esc(m.reason)}">${esc(m.reason)}</td>
</tr>`;
  }).join('');

  const bodyHtml = `<div style="margin-bottom:6px">素材 <strong>${filesN}</strong> 个 · 可应用 <strong>${okN}</strong> 条 · 槽位冲突 <strong>${confN}</strong> · 未匹配 <strong>${unmatchedN}</strong> <span class="dim">（阈值 ${thr.toFixed(2)} · 耗时 ${Math.round(Number(res.elapsed_ms) || 0)} ms）</span></div>
<div class="btn-row" style="flex-wrap:wrap;margin-bottom:4px">
  <button type="button" class="btn btn-sm" data-act="allok">全选命中</button>
  <button type="button" class="btn btn-sm" data-act="none">全不选</button>
  <button type="button" class="btn btn-sm" data-act="inv">反选</button>
  <button type="button" class="btn btn-sm" data-act="ge75">只留 ≥0.75</button>
  <button type="button" class="btn btn-sm" data-act="ge60">只留 ≥0.60</button>
</div>
${
  rows.length
    ? `<div class="modal-scroll"><table class="modal-table"><thead><tr><th style="width:30px"></th><th>状态</th><th>素材文件</th><th>→ 匹配到的音频名</th><th>得分</th><th>次优候选</th><th>说明</th></tr></thead><tbody>${trHtml}</tbody></table></div>`
    : '<div class="opnote" style="padding:18px 0;text-align:center">没有找到任何候选匹配。</div>'
}
<div class="opnote" style="margin-top:8px">提示：双击某行可单独切换勾选；未勾选的行不会被应用。素材文件夹：${esc(folder)}</div>`;

  const api = openModal({
    title: '智能匹配复核',
    wide: true,
    plainBody: true,
    bodyHtml,
    actions: [
      { label: '取消', value: null },
      {
        label: '应用选中到替换表',
        kind: 'primary',
        onClick: (a) => {
          const picked = rows
            .filter((m) => m._on && m.pickable)
            .map((m) => ({ src: m.src, name: m.name, cont: m.cont, score: m.score }));
          if (!picked.length) {
            toast('没有勾选任何命中项。', 'err');
            return true;
          }
          a.close(picked);
          return true;
        },
      },
    ],
  });

  const syncBoxes = () => {
    for (const tr of $$('tr[data-i]', api.body)) {
      const m = rows[Number(tr.dataset.i)];
      const cb = tr.querySelector('input[type=checkbox]');
      if (cb && !cb.disabled && m) cb.checked = !!m._on;
    }
  };

  api.body.addEventListener('change', (ev) => {
    const t = ev.target;
    if (!t || t.tagName !== 'INPUT' || t.type !== 'checkbox') return;
    const tr = t.closest('tr[data-i]');
    if (!tr) return;
    const m = rows[Number(tr.dataset.i)];
    if (m && m.pickable) m._on = !!t.checked;
  });

  api.body.addEventListener('click', (ev) => {
    const btn = ev.target && ev.target.closest ? ev.target.closest('button[data-act]') : null;
    if (!btn) return;
    const act = btn.dataset.act;
    if (act === 'allok') {
      for (const m of rows) m._on = !!(m.ok && m.pickable);
    } else if (act === 'none') {
      for (const m of rows) m._on = false;
    } else if (act === 'inv') {
      for (const m of rows) {
        if (m.pickable) m._on = !m._on;
      }
    } else if (act === 'ge75') {
      for (const m of rows) m._on = !!(m.ok && m.pickable && m.score >= 0.75);
    } else if (act === 'ge60') {
      for (const m of rows) m._on = !!(m.ok && m.pickable && m.score >= 0.6);
    }
    syncBoxes();
  });

  api.body.addEventListener('dblclick', (ev) => {
    if (ev.target && ev.target.tagName === 'INPUT') return;
    const tr = ev.target && ev.target.closest ? ev.target.closest('tr[data-i]') : null;
    if (!tr) return;
    const m = rows[Number(tr.dataset.i)];
    if (!m || !m.pickable) return;
    m._on = !m._on;
    syncBoxes();
  });

  return api.result;
}

async function applyMatches(picked) {
  st.busyAct = true;
  syncButtons();
  busy('正在应用匹配结果…');
  try {
    const r = await invoke('sfx_match_apply', { rows: picked });
    st.busyAct = false;
    syncButtons();
    if (r.logs) logLines(r.logs);
    if (r.payload) applyPayload(r.payload, { resetSelection: false });
    if (!r.ok) {
      idle();
      toast('应用匹配失败', 'err');
      return;
    }
    log(`✔ 已应用 ${r.n} 条替换指定`, 'ok');
    doneOk(`已应用 ${r.n} 条`);
    toast(`已应用 ${r.n} 条替换指定`, 'ok');
  } catch (e) {
    st.busyAct = false;
    syncButtons();
    doneErr('应用匹配失败');
    showErr('应用匹配失败', (e && e.message) || String(e));
  }
}

async function onAutoMatch() {
  if (st.busyAct || st.busyLoad) return;
  if (!st.payload || !st.payload.scanned) {
    showMsg('请先扫描音效库。', '智能匹配素材');
    return;
  }
  let folder;
  try {
    folder = await invoke('pick_folder', { title: '选择素材文件夹（文件名会自动模糊匹配到 MW 音频名）' });
  } catch (e) {
    showErr('智能匹配素材', (e && e.message) || String(e));
    return;
  }
  if (!folder) return;
  const thr = await askThreshold(folder);
  if (thr == null) return;
  st.busyAct = true;
  syncButtons();
  busy('正在匹配素材…');
  progressIndet('匹配');
  try {
    const r = await invoke('sfx_match', { folder, threshold: thr });
    st.busyAct = false;
    progressHide();
    syncButtons();
    if (!r || !r.ok) {
      idle();
      showMsg((r && r.msg) || '匹配失败。', '智能匹配素材');
      return;
    }
    idle();
    const picked = await reviewMatches(folder, thr, r);
    if (!picked || !picked.length) return;
    await applyMatches(picked);
  } catch (e) {
    st.busyAct = false;
    progressHide();
    syncButtons();
    doneErr('智能匹配失败');
    showErr('智能匹配素材失败', (e && e.message) || String(e));
  }
}

// ---------------------------------------------------------------- 初始化

export function initSfx() {
  elHint = $('#sfxHint');
  elScan = $('#sfxScan');
  elForce = $('#sfxForce');
  elKv = $('#sfxKv');
  elCats = $('#sfxCats');
  elSrc = $('#sfxSrc');
  elGen = $('#sfxGen');
  elInstall = $('#sfxInstall');
  elRestore = $('#sfxRestore');
  elPackExport = $('#sfxPackExport');
  elPackImport = $('#sfxPackImport');

  elPickRep = $('#sPickRep');
  elBatch = $('#sBatch');
  elAutoMatch = $('#sAutoMatch');
  elEdit = $('#sEdit');
  elAlign = $('#sAlign');
  elPlay = $('#sPlay');
  elExport = $('#sExport');
  elExportFiltered = $('#sExportFiltered');
  elClearSel = $('#sClearSel');
  elClearAll = $('#sClearAll');
  elSelAll = $('#sSelAll');
  elStop = $('#sStop');
  elSearch = $('#sSearch');
  elOnly = $('#sOnly');

  elMeta = $('#sMeta');
  elSelInfo = $('#sSelInfo');
  elTable = $('#sTable');
  elChkAll = $('#sChkAll');
  elBody = $('#sBody');
  elEmpty = $('#sEmpty');

  elScan.addEventListener('click', () => scanLibrary(false));
  elForce.addEventListener('click', () => scanLibrary(true));
  elGen.addEventListener('click', onGen);
  elInstall.addEventListener('click', onInstall);
  elRestore.addEventListener('click', onRestore);
  elPackExport.addEventListener('click', onPackExport);
  elPackImport.addEventListener('click', onPackImport);

  // 类别列表
  elCats.addEventListener('click', (ev) => {
    const btn = ev.target && ev.target.closest ? ev.target.closest('.cat-item[data-cat]') : null;
    if (!btn) return;
    const cat = btn.dataset.cat || '全部';
    if (cat === st.cat) return;
    st.cat = cat;
    st.shown = PAGE;
    renderCats();
    renderTable();
  });

  // 来源
  elSrc.addEventListener('change', () => {
    st.source = elSrc.value || 'all';
    st.shown = PAGE;
    renderTable();
  });

  elPickRep.addEventListener('click', onPickRep);
  elBatch.addEventListener('click', onBatch);
  elAutoMatch.addEventListener('click', onAutoMatch);
  elEdit.addEventListener('click', onEdit);
  elAlign.addEventListener('click', onAlign);
  elPlay.addEventListener('click', () => {
    if (!ensureScanned()) return;
    const row = firstSelectedRow();
    if (!row) {
      toast('请先在列表中选择要试听的音效。', 'err');
      return;
    }
    previewRow(row);
  });
  elExport.addEventListener('click', onExport);
  elExportFiltered.addEventListener('click', onExportFiltered);
  elClearSel.addEventListener('click', onClearSel);
  elClearAll.addEventListener('click', onClearAll);
  elStop.addEventListener('click', () => {
    stopAudio();
    idle();
  });

  elSelAll.addEventListener('click', () => {
    for (const r of st.rendering) st.selected.add(rowKey(r));
    applySelectionToDom();
  });

  elChkAll.addEventListener('change', () => {
    const onNow = elChkAll.checked;
    for (const r of st.rendering) {
      if (onNow) st.selected.add(rowKey(r));
      else st.selected.delete(rowKey(r));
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
  elTable.addEventListener('click', (ev) => {
    const th = ev.target && ev.target.closest ? ev.target.closest('th.sortable') : null;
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
  elBody.addEventListener('click', (ev) => {
    const more = ev.target && ev.target.closest ? ev.target.closest('tr.more') : null;
    if (more) {
      st.shown += 300;
      renderTable();
      return;
    }
    const tr = ev.target && ev.target.closest ? ev.target.closest('tr[data-file]') : null;
    if (!tr) return;
    const key = tr.dataset.file + '\n' + tr.dataset.name;
    const isChk = ev.target.tagName === 'INPUT';
    const want = isChk ? ev.target.checked : !st.selected.has(key);
    if (want) st.selected.add(key);
    else st.selected.delete(key);
    applySelectionToDom();
  });
  elBody.addEventListener('dblclick', (ev) => {
    if (ev.target && ev.target.tagName === 'INPUT') return;
    const tr = ev.target && ev.target.closest ? ev.target.closest('tr[data-file]') : null;
    if (!tr) return;
    if (!ensureScanned()) return;
    const row = rowFromTr(tr);
    if (row) previewRow(row);
  });

  // Ctrl+F 聚焦搜索
  window.addEventListener('keydown', (ev) => {
    if (!ev.ctrlKey || ev.altKey || ev.metaKey) return;
    if (String(ev.key).toLowerCase() !== 'f') return;
    const pane = $('#pane-sfx');
    if (!pane || !pane.classList.contains('active')) return;
    ev.preventDefault();
    elSearch.focus();
    elSearch.select();
  });

  on('payload:sfx', (p) => applyPayload(p, { resetSelection: false }));
  onTab('sfx', autoScanOnce);

  updateSortArrows();
  renderAll();
}
