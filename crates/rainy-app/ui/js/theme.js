// Rainy 主题与强调色：与数据站 PC 客户端同一套规则
// （Dark.xaml / Light.xaml 的 7 套强调色 + AccentManager 的 Soft/Line/Lite/OnAccent 派生）。
// 只负责把令牌写到 <html> 的 CSS 变量上；组件样式与 canvas 都从变量取值。

const KEY_THEME = 'rainy.theme';
const KEY_ACCENT = 'rainy.accent';

// 顺序与 PC 客户端 AccentManager.Presets / 安卓 ACCENT_COLORS 一一对应
export const ACCENTS = [
  { name: '薄荷绿', light: '#0A7D3E', dark: '#6BD9BE' },
  { name: '靛蓝', light: '#3B40C4', dark: '#636AFF' },
  { name: '玫红', light: '#B01560', dark: '#E4397E' },
  { name: '冰青', light: '#0E6E6A', dark: '#A5FFFB' },
  { name: '暗红', light: '#8E0F26', dark: '#C11735' },
  { name: '珊瑚', light: '#C41F42', dark: '#FD446A' },
  { name: '粉桃', light: '#B04E60', dark: '#F08094' },
];

const state = { theme: 'dark', accent: 0 };
const listeners = new Set();
let wired = false;

function clampIndex(i) {
  const n = Number(i);
  return Number.isInteger(n) && n >= 0 && n < ACCENTS.length ? n : 0;
}

function hexToRgb(hex) {
  const s = String(hex || '').replace('#', '');
  const v = s.length === 3 ? s.split('').map((c) => c + c).join('') : s;
  const n = parseInt(v, 16);
  if (!Number.isFinite(n) || v.length !== 6) return { r: 0, g: 0, b: 0 };
  return { r: (n >> 16) & 255, g: (n >> 8) & 255, b: n & 255 };
}

function rgbToHex(r, g, b) {
  const h = (x) => Math.max(0, Math.min(255, Math.round(x))).toString(16).padStart(2, '0').toUpperCase();
  return '#' + h(r) + h(g) + h(b);
}

/** a 以 t 的比例叠在 b 上（t=0 全是 b，t=1 全是 a）——同 AccentManager.Blend */
function blend(a, b, t) {
  const A = hexToRgb(a);
  const B = hexToRgb(b);
  return rgbToHex(A.r * t + B.r * (1 - t), A.g * t + B.g * (1 - t), A.b * t + B.b * (1 - t));
}

function rgba(hex, alpha) {
  const c = hexToRgb(hex);
  return `rgba(${c.r}, ${c.g}, ${c.b}, ${alpha})`;
}

/** 强调底上的字色：按 WCAG 相对亮度选（>0.30 配深字，否则白字）——同 AccentManager.OnAccent */
function onAccent(hex) {
  const lin = (v) => {
    const x = v / 255;
    return x <= 0.03928 ? x / 12.92 : Math.pow((x + 0.055) / 1.055, 2.4);
  };
  const c = hexToRgb(hex);
  const lum = 0.2126 * lin(c.r) + 0.7152 * lin(c.g) + 0.0722 * lin(c.b);
  return lum > 0.30 ? '#0E1620' : '#FFFFFF';
}

/** 取当前生效的 canvas 颜色变量（带缓存兜底，切主题/强调色后自动跟着变） */
export function cssVar(name, fallback) {
  try {
    const v = getComputedStyle(document.documentElement).getPropertyValue(name).trim();
    return v || fallback || '';
  } catch (_) {
    return fallback || '';
  }
}

export function getThemeState() {
  return { theme: state.theme, accent: state.accent, name: ACCENTS[state.accent].name };
}

export function onThemeChange(fn) {
  if (typeof fn === 'function') listeners.add(fn);
}

function renderSettings() {
  const root = document.documentElement;
  document.querySelectorAll('#setThemeSeg button[data-theme-val]').forEach((b) => {
    b.classList.toggle('on', b.dataset.themeVal === state.theme);
  });
  const box = document.getElementById('setAccents');
  if (box) {
    if (!box.children.length) {
      ACCENTS.forEach((p, i) => {
        const b = document.createElement('button');
        b.type = 'button';
        b.className = 'accent-dot';
        b.dataset.accent = String(i);
        b.title = p.name;
        b.setAttribute('aria-label', `强调色：${p.name}`);
        b.innerHTML = '<i></i>';
        box.appendChild(b);
      });
    }
    box.querySelectorAll('.accent-dot').forEach((b) => {
      const i = clampIndex(b.dataset.accent);
      const p = ACCENTS[i];
      const col = state.theme === 'light' ? p.light : p.dark;
      b.style.setProperty('--dot-color', col);
      b.classList.toggle('on', i === state.accent);
      b.title = p.name;
    });
  }
  const nameEl = document.getElementById('setAccentName');
  if (nameEl) nameEl.textContent = ACCENTS[state.accent].name;
  root.dataset.accent = String(state.accent);
}

function apply(theme, accent, persist) {
  const nextTheme = theme === 'light' ? 'light' : 'dark';
  const nextAccent = clampIndex(accent);
  state.theme = nextTheme;
  state.accent = nextAccent;

  const root = document.documentElement;
  root.dataset.theme = nextTheme;
  root.dataset.accent = String(nextAccent);

  const light = nextTheme === 'light';
  const preset = ACCENTS[nextAccent];
  const accentCol = light ? preset.light : preset.dark;
  const card = light ? '#FFFFFF' : '#1D1D1D';
  const soft = blend(accentCol, card, light ? 0.10 : 0.12);
  const line = blend(accentCol, card, light ? 0.30 : 0.40);
  const lite = blend('#FFFFFF', accentCol, light ? 0.45 : 0.30);
  const ink = onAccent(accentCol);

  root.style.setProperty('--accent', accentCol);
  root.style.setProperty('--accent-hi', lite);
  root.style.setProperty('--accent-dim', accentCol);
  root.style.setProperty('--accent-soft', soft);
  root.style.setProperty('--accent-line', line);
  root.style.setProperty('--accent-ink', ink);

  // 波形/时间轴 canvas 用色（强调色派生部分；其余在 tokens.css 里按主题切）
  root.style.setProperty('--c-accent', rgba(accentCol, 0.84));
  root.style.setProperty('--c-accent-soft', rgba(accentCol, 0.10));
  root.style.setProperty('--c-accent-line', rgba(accentCol, 0.62));
  root.style.setProperty('--c-sel-text', ink);

  if (persist) {
    try {
      localStorage.setItem(KEY_THEME, nextTheme);
      localStorage.setItem(KEY_ACCENT, String(nextAccent));
    } catch (_) {}
  }

  renderSettings();
  for (const fn of Array.from(listeners)) {
    try {
      fn(getThemeState());
    } catch (e) {
      console.error(e);
    }
  }
}

export function initTheme() {
  let theme = 'dark';
  let accent = 0;
  try {
    const t = localStorage.getItem(KEY_THEME);
    if (t === 'light' || t === 'dark') theme = t;
    const a = parseInt(localStorage.getItem(KEY_ACCENT), 10);
    if (Number.isFinite(a)) accent = clampIndex(a);
  } catch (_) {}

  if (!wired) {
    wired = true;
    const seg = document.getElementById('setThemeSeg');
    if (seg) {
      seg.addEventListener('click', (e) => {
        const btn = e.target && e.target.closest ? e.target.closest('button[data-theme-val]') : null;
        if (!btn) return;
        apply(btn.dataset.themeVal, state.accent, true);
      });
    }
    const box = document.getElementById('setAccents');
    if (box) {
      box.addEventListener('click', (e) => {
        const btn = e.target && e.target.closest ? e.target.closest('.accent-dot') : null;
        if (!btn) return;
        apply(state.theme, clampIndex(btn.dataset.accent), true);
      });
    }
  }
  apply(theme, accent, false);
}
