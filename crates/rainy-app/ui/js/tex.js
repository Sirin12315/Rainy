// Rainy 贴图 · 三维页：单位列表、缩略图、Three.js 涂装视口、写入/还原。

import {
  $, $$, esc, invoke, on, log, toast, busy, doneOk, doneErr,
  showErr, infoBox, confirmBox, hasModal, openModal, onTab, switchTab, listen,
} from './core.js';
import { appState, buildIndex, refreshStatus } from './status.js';
import { createViewer } from './scene.js';

const state = {
  units: [],
  filter: '全部',
  query: '',
  curId: null,
  loading: false,
  loaded: false,
  writable: false,
  modified: false,
  undo: 0,
  redo: 0,
  dirty: false,
  busyStep: false,
  listError: '',
  tool: 0,
  color: [255, 70, 70],
  brush: 12,
  textSize: 48,
  writeBusy: false,
  restoreBusy: false,
  hasAnim: false,
  equips: [],
};

let viewer = null;
const thumbCache = new Map();
const thumbFailed = new Set();
const thumbQueued = new Set();
const thumbQueue = [];
let thumbActive = 0;
let thumbObserver = null;

let elCount, elInfo, elFilters, elList, elNote, elNoteText, elRebuild;
let elVpStatus, elLoading, elLoadingText, elError, elVpUnitName, elWrite, elRestore;
let elUndo, elRedo, elToolSeg, elSwatch, elColor, elRange, elVal, elAnim, elAnimPanel, elHint;
let elSwatches, elMinus, elPlus;
let elSearchBox, elSearch, elSearchClear;
let elTextSub, elTextVal, elTextRange, elTextMinus, elTextPlus;
let elColorMore, elPalette, elCpSv, elCpSvBase, elCpSvHandle, elCpHue, elCpHueHandle, elCpPreview, elCpHex;
let elEquipPanel, elEquipList, elEquipCount;
let elImgAdjust, elImgScaleRange, elImgScaleVal, elImgSpinRange, elImgSpinVal;
let elPlaceBar, elPlaceTitle, elPlaceInfo, elPlaceOk;
let elEpBar, elEpTitle, elEpTabs, elEpState, elEpSave, elEpRestore, elEpBack;

// 单件装备涂装模式（null = 整船编辑）；形状见 startEquipPaintOn
let equipUI = null;

const ANIM_COND_ZH = { game: '游戏', menu: '菜单', ismainmenu: '菜单', battle: '战斗', isbattle: '战斗', underwater: '水下' };
const ANIM_KIND_ZH = {
  missileBay: '导弹舱', aaMissile: '防空导弹舱', missileLauncher: '导弹发射器', torpedo: '鱼雷', torpedoLauncher: '鱼雷发射器',
  antiAir: '防空', grenade: '榴弹发射器', machineGun: '机炮', autoCannon: '自动机炮', launcher: '发射器', common: '通用',
  fighter: '战斗机', bomber: '轰炸机', drone: '无人机', strikeFighter: '攻击机', helicopter: '直升机', uuv: '无人艇',
  hatch: '舱门', gear: '起落架', forsage: '加力', hover: '悬停', base: '基础模式', underwater: '潜航', uwFlag: '潜航旗',
};
const ANIM_POS_ZH = { center: '中央', central: '中央', middle: '中部', sides: '两侧', side: '两侧', left: '左侧', right: '右侧', front: '前部', back: '后部', rear: '后部', top: '顶部', bottom: '底部', upper: '上部', lower: '下部', all: '全部' };
const ANIM_KIND_START = /^(?:missile|missle|missles|issile|torpedo|edolauncher|antiair|antiait|antyair|aintiair|grenade|machine|autocannon|autocan|cannon|forsage|forsge|hover|fly|landing|underwater|flagunderwater|flag|radar|lift|elevator|hatch|centralhatch|gear|base|speed|normal|break|retract|drone|fighter|strike|bomber|helicopter|common|launcher|unmanned|idle|battlemode)/i;
const ANIM_LEFT_KEY = /^(?:missilebattery.*|missilelauncher.*|missile.*|missle.*|missles.*|torpedolauncher.*|torpedobattery.*|torpedo.*|edolauncher.*|antiair.*|antiait.*|antyair.*|aintiair.*|grenadelauncher.*|grenade.*|machinegun.*|autocannon.*|autocanon.*|cannon.*|forsage.*|forsge.*|hovermode.*|hover.*|flymode.*|landingmode.*|underwater.*|flagunderwater.*|radar.*|hatches.*|hatch.*|centralhatch.*|gear.*|basestate.*|base.*|speed.*|normal.*|break|retract|drone.*|fighters?.*|bombers?.*|strikefighter.*|helicopters?.*|common.*|launcher.*|unmannedvessel.*|idle.*|battlemode.*|elevator.*|lift.*|state|defaut|off|on)$/i;
const ANIM_MODE_KINDS = new Set(['landing', 'fly', 'retract', 'flyTrans', 'hoverMode', 'speed', 'speedGear', 'underwaterDirect', 'battle', 'idle', 'move', 'radar', 'lift', 'elevator']);

function animStripPrefix(s) {
  let t = s;
  for (let i = 0; i < 3; i++) {
    const p = t.indexOf('_');
    if (p <= 0) break;
    const left = t.slice(0, p);
    const rest = t.slice(p + 1);
    if (!rest || ANIM_LEFT_KEY.test(left)) break;
    if (!ANIM_KIND_START.test(rest) && !/^[\s_-]*(on|off)$/i.test(rest) && !/^(landingmode|flymode|flyidle|flyforward|idlefly|idlemode|hovermode|hover|idle|retract|underwater|underwaterflags|battlemode.*|normalspeed|forsage|break|speed.*|radar.*|lift.*|elevator.*|stay|move|backwards|base|common.*|unmannedvessel.*|state|defaut)/i.test(rest)) break;
    t = rest;
  }
  return t;
}

function animCanonKind(baseRaw) {
  let k = String(baseRaw || '').toLowerCase().replace(/[^a-z0-9]/g, '');
  let pos = '', pm;
  if ((pm = /(center|central|middle|sides|side|left|right|front|rear|top|bottom|upper|lower|all)$/.exec(k))) { pos = pm[1]; k = k.slice(0, pm.index); }
  else if (/^central/.test(k)) { pos = 'central'; k = k.slice(7); }
  let kind = '';
  if (/antiair|antiait|antyair|aintiair/.test(k) && /missile|missle|issile/.test(k)) kind = 'aaMissile';
  else if (/antiair|antiait|antyair|aintiair/.test(k)) kind = 'antiAir';
  else if (/torpedo|edolauncher/.test(k)) kind = /launcher|battery/.test(k) ? 'torpedoLauncher' : 'torpedo';
  else if (/missile|missle|issile/.test(k)) kind = /launcher/.test(k) ? 'missileLauncher' : 'missileBay';
  else if (/unmanned|uuv/.test(k)) kind = 'uuv';
  else if (/base/.test(k)) kind = 'base';
  else if (/grenade/.test(k)) kind = 'grenade';
  else if (/machine|autocannon|autocan|cannon/.test(k)) kind = /autocannon|autocan/.test(k) ? 'autoCannon' : 'machineGun';
  else if (/forsage|forsge/.test(k)) kind = 'forsage';
  else if (/hover/.test(k)) kind = 'hover';
  else if (/hatch/.test(k)) kind = 'hatch';
  else if (/gear/.test(k)) kind = 'gear';
  else if (/radar/.test(k)) kind = 'radar';
  else if (/strikefighter/.test(k)) kind = 'strikeFighter';
  else if (/fighter/.test(k)) kind = 'fighter';
  else if (/bomber/.test(k)) kind = 'bomber';
  else if (/drone/.test(k)) kind = 'drone';
  else if (/helicopter/.test(k)) kind = 'helicopter';
  else if (/common/.test(k)) kind = 'common';
  else if (/launcher/.test(k)) kind = 'launcher';
  else if (/flag/.test(k)) kind = 'uwFlag';
  else if (/underwater/.test(k)) kind = 'underwater';
  return { kind, pos };
}

function animParseState(raw) {
  let s = String(raw == null ? '' : raw).trim().replace(/[{}]/g, '');
  let cond = '', m;
  for (let i = 0; i < 4; i++) {
    const mm = /[_\s-]*\(?\s*(isMainMenu|IsMainMenu|isBattle|IsBattle|Battle|Game|Menu|Underwater)\s*\)?$/i.exec(s);
    if (!mm) break;
    const rest = s.slice(0, mm.index);
    if (rest.length < 3) break;
    if (!cond) cond = mm[1];
    s = rest;
  }
  s = animStripPrefix(s).replace(/[()]/g, '').trim().replace(/^[_\s-]+|[_\s-]+$/g, '');
  const out = { kind: '', act: '', id: null, pos: '', cond, mode: '', bare: false, clean: '' };
  if (/^landingmode$/i.test(s)) { out.kind = 'landing'; out.mode = '着陆模式'; return out; }
  if (/^flymode$/i.test(s)) { out.kind = 'fly'; out.mode = '飞行模式'; return out; }
  if (/^flymode(?:on)?transition$/i.test(s) || /^flymodetransition(on|off)$/i.test(s)) { out.kind = 'flyTrans'; out.mode = '飞行过渡'; return out; }
  if (/^(flyidle|idlefly)$/i.test(s)) { out.kind = 'hoverMode'; out.mode = '悬停待机'; return out; }
  if (/^flyforward$/i.test(s)) { out.kind = 'hoverMode'; out.mode = '前飞'; return out; }
  if (/^idlemode$/i.test(s)) { out.kind = 'hoverMode'; out.mode = '悬停待机'; return out; }
  if (/^hovermode$/i.test(s)) { out.kind = 'hoverMode'; out.mode = '悬停'; return out; }
  if (/^hover$/i.test(s)) { out.kind = 'hoverMode'; out.mode = '悬停'; return out; }
  if (/^retract$/i.test(s)) { out.kind = 'retract'; out.mode = '收起'; return out; }
  if (/^hovermodetransition(on|off)?$/i.test(s)) { out.kind = 'hover'; out.act = 'trans'; return out; }
  if (/^normalspeed$/i.test(s)) { out.kind = 'speed'; out.mode = '常规速度'; return out; }
  if (/^forsage$/i.test(s)) { out.kind = 'forsage'; out.act = 'on'; return out; }
  if (/^break$/i.test(s)) { out.kind = 'speed'; out.mode = '减速板'; return out; }
  if ((m = /^speed(minus|[-_])?(\d+)$/i.exec(s))) { out.kind = 'speedGear'; out.id = Number(m[2]); out.mode = m[1] ? '倒车' : (({ 0: '停船', 1: '低速', 2: '高速' })[m[2]] || `档位 ${m[2]}`); return out; }
  if (/^idle$/i.test(s)) { out.kind = 'idle'; out.mode = '待机'; return out; }
  if (/^underwater$/i.test(s)) { out.kind = 'underwaterDirect'; out.mode = '潜航'; return out; }
  if (/^underwaterflags$/i.test(s)) { out.kind = 'uwFlag'; out.mode = '潜航旗'; return out; }
  if (/^battlemode(on|off)?$/i.test(s)) { out.kind = 'battle'; out.mode = '战斗模式'; return out; }
  if (/^stay$/i.test(s)) { out.kind = 'move'; out.mode = '停留'; return out; }
  if (/^move$/i.test(s)) { out.kind = 'move'; out.mode = '移动'; return out; }
  if (/^backwards$/i.test(s)) { out.kind = 'move'; out.mode = '倒车'; return out; }
  if (/^base$/i.test(s)) { out.kind = 'base'; out.mode = '默认'; return out; }
  if ((m = /^radar_(down|up)$/i.exec(s))) { out.kind = 'radar'; out.mode = m[1].toLowerCase() === 'down' ? '降下' : '升起'; return out; }
  if ((m = /^lift_(down|up)$/i.exec(s))) { out.kind = 'lift'; out.mode = m[1].toLowerCase() === 'down' ? '降下' : '升起'; return out; }
  if ((m = /^elevator[_-]?(idle|up|down)$/i.exec(s))) { out.kind = 'elevator'; out.mode = m[1].toLowerCase() === 'up' ? '升起' : m[1].toLowerCase() === 'down' ? '降下' : '待机'; return out; }
  if (/^(defaut|default)$/i.test(s)) { out.mode = '默认'; return out; }
  if (/^state$/i.test(s)) { out.mode = '状态'; return out; }
  if (/^(antiair|antiait|antyair|aintiair)$/i.test(s)) { out.kind = 'antiAir'; out.mode = '防空'; return out; }

  let pos2 = '';
  if ((m = /^(.*?(?:off|on))[_\s-]*(middle|center|central|sides?|left|right|front|back|rear|top|bottom|all)$/i.exec(s))) { s = m[1]; pos2 = m[2].toLowerCase(); }
  let id = null;
  if ((m = /^(.*?)[_\s-]*(\d+)$/.exec(s)) && m[1].length >= 2) { id = Number(m[2]); s = m[1]; }
  let act = '', base = s;
  if ((m = /^(.*?)[_\s-]*(on|off)[_\s-]*to[_\s-]*(on|off)$/i.exec(s))) { base = m[1]; act = m[2].toLowerCase() === 'on' ? 'on2off' : 'off2on'; }
  else if ((m = /^(.*?)[_\s-]*transition[_\s-]*(on|off)?$/i.exec(s))) { base = m[1]; act = m[2] ? 't' + m[2].toLowerCase() : 'trans'; }
  else if ((m = /^(.*?)[_\s-]*(on|off)$/i.exec(s))) { base = m[1]; act = m[2].toLowerCase(); }
  if ((m = /[_\s-]*id\s*(\d+)/i.exec(base))) { if (id == null) id = Number(m[1]); base = base.replace(m[0], ''); }
  if ((m = /\d+/.exec(base))) { if (id == null) id = Number(m[0]); base = base.replace(/\d+/g, ''); }
  if ((m = /^(.*?)[_\s-]?(menu|game|battle|mainmenu|ismainmenu)$/i.exec(base)) && m[1].length >= 3) { if (!cond) cond = m[2]; base = m[1]; }
  base = base.replace(/[_\s-]+/g, ' ').trim();
  if (!base || /^(on|off)$/i.test(base)) {
    if (act) { out.bare = true; out.act = act; out.cond = ''; return out; }
    out.id = id;
    return out;
  }
  const ck = animCanonKind(base);
  out.kind = ck.kind;
  out.pos = pos2 || ck.pos;
  out.act = act;
  out.id = id;
  out.clean = base;
  return out;
}

function animCondText(p) {
  return p.cond ? `(${ANIM_COND_ZH[p.cond.toLowerCase()] || p.cond})` : '';
}

function animLabelPair(p) {
  const zh = ANIM_KIND_ZH[p.kind] || '';
  const pos = p.pos ? ANIM_POS_ZH[p.pos] || '' : '';
  const idt = p.id != null ? ` ${p.id}` : '';
  const cond = animCondText(p);
  if (p.mode) return { full: ['radar', 'lift', 'elevator'].includes(p.kind) ? `${zh}${p.mode}${cond}` : `${p.mode}${cond}`, short: p.kind === 'base' ? null : `${p.mode}${cond}` };
  if (p.bare) return { full: p.act === 'on' ? '开' : '关', short: p.act === 'on' ? '开' : '关' };
  if (p.act === 'trans') return { full: `${zh}${pos}过渡${cond}`, short: pos ? null : `过渡${cond}` };
  if (p.act === 'ton') return { full: `${zh}${pos}过渡开${cond}`, short: pos ? null : `过渡开${cond}` };
  if (p.act === 'toff') return { full: `${zh}${pos}过渡关${cond}`, short: pos ? null : `过渡关${cond}` };
  if (p.act === 'on2off') return { full: `${zh}${pos}开→关${cond}`, short: pos ? null : `开→关${cond}` };
  if (p.act === 'off2on') return { full: `${zh}${pos}关→开${cond}`, short: pos ? null : `关→开${cond}` };
  if (p.act === 'on' || p.act === 'off') {
    const d = p.act === 'on' ? '开' : '关';
    const dl = p.act === 'on' ? '开启' : '关闭';
    if (p.kind === 'hatch') {
      const head = `${pos}${p.id != null ? `${p.id} 号` : ''}舱门`;
      return { full: `${head}${d}${cond}`, short: pos || p.id != null ? null : `${dl}${cond}` };
    }
    if (!zh) return { full: `${p.clean ? `状态 ${p.clean}` : '状态'}${p.act === 'on' ? ' 开' : ' 关'}${cond}`, short: null };
    return { full: `${zh}${pos}${d}${idt}${cond}`, short: pos ? null : `${dl}${idt}${cond}` };
  }
  if (p.kind === 'gear' && p.id != null) return { full: `${zh} ${p.id}${cond}`, short: `档位 ${p.id}${cond}` };
  if (p.kind && zh) return { full: `${zh}${p.kind === 'hatch' || p.kind === 'gear' ? '' : idt}${cond}`, short: null };
  const fb = p.clean || (p.id != null ? String(p.id) : '');
  if (/^game$/i.test(fb) || /^menu$/i.test(fb)) return { full: fb.toLowerCase() === 'game' ? '游戏内' : '菜单内', short: null };
  return { full: `${fb ? `状态 ${fb}` : '状态'}${cond}`, short: null };
}

function animLayerInfo(names) {
  const ps = names.map((n) => animParseState(n));
  const pairs = ps.map((p) => {
    if (p.kind === 'idle' && ps.some((q) => q.kind === 'underwaterDirect' || q.kind === 'uwFlag')) return { full: '浮航', short: '浮航' };
    if (p.kind === 'base' && ps.some((q) => q.kind === 'move')) return { full: '前进', short: '前进' };
    return animLabelPair(p);
  });
  const kinds = [...new Set(ps.map((p) => p.kind).filter(Boolean))];
  const k = kinds[0];
  const single = kinds.length === 1 && !ANIM_MODE_KINDS.has(k);
  const hasOn = ps.some((p) => p.kind === k && p.act === 'on');
  const hasOff = ps.some((p) => p.kind === k && p.act === 'off');
  const labels = ps.map((p, i) => {
    if (single && pairs[i].short) return pairs[i].short;
    if (single && p.kind === k && !p.act && k === 'base') {
      if (hasOn && !hasOff) return '关闭';
      if (hasOff && !hasOn) return '开启';
    }
    return pairs[i].full;
  });
  const seen = {};
  const uniq = labels.map((l) => { seen[l] = (seen[l] || 0) + 1; return seen[l] > 1 ? `${l} ${seen[l]}` : l; });
  return { labels: uniq, kinds };
}

function animLayerTitle(info) {
  const k = new Set(info.kinds);
  const has = (...xs) => xs.some((x) => k.has(x));
  const only = (...xs) => k.size > 0 && [...k].every((x) => xs.includes(x));
  const craft = ['fighter', 'bomber', 'drone', 'strikeFighter', 'helicopter', 'uuv'];
  const weapons = ['missileBay', 'aaMissile', 'missileLauncher', 'torpedo', 'torpedoLauncher', 'antiAir', 'grenade', 'machineGun', 'autoCannon', 'launcher'];
  if (!k.size) return '开关';
  if (has('landing', 'fly', 'retract', 'flyTrans')) return '飞行姿态';
  if (only('hoverMode', 'lift')) return has('lift') && has('hoverMode') ? '悬停起降' : has('lift') ? '升降台' : '悬停模式';
  if (only('idle', 'hoverMode') && has('hoverMode')) return '悬停模式';
  if (only('speedGear')) return '航速档位';
  if (only('speed', 'forsage', 'hover') && (has('speed') || (has('forsage') && has('hover')))) return '动力模式';
  if (only('forsage')) return '加力';
  if (only('hover')) return '悬停';
  if (only('radar')) return '雷达';
  if (only('lift')) return '升降台';
  if (only('elevator')) return '升降机';
  if (only('underwater')) return '潜航';
  if (only('uwFlag')) return '潜航旗';
  if (only('underwater', 'underwaterDirect', 'uwFlag', 'idle') && has('underwater', 'underwaterDirect', 'uwFlag')) return '潜航状态';
  if (only('battle', 'idle') && has('battle')) return '战斗状态';
  if (only('move')) return '移动状态';
  if (only('move', 'base', 'idle') && has('move')) return '航行状态';
  if (only('base', 'idle')) return has('base') ? '基础模式' : '';
  if (only(...craft)) return k.size === 1 ? (k.has('uuv') ? '无人艇' : `${ANIM_KIND_ZH[[...k][0]]}舱门`) : '舰载机舱门';
  if (only('hatch')) return '舱门';
  if (only('gear')) return '起落架';
  if (only('gear', 'hatch')) return '起落架与舱门';
  if (only(...weapons)) return k.size === 1 ? ANIM_KIND_ZH[[...k][0]] : '武器系统';
  if (only('common')) return '通用';
  if (only(...weapons, ...craft)) return '舰载机与武器';
  if (only(...weapons, 'hatch')) return '舱门与武器';
  if (only(...craft, 'hatch')) return '舱门与舰载机';
  if (only(...weapons, 'speedGear', 'speed')) return '武器与动力';
  if (only(...weapons, 'battle', 'idle')) return '战斗与武器';
  return '';
}

// 锁定装备自带状态机（弹仓/发射架展开收起）：状态名多为引擎里的英文标记，这里给常用名配中文
const EQUIP_STATE_ZH = {
  idle: '收起', default: '收起', closed: '收起', close: '收起', stowed: '收起', retract: '收起',
  selected: '展开', open: '展开', opened: '展开', deploy: '展开', deployed: '展开',
  activated: '展开', active: '展开',
  isgamemode: '展开·游戏内', activatedingame: '展开·游戏内', activatedinbattle: '展开·游戏内',
  activatedinmainmenu: '展开·菜单', activatedinmenu: '展开·菜单',
  unselected: '收起·过渡', deactivated: '收起·过渡', deactivate: '收起·过渡', closing: '收起·过渡', undeploy: '收起·过渡',
};

function equipStateLabel(raw) {
  const s = String(raw == null ? '' : raw).trim();
  const key = s.toLowerCase().replace(/[^a-z0-9]/g, '');
  if (EQUIP_STATE_ZH[key]) return EQUIP_STATE_ZH[key];
  const pair = animLabelPair(animParseState(s));
  const full = pair && pair.full ? pair.full : '';
  if (full && !full.startsWith('状态')) return full;
  return s || '—';
}

function equipAnimHtml(anim) {
  const layers = anim && Array.isArray(anim.layers) ? anim.layers : [];
  if (!layers.length) return '';
  return layers
    .map((L, li) => {
      const states = (L && L.states) || [];
      if (!states.length) return '';
      const def = Math.max(0, Math.min(states.length - 1, ((L && L.default) | 0) || 0));
      const names = states.map((s) => (s && s.name) || '');
      const title = animLayerTitle(animLayerInfo(names)) || '展开状态';
      const btns = states
        .map((s, si) => {
          const dis = !(Number.isInteger(s.clip) && s.clip >= 0);
          const tip = `${s.name || ''}${s.sp && Number(s.sp) !== 1 ? ` · 速度 ${s.sp}` : ''}`;
          return `<button type="button" data-eq-state="${si}" class="${si === def ? 'on' : ''}" ${dis ? 'disabled' : ''} title="${esc(tip)}">${esc(equipStateLabel(s.name))}</button>`;
        })
        .join('');
      return `<div class="vp-anim-group" data-eq-layer="${li}"><span class="vp-anim-label">${esc(title)}</span><div class="seg vp-anim-seg">${btns}</div></div>`;
    })
    .join('');
}

function renderAnim(anim) {
  if (!elAnim) return;
  const layers = anim && Array.isArray(anim.layers) ? anim.layers : [];
  if (!layers.length) {
    elAnim.hidden = true;
    elAnim.innerHTML = '';
    if (elAnimPanel) elAnimPanel.classList.add('hidden');
    return;
  }
  const infos = layers.map((L) => animLayerInfo(((L && L.states) || []).map((s) => s && s.name)));
  const bases = infos.map((inf, i) => animLayerTitle(inf) || `控制组 ${i + 1}`);
  const totals = {};
  for (const b of bases) totals[b] = (totals[b] || 0) + 1;
  const seen = {};
  elAnim.innerHTML = layers
    .map((L, li) => {
      const base = bases[li];
      seen[base] = (seen[base] || 0) + 1;
      const label = totals[base] > 1 ? `${base} ${seen[base]}` : base;
      const states = (L && L.states) || [];
      const def = Math.max(0, Math.min(states.length - 1, ((L && L.default) | 0) || 0));
      const labs = infos[li].labels;
      const btns = states
        .map((s, si) => {
          const dis = !(Number.isInteger(s.clip) && s.clip >= 0);
          const tip = `${s.name || ''}${s.lp ? ' · 循环' : ''}${s.sp && Number(s.sp) !== 1 ? ` · 速度 ${s.sp}` : ''}`;
          return `<button type="button" data-state="${si}" class="${si === def ? 'on' : ''}" ${dis ? 'disabled' : ''} title="${esc(tip)}">${esc(labs[si] || s.name || '—')}</button>`;
        })
        .join('');
      return `<div class="vp-anim-group" data-layer="${li}"><span class="vp-anim-label">${esc(label)}</span><div class="seg vp-anim-seg">${btns}</div></div>`;
    })
    .join('');
  elAnim.hidden = false;
  if (elAnimPanel) elAnimPanel.classList.remove('hidden');
}

function syncAnimUi() {
  if (!elAnim || elAnim.hidden) return;
  const cur = viewer && viewer.getAnimState ? viewer.getAnimState() : null;
  if (!cur) return;
  for (const grp of $$('.vp-anim-group', elAnim)) {
    const li = Number(grp.dataset.layer);
    for (const b of $$('button[data-state]', grp)) {
      b.classList.toggle('on', Number(b.dataset.state) === cur[li]);
    }
  }
}

const rgbToHex = (rgb) =>
  '#' + rgb.slice(0, 3).map((v) => Math.max(0, Math.min(255, Number(v) | 0)).toString(16).padStart(2, '0')).join('');

function parseHex(hex) {
  const m = /^#?([0-9a-f]{6})$/i.exec(String(hex || '').trim());
  if (!m) return null;
  const n = parseInt(m[1], 16);
  return [(n >> 16) & 255, (n >> 8) & 255, n & 255];
}

function rgbToHsv(rgb) {
  const r = rgb[0] / 255, g = rgb[1] / 255, b = rgb[2] / 255;
  const max = Math.max(r, g, b), min = Math.min(r, g, b);
  const d = max - min;
  let h = 0;
  if (d > 1e-6) {
    if (max === r) h = ((g - b) / d) % 6;
    else if (max === g) h = (b - r) / d + 2;
    else h = (r - g) / d + 4;
    h *= 60;
    if (h < 0) h += 360;
  }
  return [h, max <= 1e-6 ? 0 : d / max, max];
}

function hsvToRgb(h, s, v) {
  h = ((h % 360) + 360) % 360;
  s = Math.max(0, Math.min(1, s));
  v = Math.max(0, Math.min(1, v));
  const c = v * s;
  const x = c * (1 - Math.abs(((h / 60) % 2) - 1));
  const m = v - c;
  let r = 0, g = 0, b = 0;
  if (h < 60) { r = c; g = x; }
  else if (h < 120) { r = x; g = c; }
  else if (h < 180) { g = c; b = x; }
  else if (h < 240) { g = x; b = c; }
  else if (h < 300) { r = x; b = c; }
  else { r = c; b = x; }
  return [Math.round((r + m) * 255), Math.round((g + m) * 255), Math.round((b + m) * 255)];
}

function curItem() {
  return state.curId == null ? null : state.units.find((u) => u.id === state.curId) || null;
}

// ---------------------------------------------------------------- 缩略图懒加载

function applyThumb(id) {
  const url = thumbCache.get(id);
  if (!url) return;
  const list = elList;
  if (!list) return;
  for (const card of $$('.unit-card', list)) {
    if (card.dataset.id !== id) continue;
    const box = card.querySelector('.unit-thumb');
    if (box && !box.querySelector('img')) {
      box.textContent = '';
      const img = new Image();
      img.alt = '';
      img.src = url;
      box.appendChild(img);
    }
  }
}

function pumpThumbs() {
  while (thumbActive < 3 && thumbQueue.length) {
    const id = thumbQueue.shift();
    thumbActive++;
    (async () => {
      try {
        if (thumbCache.has(id)) {
          applyThumb(id);
          return;
        }
        const r = await invoke('get_thumb', { id });
        if (r && r.ok && r.png) {
          thumbCache.set(id, 'data:image/png;base64,' + r.png);
          applyThumb(id);
        } else {
          thumbFailed.add(id);
        }
      } catch (_) {
        thumbFailed.add(id);
      } finally {
        thumbQueued.delete(id);
      }
    })().finally(() => {
      thumbActive--;
      pumpThumbs();
    });
  }
}

function queueThumb(id) {
  if (thumbCache.has(id)) {
    applyThumb(id);
    return;
  }
  if (thumbFailed.has(id) || thumbQueued.has(id)) return;
  thumbQueued.add(id);
  thumbQueue.push(id);
  pumpThumbs();
}

async function refreshThumb(id) {
  thumbCache.delete(id);
  thumbFailed.delete(id);
  try {
    const r = await invoke('get_thumb', { id });
    if (r && r.ok && r.png) {
      thumbCache.set(id, 'data:image/png;base64,' + r.png);
      applyThumb(id);
    } else {
      thumbFailed.add(id);
    }
  } catch (_) {
    thumbFailed.add(id);
  }
}

// ---------------------------------------------------------------- 列表渲染

function renderIndexNote() {
  if (!elNote) return;
  const s = appState.status;
  if (!s) {
    elNote.classList.add('hidden');
    return;
  }
  const idx = s.index;
  if (!idx) {
    elNote.classList.remove('hidden');
    elNoteText.textContent = s.game_dir_ok ? '还没有贴图索引，需要先建立索引。' : '请先设置正确的游戏目录，再建立贴图索引。';
    elRebuild.textContent = '建立索引';
    elRebuild.disabled = !s.game_dir_ok || !!appState._building;
  } else if (idx.stale) {
    elNote.classList.remove('hidden');
    elNoteText.textContent = `贴图索引已过期（游戏文件有变动），当前 ${idx.count} 个单位，建议重建。`;
    elRebuild.textContent = '重建索引';
    elRebuild.disabled = !!appState._building;
  } else {
    elNote.classList.add('hidden');
    elRebuild.disabled = !!appState._building;
  }
}

function categories() {
  const cats = [];
  for (const u of state.units) {
    const c = u.catcn || '其他';
    if (!cats.includes(c)) cats.push(c);
  }
  return cats;
}

function renderFilters() {
  const cats = categories();
  if (!state.units.length) {
    elFilters.innerHTML = '';
    return;
  }
  const total = state.units.length;
  const items = [{ c: '全部', n: total }];
  for (const c of cats) items.push({ c, n: state.units.filter((u) => (u.catcn || '其他') === c).length });
  elFilters.innerHTML = items
    .map((it) => `<button type="button" class="chipbtn${state.filter === it.c ? ' on' : ''}" data-cat="${esc(it.c)}">${esc(it.c)} ${it.n}</button>`)
    .join('');
}

function cardHtml(u) {
  const label = u.label || u.name || u.id;
  const sub = u.name && u.name !== label ? u.name : u.id;
  const url = thumbCache.get(u.id);
  const thumb = url ? `<img alt="" src="${url}">` : esc(u.catcn || '—');
  return `<button type="button" class="unit-card${u.id === state.curId ? ' active' : ''}" data-id="${esc(u.id)}" title="${esc(u.id)}">
  <span class="unit-thumb">${thumb}</span>
  <div class="uc-text"><div class="uc-label">${esc(label)}</div><div class="uc-sub">${esc(sub)}</div></div>
  ${u.modified ? '<span class="uc-dot" title="已修改过"></span>' : ''}
</button>`;
}

function matchQuery(u, q) {
  if (!q) return true;
  const hay = `${u.label || ''} ${u.name || ''} ${u.id || ''} ${u.catcn || ''} ${u.subcn || ''}`.toLowerCase();
  return q.split(/\s+/).every((w) => hay.includes(w));
}

function syncSearchUi() {
  if (!elSearchBox || !elSearch) return;
  const has = !!elSearch.value;
  elSearchBox.classList.toggle('has-value', has);
  if (elSearchClear) elSearchClear.classList.toggle('hidden', !has);
}

function renderList() {
  if (thumbObserver) {
    try {
      thumbObserver.disconnect();
    } catch (_) {
      /* ignore */
    }
    thumbObserver = null;
  }
  const total = state.units.length;
  if (!total) {
    elCount.textContent = '';
    const hasIdx = !!(appState.status && appState.status.index);
    const msg = hasIdx ? '索引里没有可显示的单位。' : '还没有贴图索引。<br>点上方按钮建立索引后再来选单位。';
    elList.innerHTML = `<div class="empty">${msg}</div>`;
    return;
  }
  const q = state.query.trim().toLowerCase();
  const inCat = state.units.filter((u) => state.filter === '全部' || (u.catcn || '其他') === state.filter);
  const filtered = q ? inCat.filter((u) => matchQuery(u, q)) : inCat;
  elCount.textContent = q ? `${filtered.length} / ${total}` : `共 ${total}`;
  if (!filtered.length) {
    elList.innerHTML = `<div class="empty">${q ? '没有匹配的单位。' : '这个分类下没有单位。'}</div>`;
    return;
  }
  elList.innerHTML = filtered.map(cardHtml).join('');

  if (typeof IntersectionObserver === 'function') {
    thumbObserver = new IntersectionObserver(
      (entries) => {
        for (const en of entries) {
          if (!en.isIntersecting) continue;
          const id = en.target.dataset.id;
          if (!id) continue;
          thumbObserver.unobserve(en.target);
          queueThumb(id);
        }
      },
      { root: elList, rootMargin: '160px 0px' }
    );
    for (const card of $$('.unit-card', elList)) thumbObserver.observe(card);
  } else {
    for (const u of filtered) queueThumb(u.id);
  }
}

function updateCardActive() {
  for (const card of $$('.unit-card', elList)) {
    card.classList.toggle('active', card.dataset.id === state.curId);
  }
}

function setCardModified(id, modified) {
  for (const card of $$('.unit-card', elList)) {
    if (card.dataset.id !== id) continue;
    const has = !!card.querySelector('.uc-dot');
    if (modified && !has) {
      const dot = document.createElement('span');
      dot.className = 'uc-dot';
      dot.title = '已修改过';
      card.appendChild(dot);
    } else if (!modified && has) {
      const old = card.querySelector('.uc-dot');
      if (old) old.remove();
    }
  }
}

function renderInfo() {
  if (!elInfo) return;
  const u = curItem();
  if (!u) {
    elInfo.innerHTML = '<div class="ui-empty">从下方列表选一个单位开始涂装</div>';
    return;
  }
  const tags = [];
  if (u.catcn) tags.push(`<span class="badge badge-accent">${esc(u.catcn)}</span>`);
  if (u.subcn) tags.push(`<span class="badge">${esc(u.subcn)}</span>`);
  if (u.w && u.h) tags.push(`<span class="badge">${u.w}×${u.h}</span>`);
  if (u.fmtn) tags.push(`<span class="badge">${esc(u.fmtn)}</span>`);
  if (u.mips) tags.push(`<span class="badge">mip ${u.mips}</span>`);
  if (u.modified) tags.push('<span class="badge badge-mod" title="已写入过自定义涂装">已修改</span>');
  if (!u.writable) tags.push('<span class="badge badge-warn" title="该贴图格式不支持写入">只读</span>');
  if (u.shared > 1) tags.push(`<span class="badge" title="这张贴图被多个单位共用">共享 ×${u.shared}</span>`);
  if (u.parts > 1) tags.push(`<span class="badge" title="该单位由多个部件拼合">部件 ${u.parts}</span>`);
  elInfo.innerHTML =
    `<div class="ui-name" title="${esc(u.label || u.name || u.id)}">${esc(u.label || u.name || u.id)}</div>` +
    `<div class="ui-id" title="${esc(u.id)}">${esc(u.id)}</div>` +
    `<div class="ui-tags">${tags.join('')}</div>`;
}

// ---------------------------------------------------------------- 视口状态

const TOOL_HINTS = [
  '左键涂抹 · 右键旋转 · 滚轮缩放 · 双击复位',
  '左键擦除 · 右键旋转 · 滚轮缩放 · 双击复位',
  '左键点击取色 · 右键旋转 · 滚轮缩放 · 双击复位',
  '左键点击填充 · 右键旋转 · 滚轮缩放 · 双击复位',
  '左键拖动移动模型位置 · 右键旋转 · 滚轮缩放 · 双击复位',
  '左键点击模型放置文字 · 右键旋转 · 滚轮缩放 · 双击复位',
];

function syncBrushUi() {
  if (elVal) elVal.textContent = `${state.brush} px`;
  if (elSwatch) elSwatch.style.background = state.tool === 1 ? '#000000' : `rgb(${state.color[0]},${state.color[1]},${state.color[2]})`;
  const hex = rgbToHex(state.color);
  let matched = false;
  if (elSwatches) {
    for (const b of $$('.swatch-btn', elSwatches)) {
      const on = b.dataset.color === hex;
      b.classList.toggle('on', on);
      matched = matched || on;
    }
  }
  if (elColor && elColor.parentElement) elColor.parentElement.classList.toggle('on', !matched);
  if (elHint) elHint.textContent = TOOL_HINTS[state.tool] || TOOL_HINTS[0];
  if (elTextSub) elTextSub.classList.toggle('hidden', state.tool !== 5);
  if (elToolSeg) for (const b of $$('button.tool-item', elToolSeg)) b.classList.toggle('on', Number(b.dataset.tool) === state.tool);
}

function setBrush(n) {
  state.brush = Math.max(1, Math.min(200, Math.round(Number(n) || 12)));
  if (elRange) elRange.value = String(state.brush);
  if (viewer) viewer.setBrush(state.brush);
  syncBrushUi();
}

function setTextSize(n) {
  state.textSize = Math.max(8, Math.min(300, Math.round(Number(n) || 48)));
  if (elTextRange) elTextRange.value = String(state.textSize);
  if (elTextVal) elTextVal.textContent = `${state.textSize} px`;
}

// 调色盘（HSV：饱和度×明度方块 + 色相条 + 十六进制输入），选色即时同步到当前颜色
const palette = { open: false, h: 0, s: 1, v: 1, drag: '' };

function applyColor(rgb) {
  if (!rgb) return;
  state.color = rgb.slice(0, 3).map((v) => Math.max(0, Math.min(255, Number(v) | 0)));
  if (elColor) elColor.value = rgbToHex(state.color);
  if (viewer) viewer.setColor(state.color);
  syncBrushUi();
  if (palette.open) {
    paletteFromColor(state.color);
    palettePaint();
  }
}

function paletteFromColor(rgb) {
  const [h, s, v] = rgbToHsv(rgb);
  palette.s = s;
  palette.v = v;
  if (s > 0.001 && v > 0.001) palette.h = h;
}

function palettePaint() {
  if (!elPalette) return;
  const h = ((palette.h % 360) + 360) % 360;
  if (elCpSvBase) elCpSvBase.style.background = `hsl(${h.toFixed(1)}, 100%, 50%)`;
  if (elCpSvHandle) {
    elCpSvHandle.style.left = `${(palette.s * 100).toFixed(2)}%`;
    elCpSvHandle.style.top = `${((1 - palette.v) * 100).toFixed(2)}%`;
  }
  if (elCpHueHandle) elCpHueHandle.style.left = `${((h / 360) * 100).toFixed(2)}%`;
  const hex = rgbToHex(state.color);
  if (elCpPreview) elCpPreview.style.background = hex;
  if (elCpHex && document.activeElement !== elCpHex) elCpHex.value = hex.toUpperCase();
}

function paletteApply() {
  const rgb = hsvToRgb(palette.h, palette.s, palette.v);
  state.color = rgb;
  if (elColor) elColor.value = rgbToHex(rgb);
  if (viewer) viewer.setColor(rgb);
  syncBrushUi();
  palettePaint();
}

function openPalette() {
  if (!elPalette || !elColorMore) return;
  paletteFromColor(state.color);
  palette.open = true;
  elPalette.classList.remove('hidden');
  palettePaint();
  const r = elColorMore.getBoundingClientRect();
  const pw = elPalette.offsetWidth;
  const ph = elPalette.offsetHeight;
  let left = r.right - pw;
  left = Math.max(8, Math.min(left, window.innerWidth - pw - 8));
  let top = r.bottom + 6;
  if (top + ph > window.innerHeight - 8) top = Math.max(8, r.top - ph - 6);
  elPalette.style.left = `${Math.round(left)}px`;
  elPalette.style.top = `${Math.round(top)}px`;
  elColorMore.classList.add('on');
  elColorMore.setAttribute('aria-expanded', 'true');
}

function closePalette() {
  if (!palette.open) return;
  palette.open = false;
  palette.drag = '';
  if (elPalette) elPalette.classList.add('hidden');
  if (elColorMore) {
    elColorMore.classList.remove('on');
    elColorMore.setAttribute('aria-expanded', 'false');
  }
  if (elCpHex) {
    elCpHex.value = rgbToHex(state.color).toUpperCase();
    try {
      elCpHex.blur();
    } catch (_) {
      /* ignore */
    }
  }
}

function bindPaletteDrag(area, kind, onMove) {
  if (!area) return;
  area.addEventListener('pointerdown', (e) => {
    if (e.button !== 0) return;
    e.preventDefault();
    try {
      area.setPointerCapture(e.pointerId);
    } catch (_) {
      /* ignore */
    }
    palette.drag = kind;
    onMove(e.clientX, e.clientY);
  });
  area.addEventListener('pointermove', (e) => {
    if (!palette.open || palette.drag !== kind) return;
    onMove(e.clientX, e.clientY);
  });
  const end = (e) => {
    if (palette.drag !== kind) return;
    palette.drag = '';
    try {
      area.releasePointerCapture(e.pointerId);
    } catch (_) {
      /* ignore */
    }
  };
  area.addEventListener('pointerup', end);
  area.addEventListener('pointercancel', end);
}

function openTextDialog(p) {
  if (!viewer || !viewer.drawText || !p) return;
  if (!state.loaded || state.loading || state.busyStep || imgPlaceUI) return;
  if (equipUI && equipUI.busy) return;
  let inputEl = null;
  const submit = (api) => {
    const txt = String((inputEl && inputEl.value) || '').trim();
    if (!txt) {
      if (inputEl) inputEl.focus();
      return true;
    }
    if (equipUI && (equipUI.busy || state.busyStep || !state.loaded || state.loading)) {
      toast('正在处理贴图，请稍后再试', 'warn');
      return true;
    }
    const ok = viewer.drawText(txt, p.x, p.y, state.textSize);
    if (!ok) {
      toast('当前无法添加文字', 'warn');
      return true;
    }
    log(`添加文字「${txt.length > 12 ? txt.slice(0, 12) + '…' : txt}」· ${state.textSize} px`, 'dim');
    return false;
  };
  const api = openModal({
    title: '添加文字',
    plainBody: true,
    bodyHtml: '<div class="text-dialog"><input type="text" class="input" id="texTextInput" placeholder="输入要写在模型上的文字" autocomplete="off" spellcheck="false" maxlength="80"></div>',
    actions: [
      { label: '取消', value: 'cancel' },
      { label: '添加', kind: 'primary', onClick: (m) => submit(m) },
    ],
  });
  inputEl = api.body.querySelector('#texTextInput');
  if (inputEl) {
    inputEl.addEventListener('keydown', (e) => {
      if (e.key !== 'Enter' || e.isComposing || e.keyCode === 229) return;
      e.preventDefault();
      if (submit(api) !== true) api.close('ok');
    });
    setTimeout(() => {
      if (api.closed || !inputEl) return;
      try {
        inputEl.focus();
      } catch (_) {
        /* ignore */
      }
    }, 30);
  }
}

function syncButtons() {
  if (!elUndo) return;
  if (equipUI) {
    const e = equipUI;
    const busy = !state.loaded || state.loading || state.busyStep || e.busy || !!imgPlaceUI;
    const wbusy = busy || state.writeBusy || state.restoreBusy;
    elUndo.disabled = busy || e.undo <= 1;
    elRedo.disabled = busy || e.redo <= 0;
    elWrite.disabled = wbusy || !(e.meta && e.meta.writable);
    elRestore.disabled = wbusy || !e.written;
    if (elEpSave) elEpSave.disabled = busy || !e.dirty;
    if (elEpRestore) elEpRestore.disabled = busy || (!e.saved && !e.dirty);
    if (elEpBack) elEpBack.disabled = wbusy;
    if (elEpTabs) {
      for (const b of $$('button', elEpTabs)) b.disabled = busy;
    }
    return;
  }
  const can = state.loaded && !state.loading && !state.busyStep && !imgPlaceUI;
  elUndo.disabled = !(can && state.writable && state.undo > 1);
  elRedo.disabled = !(can && state.writable && state.redo > 0);
  elWrite.disabled = !(can && state.writable) || state.writeBusy || state.restoreBusy;
  elRestore.disabled = !(can && state.modified) || state.writeBusy || state.restoreBusy;
}

function setLoading(on, text) {
  elLoading.hidden = !on;
  if (text) elLoadingText.textContent = text;
}

function renderEquips(list) {
  state.equips = (Array.isArray(list) ? list : []).map((e) => ({
    key: String((e && e.key) || ''),
    name: (e && (e.name || e.key || e.item)) || '',
    count: Number(e && e.count) | 0,
    visible: true,
    item: String((e && e.item) || ''),
    texPngs: Array.isArray(e && e.tex_pngs) ? e.tex_pngs : [],
    textures: Array.isArray(e && e.model && e.model.textures) ? e.model.textures : [],
    anim: (e && e.model && e.model.anim) || null,
    texMeta: Array.isArray(e && e.tex_meta) ? e.tex_meta : [],
    savedTex: Array.isArray(e && e.saved_tex) ? e.saved_tex : [],
  }));
  if (!elEquipPanel || !elEquipList) return;
  if (!state.equips.length) {
    elEquipPanel.classList.add('hidden');
    elEquipList.innerHTML = '';
    if (elEquipCount) elEquipCount.textContent = '';
    return;
  }
  elEquipPanel.classList.remove('hidden');
  if (elEquipCount) elEquipCount.textContent = `${state.equips.length}`;
  elEquipList.innerHTML = state.equips
    .map((e) => {
      const tip = `${e.name}${e.count > 1 ? `\n${e.count} 处` : ''}\n取消勾选可隐藏该装备模型\n右键可选择「绘制」，单独显示并涂装该装备`;
      const badge = e.count > 1 ? `<span class="equip-n">×${e.count}</span>` : '';
      const row = `<label class="equip-item" data-key="${esc(e.key)}" title="${esc(tip)}"><input type="checkbox" data-key="${esc(e.key)}" checked><span class="equip-name">${esc(e.name)}</span>${badge}</label>`;
      const anim = equipAnimHtml(e.anim);
      return anim ? `<div class="equip-entry" data-key="${esc(e.key)}">${row}<div class="vp-anim equip-anim">${anim}</div></div>` : row;
    })
    .join('');
}

function syncEquipAnimUi(key) {
  if (!elEquipList || !viewer || !viewer.getEquipAnimState) return;
  const k = String(key || '');
  const st = viewer.getEquipAnimState(k);
  if (!st) return;
  for (const entry of $$('.equip-entry', elEquipList)) {
    if (entry.dataset.key !== k) continue;
    for (const grp of $$('.vp-anim-group', entry)) {
      const li = Number(grp.dataset.eqLayer) | 0;
      for (const b of $$('button[data-eq-state]', grp)) {
        b.classList.toggle('on', Number(b.dataset.eqState) === st[li]);
      }
    }
  }
}

// ---------------------------------------------------------------- 单件装备涂装

function equipTexLabel(ent, i) {
  const tm = ent && ent.textures && ent.textures[i];
  return (tm && tm.name) ? String(tm.name) : `贴图 ${i + 1}`;
}

function syncEquipPaintRow() {
  if (!elEquipList) return;
  for (const row of $$('.equip-item', elEquipList)) {
    row.classList.toggle('painting', !!(equipUI && row.dataset.key === equipUI.key));
  }
}

function renderEquipPaintBar() {
  if (!elEpBar) return;
  if (elImgApply) {
    const t = equipUI ? '贴到装备' : '贴上船只';
    if (elImgApply.textContent !== t) elImgApply.textContent = t;
    elImgApply.title = equipUI
      ? '把选中的图片贴到这件装备的当前贴图上（也可双击图片）'
      : '在船模上摆放选中的图片并贴上（也可双击图片）';
  }
  if (!equipUI) {
    elEpBar.classList.add('hidden');
    if (elWrite) elWrite.title = '';
    if (elRestore) elRestore.title = '';
    return;
  }
  const e = equipUI;
  const ent = state.equips.find((x) => x.key === e.key);
  elEpBar.classList.remove('hidden');
  elEpTitle.textContent = `装备涂装 · ${e.name}`;
  elEpTitle.title = e.name;
  if (elEpTabs) {
    const tabs = [];
    if (ent) {
      for (let i = 0; i < ent.texPngs.length; i++) if (ent.texPngs[i]) tabs.push(i);
    }
    if (tabs.length > 1) {
      elEpTabs.classList.remove('hidden');
      elEpTabs.innerHTML = tabs
        .map((i) => {
          const tm = (ent.textures && ent.textures[i]) || {};
          const tip = `${tm.name || `贴图 ${i + 1}`}${tm.w && tm.h ? ` (${tm.w}×${tm.h})` : ''}`;
          const on = i === e.tex;
          return `<button type="button" role="tab" aria-selected="${on}" class="${on ? 'on' : ''}" data-ep-tex="${i}" title="${esc(tip)}">${esc(equipTexLabel(ent, i))}</button>`;
        })
        .join('');
    } else {
      elEpTabs.classList.add('hidden');
      elEpTabs.innerHTML = '';
    }
  }
  const tags = [];
  if (e.written) tags.push('已写入游戏');
  if (e.saved) tags.push('已另存');
  let st = '原贴图';
  let cls = '';
  if (e.dirty) {
    st = tags.length ? `有未保存的修改 · ${tags.join(' · ')}` : '有未保存的修改';
    cls = 'is-dirty';
  } else if (tags.length) {
    st = tags.join(' · ');
    cls = 'is-saved';
  }
  elEpState.textContent = `${e.w || 0}×${e.h || 0} · ${st}`;
  elEpState.className = `paint-state ${cls}`;
  elEpState.title = e.meta && e.meta.bundle ? `资源包：${e.meta.bundle}` : '';
  if (elWrite) {
    let t = !e.meta
      ? '缺少这张装备贴图的写回信息'
      : e.meta.writable
        ? `把当前装备贴图（${e.meta.w}×${e.meta.h} ${e.meta.fmtn}）写入游戏资源包，原版会先自动备份${e.layer ? '\n注意：这件装备贴图有 UV 重叠/镜像，贴上的图片会烘进贴图（和船只/飞机一样），重叠或镜像的位置可能一起出现' : ''}`
        : `这张贴图原图 ${e.meta.w}×${e.meta.h}（${e.meta.fmtn || '未知格式'}）暂不支持写入游戏：只支持原尺寸不超过 2048×2048 的定长块贴图`;
    if (e.meta && e.meta.writable && !e.dirty && !e.saved) {
      t += '\n当前没有可写入的改动：请先用画笔涂抹/填充/擦除或贴上的图片';
    }
    elWrite.title = t;
  }
  if (elRestore) {
    elRestore.title = e.written
      ? '把游戏里的这张装备贴图恢复成最初备份的原版，并清除另存贴图'
      : '这张装备贴图还没有写入过游戏，无需还原';
  }
}

function equipEnteredStatus() {
  const e = equipUI;
  if (!e) return '';
  return `装备涂装：${e.name} · ${e.w}×${e.h} · 左键绘制，右键旋转，Esc 返回整船`;
}

async function startEquipPaintOn(ent, t, prev) {
  let r;
  try {
    r = await invoke('equip_open', { item: ent.item, tex: t });
  } catch (e) {
    showErr('打开装备贴图失败', errMsg(e));
    return false;
  }
  let info;
  if (prev) info = await viewer.setEquipPaintTex(t, r.png);
  else info = await viewer.enterEquipPaint(ent.key, t, r.png);
  if (!info) {
    toast('这件装备的贴图无法单独绘制', 'warn');
    return false;
  }
  const meta = (ent.texMeta && ent.texMeta[t]) || null;
  equipUI = {
    key: ent.key,
    item: ent.item,
    name: ent.name,
    tex: t,
    w: info.w,
    h: info.h,
    undo: r.undo,
    redo: r.redo,
    dirty: !!r.dirty,
    saved: !!r.saved,
    written: !!r.written,
    meta,
    layer: !!info.layer && !(meta && meta.split),
    pending: Promise.resolve(),
    busy: false,
  };
  viewer.setEditable(true);
  viewer.setTool(state.tool);
  renderEquipPaintBar();
  syncEquipPaintRow();
  renderImgPanel();
  syncButtons();
  if (elVpUnitName) elVpUnitName.innerHTML = `${esc(ent.name)} <small>${esc(ent.item)} · ${esc(equipTexLabel(ent, t))}</small>`;
  if (elVpStatus) elVpStatus.textContent = equipEnteredStatus();
  if (!prev) log(`装备涂装：${ent.name}（${ent.item} · 贴图 ${t}）`, 'dim');
  return true;
}

async function enterEquipPaint(key) {
  const ent = state.equips.find((x) => x.key === key);
  if (!ent) return;
  if (!state.loaded || state.loading || state.busyStep || state.writeBusy || state.restoreBusy || !viewer) return;
  if (equipUI) {
    if (equipUI.key === key) return;
    try {
      await equipUI.pending;
    } catch (_) {
      /* ignore */
    }
    exitEquipPaint();
  }
  if (imgPlaceUI) cancelImgPlacement(true);
  if (!ent.item) {
    toast('这件装备缺少资源标识，无法另存贴图', 'warn');
    return;
  }
  let t = -1;
  let best = -1;
  for (let i = 0; i < ent.texPngs.length; i++) {
    if (!ent.texPngs[i]) continue;
    const tm = ent.textures[i] || {};
    const area = (Number(tm.w) | 0) * (Number(tm.h) | 0) || 1;
    if (area > best) {
      best = area;
      t = i;
    }
  }
  if (t < 0) {
    toast('这件装备没有可绘制的贴图', 'warn');
    return;
  }
  await startEquipPaintOn(ent, t, null);
}

async function switchEquipPaintTex(t) {
  const e = equipUI;
  if (!e || e.busy || state.busyStep || state.writeBusy || state.restoreBusy || e.tex === t || imgPlaceUI) return;
  const ent = state.equips.find((x) => x.key === e.key);
  if (!ent || !ent.texPngs[t]) return;
  e.busy = true;
  syncButtons();
  try {
    await e.pending;
    await startEquipPaintOn(ent, t, e);
  } catch (err) {
    showErr('切换装备贴图失败', errMsg(err));
  } finally {
    if (equipUI === e) e.busy = false;
    syncButtons();
  }
}

function exitEquipPaint() {
  if (!equipUI) return;
  if (state.writeBusy || state.restoreBusy) return;
  if (imgPlaceUI) cancelImgPlacement(true);
  equipUI = null;
  if (viewer) {
    viewer.exitEquipPaint();
    viewer.setEditable(state.loaded && state.writable);
  }
  renderEquipPaintBar();
  syncEquipPaintRow();
  renderImgPanel();
  const u = state.units.find((x) => x.id === state.curId);
  if (elVpUnitName) elVpUnitName.innerHTML = u ? `${esc(u.label || u.name || u.id)} <small>${esc(u.id)}</small>` : '未选择单位';
  syncButtons();
  if (elVpStatus) {
    elVpStatus.textContent = (state.writable ? '就绪 · 左键涂抹，右键旋转（选「移动」拖动位置）' : '只读单位 · 该贴图格式不支持写入') + (state.hasAnim ? ' · 底部切换动画' : '');
  }
}

async function saveEquipPaint() {
  const e = equipUI;
  if (!e || e.busy || state.busyStep || state.writeBusy || state.restoreBusy || !e.dirty || imgPlaceUI) return;
  e.busy = true;
  syncButtons();
  try {
    await e.pending;
    const r = await invoke('equip_save', { item: e.item, tex: e.tex });
    if (equipUI !== e) return;
    e.dirty = !!r.dirty;
    e.saved = !!r.saved;
    e.written = !!r.written;
    renderEquipPaintBar();
    if (elVpStatus) elVpStatus.textContent = `已另存装备贴图：${e.name} · 只在本工具里显示，要进游戏请点「写入游戏」`;
    toast(`已另存装备贴图：${e.name}`, 'ok');
    log(`✔ 已另存装备贴图：${e.name}（${e.item} · 贴图 ${e.tex}）`, 'ok');
  } catch (err) {
    showErr('保存装备贴图失败', errMsg(err));
  } finally {
    if (equipUI === e) e.busy = false;
    syncButtons();
  }
}

async function restoreEquipPaint() {
  const e = equipUI;
  if (!e || e.busy || state.busyStep || state.writeBusy || state.restoreBusy || (!e.saved && !e.dirty) || imgPlaceUI) return;
  const ok = await confirmBox({
    title: '还原原贴图',
    text: `把「${e.name}」的这张装备贴图恢复成游戏里当前的贴图？\n\n只清除本工具里的另存贴图与未保存的修改，不改游戏文件；要把游戏里的贴图恢复成原版请用右下角「还原为原版」。`,
    okText: '还原',
    danger: true,
  });
  if (!ok || equipUI !== e) return;
  e.busy = true;
  syncButtons();
  try {
    await e.pending;
    const r = await invoke('equip_restore', { item: e.item, tex: e.tex });
    if (equipUI !== e) return;
    e.undo = r.undo;
    e.redo = r.redo;
    e.dirty = !!r.dirty;
    e.saved = !!r.saved;
    e.written = !!r.written;
    if (r.changed) {
      canvasVer++;
      await viewer.syncEquipPng(r.png);
    }
    renderEquipPaintBar();
    if (elVpStatus) elVpStatus.textContent = `已还原原贴图：${e.name}`;
    toast('已还原为游戏当前贴图', 'ok');
    log(`已还原装备贴图：${e.name}（${e.item} · 贴图 ${e.tex}）`, 'ok');
  } catch (err) {
    showErr('还原装备贴图失败', errMsg(err));
  } finally {
    if (equipUI === e) e.busy = false;
    syncButtons();
  }
}

// ---------------------------------------------------------------- 载入单位

export async function openUnit(id) {
  if (state.loading || state.writeBusy || state.restoreBusy) return;
  const item = state.units.find((u) => u.id === id);
  if (!item) return;
  if (equipUI) {
    if (equipUI.dirty) {
      const ok = await confirmBox({
        title: '放弃装备涂装？',
        text: `「${equipUI.name}」的装备贴图还有未保存的修改，切换单位后会丢失。`,
        okText: '放弃并切换',
        danger: true,
      });
      if (!ok || id === state.curId) return;
    }
    exitEquipPaint();
  }
  if (imgPlaceUI) cancelImgPlacement(true);
  equipLayerToken++;
  canvasVer++;
  placedBase.clear();
  renderImgPanel();
  state.loading = true;
  state.loaded = false;
  state.curId = id;
  state.writable = false;
  state.modified = !!item.modified;
  state.undo = 0;
  state.redo = 0;
  state.dirty = false;

  renderInfo();
  updateCardActive();
  elError.hidden = true;
  elError.textContent = '';
  elVpUnitName.innerHTML = `${esc(item.label || item.name || item.id)} <small>${esc(item.id)}</small>`;
  elVpStatus.textContent = '正在载入模型与贴图…';
  setLoading(true, '正在载入模型与贴图…');
  viewer.clear();
  renderAnim(null);
  renderEquips([]);
  syncButtons();

  try {
    const res = await invoke('load_unit', { id });
    const meta = await viewer.setUnit(res.mesh, res.png, res.tex_pngs || [], res.model || null);
    if (!meta) throw new Error('模型载入被中断');
    await viewer.setEquips(res.equips || []);
    renderEquips(res.equips || []);
    state.loading = false;
    state.loaded = true;
    state.hasAnim = !!(meta.anim && meta.anim.layers);
    state.writable = !!item.writable;
    state.modified = !!res.modified;
    state.undo = 1;
    state.redo = 0;
    state.dirty = false;
    if (item.modified !== state.modified) {
      item.modified = state.modified;
      setCardModified(id, state.modified);
    }
    viewer.setEditable(state.writable);
    renderAnim(res.model && res.model.anim ? res.model.anim : null);
    setLoading(false);
    elVpStatus.textContent = (state.writable ? '就绪 · 左键涂抹，右键旋转（选「移动」拖动位置）' : '只读单位 · 该贴图格式不支持写入') + (meta.anim && meta.anim.layers ? ' · 底部切换动画' : '');
    renderInfo();
    log(`载入单位：${item.label || item.name || item.id}（${item.id}）· ${res.w}×${res.h} · ${Math.round(res.elapsed_ms)} ms`, 'dim');
    syncButtons();
    refreshImgList();
  } catch (e) {
    state.loading = false;
    state.loaded = false;
    setLoading(false);
    elError.textContent = e && e.message ? e.message : String(e);
    elError.hidden = false;
    elVpStatus.textContent = '载入失败';
    renderAnim(null);
    renderEquips([]);
    showErr('载入单位失败', elError.textContent);
    renderInfo();
    syncButtons();
  }
}

async function stepUndo(isRedo) {
  if (equipUI) {
    const e = equipUI;
    if (!state.loaded || state.loading || state.busyStep || e.busy || state.writeBusy || state.restoreBusy || imgPlaceUI) return;
    if (isRedo ? e.redo <= 0 : e.undo <= 1) return;
    state.busyStep = true;
    syncButtons();
    try {
      await e.pending;
      const r = await invoke(isRedo ? 'equip_redo' : 'equip_undo', { item: e.item, tex: e.tex });
      if (equipUI !== e) return;
      e.undo = r.undo;
      e.redo = r.redo;
      e.dirty = !!r.dirty;
      if (r.changed) {
        canvasVer++;
        await viewer.syncEquipPng(r.png);
      }
      renderEquipPaintBar();
      if (elVpStatus) elVpStatus.textContent = isRedo ? `已重做 · 撤销 ${Math.max(0, e.undo - 1)} 步可退` : `已撤销 · 还可重做 ${e.redo} 步`;
    } catch (e2) {
      showErr(isRedo ? '重做失败' : '撤销失败', errMsg(e2), { modal: false });
    } finally {
      state.busyStep = false;
      syncButtons();
    }
    return;
  }
  if (!state.loaded || state.loading || state.busyStep || !state.writable || imgPlaceUI) return;
  if (isRedo ? state.redo <= 0 : state.undo <= 1) return;
  state.busyStep = true;
  syncButtons();
  try {
    const r = await invoke(isRedo ? 'redo_stroke' : 'undo_stroke');
    state.undo = r.undo;
    state.redo = r.redo;
    state.dirty = r.dirty;
    if (r.changed) {
      await viewer.syncFromPng(r.png);
      canvasVer++;
    }
    elVpStatus.textContent = isRedo ? `已重做 · 撤销 ${Math.max(0, state.undo - 1)} 步可退` : `已撤销 · 还可重做 ${state.redo} 步`;
  } catch (e) {
    showErr(isRedo ? '重做失败' : '撤销失败', e.message, { modal: false });
  } finally {
    state.busyStep = false;
    syncButtons();
  }
}

async function onWrite() {
  if (equipUI) return writeEquipToGame();
  const item = curItem();
  if (!item || !state.loaded || !state.writable || state.writeBusy || state.restoreBusy || imgPlaceUI) return;
  const label = item.label || item.name || item.id;
  const ok = await confirmBox({
    title: '写入游戏',
    text: `即将把当前涂装写入游戏贴图文件：\n\n${label}（${item.id}）\n\n原版会先自动备份，之后可点「还原为原版」恢复。\n请确认游戏已完全退出。\n\n继续写入？`,
    okText: '写入',
  });
  if (!ok) return;
  state.writeBusy = true;
  syncButtons();
  busy('正在写入贴图…');
  setLoading(true, '正在写入游戏贴图…');
  try {
    const r = await invoke('write_unit', { id: item.id });
    state.writeBusy = false;
    setLoading(false);
    state.dirty = false;
    state.modified = true;
    item.modified = true;
    setCardModified(item.id, true);
    renderInfo();
    log(`✔ 已写入游戏：${label} → ${r.bundle || basenameSafe(r.backup)}`, 'ok');
    refreshThumb(item.id);
    doneOk(`已写入：${label}`);
    syncButtons();
    const detail = [
      `已把「${label}」写入游戏贴图文件。`,
      '',
      `· 容器：${r.bundle || '—'}`,
      `· 大小：${r.size} 字节 · 写入 ${r.bytes} 字节`,
      `· 备份：${r.backup || '（无）'}`,
      `· 耗时：${Math.round(r.elapsed_ms)} ms`,
      '',
      '启动游戏即可看到新涂装；想恢复点「还原为原版」。',
    ].join('\n');
    if (r.ok === false) infoBox('写入结果', '写入完成但返回了未成功标记。\n\n' + detail);
    else infoBox('写入成功', detail);
  } catch (e) {
    state.writeBusy = false;
    setLoading(false);
    doneErr('写入失败');
    syncButtons();
    showErr('写入失败', e.message);
  }
}

function basenameSafe(p) {
  const s = String(p || '').replace(/[\\/]+$/, '');
  const i = Math.max(s.lastIndexOf('\\'), s.lastIndexOf('/'));
  return i >= 0 ? s.slice(i + 1) : s;
}

async function onRestore() {
  if (imgPlaceUI) return;
  if (equipUI) return restoreEquipGame();
  const item = curItem();
  if (!item || !state.loaded || !state.modified || state.writeBusy || state.restoreBusy) return;
  const label = item.label || item.name || item.id;
  const ok = await confirmBox({
    title: '还原为原版',
    text: `把「${label}」还原为游戏原版？\n\n游戏里的这张贴图会恢复成最初备份的原版，当前涂装内容将丢失。`,
    okText: '还原',
    danger: true,
  });
  if (!ok) return;
  state.restoreBusy = true;
  syncButtons();
  busy('正在还原贴图…');
  setLoading(true, '正在还原为原版…');
  try {
    const r = await invoke('restore_unit', { id: item.id });
    const res = r.result || {};
    state.restoreBusy = false;
    setLoading(false);
    if (!res.ok) {
      doneErr('还原失败');
      syncButtons();
      log('✘ 还原未成功完成', 'err');
      infoBox('还原未完成', `「${label}」没有还原成功，请检查游戏目录与游戏是否已退出。`);
      return;
    }
    await viewer.syncFromPng(r.png);
    canvasVer++;
    state.undo = 1;
    state.redo = 0;
    state.dirty = false;
    state.modified = false;
    item.modified = false;
    setCardModified(item.id, false);
    renderInfo();
    log(`✔ 已还原为原版：${label} → ${res.bundle || ''}`, 'ok');
    refreshThumb(item.id);
    doneOk(`已还原：${label}`);
    syncButtons();
    elVpStatus.textContent = '已还原为原版';
    infoBox(
      '还原完成',
      `已把「${label}」还原为游戏原版。\n\n· 容器：${res.bundle || '—'}\n· 大小：${res.size} 字节\n· 耗时：${Math.round(res.elapsed_ms)} ms`
    );
  } catch (e) {
    state.restoreBusy = false;
    setLoading(false);
    doneErr('还原失败');
    syncButtons();
    showErr('还原失败', e.message);
  }
}

// 单件装备涂装：把当前画布写进游戏资源包（画笔/填充/擦除和贴上的图片都已烘进贴图）
async function writeEquipToGame() {
  const e = equipUI;
  if (!e || !state.loaded || state.loading || state.busyStep || e.busy || state.writeBusy || state.restoreBusy || imgPlaceUI) return;
  const meta = e.meta;
  if (!meta) {
    toast('这张装备贴图缺少资源信息，无法写入游戏', 'warn');
    return;
  }
  if (!meta.writable) {
    toast(`这张贴图原图 ${meta.w}×${meta.h}（${meta.fmtn || '未知格式'}），暂不支持写入游戏`, 'warn');
    return;
  }
  try {
    await e.pending;
  } catch (_) {
    /* ignore */
  }
  if (equipUI !== e) return;
  if (!e.dirty && !e.saved) {
    const d = '当前画布和游戏里的贴图一样，没有画笔 / 填充 / 擦除或贴上的图片的改动。\n\n先涂点东西或贴张图片，等状态变成「有未保存的修改」后再点「写入游戏」。\n\n这次没有改动游戏文件。';
    log('没有可写入的修改：当前画布相对游戏里的贴图没有改动', 'dim');
    infoBox('没有可写入的修改', d);
    return;
  }
  const ent = state.equips.find((x) => x.key === e.key);
  const texName = equipTexLabel(ent, e.tex);
  const lines = [];
  if (e.layer) {
    lines.push('注意：这件装备贴图有 UV 重叠/镜像，贴上的图片会和船体、飞机一样烘进贴图，写入游戏后可能同时出现在重叠或镜像的位置。');
  }
  if (meta.split) {
    lines.push('这张贴图已拆成 1024×1024 图集（镜像/重叠的 UV 岛搬到了独立位置），写入时会同时改写对应的网格包 UV 与贴图包。');
  }
  lines.push('只写入当前贴图里的画笔涂抹、填充、擦除与贴上的图片。');
  const ok = await confirmBox({
    title: '写入游戏',
    text: `即将把当前装备贴图写入游戏资源包：\n\n${e.name} · ${texName}（${e.item}）\n${meta.w}×${meta.h} · ${meta.fmtn} · ${meta.mips} 级 mip\n\n原版会先自动备份，之后可点「还原为原版」恢复；写入后另存贴图副本会清掉（游戏里已是最新）。\n请确认游戏已完全退出。\n\n${lines.join('\n')}\n\n继续写入？`,
    okText: '写入',
  });
  if (!ok || equipUI !== e) return;
  state.writeBusy = true;
  syncButtons();
  busy('正在写入装备贴图…');
  setLoading(true, '正在写入游戏贴图…');
  try {
    await e.pending;
    const r = await invoke('equip_write', { item: e.item, tex: e.tex });
    state.writeBusy = false;
    setLoading(false);
    if (equipUI !== e) {
      syncButtons();
      return;
    }
    if (r.ok) {
      e.dirty = false;
      e.saved = false;
      e.written = true;
    }
    renderEquipPaintBar();
    log(`✔ 已写入游戏：${e.name} · ${texName} → ${r.bundle || basenameSafe(r.backup)}`, 'ok');
    doneOk(`已写入：${e.name} · ${texName}`);
    syncButtons();
    if (r.ok) elVpStatus.textContent = `已写入游戏：${e.name} · ${texName}`;
    const detail = [
      r.ok ? `已把「${e.name}」的「${texName}」写入游戏资源包。` : `「${e.name}」的「${texName}」写入完成，但回读校验没有通过，请检查游戏目录。`,
      '',
      `· 容器：${r.bundle || '—'}`,
      `· 贴图：${meta.w}×${meta.h} ${meta.fmtn} · ${meta.mips} 级 mip`,
      ...(meta.split ? ['· 拆分：UV 已去重并搬进 1024×1024 图集，本次写入同时改写了网格包里的 UV 与贴图包'] : []),
      `· 大小：${r.size} 字节 · 资源包 ${r.bytes} 字节`,
      `· 备份：${r.backup || '（无）'}${r.first ? '（首次写入，已备份原版）' : '（沿用首次备份的原版）'}`,
      `· 耗时：${Math.round(r.elapsed_ms)} ms`,
      ...(e.layer ? ['', '注意：这件装备贴图有 UV 重叠/镜像，贴上的图片已按船只/飞机的方式烘进贴图，会随这次写入进游戏，并在重叠或镜像的位置一起出现。'] : []),
      ...(r.ok ? ['', '重新启动游戏即可看到新涂装；想恢复点「还原为原版」。'] : []),
    ].join('\n');
    infoBox(r.ok ? '写入成功' : '写入结果', detail);
  } catch (err) {
    state.writeBusy = false;
    setLoading(false);
    doneErr('写入失败');
    syncButtons();
    showErr('写入失败', errMsg(err));
  }
}

// 单件装备涂装：把游戏里的装备贴图从备份还原为原版，画布与另存副本一起回到原版
async function restoreEquipGame() {
  const e = equipUI;
  if (!e || !e.written || !state.loaded || state.loading || state.busyStep || e.busy || state.writeBusy || state.restoreBusy || imgPlaceUI) return;
  const ent = state.equips.find((x) => x.key === e.key);
  const texName = equipTexLabel(ent, e.tex);
  const splitMesh = !!(e.meta && (e.meta.split || (e.meta.w === 1024 && e.meta.h === 1024 && e.meta.mips === 11)));
  const ok = await confirmBox({
    title: '还原为原版',
    text: `把「${e.name}」的「${texName}」在游戏资源包里还原成最初备份的原版？\n\n游戏贴图会恢复原样；当前画布上的修改与另存的贴图也会一并清除。${splitMesh ? '\n\n这张贴图是拆分后的 1024 图集：还原时会同时把对应的网格包 UV 与贴图包恢复原版。' : ''}`,
    okText: '还原',
    danger: true,
  });
  if (!ok || equipUI !== e) return;
  state.restoreBusy = true;
  syncButtons();
  busy('正在还原装备贴图…');
  setLoading(true, '正在还原为原版…');
  try {
    await e.pending;
    const r = await invoke('equip_restore_game', { item: e.item, tex: e.tex });
    state.restoreBusy = false;
    setLoading(false);
    if (equipUI !== e) {
      syncButtons();
      return;
    }
    const res = r.result || {};
    if (!res.ok) {
      doneErr('还原失败');
      syncButtons();
      log('✘ 装备贴图还原未成功完成', 'err');
      infoBox('还原未完成', `「${e.name}」的「${texName}」没有还原成功，请检查游戏目录与游戏是否已退出。`);
      return;
    }
    e.undo = r.undo;
    e.redo = r.redo;
    e.dirty = !!r.dirty;
    e.saved = !!r.saved;
    e.written = !!r.written;
    if (res.kind === 'split' && e.meta) {
      Object.assign(e.meta, { w: 1024, h: 1024, mips: 11, fmtn: 'DXT5', split: true, writable: true });
    }
    if (r.png) {
      canvasVer++;
      await viewer.syncEquipPng(r.png);
    }
    renderEquipPaintBar();
    if (elVpStatus) elVpStatus.textContent = `已还原为原版：${e.name} · ${texName}`;
    log(`✔ 已还原为原版：${e.name} · ${texName} → ${res.bundle || ''}`, 'ok');
    doneOk(`已还原：${e.name} · ${texName}`);
    syncButtons();
    infoBox(
      '还原完成',
      `已把「${e.name}」的「${texName}」还原为游戏原版。\n\n· 容器：${res.bundle || '—'}\n· 大小：${res.size} 字节\n· 耗时：${Math.round(res.elapsed_ms)} ms${res.kind === 'split' ? '\n· 拆分：网格包 UV 与贴图包已一并恢复为原版，画布已换成重新生成的 1024×1024 图集' : ''}`
    );
  } catch (err) {
    state.restoreBusy = false;
    setLoading(false);
    doneErr('还原失败');
    syncButtons();
    showErr('还原失败', errMsg(err));
  }
}

// ---------------------------------------------------------------- 列表刷新

export async function refreshUnits() {
  renderIndexNote();
  try {
    const res = await invoke('list_units');
    state.units = res.items || [];
    state.listError = '';
  } catch (e) {
    state.units = [];
    state.listError = e.message || String(e);
  }
  const cats = categories();
  if (state.filter !== '全部' && !cats.includes(state.filter)) state.filter = '全部';
  renderFilters();
  renderList();
  renderInfo();
  syncButtons();
}

// ---------------------------------------------------------------- 导入图片 / 素材库 / 图片编辑

const IMG_EXT_RE = /\.(png|jpe?g|webp|bmp|gif)$/i;
export function isImagePath(p) {
  return IMG_EXT_RE.test(String(p || ''));
}

const imgState = {
  store: 'imports',
  lists: { imports: [], library: [] },
  selected: { imports: null, library: null },
  loaded: false,
  busy: false,
};

// 船体贴图每次改动的版本号；贴图摆放前记下底图快照，版本一致时再次调整可无痕移动贴纸（不残留旧图）
let canvasVer = 0;
const placedBase = new Map(); // `${unit}|${store}|${id}` -> { ver, canvas }

let elDropVeil, elImgCtx;
let elImgCount, elImgPick, elImgApply, elImgTabs, elImgGrid;
let elImgAttached, elImgAttachedList, elImgAttachedCount;

function errMsg(e) {
  return (e && e.message) || String(e);
}

function loadImgData(url) {
  return new Promise((resolve, reject) => {
    const img = new Image();
    img.onload = () => resolve(img);
    img.onerror = () => reject(new Error('图片解码失败'));
    img.src = url;
  });
}

function imgItemMeta(store, id) {
  return (imgState.lists[store] || []).find((m) => m.id === id) || null;
}

function decalOf(meta, unit) {
  if (!meta || !unit || !Array.isArray(meta.decals)) return null;
  for (const d of meta.decals) {
    if (d && d.unit === unit) return d;
  }
  return null;
}

// 当前摆放/贴花归属的模型标识：整船用单位 id；单件涂装里用「单位|eq|装备|贴图」隔开，各装备各贴图互不影响
function imgUnitKey() {
  const unit = state.curId || '';
  if (equipUI) return `${unit}|eq|${equipUI.item}|${equipUI.tex}`;
  return unit;
}

// 本模型已贴图片：按图片 id 去重（同时存在于导入与素材库时优先素材库里的那份）
function attachedImages() {
  const unit = imgUnitKey();
  const out = new Map();
  if (!unit) return out;
  for (const store of ['imports', 'library']) {
    for (const m of imgState.lists[store] || []) {
      const decal = decalOf(m, unit);
      if (decal) out.set(m.id, { store, meta: m, decal });
    }
  }
  return out;
}

// 投影贴花层：装备贴图上贴花碰到 UV 冲突纹素（镜像/重叠 UV 岛）时不写进贴图，按已贴记录里的 layer 标记做投影层显示（与摆放预览一致）
// 整船与单件涂装共用同一批记录：scene 在整船视图铺到装备全部摆放实例，单件涂装里只铺当前装备当前贴图
let equipLayerToken = 0;

function layerDecalEntries() {
  const cur = state.curId || '';
  if (!cur) return [];
  const pref = `${cur}|eq|`;
  const map = new Map();
  for (const store of ['imports', 'library']) {
    for (const m of imgState.lists[store] || []) {
      if (!m || !Array.isArray(m.decals)) continue;
      for (const d of m.decals) {
        if (!d || !d.layer || typeof d.unit !== 'string' || !d.unit.startsWith(pref)) continue;
        const rest = d.unit.slice(pref.length);
        const bar = rest.lastIndexOf('|');
        if (bar <= 0) continue;
        const item = rest.slice(0, bar);
        const tex = Number(rest.slice(bar + 1)) | 0;
        map.set(`${m.id}|${d.unit}`, { key: `${store}|${m.id}`, store, id: m.id, equipKey: item, tex, decal: d });
      }
    }
  }
  return Array.from(map.values());
}

async function refreshDecalLayers() {
  const token = ++equipLayerToken;
  if (!viewer || !viewer.setDecalLayers) return;
  if (!state.loaded || !state.curId) {
    viewer.setDecalLayers([]);
    return;
  }
  const entries = layerDecalEntries();
  const imgs = new Map();
  const list = [];
  for (const e of entries) {
    const ik = `${e.store}|${e.id}`;
    let img = imgs.get(ik);
    if (img === undefined) {
      try {
        const r = await invoke('img_get', { store: e.store, id: e.id });
        img = await loadImgData(r.png);
      } catch (_) {
        img = null;
      }
      imgs.set(ik, img);
    }
    if (token !== equipLayerToken) return;
    if (img) list.push({ key: e.key, equipKey: e.equipKey, tex: e.tex, img, decal: e.decal });
  }
  if (token !== equipLayerToken) return;
  viewer.setDecalLayers(list);
}

function renderImgAttached() {
  if (!elImgAttached || !elImgAttachedList) return;
  if (!state.loaded || !state.curId) {
    elImgAttached.classList.add('hidden');
    return;
  }
  const map = attachedImages();
  elImgAttached.classList.remove('hidden');
  if (elImgAttachedCount) elImgAttachedCount.textContent = map.size ? `${map.size}` : '';
  if (!map.size) {
    elImgAttachedList.innerHTML = `<div class="img-attached-empty">${equipUI ? '还没有在这件装备的当前贴图上贴图片' : '还没有在本模型上贴图片'}</div>`;
    return;
  }
  elImgAttachedList.innerHTML = Array.from(map.values())
    .map(({ store, meta, decal }) => {
      const layer = !!(decal && decal.layer);
      const thumb = meta.thumb ? `<img alt="" src="${meta.thumb}" draggable="false">` : '<span class="img-noimg">无图</span>';
      const where = layer ? '旧版保存的投影贴花层（仅工坊预览，不写入贴图/游戏）' : equipUI ? '已贴在这件装备的当前贴图' : '已贴在本模型';
      const tip = `${meta.name || '图片'}\n${where}\n双击再次调整位置与大小\n右键：编辑 / 设置大小 / 删除${layer ? '\n双击重新贴一次即可改为烘进贴图，随「写入游戏」进游戏' : ''}`;
      return `<button type="button" class="img-placed-item${layer ? ' is-layer' : ''}" data-id="${esc(meta.id)}" data-store="${esc(store)}" title="${esc(tip)}"><span class="img-placed-thumb">${thumb}</span><span class="img-placed-name">${esc(meta.name || '图片')}</span></button>`;
    })
    .join('');
}

function renderImgPanel(keepAttached) {
  if (!elImgGrid) return;
  for (const b of $$('button', elImgTabs)) b.classList.toggle('on', b.dataset.store === imgState.store);
  const items = imgState.lists[imgState.store] || [];
  if (elImgCount) elImgCount.textContent = items.length ? `共 ${items.length}` : '';
  if (!items.length) {
    elImgGrid.innerHTML = `<div class="empty">${
      imgState.store === 'imports'
        ? '还没有导入图片。<br>拖图片到窗口，或点「选择图片」。'
        : '素材库还是空的。<br>在「导入」里右键图片 → 素材库。'
    }</div>`;
  } else {
    const sel = imgState.selected[imgState.store];
    elImgGrid.innerHTML = items
      .map((m) => {
        const thumb = m.thumb ? `<img alt="" src="${m.thumb}" draggable="false">` : '<span class="img-noimg">无缩略图</span>';
        const dd = decalOf(m, imgUnitKey());
        const sized = dd ? (dd.layer ? '\n旧版投影贴花层（仅工坊预览，不进游戏；双击重新贴一次可烘进贴图）' : equipUI ? '\n已贴在这件装备的当前贴图' : '\n已贴在本模型') : '';
        const tip = `${m.name || '图片'}\n原图：${m.w}×${m.h}${sized}\n右键：编辑 / 设置大小 / 删除${imgState.store === 'imports' ? ' / 素材库' : ''}`;
        return `<button type="button" class="img-item${m.id === sel ? ' on' : ''}" data-id="${esc(m.id)}" data-store="${esc(imgState.store)}" title="${esc(tip)}"><span class="img-thumb">${thumb}</span><span class="img-item-name">${esc(m.name || '图片')}</span></button>`;
      })
      .join('');
  }
  if (!keepAttached) renderImgAttached();
  if (elImgApply) elImgApply.disabled = !imgState.selected[imgState.store];
  closeImgMenu();
}

async function refreshImgList() {
  try {
    const [imports, library] = await Promise.all([
      invoke('img_list', { store: 'imports' }),
      invoke('img_list', { store: 'library' }),
    ]);
    imgState.lists.imports = Array.isArray(imports) ? imports : [];
    imgState.lists.library = Array.isArray(library) ? library : [];
    for (const st of ['imports', 'library']) {
      const sel = imgState.selected[st];
      if (sel && !imgState.lists[st].some((m) => m.id === sel)) imgState.selected[st] = null;
    }
    imgState.loaded = true;
    renderImgPanel();
    await refreshDecalLayers();
  } catch (e) {
    log(`读取图片列表失败：${errMsg(e)}`, 'err');
  }
}

function closeImgMenu() {
  if (elImgCtx) elImgCtx.classList.add('hidden');
}

function openImgMenu(store, id, x, y) {
  if (!elImgCtx) return;
  const acts = store === 'imports'
    ? [['edit', '编辑'], ['size', '设置大小…'], ['library', '素材库'], ['del', '删除']]
    : [['edit', '编辑'], ['size', '设置大小…'], ['del', '删除']];
  elImgCtx.innerHTML = acts
    .map(([a, label]) => `<button type="button" role="menuitem"${a === 'del' ? ' class="is-danger"' : ''} data-act="${a}" data-store="${esc(store)}" data-id="${esc(id)}">${label}</button>`)
    .join('');
  elImgCtx.classList.remove('hidden');
  const mw = elImgCtx.offsetWidth;
  const mh = elImgCtx.offsetHeight;
  const left = Math.min(window.innerWidth - mw - 6, Math.max(6, x));
  const top = Math.min(window.innerHeight - mh - 6, Math.max(6, y));
  elImgCtx.style.left = `${left}px`;
  elImgCtx.style.top = `${top}px`;
}

// 锁定装备 / 挂载的右键菜单：单独显示并涂装该装备
function openEquipMenu(key, x, y) {
  if (!elImgCtx) return;
  elImgCtx.innerHTML = `<button type="button" role="menuitem" data-kind="equip" data-act="paint" data-key="${esc(key)}">绘制</button>`;
  elImgCtx.classList.remove('hidden');
  const mw = elImgCtx.offsetWidth;
  const mh = elImgCtx.offsetHeight;
  const left = Math.min(window.innerWidth - mw - 6, Math.max(6, x));
  const top = Math.min(window.innerHeight - mh - 6, Math.max(6, y));
  elImgCtx.style.left = `${left}px`;
  elImgCtx.style.top = `${top}px`;
}

async function deleteImage(store, id) {
  if (imgState.busy) return;
  const meta = imgItemMeta(store, id);
  if (!meta) return;
  const nm = meta.name || '图片';
  const isLib = store === 'library';
  const ok = await confirmBox({
    title: isLib ? '删除素材' : '删除图片',
    text: isLib
      ? `把「${nm}」从素材库删除？\n\n会删掉素材库里的这张图片文件（导入列表里的副本不受影响）；已经贴到船体贴图上的画面不会自动擦除。`
      : `从导入列表删除「${nm}」？\n\n只会删掉这张导入的图片；素材库里的副本不受影响。`,
    okText: '删除',
    danger: true,
  });
  if (!ok) return;
  imgState.busy = true;
  try {
    if (imgPlaceUI && imgPlaceUI.store === store && imgPlaceUI.id === id) cancelImgPlacement(true);
    await invoke('img_delete', { store, id });
    if (imgState.selected[store] === id) imgState.selected[store] = null;
    for (const k of Array.from(placedBase.keys())) {
      if (k.endsWith(`|${store}|${id}`)) placedBase.delete(k);
    }
    await refreshImgList();
    toast(`已删除：${nm}`, 'ok');
    log(`已删除${isLib ? '素材库' : '导入'}图片：${nm}`, 'ok');
  } catch (e) {
    showErr('删除图片失败', errMsg(e));
  } finally {
    imgState.busy = false;
  }
}

async function toLibrary(id) {
  if (imgState.busy) return;
  if (imgPlaceUI) cancelImgPlacement(true);
  imgState.busy = true;
  try {
    const meta = await invoke('img_to_library', { id });
    await refreshImgList();
    const nm = (meta && meta.name) || id;
    toast(`已存入素材库：${nm}`, 'ok');
    log(`已存入素材库：${nm}`, 'ok');
  } catch (e) {
    showErr('存入素材库失败', errMsg(e));
  } finally {
    imgState.busy = false;
  }
}

// ---- 在船模上摆放图片：把图片当作贴花投影贴到船体某处（拖动移动、拉边框缩放、点空白完成） ----

let imgPlaceUI = null;
let imgPlaceToken = 0;

// 鼠标命中点是否落在某张贴纸的贴花框内；落在框内时返回它离贴花平面的距离
function decalHitDist(decal, pick) {
  const dx = pick.wx - decal.cx, dy = pick.wy - decal.cy, dz = pick.wz - decal.cz;
  const w = decal.w > 1e-9 ? decal.w : 1;
  const h = decal.h > 1e-9 ? decal.h : 1;
  const u = (dx * decal.rx + dy * decal.ry + dz * decal.rz) / w + 0.5;
  const t = 0.5 - (dx * decal.ux + dy * decal.uy + dz * decal.uz) / h;
  if (u < 0 || u > 1 || t < 0 || t > 1) return Infinity;
  const nx = decal.ry * decal.uz - decal.rz * decal.uy;
  const ny = decal.rz * decal.ux - decal.rx * decal.uz;
  const nz = decal.rx * decal.uy - decal.ry * decal.ux;
  return Math.abs(dx * nx + dy * ny + dz * nz);
}

// 模型上命中点对应的贴纸（多个重叠时取离贴花平面最近的）
function stickerAtPoint(pick) {
  if (!pick) return null;
  let best = null, bestD = Infinity;
  for (const [id, v] of attachedImages()) {
    const d = decalHitDist(v.decal, pick);
    if (d < bestD) {
      bestD = d;
      best = { store: v.store, id };
    }
  }
  return best;
}

function updatePlaceInfo(info) {
  if (!info) return;
  const p = imgPlaceUI;
  const iw = (p && p.img && (p.img.naturalWidth || p.img.width)) || 0;
  const ih = (p && p.img && (p.img.naturalHeight || p.img.height)) || 0;
  const sc = Math.max(1, Math.round((Number(info.scale) || 1) * 100));
  if (elPlaceInfo) elPlaceInfo.textContent = `图片 ${iw} × ${ih} px · 缩放 ${sc}%`;
  const deg = info.spin != null ? Math.round((((info.spin * 180) / Math.PI) % 360 + 360) % 360) % 360 : 0;
  if (elImgScaleVal) elImgScaleVal.textContent = `${sc}%`;
  if (elImgScaleRange) {
    const lo = Number(elImgScaleRange.min) || 10, hi = Number(elImgScaleRange.max) || 400;
    elImgScaleRange.value = String(Math.max(lo, Math.min(hi, sc)));
  }
  if (elImgSpinVal) elImgSpinVal.textContent = `${deg}°`;
  if (elImgSpinRange) elImgSpinRange.value = String(deg);
}

function setPlacingUi(on, meta) {
  if (elPlaceBar) elPlaceBar.classList.toggle('hidden', !on);
  if (elToolSeg) elToolSeg.classList.toggle('is-disabled', !!on);
  if (elHint) elHint.hidden = !!on;
  if (elImgAdjust) {
    elImgAdjust.classList.toggle('hidden', !on);
    if (on && elImgAdjust.scrollIntoView) elImgAdjust.scrollIntoView({ block: 'nearest' });
  }
  if (on) {
    if (elPlaceTitle) {
      const nm = (meta && meta.name) || '图片';
      elPlaceTitle.textContent = equipUI ? `在装备「${equipUI.name}」上摆放「${nm}」` : `在船模上摆放「${nm}」`;
    }
    if (elPlaceOk) elPlaceOk.textContent = equipUI || state.writable ? '完成并贴上' : '完成';
    if (elVpStatus) elVpStatus.textContent = equipUI ? `正在把图片贴到装备「${equipUI.name}」上…` : '正在摆放图片…';
  }
  syncButtons();
}

function endImgPlacement() {
  if (!imgPlaceUI) return;
  imgPlaceUI = null;
  setPlacingUi(false);
  if (elVpStatus && state.loaded) {
    elVpStatus.textContent = equipUI
      ? equipEnteredStatus()
      : (state.writable ? '就绪 · 左键涂抹，右键旋转（选「移动」拖动位置）' : '只读单位 · 该贴图格式不支持写入') + (state.hasAnim ? ' · 底部切换动画' : '');
  }
}

function cancelImgPlacement(silent) {
  imgPlaceToken++;
  if (!imgPlaceUI) return;
  if (viewer) viewer.stopPlacement();
  const nm = imgPlaceUI.name || '图片';
  endImgPlacement();
  if (!silent) log(`已取消摆放图片「${nm}」`, 'dim');
}

function resetImgPlacement() {
  if (!imgPlaceUI || !viewer) return;
  if (viewer.resetPlacement) viewer.resetPlacement();
}

async function startImgPlacement(store, id) {
  const meta = imgItemMeta(store, id);
  if (!meta) return;
  if (!state.loaded || state.loading || !viewer || !viewer.startPlacement) {
    toast('请先在左侧打开一个贴图单位，再在船模上设置图片大小和位置', 'warn');
    return;
  }
  if (state.writeBusy || state.restoreBusy || state.busyStep || (equipUI && equipUI.busy)) {
    toast('正在处理贴图，请稍后再试', 'warn');
    return;
  }
  if (imgPlaceUI) cancelImgPlacement(true);
  const curId = state.curId;
  const eq0 = equipUI;
  const eq = eq0 ? { key: eq0.key, item: eq0.item, tex: eq0.tex, name: eq0.name } : null;
  const token = ++imgPlaceToken;
  if (eq0) {
    // 等这笔装备贴图的笔迹提交落完，再取底图快照
    try {
      await eq0.pending;
    } catch (_) {
      /* ignore */
    }
    if (token !== imgPlaceToken) return;
  }
  let r;
  try {
    r = await invoke('img_get', { store, id });
  } catch (e) {
    showErr('读取图片失败', errMsg(e));
    return;
  }
  let img;
  try {
    img = await loadImgData(r.png);
  } catch (e) {
    showErr('图片解码失败', errMsg(e));
    return;
  }
  if (token !== imgPlaceToken) return;
  if (!state.loaded || state.loading || !state.curId) {
    toast('单位已切换，请重新打开图片摆放', 'warn');
    return;
  }
  if (eq ? (!equipUI || equipUI !== eq0) : !!equipUI) {
    toast('装备涂装状态已变化，请重新打开图片摆放', 'warn');
    return;
  }
  if (state.curId !== curId) {
    toast('单位已切换，请重新打开图片摆放', 'warn');
    return;
  }
  const size = viewer.uvSize();
  if (!size.w || !size.h) {
    toast('当前贴图尺寸异常', 'err');
    return;
  }
  const unit = eq ? `${curId}|eq|${eq.item}|${eq.tex}` : curId;
  const saved = decalOf(meta, unit);
  const key = `${unit}|${store}|${id}`;
  const rec = saved ? placedBase.get(key) : null;
  // 同一张贴纸没被别的改动打断时，用贴之前的底图快照重新合成，移动/重贴都不会残留旧图
  const baseCanvas = saved && rec && rec.ver === canvasVer ? rec.canvas : null;
  const ui = { store, id, meta, img, unit, name: r.name || meta.name || '图片', baseCanvas, equip: eq };
  imgPlaceUI = ui;
  closeImgMenu();
  const hideLayerKey = saved && saved.layer ? `${store}|${id}` : null;
  const ok = viewer.startPlacement({
    img,
    decal: saved || null,
    baseCanvas,
    hideLayerKey,
    onChange: updatePlaceInfo,
    onCommit: (res) => commitImgPlacement(res),
    onCancel: () => {
      endImgPlacement();
      log(`已取消摆放图片「${ui.name}」`, 'dim');
    },
  });
  if (!ok) {
    imgPlaceUI = null;
    toast('请先在左侧打开一个贴图单位，再在船模上设置图片大小和位置', 'warn');
    return;
  }
  setPlacingUi(true, meta);
  const place = eq ? `装备「${eq.name}」的贴图` : '船模';
  log(saved ? `继续调整已贴图片「${ui.name}」（${place}）` : `开始在${place}上摆放图片「${ui.name}」`, 'dim');
}

async function commitImgPlacement(res) {
  const p = imgPlaceUI;
  if (!p) return;
  const nm = p.name || '图片';
  const decal = res && res.decal;
  const overlay = res && res.overlay;
  const eq = p.equip;
  // 投影贴花层模式：装备贴图 UV 重叠/镜像，只保存贴花位置并显示为投影层，不写进贴图
  const layerMode = !!(eq && res && res.mode === 'layer');
  if (!decal || (!overlay && !layerMode)) {
    showErr('贴上图片失败', '没有生成可贴到船体的内容', { modal: false });
    if (viewer && viewer.setPlacementBusy) viewer.setPlacementBusy(false);
    return;
  }
  try {
    await invoke('img_place', { store: p.store, id: p.id, unit: p.unit, decal });
  } catch (e) {
    showErr('保存贴纸位置失败', errMsg(e), { modal: false });
    if (viewer && viewer.setPlacementBusy) viewer.setPlacementBusy(false);
    return;
  }
  let applied = false;
  let baseUsed = null;
  const canApply = eq
    ? !!(equipUI && equipUI.item === eq.item && equipUI.tex === eq.tex && state.loaded && !state.loading)
    : !!(state.writable && state.loaded && !state.loading);
  if (canApply && !layerMode) {
    baseUsed = p.baseCanvas || (viewer && viewer.uvSnapshot ? viewer.uvSnapshot() : null);
    applied = eq ? await applyCanvasToEquip(overlay, nm, baseUsed, eq) : await applyCanvasToShip(overlay, nm, baseUsed);
    if (!applied) baseUsed = null;
  }
  if (layerMode) {
    // 先把已贴记录拉新并重建投影层（摆放中这一层暂时隐藏），再收起摆放预览，画面直接换成新位置的层
    await refreshImgList();
    if (viewer) viewer.stopPlacement();
  } else {
    if (viewer) viewer.stopPlacement();
    if (applied && baseUsed) placedBase.set(`${p.unit}|${p.store}|${p.id}`, { ver: canvasVer, canvas: baseUsed });
  }
  if (imgPlaceUI === p) {
    endImgPlacement();
    if (layerMode && elVpStatus) elVpStatus.textContent = `已贴上图片「${nm}」· 投影贴花，可在左侧「已贴」里双击再次调整`;
    else if (applied && elVpStatus) elVpStatus.textContent = `已贴上图片「${nm}」· Ctrl+Z 撤销`;
  }
  if (!layerMode) await refreshImgList();
  if (layerMode) {
    toast(`已贴上「${nm}」`, 'ok');
    log(`已把图片「${nm}」贴到装备「${eq.name}」上并保存位置（贴花落在该贴图 UV 重叠/镜像的纹素上，保留为投影贴花层，不写入贴图）`, 'ok');
  } else if (applied) {
    toast(`已贴上「${nm}」`, 'ok');
    log(eq ? `已把图片「${nm}」贴到装备「${eq.name}」的贴图上并保存位置` : `已把图片「${nm}」贴到船体表面并保存位置`, 'ok');
  } else {
    toast(`已保存「${nm}」的贴纸位置`, 'ok');
    log(`已保存图片「${nm}」的贴纸位置（未写入当前贴图）`, 'ok');
  }
}

// ---- 图片编辑（独立窗口：PhotoCraft） ----

async function openEditor(store, id) {
  closeImgMenu();
  if (imgPlaceUI) cancelImgPlacement(true);
  try {
    await invoke('open_img_editor', { store: store === 'library' ? 'library' : 'imports', id: String(id || '') });
  } catch (e) {
    showErr('打开图片编辑窗口失败', errMsg(e));
  }
}

// ---- 贴上船只 ----

async function applyCanvasToShip(overlay, label, baseCanvas) {
  if (!state.loaded || state.loading) {
    toast('请先在左侧打开一个贴图单位，再贴上图片', 'warn');
    return false;
  }
  if (!state.writable) {
    toast('当前单位贴图只读，无法贴上图片', 'warn');
    return false;
  }
  if (state.writeBusy || state.restoreBusy || state.busyStep) {
    toast('正在处理贴图，请稍后再试', 'warn');
    return false;
  }
  const size = viewer.uvSize();
  const W = size.w;
  const H = size.h;
  if (!W || !H || !overlay || !overlay.width || !overlay.height) {
    toast('当前贴图尺寸异常', 'err');
    return false;
  }
  const c = document.createElement('canvas');
  c.width = W;
  c.height = H;
  const cx = c.getContext('2d');
  // 以底图（贴之前的贴图/快照）为底，叠上只覆盖贴纸投影区域的覆盖层
  const base = baseCanvas || (viewer.uvSnapshot ? viewer.uvSnapshot() : null);
  if (base) cx.drawImage(base, 0, 0);
  else {
    cx.fillStyle = '#000';
    cx.fillRect(0, 0, W, H);
  }
  cx.drawImage(overlay, 0, 0);
  const pngB64 = c.toDataURL('image/png').split(',')[1];
  state.busyStep = true;
  syncButtons();
  try {
    const r = await invoke('commit_stroke', { pngB64 });
    state.undo = r.undo;
    state.redo = r.redo;
    state.dirty = r.dirty;
    canvasVer++;
    await viewer.syncFromPng(pngB64);
    if (elVpStatus) elVpStatus.textContent = `已贴上图片「${label}」· Ctrl+Z 撤销`;
    log(`已贴上图片：${label}（${W}×${H}）`, 'ok');
    return true;
  } catch (e) {
    showErr('贴上图片失败', errMsg(e));
    return false;
  } finally {
    state.busyStep = false;
    syncButtons();
  }
}

// 单件涂装里贴上图片：合成到当前装备贴图，记录进装备贴图的撤销栈（与画笔共用「保存贴图 / 还原原贴图」）
async function applyCanvasToEquip(overlay, label, baseCanvas, eq) {
  const e = equipUI;
  if (!e || e.item !== eq.item || e.tex !== eq.tex) {
    toast('装备涂装状态已变化，请重新进入该装备再贴图片', 'warn');
    return false;
  }
  if (state.loading || state.busyStep || e.busy) {
    toast('正在处理贴图，请稍后再试', 'warn');
    return false;
  }
  const size = viewer.uvSize();
  const W = size.w;
  const H = size.h;
  if (!W || !H || !overlay || !overlay.width || !overlay.height) {
    toast('当前贴图尺寸异常', 'err');
    return false;
  }
  const c = document.createElement('canvas');
  c.width = W;
  c.height = H;
  const cx = c.getContext('2d');
  const base = baseCanvas || (viewer.uvSnapshot ? viewer.uvSnapshot() : null);
  if (base) cx.drawImage(base, 0, 0);
  else {
    cx.fillStyle = '#000';
    cx.fillRect(0, 0, W, H);
  }
  cx.drawImage(overlay, 0, 0);
  const pngB64 = c.toDataURL('image/png').split(',')[1];
  state.busyStep = true;
  syncButtons();
  try {
    const item = e.item;
    const tex = e.tex;
    const task = e.pending.then(() => invoke('equip_commit_stroke', { item, tex, pngB64 }));
    e.pending = task.catch(() => {});
    const r = await task;
    if (equipUI !== e) return false;
    e.undo = r.undo;
    e.redo = r.redo;
    e.dirty = true;
    canvasVer++;
    await viewer.syncEquipPng(pngB64);
    if (elVpStatus) elVpStatus.textContent = `已贴上图片「${label}」· Ctrl+Z 撤销`;
    renderEquipPaintBar();
    log(`已贴上图片：${label}（${W}×${H}）`, 'ok');
    return true;
  } catch (err) {
    showErr('贴上图片失败', errMsg(err));
    return false;
  } finally {
    state.busyStep = false;
    syncButtons();
  }
}

// ---- 导入（拖入 / 文件选择） ----

async function importImageFile(path) {
  const f = await invoke('read_image_file', { path });
  const mime = f.mime || 'image/png';
  const file = String(f.name || '图片');
  const dataUrl = `data:${mime};base64,${f.b64}`;
  const name = file.replace(/\.[^.]+$/, '');
  try {
    return await invoke('img_add', { store: 'imports', name, dataB64: dataUrl });
  } catch (e) {
    if (!/UNSUPPORTED|图像解析失败/.test(errMsg(e))) throw e;
  }
  // 后端不支持的格式（webp / bmp / gif 等）交给 WebView 解码，再转成 PNG 保存
  let img;
  try {
    img = await loadImgData(dataUrl);
  } catch (_) {
    throw new Error('无法解码该图片');
  }
  const c = document.createElement('canvas');
  c.width = img.naturalWidth;
  c.height = img.naturalHeight;
  const cx = c.getContext('2d');
  cx.fillStyle = '#000';
  cx.fillRect(0, 0, c.width, c.height);
  cx.drawImage(img, 0, 0);
  return await invoke('img_add', { store: 'imports', name, dataB64: c.toDataURL('image/png') });
}

export async function handleImagePaths(paths) {
  const list = (Array.isArray(paths) ? paths : []).filter(isImagePath);
  if (!list.length) return;
  if (imgState.busy) {
    toast('正在导入图片，请稍候…', 'warn');
    return;
  }
  if (imgPlaceUI) cancelImgPlacement(true);
  imgState.busy = true;
  if (elDropVeil) elDropVeil.classList.add('hidden');
  try {
    switchTab('tex');
    let last = null;
    let ok = 0;
    const fails = [];
    for (const p of list) {
      try {
        const meta = await importImageFile(p);
        if (meta && meta.id) {
          ok++;
          last = meta;
        }
      } catch (e) {
        fails.push(`${basenameSafe(p)}：${errMsg(e)}`);
      }
    }
    if (ok) {
      imgState.store = 'imports';
      if (last) imgState.selected.imports = last.id;
      await refreshImgList();
      log(`导入图片 ${ok} 张${last ? `：${last.name}（${last.w}×${last.h}）` : ''}`, 'ok');
    }
    if (fails.length) showErr('部分图片导入失败', fails.join('\n'));
    if (!last) return;
    if (state.loaded && (state.writable || equipUI) && !state.loading) {
      await startImgPlacement('imports', last.id);
    } else if (state.loaded && !equipUI && !state.writable) {
      toast(`已导入图片「${last.name}」；当前单位只读，无法贴上`, 'warn');
    } else {
      toast(`已导入图片「${last.name}」；打开贴图单位后点「贴上船只」`, 'ok');
    }
  } finally {
    imgState.busy = false;
  }
}

function initImgUi() {
  elDropVeil = $('#dropVeil');
  elImgCtx = $('#imgCtxMenu');
  elImgCount = $('#imgCount');
  elImgPick = $('#imgPickBtn');
  elImgApply = $('#imgApplyBtn');
  elImgTabs = $('#imgStoreTabs');
  elImgGrid = $('#imgGrid');
  elImgAttached = $('#imgAttached');
  elImgAttachedList = $('#imgAttachedList');
  elImgAttachedCount = $('#imgAttachedCount');
  if (!elImgGrid) return;

  elImgTabs.addEventListener('click', (e) => {
    const btn = e.target.closest('button[data-store]');
    if (!btn) return;
    imgState.store = btn.dataset.store === 'library' ? 'library' : 'imports';
    renderImgPanel();
  });

  elImgGrid.addEventListener('click', (e) => {
    const item = e.target.closest('.img-item');
    if (!item) return;
    const store = item.dataset.store === 'library' ? 'library' : 'imports';
    imgState.selected[store] = item.dataset.id;
    // 原地更新选中态，不重绘列表（否则双击的第二次点击落到新节点上，dblclick 不触发）
    for (const el of $$('.img-item', elImgGrid)) el.classList.toggle('on', el.dataset.id === imgState.selected[imgState.store]);
    if (elImgApply) elImgApply.disabled = !imgState.selected[imgState.store];
  });
  // 双击图片列表里的贴纸：直接进入船模上调整位置与大小
  elImgGrid.addEventListener('dblclick', (e) => {
    const item = e.target.closest('.img-item');
    if (!item) return;
    if (imgPlaceUI) return;
    startImgPlacement(item.dataset.store === 'library' ? 'library' : 'imports', item.dataset.id);
  });

  elImgGrid.addEventListener('contextmenu', (e) => {
    const item = e.target.closest('.img-item');
    if (!item) return;
    e.preventDefault();
    e.stopPropagation();
    const store = item.dataset.store === 'library' ? 'library' : 'imports';
    imgState.selected[store] = item.dataset.id;
    renderImgPanel();
    openImgMenu(store, item.dataset.id, e.clientX, e.clientY);
  });

  // 本模型已贴图片：点选可切到对应分类，双击再次进入船模调整位置与大小，右键同图片菜单
  if (elImgAttachedList) {
    elImgAttachedList.addEventListener('click', (e) => {
      const item = e.target.closest('.img-placed-item');
      if (!item) return;
      const store = item.dataset.store === 'library' ? 'library' : 'imports';
      imgState.store = store;
      imgState.selected[store] = item.dataset.id;
      renderImgPanel(true);
    });
    elImgAttachedList.addEventListener('dblclick', (e) => {
      const item = e.target.closest('.img-placed-item');
      if (!item) return;
      if (imgPlaceUI) return;
      startImgPlacement(item.dataset.store === 'library' ? 'library' : 'imports', item.dataset.id);
    });
    elImgAttachedList.addEventListener('contextmenu', (e) => {
      const item = e.target.closest('.img-placed-item');
      if (!item) return;
      e.preventDefault();
      e.stopPropagation();
      const store = item.dataset.store === 'library' ? 'library' : 'imports';
      openImgMenu(store, item.dataset.id, e.clientX, e.clientY);
    });
  }

  elImgCtx.addEventListener('click', (e) => {
    const btn = e.target.closest('button[data-act]');
    if (!btn) return;
    const act = btn.dataset.act;
    if (btn.dataset.kind === 'equip') {
      const key = btn.dataset.key || '';
      closeImgMenu();
      if (act === 'paint') enterEquipPaint(key);
      return;
    }
    const store = btn.dataset.store === 'library' ? 'library' : 'imports';
    const id = btn.dataset.id;
    closeImgMenu();
    if (act === 'edit') openEditor(store, id);
    else if (act === 'size') startImgPlacement(store, id);
    else if (act === 'library') toLibrary(id);
    else if (act === 'del') deleteImage(store, id);
  });

  document.addEventListener('click', (e) => {
    if (elImgCtx.classList.contains('hidden')) return;
    if (e.target && e.target.closest && e.target.closest('#imgCtxMenu')) return;
    closeImgMenu();
  });
  window.addEventListener('keydown', (e) => {
    if (e.key === 'Escape') closeImgMenu();
  });
  window.addEventListener('blur', closeImgMenu);
  window.addEventListener('resize', closeImgMenu);

  elImgPick.addEventListener('click', async () => {
    if (imgState.busy) return;
    try {
      const paths = await invoke('pick_files', {
        title: '选择图片（可多选）',
        exts: ['png', 'jpg', 'jpeg', 'webp', 'bmp', 'gif'],
      });
      if (Array.isArray(paths) && paths.length) await handleImagePaths(paths);
    } catch (e) {
      showErr('选择图片失败', errMsg(e));
    }
  });

  elImgApply.addEventListener('click', async () => {
    const store = imgState.store;
    const id = imgState.selected[store];
    if (!id) {
      toast('请先选中一张图片', 'warn');
      return;
    }
    if (imgPlaceUI) {
      toast('正在船模上摆放图片，请先点「完成」或「取消」', 'warn');
      return;
    }
    if (!state.loaded || state.loading) {
      toast('请先在左侧打开一个贴图单位', 'warn');
      return;
    }
    if (!state.writable && !equipUI) {
      toast('当前单位贴图只读，无法贴上图片', 'warn');
      return;
    }
    await startImgPlacement(store, id);
  });

  // 独立编辑窗口（PhotoCraft）保存后刷新列表；点「贴上船只」时进入船模上摆放（自动出现调整框）
  listen('rainy://img-updated', async () => {
    await refreshImgList();
  });
  listen('rainy://apply-image', async (payload) => {
    const store = payload && payload.store === 'library' ? 'library' : 'imports';
    const id = payload && payload.id;
    if (!id) return;
    if (imgPlaceUI) cancelImgPlacement(true);
    await refreshImgList();
    await startImgPlacement(store, String(id));
  });

  // 船模上摆放图片：顶部工具条的按钮
  elPlaceBar = $('#placeBar');
  elPlaceTitle = $('#placeTitle');
  elPlaceInfo = $('#placeInfo');
  elPlaceOk = $('#placeOk');
  elImgAdjust = $('#imgAdjust');
  elImgScaleRange = $('#imgScaleRange');
  elImgScaleVal = $('#imgScaleVal');
  elImgSpinRange = $('#imgSpinRange');
  elImgSpinVal = $('#imgSpinVal');
  if (elPlaceBar) {
    $('#placeReset').addEventListener('click', resetImgPlacement);
    $('#placeCancel').addEventListener('click', () => cancelImgPlacement(false));
    elPlaceOk.addEventListener('click', () => {
      if (viewer && viewer.isPlacing && viewer.isPlacing()) viewer.commitPlacement();
    });
  }
  // 摆放图片：侧栏大小 / 旋转滑块
  if (elImgScaleRange) elImgScaleRange.addEventListener('input', () => {
    if (imgPlaceUI && viewer && viewer.setPlacementScale) viewer.setPlacementScale(Number(elImgScaleRange.value) / 100);
  });
  if (elImgSpinRange) elImgSpinRange.addEventListener('input', () => {
    if (imgPlaceUI && viewer && viewer.setPlacementSpin) viewer.setPlacementSpin(Number(elImgSpinRange.value));
  });

  refreshImgList();
}

// ---------------------------------------------------------------- 初始化

export function initTex() {
  elCount = $('#texCount');
  elInfo = $('#unitInfo');
  elFilters = $('#texFilters');
  elList = $('#unitList');
  elNote = $('#texIndexNote');
  elNoteText = $('#texIndexNoteText');
  elRebuild = $('#texRebuildBtn');
  elVpStatus = $('#vpStatus');
  elLoading = $('#vpLoading');
  elLoadingText = $('#vpLoadingText');
  elError = $('#vpError');
  elVpUnitName = $('#vpUnitName');
  elWrite = $('#btnWrite');
  elRestore = $('#btnRestore');
  elUndo = $('#vpUndo');
  elRedo = $('#vpRedo');
  elToolSeg = $('#toolSeg');
  elSwatch = $('#brushSwatch');
  elColor = $('#brushColor');
  elRange = $('#brushRange');
  elVal = $('#brushVal');
  elAnim = $('#vpAnim');
  elAnimPanel = $('#animPanel');
  elEquipPanel = $('#equipPanel');
  elEquipList = $('#equipList');
  elEquipCount = $('#equipCount');
  elSwatches = $('#brushSwatches');
  elMinus = $('#brushMinus');
  elPlus = $('#brushPlus');
  elHint = $('#vpHint');
  elSearchBox = $('#texSearchBox');
  elSearch = $('#texSearch');
  elSearchClear = $('#texSearchClear');
  elTextSub = $('#textSub');
  elTextVal = $('#textSizeVal');
  elTextRange = $('#textSizeRange');
  elTextMinus = $('#textSizeMinus');
  elTextPlus = $('#textSizePlus');
  elColorMore = $('#colorMoreBtn');
  elPalette = $('#colorPalette');
  elCpSv = $('#cpSv');
  elCpSvBase = $('#cpSvBase');
  elCpSvHandle = $('#cpSvHandle');
  elCpHue = $('#cpHue');
  elCpHueHandle = $('#cpHueHandle');
  elCpPreview = $('#cpPreview');
  elCpHex = $('#cpHex');

  const initial = parseHex(elColor && elColor.value);
  if (initial) state.color = initial;
  state.brush = Math.max(1, Math.min(200, Number(elRange && elRange.value) || 12));
  if (elRange) elRange.value = String(state.brush);
  setTextSize(Number(elTextRange && elTextRange.value) || 48);
  syncBrushUi();

  viewer = createViewer($('#scene3d'), {
    onHint(kind, text) {
      if (elVpStatus) elVpStatus.textContent = text;
    },
    onPick(rgb) {
      applyColor(rgb);
    },
    onTextClick(p) {
      openTextDialog(p);
    },
    onCommit: async (pngB64) => {
      if (equipUI) {
        const e = equipUI;
        const item = e.item;
        const tex = e.tex;
        const task = e.pending.then(() => invoke('equip_commit_stroke', { item, tex, pngB64 }));
        e.pending = task.catch(() => {});
        const r = await task;
        if (equipUI !== e) return;
        e.undo = r.undo;
        e.redo = r.redo;
        e.dirty = true;
        canvasVer++;
        renderEquipPaintBar();
        syncButtons();
        return;
      }
      const r = await invoke('commit_stroke', { pngB64 });
      state.undo = r.undo;
      state.redo = r.redo;
      state.dirty = r.dirty;
      canvasVer++;
      syncButtons();
    },
    onError(e) {
      showErr('贴图操作失败', (e && e.message) || String(e), { modal: false });
      doneErr('贴图操作失败');
    },
    // 模型上已贴的贴纸（命中点落在贴花框内）与双击进入调整；装备涂装模式下都不适用
    isStickerArea(pick) {
      return !equipUI && !!(pick && stickerAtPoint(pick));
    },
    onStickerDblClick(ev) {
      if (equipUI || imgPlaceUI || !state.loaded || state.loading || state.busyStep) return false;
      if (!viewer || !viewer.pickAtClient) return false;
      const pick = viewer.pickAtClient(ev.clientX, ev.clientY);
      const hit = stickerAtPoint(pick);
      if (!hit) return false;
      startImgPlacement(hit.store, hit.id);
      return true;
    },
  });

  // 工具切换
  elToolSeg.addEventListener('click', (e) => {
    const btn = e.target.closest('button[data-tool]');
    if (!btn) return;
    if (imgPlaceUI) return;
    state.tool = Number(btn.dataset.tool) | 0;
    viewer.setTool(state.tool);
    syncBrushUi();
  });

  // 颜色
  elColor.addEventListener('input', () => {
    const rgb = parseHex(elColor.value);
    if (rgb) applyColor(rgb);
  });
  elColor.addEventListener('change', () => {
    const rgb = parseHex(elColor.value);
    if (rgb) applyColor(rgb);
  });

  // 快捷色块
  if (elSwatches) {
    elSwatches.addEventListener('click', (e) => {
      const btn = e.target.closest('.swatch-btn');
      const rgb = btn && parseHex(btn.dataset.color);
      if (!rgb) return;
      applyColor(rgb);
    });
  }

  // 笔刷大小：滑块与两侧 −/+
  const brushStep = () => (state.brush >= 20 ? 5 : 1);
  elRange.addEventListener('input', () => setBrush(Number(elRange.value)));
  if (elMinus) elMinus.addEventListener('click', () => setBrush(state.brush - brushStep()));
  if (elPlus) elPlus.addEventListener('click', () => setBrush(state.brush + brushStep()));

  // 文字字号
  if (elTextRange) elTextRange.addEventListener('input', () => setTextSize(Number(elTextRange.value)));
  const textStep = () => (state.textSize >= 64 ? 10 : state.textSize >= 24 ? 4 : 1);
  if (elTextMinus) elTextMinus.addEventListener('click', () => setTextSize(state.textSize - textStep()));
  if (elTextPlus) elTextPlus.addEventListener('click', () => setTextSize(state.textSize + textStep()));

  // 调色盘：箭头开合、SV 方块/色相条拖拽、十六进制输入
  if (elColorMore) {
    elColorMore.addEventListener('click', () => {
      if (palette.open) closePalette();
      else openPalette();
    });
  }
  bindPaletteDrag(elCpSv, 'sv', (x, y) => {
    const r = elCpSv.getBoundingClientRect();
    if (!r.width || !r.height) return;
    palette.s = Math.max(0, Math.min(1, (x - r.left) / r.width));
    palette.v = Math.max(0, Math.min(1, 1 - (y - r.top) / r.height));
    paletteApply();
  });
  bindPaletteDrag(elCpHue, 'hue', (x) => {
    const r = elCpHue.getBoundingClientRect();
    if (!r.width) return;
    palette.h = Math.max(0, Math.min(359.999, ((x - r.left) / r.width) * 360));
    paletteApply();
  });
  if (elCpHex) {
    elCpHex.addEventListener('input', () => {
      const rgb = parseHex(elCpHex.value);
      if (rgb) applyColor(rgb);
    });
    elCpHex.addEventListener('change', () => {
      const rgb = parseHex(elCpHex.value);
      if (rgb) applyColor(rgb);
      else elCpHex.value = rgbToHex(state.color).toUpperCase();
    });
    elCpHex.addEventListener('keydown', (e) => {
      if (e.key === 'Enter') {
        e.preventDefault();
        elCpHex.blur();
      }
    });
    elCpHex.addEventListener('focus', () => elCpHex.select());
  }
  document.addEventListener(
    'pointerdown',
    (e) => {
      if (!palette.open) return;
      const t = e.target;
      if ((elPalette && elPalette.contains(t)) || (elColorMore && elColorMore.contains(t))) return;
      closePalette();
    },
    true
  );
  document.addEventListener(
    'scroll',
    () => {
      if (palette.open) closePalette();
    },
    true
  );
  window.addEventListener('resize', () => {
    if (palette.open) closePalette();
  });
  window.addEventListener(
    'keydown',
    (e) => {
      if (e.key !== 'Escape' || !palette.open) return;
      e.preventDefault();
      e.stopPropagation();
      closePalette();
      if (elColorMore) elColorMore.focus();
    },
    true
  );

  // 撤销 / 重做 / 复位
  elUndo.addEventListener('click', () => stepUndo(false));
  elRedo.addEventListener('click', () => stepUndo(true));
  $('#vpFit').addEventListener('click', () => viewer.fit());

  // 锁定装备 / 挂载显隐 + 右键「绘制」单独涂装
  if (elEquipList) {
    elEquipList.addEventListener('change', (e) => {
      const cb = e.target && e.target.closest ? e.target.closest('input[type="checkbox"][data-key]') : null;
      if (!cb) return;
      const key = cb.dataset.key;
      const ent0 = state.equips.find((x) => x.key === key);
      if (equipUI) {
        // 涂装模式只显示当前装备，显隐开关暂不生效
        cb.checked = ent0 ? !!ent0.visible : true;
        return;
      }
      const on = !!cb.checked;
      const row = cb.closest('.equip-item');
      if (row) row.classList.toggle('off', !on);
      const ent = ent0;
      if (ent) ent.visible = on;
      if (viewer) viewer.setEquipVisible(key, on);
    });
    elEquipList.addEventListener('click', (e) => {
      const btn = e.target && e.target.closest ? e.target.closest('button[data-eq-state]') : null;
      if (!btn || btn.disabled || !viewer) return;
      if (imgPlaceUI) {
        toast('正在船模上摆放图片，完成或取消后再切换动画', 'warn');
        return;
      }
      const entry = btn.closest('.equip-entry');
      const grp = btn.closest('.vp-anim-group');
      if (!entry || !grp) return;
      const key = entry.dataset.key || '';
      const li = Number(grp.dataset.eqLayer) | 0;
      const si = Number(btn.dataset.eqState) | 0;
      if (viewer.setEquipAnimState(key, li, si)) syncEquipAnimUi(key);
    });
    elEquipList.addEventListener('contextmenu', (e) => {
      const row = e.target && e.target.closest ? e.target.closest('.equip-item') : null;
      if (!row) return;
      const key = row.dataset.key || '';
      if (!key) return;
      e.preventDefault();
      e.stopPropagation();
      if (equipUI && equipUI.busy) return;
      if (imgPlaceUI) return;
      openEquipMenu(key, e.clientX, e.clientY);
    });
  }

  // 装备涂装模式条（视口左上角）
  elEpBar = $('#equipPaintBar');
  elEpTitle = $('#epTitle');
  elEpTabs = $('#epTexTabs');
  elEpState = $('#epState');
  elEpSave = $('#epSave');
  elEpRestore = $('#epRestore');
  elEpBack = $('#epBack');
  if (elEpBar) {
    elEpSave.addEventListener('click', saveEquipPaint);
    elEpRestore.addEventListener('click', restoreEquipPaint);
    elEpBack.addEventListener('click', exitEquipPaint);
    elEpTabs.addEventListener('click', (e) => {
      const btn = e.target.closest('button[data-ep-tex]');
      if (!btn || btn.disabled || imgPlaceUI) return;
      switchEquipPaintTex(Number(btn.dataset.epTex) | 0);
    });
  }

  // 动画状态切换
  if (elAnim) {
    elAnim.addEventListener('click', (e) => {
      const btn = e.target.closest('button[data-state]');
      if (!btn || btn.disabled) return;
      const grp = btn.closest('.vp-anim-group');
      if (!grp) return;
      const li = Number(grp.dataset.layer);
      const si = Number(btn.dataset.state);
      if (imgPlaceUI) {
        toast('正在船模上摆放图片，完成或取消后再切换动画', 'warn');
        return;
      }
      if (equipUI) {
        toast('正在装备涂装，先点「返回整船」再切换动画', 'warn');
        return;
      }
      if (viewer.setAnimState(li, si)) syncAnimUi();
    });
  }

  // 写入 / 还原
  elWrite.addEventListener('click', onWrite);
  elRestore.addEventListener('click', onRestore);

  // 分类筛选
  elFilters.addEventListener('click', (e) => {
    const btn = e.target.closest('.chipbtn[data-cat]');
    if (!btn) return;
    state.filter = btn.dataset.cat;
    renderFilters();
    renderList();
  });

  // 单位搜索
  if (elSearch) {
    elSearch.addEventListener('input', () => {
      state.query = elSearch.value;
      syncSearchUi();
      renderList();
    });
    elSearch.addEventListener('keydown', (e) => {
      if (e.key !== 'Escape' || e.isComposing || e.keyCode === 229) return;
      e.stopPropagation();
      if (elSearch.value) {
        elSearch.value = '';
        state.query = '';
        syncSearchUi();
        renderList();
      } else {
        elSearch.blur();
      }
    });
  }
  if (elSearchClear) {
    elSearchClear.addEventListener('click', () => {
      if (!elSearch) return;
      elSearch.value = '';
      state.query = '';
      syncSearchUi();
      renderList();
      elSearch.focus();
    });
  }

  // 单位列表（事件委托）
  elList.addEventListener('click', (e) => {
    const card = e.target.closest('.unit-card');
    if (!card) return;
    const id = card.dataset.id;
    if (!id) return;
    if (id === state.curId && (state.loading || state.loaded)) return;
    openUnit(id);
  });

  // 刷新
  $('#texRefresh').addEventListener('click', async () => {
    await refreshStatus();
    await refreshUnits();
    toast('已刷新', 'ok');
  });
  elRebuild.addEventListener('click', () => {
    const hasIdx = !!(appState.status && appState.status.index);
    buildIndex(hasIdx);
  });

  // 快捷键：贴图页 Ctrl+F 聚焦搜索，Ctrl+Z / Ctrl+Shift+Z / Ctrl+Y 撤销重做
  window.addEventListener('keydown', (e) => {
    if (!e.ctrlKey || e.altKey || e.metaKey) return;
    if (!elList || !$('#pane-tex').classList.contains('active')) return;
    if (hasModal() || imgPlaceUI) return;
    const k = String(e.key || '').toLowerCase();
    if (k === 'f') {
      e.preventDefault();
      if (elSearch) {
        elSearch.focus();
        elSearch.select();
      }
      return;
    }
    const tag = ((e.target && e.target.tagName) || '').toLowerCase();
    if (tag === 'input' || tag === 'textarea' || tag === 'select') return;
    if (k === 'z') {
      e.preventDefault();
      stepUndo(!!e.shiftKey);
    } else if (k === 'y') {
      e.preventDefault();
      stepUndo(true);
    }
  });

  // Esc 返回整船（右键菜单打开时先只关菜单；有弹窗或正在摆放图片时不退出）
  window.addEventListener('keydown', (e) => {
    if (e.key !== 'Escape' || !equipUI) return;
    if (hasModal() || imgPlaceUI) return;
    if (elImgCtx && !elImgCtx.classList.contains('hidden')) return;
    if (!$('#pane-tex').classList.contains('active')) return;
    e.preventDefault();
    exitEquipPaint();
  });

  onTab('tex', () => {
    if (viewer) viewer.resize();
  });

  on('status', () => renderIndexNote());
  on('units:reload', () => refreshUnits());
  on('gamedir', () => refreshUnits());

  initImgUi();
}
