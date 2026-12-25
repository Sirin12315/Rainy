// PhotoCraft 独立编辑窗口（Rainy）：
// 通过主窗口传入的图片 id 读取图片 → 合成拖放事件送进内嵌 PhotoCraft Web → 拦截它的保存下载，
// 写回 Rainy 的图片素材（img_update），并可把已保存版本贴到主窗口当前船只上。

const $ = (sel, root = document) => root.querySelector(sel);

async function invoke(cmd, args) {
  try {
    return await window.__TAURI__.core.invoke(cmd, args === undefined ? {} : args);
  } catch (e) {
    throw new Error(typeof e === 'string' ? e : e && e.message ? e.message : String(e));
  }
}

const elFrame = $('#edFrame');
const elBadge = $('#edBadge');
const elCorner = $('.ed-corner');
const elDrag = $('#edDrag');
const elName = $('#edName');
const elDims = $('#edDims');
const elStatus = $('#edStatus');
const elStatusText = $('#edStatusText');
const elApply = $('#edApply');
const elClose = $('#edClose');
const elMin = $('#edMin');
const elMax = $('#edMax');
const elOverlay = $('#edOverlay');
const elOvTitle = $('#edOvTitle');
const elOvSub = $('#edOvSub');
const elRetry = $('#edRetry');
const elToast = $('#edToast');

const state = {
  cfg: null,
  name: '',
  fileName: 'image.png',
  bytes: null,
  saved: false,
  ready: false,
  loading: false,
  saving: false,
  timer: 0,
  blobs: new Map(),
  toastTimer: 0,
  seq: 0,
};

function errMsg(e) {
  return (e && e.message) || String(e);
}

// PhotoCraft 菜单栏最右「帮助(H)」约在 608px 处（CSS 像素），拖动区从其右侧留足余量后开始，
// 只占用菜单栏与右侧控件组之间的空白，绝不盖住菜单项。
const DRAG_SAFE_LEFT = 640;

function layoutTop() {
  if (!elCorner || !elDrag) return;
  const left = elCorner.getBoundingClientRect().left;
  const w = Math.floor(left - 10 - DRAG_SAFE_LEFT);
  if (w >= 16) {
    elDrag.hidden = false;
    elDrag.style.width = `${w}px`;
  } else {
    elDrag.hidden = true;
  }
}

function setStatus(kind, text) {
  elStatus.dataset.kind = kind;
  elStatusText.textContent = text;
  elStatus.title = text;
  layoutTop();
}

function showToast(text, isErr = false) {
  elToast.textContent = text;
  elToast.classList.toggle('err', !!isErr);
  elToast.hidden = false;
  clearTimeout(state.toastTimer);
  state.toastTimer = setTimeout(() => {
    elToast.hidden = true;
  }, 3200);
}

function showOverlay(title, sub = '', isError = false) {
  elOverlay.dataset.state = isError ? 'error' : 'loading';
  elOverlay.classList.remove('ed-hidden');
  elOvTitle.textContent = title;
  elOvSub.textContent = sub;
  elRetry.classList.toggle('ed-hidden', !isError);
}

function hideOverlay() {
  elOverlay.classList.add('ed-hidden');
}

function dataUrlToBytes(url) {
  const i = url.indexOf(',');
  if (i < 0) throw new Error('图片数据格式错误');
  const bin = atob(url.slice(i + 1));
  const out = new Uint8Array(bin.length);
  for (let k = 0; k < bin.length; k++) out[k] = bin.charCodeAt(k);
  return out;
}

function bytesToBase64(bytes) {
  let bin = '';
  const CH = 0x8000;
  for (let i = 0; i < bytes.length; i += CH) {
    bin += String.fromCharCode.apply(null, bytes.subarray(i, i + CH));
  }
  return btoa(bin);
}

function syncChrome(w, h) {
  elName.textContent = state.name || '—';
  elName.title = state.name || '';
  elDims.textContent = w && h ? `${w}×${h}` : '';
  const dims = w && h ? `（${w}×${h}）` : '';
  elBadge.title = `Rainy · 图片编辑${state.name ? ` — ${state.name}${dims}` : ''}`;
  elApply.disabled = !state.saved || state.saving;
  layoutTop();
}

function decodeDims(bytes) {
  return new Promise((resolve) => {
    const url = URL.createObjectURL(new Blob([bytes], { type: 'image/png' }));
    const img = new Image();
    img.onload = () => {
      const d = { w: img.naturalWidth, h: img.naturalHeight };
      URL.revokeObjectURL(url);
      resolve(d);
    };
    img.onerror = () => {
      URL.revokeObjectURL(url);
      resolve({ w: 0, h: 0 });
    };
    img.src = url;
  });
}

// ---------- 注入 PhotoCraft 页面（同源 iframe） ----------

function patchRealm(cw) {
  if (!cw) return;
  // 桌面窗口内不弹浏览器原生的「是否离开网站？」确认：PhotoCraft 在应用启动后会注册
  // beforeunload 守卫，切图重载 iframe 或关窗时会被 WebView2 拦下。这里在它注册前把
  // iframe 域内的 beforeunload 监听全部拦掉（应用启动耗时远大于首个 150ms 轮询）。
  if (!cw.__rainyNoUnload) {
    try {
      const ET = cw.EventTarget;
      if (ET && ET.prototype && typeof ET.prototype.addEventListener === 'function') {
        const origAdd = ET.prototype.addEventListener;
        ET.prototype.addEventListener = function (type, listener, options) {
          if (String(type).toLowerCase() === 'beforeunload') return undefined;
          return origAdd.call(this, type, listener, options);
        };
        cw.__rainyNoUnload = true;
      }
    } catch (_) {
      /* ignore */
    }
  }
  if (cw.__rainyPatched) return;
  let U, A;
  try {
    U = cw.URL;
    A = cw.HTMLAnchorElement;
  } catch (_) {
    return;
  }
  if (!U || !A || typeof U.createObjectURL !== 'function') return;
  cw.__rainyPatched = true;
  const blobs = state.blobs;
  const origCreate = U.createObjectURL.bind(U);
  U.createObjectURL = function (obj) {
    const url = origCreate(obj);
    try {
      if (obj && typeof obj.size === 'number' && typeof obj.arrayBuffer === 'function') blobs.set(url, obj);
    } catch (_) {
      /* ignore */
    }
    return url;
  };
  const origRevoke = U.revokeObjectURL.bind(U);
  U.revokeObjectURL = function (url) {
    blobs.delete(url);
    try {
      return origRevoke(url);
    } catch (_) {
      /* ignore */
    }
  };
  const origClick = A.prototype.click;
  A.prototype.click = function () {
    const href = this.getAttribute('href') || this.href || '';
    const dl = this.getAttribute('download');
    if (dl && blobs.has(href)) {
      const blob = blobs.get(href);
      blobs.delete(href);
      handleExport(blob, dl);
      return; // 拦截浏览器下载，改由 Rainy 写回
    }
    return origClick.apply(this, arguments);
  };
}

// ---------- PSD 合并图解码（PhotoCraft Ctrl+S 的默认保存格式） ----------
// 只解 8-bit RGB / RGBA 的合并图，支持 Raw(0) / RLE(1) / Zip(2) / ZipPrediction(3)，
// 布局与编码规则对齐 PhotoCraft 源码 crates/psd/src/compression.rs。

function inflateZlib(bytes) {
  if (typeof DecompressionStream !== 'function') {
    return Promise.reject(new Error('当前环境不支持 Zip 压缩的 PSD'));
  }
  const stream = new Blob([bytes]).stream().pipeThrough(new DecompressionStream('deflate'));
  return new Response(stream).arrayBuffer().then((buf) => new Uint8Array(buf));
}

// ZipPrediction（8-bit）：每行内按字节做前缀和还原
function unpredict8(planes, rows, rowBytes) {
  for (let r = 0; r < rows; r++) {
    const base = r * rowBytes;
    for (let i = 1; i < rowBytes; i++) {
      planes[base + i] = (planes[base + i] + planes[base + i - 1]) & 0xff;
    }
  }
}

async function decodePsdComposite(bytes) {
  const len = bytes.length;
  if (len < 26 || bytes[0] !== 0x38 || bytes[1] !== 0x42 || bytes[2] !== 0x50 || bytes[3] !== 0x53) {
    throw new Error('不是有效的 PSD 文件');
  }
  const dv = new DataView(bytes.buffer, bytes.byteOffset, len);
  const version = dv.getUint16(4);
  if (version !== 1 && version !== 2) throw new Error(`不支持的 PSD 版本 ${version}`);
  const channels = dv.getUint16(12);
  const height = dv.getUint32(14);
  const width = dv.getUint32(18);
  const depth = dv.getUint16(22);
  const mode = dv.getUint16(24);
  if (!width || !height) throw new Error('PSD 尺寸无效');
  if (depth !== 8) throw new Error(`暂只支持 8 位 PSD（当前 ${depth} 位）`);
  if (mode !== 3) throw new Error(`暂只支持 RGB 模式的 PSD（当前模式 ${mode}）`);
  if (channels < 3) throw new Error('PSD 通道数不足');
  const total = width * height * channels;
  if (!Number.isSafeInteger(total) || total > 512 * 1024 * 1024) throw new Error('PSD 图像过大，无法解码');
  let p = 26;
  const skipBlock = (lenBytes) => {
    if (p + lenBytes > len) throw new Error('PSD 数据被截断');
    const n = lenBytes === 8 ? Number(dv.getBigUint64(p)) : dv.getUint32(p);
    p += lenBytes;
    if (p + n > len) throw new Error('PSD 数据被截断');
    p += n;
  };
  skipBlock(4); // ColorModeData
  skipBlock(4); // ImageResources
  skipBlock(version === 2 ? 8 : 4); // LayerAndMaskInfo
  if (p + 2 > len) throw new Error('PSD 数据被截断');
  const comp = dv.getUint16(p);
  p += 2;
  const rowBytes = width;
  const rows = channels * height;
  const planeSize = width * height;
  let planes;
  if (comp === 0) {
    if (p + total > len) throw new Error('PSD 像素数据不完整');
    planes = bytes.subarray(p, p + total);
  } else if (comp === 1) {
    const cntBytes = version === 2 ? 4 : 2;
    if (p + rows * cntBytes > len) throw new Error('PSD RLE 行表不完整');
    const counts = new Uint32Array(rows);
    for (let i = 0; i < rows; i++) {
      counts[i] = cntBytes === 4 ? dv.getUint32(p) : dv.getUint16(p);
      p += cntBytes;
    }
    planes = new Uint8Array(total);
    let out = 0;
    for (let i = 0; i < rows; i++) {
      const n = counts[i];
      if (p + n > len) throw new Error('PSD RLE 数据不完整');
      let rp = p;
      const re = p + n;
      const end = out + rowBytes;
      while (out < end) {
        if (rp >= re) throw new Error('PSD RLE 行数据不完整');
        const h = (bytes[rp++] << 24) >> 24;
        if (h >= 0) {
          const run = h + 1;
          if (rp + run > re || out + run > end) throw new Error('PSD RLE 行数据无效');
          planes.set(bytes.subarray(rp, rp + run), out);
          rp += run;
          out += run;
        } else if (h !== -128) {
          const run = 1 - h;
          if (rp >= re || out + run > end) throw new Error('PSD RLE 行数据无效');
          planes.fill(bytes[rp++], out, out + run);
          out += run;
        }
      }
      if (out !== end) throw new Error('PSD RLE 行长度不符');
      p = re;
    }
  } else if (comp === 2 || comp === 3) {
    const raw = await inflateZlib(bytes.subarray(p));
    if (raw.length < total) throw new Error('PSD Zip 数据不完整');
    planes = raw.subarray(0, total);
    if (comp === 3) unpredict8(planes, rows, rowBytes);
  } else {
    throw new Error(`不支持的 PSD 压缩方式 ${comp}`);
  }
  // 合并图平面顺序 R,G,B[,A,...]；仅 4 通道时第 4 通道按 alpha 处理，更多通道（专色/额外阿尔法）忽略
  const hasAlpha = channels === 4;
  const rgba = new Uint8ClampedArray(planeSize * 4);
  const o1 = planeSize;
  const o2 = planeSize * 2;
  const o3 = planeSize * 3;
  for (let i = 0; i < planeSize; i++) {
    let r = planes[i];
    let g = planes[o1 + i];
    let b = planes[o2 + i];
    let a = hasAlpha ? planes[o3 + i] : 255;
    if (a !== 255) {
      // PhotoCraft 导出的合成图已与白底混合；还原为直通 alpha 再交给画布，避免透明边发白
      if (a === 0) {
        r = 0;
        g = 0;
        b = 0;
      } else {
        const inv = 255 - a;
        r = Math.max(0, Math.min(255, Math.round(((r - inv) * 255) / a)));
        g = Math.max(0, Math.min(255, Math.round(((g - inv) * 255) / a)));
        b = Math.max(0, Math.min(255, Math.round(((b - inv) * 255) / a)));
      }
    }
    const o = i * 4;
    rgba[o] = r;
    rgba[o + 1] = g;
    rgba[o + 2] = b;
    rgba[o + 3] = a;
  }
  return { w: width, h: height, rgba };
}

function psdToPngDataUrl(psd) {
  const c = document.createElement('canvas');
  c.width = psd.w;
  c.height = psd.h;
  const ctx = c.getContext('2d');
  if (!ctx) throw new Error('无法创建画布');
  ctx.putImageData(new ImageData(psd.rgba, psd.w, psd.h), 0, 0);
  return c.toDataURL('image/png');
}

// PhotoCraft 的 Web 端把保存/导出做成 <a download> 点击；这里把字节送回 Rainy。
async function handleExport(blob, fileName) {
  const cfg = state.cfg;
  if (!cfg || !blob || state.saving) return;
  state.saving = true;
  elApply.disabled = true;
  setStatus('load', '正在写回 Rainy…');
  try {
    const bytes = new Uint8Array(await blob.arrayBuffer());
    if (!bytes.length) throw new Error('导出内容为空');
    let dataUrl;
    const isPsd = bytes.length >= 4 && bytes[0] === 0x38 && bytes[1] === 0x42 && bytes[2] === 0x50 && bytes[3] === 0x53;
    const isPng = bytes.length >= 4 && bytes[0] === 0x89 && bytes[1] === 0x50 && bytes[2] === 0x4e && bytes[3] === 0x47;
    if (isPsd) {
      const psd = await decodePsdComposite(bytes);
      dataUrl = psdToPngDataUrl(psd);
    } else if (blob.type === 'image/png' || isPng) {
      dataUrl = `data:image/png;base64,${bytesToBase64(bytes)}`;
    } else {
      const bmp = await createImageBitmap(blob);
      const c = document.createElement('canvas');
      c.width = bmp.width;
      c.height = bmp.height;
      c.getContext('2d').drawImage(bmp, 0, 0);
      dataUrl = c.toDataURL('image/png');
      if (bmp.close) bmp.close();
    }
    const meta = await invoke('img_update', { store: cfg.store, id: cfg.id, dataB64: dataUrl });
    state.saved = true;
    if (meta) {
      if (meta.name) state.name = meta.name;
      state.dims = { w: meta.w, h: meta.h };
    }
    syncChrome(state.dims && state.dims.w, state.dims && state.dims.h);
    setStatus('saved', `已保存（${meta.w}×${meta.h}）· 可点「贴上船只」`);
    showToast(`已保存：${state.name}（${meta.w}×${meta.h}${fileName && fileName !== state.fileName ? ` · ${fileName}` : ''}）`);
    emitToMain('rainy://img-updated', { store: cfg.store, id: cfg.id, w: meta.w, h: meta.h });
  } catch (e) {
    setStatus('err', `保存失败：${errMsg(e)}`);
    showToast(`保存失败：${errMsg(e)}`, true);
  } finally {
    state.saving = false;
    elApply.disabled = !state.saved;
  }
}

async function emitToMain(name, payload) {
  try {
    await window.__TAURI__.event.emit(name, payload);
  } catch (e) {
    console.error('emit failed', name, e);
  }
}

// 用合成 DragEvent 把当前图片作为文件“拖”进 PhotoCraft 画布（eframe Web 监听画布的 drop）。
function sendFileToPhotoCraft() {
  if (!state.ready || !state.bytes) return false;
  let cw, doc;
  try {
    cw = elFrame.contentWindow;
    doc = elFrame.contentDocument;
  } catch (_) {
    return false;
  }
  const canvas = doc && doc.getElementById('photocraft_canvas');
  if (!cw || !canvas) return false;
  try {
    const dt = new cw.DataTransfer();
    dt.items.add(new cw.File([state.bytes], state.fileName, { type: 'image/png' }));
    const rect = canvas.getBoundingClientRect();
    const ev = new cw.DragEvent('drop', {
      bubbles: true,
      cancelable: true,
      clientX: rect.left + rect.width / 2,
      clientY: rect.top + rect.height / 2,
      dataTransfer: dt,
    });
    canvas.dispatchEvent(ev);
    return true;
  } catch (e) {
    console.error('drop failed', e);
    return false;
  }
}

function stopPolling() {
  if (state.timer) {
    clearInterval(state.timer);
    state.timer = 0;
  }
}

function failPhotoCraft(msg) {
  stopPolling();
  state.loading = false;
  state.ready = false;
  setStatus('err', 'PhotoCraft 启动失败');
  showOverlay('PhotoCraft 启动失败', msg, true);
}

function startPolling(seq) {
  stopPolling();
  const t0 = performance.now();
  const marker = `win=${seq}-`;
  state.timer = setInterval(() => {
    if (seq !== state.seq) {
      stopPolling();
      return;
    }
    let cw, doc;
    try {
      cw = elFrame.contentWindow;
      doc = elFrame.contentDocument;
    } catch (_) {
      return;
    }
    if (!cw || !doc) return;
    // 切换图片会重载 iframe；等新页面真正导航到位后再检查，避免误判旧页面已就绪
    let search = '';
    try {
      search = String(doc.location.search || '');
    } catch (_) {
      return;
    }
    if (!search.includes(marker)) return;
    if (doc.readyState !== 'loading') patchRealm(cw);
    const stopped = doc.getElementById('photocraft_stopped');
    if (stopped && !stopped.hidden) {
      const detail = doc.getElementById('photocraft_stopped_detail');
      failPhotoCraft(`编辑器内核异常停止。${detail && detail.textContent ? `\n${detail.textContent}` : ''}`);
      return;
    }
    const canvas = doc.getElementById('photocraft_canvas');
    const loadingEl = doc.getElementById('photocraft_loading');
    if (canvas && !loadingEl) {
      patchRealm(cw);
      stopPolling();
      state.ready = true;
      state.loading = false;
      hideOverlay();
      const sent = sendFileToPhotoCraft();
      if (sent) {
        setStatus('ready', '已载入 · 按 Ctrl+S 保存回 Rainy');
      } else {
        setStatus('ready', '请用「文件 → 打开」载入图片');
      }
      return;
    }
    if (performance.now() - t0 > 45000) {
      failPhotoCraft('45 秒内未能启动 PhotoCraft。\n可能是 WebView2 无法初始化 WebGL2/WebGPU；点「重试」再试一次。');
    }
  }, 150);
}

function startPhotoCraft() {
  state.seq += 1;
  const seq = state.seq;
  state.ready = false;
  state.loading = true;
  state.blobs.clear();
  showOverlay('正在启动 PhotoCraft…', '首次启动需要载入约 35 MB 的编辑器内核');
  setStatus('load', '正在启动 PhotoCraft…');
  elFrame.src = `./web/index.html?win=${seq}-${Date.now()}`;
  startPolling(seq);
}

async function openImage(cfg) {
  if (!cfg || !cfg.id) {
    showOverlay('没有要编辑的图片', '请从 Rainy 主窗口右键图片 → 编辑。', true);
    return;
  }
  state.cfg = { store: cfg.store === 'library' ? 'library' : 'imports', id: String(cfg.id) };
  state.saved = false;
  state.bytes = null;
  syncChrome(0, 0);
  setStatus('load', '正在读取图片…');
  showOverlay('正在读取图片…', '');
  try {
    const r = await invoke('img_get', { store: state.cfg.store, id: state.cfg.id });
    const bytes = dataUrlToBytes(r.png);
    state.bytes = bytes;
    state.name = r.name || '图片';
    state.fileName = /\.png$/i.test(state.name) ? state.name : `${state.name}.png`;
    elName.textContent = state.name;
    elName.title = state.name;
    const dims = await decodeDims(bytes);
    state.dims = dims;
    syncChrome(dims.w, dims.h);
  } catch (e) {
    setStatus('err', '读取图片失败');
    showOverlay('读取图片失败', errMsg(e), true);
    return;
  }
  startPhotoCraft();
}

// 主窗口已打开编辑窗口时，再次右键「编辑」会通过主程序调用这里切换到新图片。
window.__rainyOpenImage = (cfg) => {
  openImage(cfg);
  showToast('已切换编辑图片');
};

// ---------- 顶栏交互 ----------

elApply.addEventListener('click', async () => {
  if (!state.cfg || !state.saved) {
    showToast('请先在 PhotoCraft 中保存（Ctrl+S），再贴上船只', true);
    return;
  }
  await emitToMain('rainy://apply-image', { store: state.cfg.store, id: state.cfg.id });
  showToast('已贴到主窗口当前船只的贴图上');
  try {
    const wins = window.__TAURI__.window.getAllWindows();
    const main = wins.find((w) => w.label === 'main');
    if (main) await main.setFocus();
  } catch (_) {
    /* 聚焦失败不影响贴图 */
  }
});

function currentWindow() {
  try {
    return window.__TAURI__.window.getCurrentWindow();
  } catch (_) {
    return null;
  }
}

function winCall(fn) {
  const w = currentWindow();
  if (!w) return;
  try {
    const p = fn(w);
    if (p && typeof p.catch === 'function') p.catch((e) => console.error(e));
  } catch (e) {
    console.error(e);
  }
}

elMin.addEventListener('click', () => winCall((w) => w.minimize()));
elMax.addEventListener('click', () => winCall((w) => w.toggleMaximize()));

elClose.addEventListener('click', () => {
  const w = currentWindow();
  if (w) winCall((x) => x.close());
  else window.close();
});

elRetry.addEventListener('click', () => {
  if (state.bytes) startPhotoCraft();
  else if (state.cfg) openImage(state.cfg);
});

// 资源目录缺失等错误由主程序协议层返回 404 文本页，这里直接读出来显示
elFrame.addEventListener('load', () => {
  try {
    const doc = elFrame.contentDocument;
    if (!doc || !doc.body) return;
    const text = String(doc.body.textContent || '').trim();
    if (/未找到 PhotoCraft 资源/.test(text) || /^Not Found$/.test(text)) {
      failPhotoCraft(text || '未找到 PhotoCraft 资源');
      return;
    }
    patchRealm(elFrame.contentWindow);
  } catch (_) {
    /* ignore */
  }
});

// 初始化
window.addEventListener('resize', layoutTop);
if (document.fonts && document.fonts.ready) document.fonts.ready.then(layoutTop).catch(() => {});
layoutTop();
const initial = window.__RAINY_EDITOR__ || null;
if (initial) {
  window.__RAINY_EDITOR__ = null;
  openImage(initial);
} else {
  showOverlay('没有要编辑的图片', '请从 Rainy 主窗口右键图片 → 编辑。', true);
  setStatus('err', '未指定图片');
}
