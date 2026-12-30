#!/usr/bin/env node
/**
 * Frontend performance benchmark executing the ACTUAL production code from:
 *   - ui/app.js (extracted via JS-aware brace parser)
 *   - ui/modules/webgl-grade.js (imported directly as ESM)
 *   - ui/modules/webcodecs.js (imported directly as ESM)
 *   - ui/modules/state.js, ui/modules/grade-math.js, ui/modules/springs.js
 *
 * Scenarios:
 *   1. 60 frames of syncPillHighlightOverlay gliding across 5 tabs (49 .tab-ch + 5 .icon-swap).
 *   2. 120 frames of Pro Color Grade slider drag (syncGradeUi + renderPreviewDom + renderPreviewGradeCanvas).
 *   3. 120 frames of live WebSocket mirror + WebCodecs video bursts (40 hidden frames,
 *      back-to-back mirror frames before rAF, decodeQueueSize > 3 P-frames, and idle disconnects).
 */
import fs from "node:fs";
import path from "node:path";
import vm from "node:vm";
import { performance } from "node:perf_hooks";
import { pathToFileURL } from "node:url";

const repoRoot = process.cwd();
const appJsSrc = fs.readFileSync(path.join(repoRoot, "ui", "app.js"), "utf8");

// ---------- Metrics collector ----------
function createMetrics() {
  return {
    layoutDirty: false,
    forcedReflows: 0,
    layoutReads: 0,
    styleWrites: 0,
    drawImage2d: 0,
    putImageData2d: 0,
    getImageData2d: 0,
    texImage2D: 0,
    texSubImage2D: 0,
    glDrawArrays: 0,
    glUniformCalls: 0,
    uint32Allocs: 0,
    videoDecodes: 0,
    hiddenDecodes: 0,
    droppedPFramesInQueue: 0,
    histogramCalls: 0,
    renderPreviewDomCalls: 0,
    syncSettingsUiCalls: 0,
    update3dStackCalls: 0,
    fpsDropped: 0,
    fpsRendered: 0,
    wallMs: 0,
  };
}

let M = createMetrics();
const LAYOUT_DIRTY_STYLES = new Set([
  "width",
  "height",
  "left",
  "top",
  "right",
  "bottom",
  "fontWeight",
  "fontVariationSettings",
  "fontSize",
  "padding",
  "margin",
  "display",
]);

function markLayoutRead() {
  M.layoutReads += 1;
  if (M.layoutDirty) {
    M.forcedReflows += 1;
    M.layoutDirty = false;
  }
}

// ---------- Minimal instrumented DOM / WebGL / WebCodecs harness ----------
class MockClassList {
  constructor(initial = []) {
    this._set = new Set(initial);
  }
  add(...names) {
    for (const n of names) {
      if (n === "hidden" && !this._set.has("hidden")) M.layoutDirty = true;
      this._set.add(n);
    }
  }
  remove(...names) {
    for (const n of names) {
      if (n === "hidden" && this._set.has("hidden")) M.layoutDirty = true;
      this._set.delete(n);
    }
  }
  toggle(name, force) {
    const has = this._set.has(name);
    const next = force !== undefined ? Boolean(force) : !has;
    if (next !== has) {
      if (name === "hidden") M.layoutDirty = true;
      if (next) this._set.add(name);
      else this._set.delete(name);
    }
    return next;
  }
  contains(name) {
    return this._set.has(name);
  }
}

function makeStyleProxy(backing = {}) {
  const vars = {};
  return new Proxy(backing, {
    get(target, prop) {
      if (prop === "setProperty") {
        return (k, v) => {
          M.styleWrites += 1;
          vars[k] = String(v);
        };
      }
      if (prop === "getPropertyValue") {
        return (k) => vars[k] || "";
      }
      return target[prop] ?? "";
    },
    set(target, prop, value) {
      const str = value == null ? "" : String(value);
      M.styleWrites += 1;
      target[prop] = str;
      if (LAYOUT_DIRTY_STYLES.has(prop)) {
        M.layoutDirty = true;
      }
      return true;
    },
  });
}

function makeMockGl() {
  const texParams = {};
  return {
    VERTEX_SHADER: 35633,
    FRAGMENT_SHADER: 35632,
    COMPILE_STATUS: 35713,
    LINK_STATUS: 35714,
    ARRAY_BUFFER: 34962,
    STATIC_DRAW: 35044,
    FLOAT: 5126,
    TEXTURE0: 33984,
    TEXTURE1: 33985,
    TEXTURE_2D: 3553,
    TEXTURE_3D: 32879,
    TEXTURE_MIN_FILTER: 10241,
    TEXTURE_MAG_FILTER: 10240,
    TEXTURE_WRAP_S: 10242,
    TEXTURE_WRAP_T: 10243,
    TEXTURE_WRAP_R: 32882,
    LINEAR: 9729,
    CLAMP_TO_EDGE: 33071,
    UNPACK_ALIGNMENT: 3317,
    UNPACK_FLIP_Y_WEBGL: 37440,
    RGB8: 32849,
    RGB: 6407,
    RGBA: 6408,
    UNSIGNED_BYTE: 5121,
    TRIANGLE_STRIP: 5,
    _contextLost: false,
    isContextLost() { return this._contextLost; },
    createShader() { return {}; },
    shaderSource() {},
    compileShader() {},
    getShaderParameter() { return true; },
    deleteShader() {},
    createProgram() { return {}; },
    attachShader() {},
    linkProgram() {},
    getProgramParameter() { return true; },
    deleteProgram() {},
    useProgram() {},
    createBuffer() { return {}; },
    bindBuffer() {},
    bufferData() {},
    getAttribLocation() { return 0; },
    enableVertexAttribArray() {},
    vertexAttribPointer() {},
    createTexture() { return {}; },
    activeTexture() {},
    bindTexture() {},
    texParameteri(t, p, v) { texParams[p] = v; },
    pixelStorei() {},
    texImage3D() {},
    texSubImage3D() {},
    getUniformLocation(_p, n) { return { name: n }; },
    uniform1i() { M.glUniformCalls += 1; },
    uniform1f() { M.glUniformCalls += 1; },
    uniform3f() { M.glUniformCalls += 1; },
    viewport() {},
    texImage2D() { M.texImage2D += 1; },
    texSubImage2D() { M.texSubImage2D += 1; },
    drawArrays() { M.glDrawArrays += 1; },
    deleteTexture() {},
    deleteBuffer() {},
  };
}

function makeMock2dCtx(canvas) {
  const buf = new Uint8ClampedArray(Math.max(4, canvas._width * canvas._height * 4));
  for (let i = 0; i < buf.length; i += 4) {
    buf[i] = (i * 3) & 255;
    buf[i + 1] = (i * 5) & 255;
    buf[i + 2] = (i * 7) & 255;
    buf[i + 3] = 255;
  }
  return {
    fillStyle: "",
    globalCompositeOperation: "source-over",
    clearRect() {},
    fillRect() {},
    save() {},
    restore() {},
    translate() {},
    rotate() {},
    scale() {},
    beginPath() {},
    moveTo() {},
    lineTo() {},
    closePath() {},
    fill() {},
    drawImage() { M.drawImage2d += 1; },
    putImageData() { M.putImageData2d += 1; },
    getImageData(_x, _y, w, h) {
      M.getImageData2d += 1;
      const len = Math.max(4, w * h * 4);
      return { width: w, height: h, data: buf.length >= len ? buf.subarray(0, len) : new Uint8ClampedArray(len) };
    },
  };
}

class MockElement {
  constructor(tagName, id = "", opts = {}) {
    this.tagName = tagName.toUpperCase();
    this.id = id;
    this.classList = new MockClassList(opts.classes || []);
    this.className = (opts.classes || []).join(" ");
    this.style = makeStyleProxy();
    this.dataset = { ...(opts.dataset || {}) };
    this.attributes = {};
    this.children = [];
    this.parentElement = null;
    this.offsetParent = null;
    this._offsetLeft = opts.offsetLeft ?? 0;
    this._offsetWidth = opts.offsetWidth ?? 100;
    this._offsetHeight = opts.offsetHeight ?? 40;
    this._clientWidth = opts.clientWidth ?? opts.offsetWidth ?? 100;
    this._clientHeight = opts.clientHeight ?? opts.offsetHeight ?? 40;
    this._width = opts.width ?? 640;
    this._height = opts.height ?? 360;
    this.naturalWidth = opts.naturalWidth ?? 540;
    this.naturalHeight = opts.naturalHeight ?? 600;
    this.complete = true;
    this.textContent = opts.textContent ?? "";
    this.value = opts.value ?? "0";
    this.min = opts.min ?? "-1";
    this.max = opts.max ?? "1";
    this.checked = false;
    this.disabled = false;
    this._listeners = new Map();
    this._gl = null;
    this._ctx2d = null;
  }
  get offsetLeft() {
    markLayoutRead();
    return this._offsetLeft;
  }
  get offsetWidth() {
    markLayoutRead();
    return this._offsetWidth;
  }
  get offsetHeight() {
    markLayoutRead();
    return this._offsetHeight;
  }
  get clientWidth() {
    markLayoutRead();
    return this._clientWidth;
  }
  get clientHeight() {
    markLayoutRead();
    return this._clientHeight;
  }
  getBoundingClientRect() {
    markLayoutRead();
    return {
      left: this._offsetLeft,
      top: 0,
      width: this._clientWidth,
      height: this._clientHeight,
      right: this._offsetLeft + this._clientWidth,
      bottom: this._clientHeight,
    };
  }
  get width() { return this._width; }
  set width(v) {
    this._width = v;
    if (this._ctx2d) this._ctx2d = makeMock2dCtx(this);
  }
  get height() { return this._height; }
  set height(v) {
    this._height = v;
    if (this._ctx2d) this._ctx2d = makeMock2dCtx(this);
  }
  appendChild(child) {
    child.parentElement = this;
    child.offsetParent = this;
    this.children.push(child);
    return child;
  }
  addEventListener(type, fn) {
    if (!this._listeners.has(type)) this._listeners.set(type, []);
    this._listeners.get(type).push(fn);
  }
  removeEventListener(type, fn) {
    const arr = this._listeners.get(type);
    if (!arr) return;
    const idx = arr.indexOf(fn);
    if (idx >= 0) arr.splice(idx, 1);
  }
  setAttribute(k, v) { this.attributes[k] = String(v); }
  getAttribute(k) { return this.attributes[k] ?? ""; }
  matches(sel) {
    if (sel.startsWith(".")) return this.classList.contains(sel.slice(1));
    if (sel.startsWith("#")) return this.id === sel.slice(1);
    return this.tagName.toLowerCase() === sel.toLowerCase();
  }
  querySelectorAll(selector) {
    const parts = selector.split(",").map((s) => s.trim());
    const out = [];
    const matchChain = (node, chain) => {
      const toks = chain.split(/\s+/).filter(Boolean);
      const last = toks[toks.length - 1];
      if (!last) return false;
      if (last.includes("[data-lut]")) {
        return node.dataset?.lut !== undefined;
      }
      if (!node.matches(last)) return false;
      if (toks.length === 1) return true;
      let cur = node.parentElement;
      for (let i = toks.length - 2; i >= 0; i--) {
        while (cur && !cur.matches(toks[i])) cur = cur.parentElement;
        if (!cur) return false;
        cur = cur.parentElement;
      }
      return true;
    };
    const walk = (node) => {
      for (const ch of node.children) {
        if (parts.some((p) => matchChain(ch, p))) out.push(ch);
        walk(ch);
      }
    };
    walk(this);
    return out;
  }
  querySelector(selector) {
    return this.querySelectorAll(selector)[0] || null;
  }
  getContext(type) {
    if (type === "webgl2") {
      if (!this._gl) this._gl = makeMockGl();
      return this._gl;
    }
    if (type === "2d") {
      if (!this._ctx2d) this._ctx2d = makeMock2dCtx(this);
      return this._ctx2d;
    }
    return null;
  }
}

// ---------- Install globals ----------
const elementsById = new Map();
function reg(el) {
  if (el.id) elementsById.set(el.id, el);
  return el;
}

const previewStage = reg(new MockElement("div", "preview-stage", { offsetWidth: 800, offsetHeight: 500, clientWidth: 800, clientHeight: 500 }));
const previewTile = reg(new MockElement("div", "preview-tile", { offsetWidth: 640, offsetHeight: 400, clientWidth: 640, clientHeight: 400 }));
previewStage.appendChild(previewTile);
const previewScene = reg(new MockElement("div", "preview-scene", { offsetWidth: 640, offsetHeight: 400 }));
previewTile.appendChild(previewScene);
reg(new MockElement("div", "preview-chicken-wrap"));
reg(new MockElement("img", "chicken-svg", { naturalWidth: 540, naturalHeight: 600 }));
reg(new MockElement("img", "custom-mascot-img", { classes: ["hidden"], naturalWidth: 512, naturalHeight: 512 }));
const previewGradeCanvas = reg(new MockElement("canvas", "preview-grade-canvas", { classes: ["hidden"], width: 640, height: 400 }));
const previewLiveRawCanvas = reg(new MockElement("canvas", "preview-live-raw-canvas", { classes: ["hidden"], width: 1, height: 1 }));
const photoLiveCanvas = reg(new MockElement("canvas", "photo-live-canvas", { classes: ["hidden"], width: 1, height: 1 }));
const photoViewfinderStage = reg(new MockElement("div", "photo-viewfinder-stage", { offsetWidth: 1280, offsetHeight: 720, clientWidth: 1280, clientHeight: 720 }));
reg(new MockElement("canvas", "grade-histogram-canvas", { width: 240, height: 64 }));
reg(new MockElement("div", "photo-app-shell"));
reg(new MockElement("div", "grade-3d-stack"));
reg(new MockElement("div", "grade-overhang-cutout"));
reg(new MockElement("canvas", "grade-backdrop-preview-canvas", { width: 640, height: 400 }));
for (const id of [
  "crop-mask-left", "crop-mask-right", "crop-mask-top", "crop-mask-bottom",
  "preview-tilt-guide", "hud-rec-pill", "hud-rec-text", "hud-lens-pill",
  "hud-torch-pill", "hud-xform-pill", "hud-spec-pill", "hud-mic-dot",
  "hud-studio-label", "hud-mode-chip", "hud-zoom-chip", "hud-ar-chip",
  "chk-pro-grade-enabled", "hud-grade-pill", "grade-layer-effects-label",
  "chip-custom-lut", "btn-clear-lut", "btn-grade-bypass", "lbl-grade-bypass",
  "btn-grade-split", "btn-grade-3d", "grade-split-handle", "badge-route-obs",
  "badge-route-photo", "badge-route-rec", "grade-active-hint", "btn-grade-rec",
  "slider-grade-lut-int", "lbl-grade-lut-int",
  "slider-grade-exp", "lbl-grade-exp",
  "slider-grade-con", "lbl-grade-con",
  "slider-grade-hi", "lbl-grade-hi",
  "slider-grade-sh", "lbl-grade-sh",
  "slider-grade-temp", "lbl-grade-temp",
  "slider-grade-tint", "lbl-grade-tint",
  "slider-grade-sat", "lbl-grade-sat",
  "slider-grade-vib", "lbl-grade-vib",
  "lbl-preview-bg-hex", "input-preview-bg",
]) {
  reg(new MockElement("div", id));
}
previewGradeCanvas.parentElement = previewScene;
previewLiveRawCanvas.parentElement = previewScene;
photoLiveCanvas.parentElement = photoViewfinderStage;

// Mock rAF queue so we can flush deterministically
let nextRafId = 1;
let rafQueue = new Map();
let fakeNowMs = 1000;

globalThis.window = {
  devicePixelRatio: 1,
  innerWidth: 1280,
  innerHeight: 800,
  matchMedia: () => ({ matches: false }),
  __TAURI__: { core: { invoke: async () => null }, event: { listen: async () => () => {} } },
  addEventListener() {},
};

const origUint32Array = globalThis.Uint32Array;
globalThis.Uint32Array = new Proxy(origUint32Array, {
  construct(target, args, newTarget) {
    M.uint32Allocs += 1;
    return Reflect.construct(target, args, newTarget);
  },
});

const origPerf = globalThis.performance;
Object.defineProperty(globalThis, "performance", {
  configurable: true,
  value: {
    now: () => fakeNowMs,
  },
});

globalThis.requestAnimationFrame = (cb) => {
  const id = nextRafId++;
  rafQueue.set(id, cb);
  return id;
};
globalThis.cancelAnimationFrame = (id) => {
  rafQueue.delete(id);
};
function flushRaf(stepMs = 16.67) {
  fakeNowMs += stepMs;
  const pending = [...rafQueue.values()];
  rafQueue.clear();
  for (const cb of pending) cb(fakeNowMs);
}

globalThis.document = {
  hidden: false,
  documentElement: { style: makeStyleProxy() },
  getElementById: (id) => elementsById.get(id) || null,
  querySelectorAll: () => [],
  querySelector: () => null,
  createElement: (tag) => new MockElement(tag),
  createDocumentFragment: () => new MockElement("fragment"),
  fonts: { ready: Promise.resolve() },
  addEventListener() {},
};

globalThis.ImageData = class ImageData {
  constructor(data, w, h) {
    this.data = data;
    this.width = w;
    this.height = h;
  }
};

globalThis.ResizeObserver = class ResizeObserver {
  constructor(cb) { this.cb = cb; }
  observe() {}
  disconnect() {}
};

// Mock WebSocket & WebCodecs VideoDecoder / EncodedVideoChunk
const mockSockets = [];
globalThis.WebSocket = class MockWebSocket {
  static OPEN = 1;
  constructor(url) {
    this.url = url;
    this.readyState = 1;
    this.binaryType = "arraybuffer";
    this.onopen = null;
    this.onmessage = null;
    this.onerror = null;
    this.onclose = null;
    mockSockets.push(this);
  }
  close() {
    this.readyState = 3;
  }
};

globalThis.EncodedVideoChunk = class MockEncodedVideoChunk {
  constructor(init) {
    this.type = init.type;
    this.timestamp = init.timestamp;
    this.data = init.data;
  }
};

let lastDecoder = null;
globalThis.VideoDecoder = class MockVideoDecoder {
  constructor(init) {
    this._output = init.output;
    this._error = init.error;
    this.state = "unconfigured";
    this.decodeQueueSize = 0;
    lastDecoder = this;
  }
  configure() { this.state = "configured"; }
  decode(chunk) {
    M.videoDecodes += 1;
    if (document.hidden) M.hiddenDecodes += 1;
    const frame = {
      displayWidth: 1280,
      displayHeight: 720,
      codedWidth: 1280,
      codedHeight: 720,
      timestamp: chunk.timestamp,
      close() {},
    };
    this._output(frame);
  }
  close() { this.state = "closed"; }
};

// Shim for baseline webgl-grade.js bare `proGradeOpen` reference check
let bareProGradeOpenThrew = false;

// ---------- Dynamic ESM imports of REAL repo modules ----------
const { store, DEFAULT_COLOR_GRADE, LUT_PRESET_LABELS, LUT_PRESET_INDEX, ensureGradeObj } = await import(
  pathToFileURL(path.join(repoRoot, "ui", "modules", "state.js")).href
);
const { isGradeActive } = await import(
  pathToFileURL(path.join(repoRoot, "ui", "modules", "grade-math.js")).href
);
const { updateRangeFill, animateReveal } = await import(
  pathToFileURL(path.join(repoRoot, "ui", "modules", "springs.js")).href
);
const { createWebGLGradeRenderer, drawGradeHistogram } = await import(
  pathToFileURL(path.join(repoRoot, "ui", "modules", "webgl-grade.js")).href
);
const { createStreamController } = await import(
  pathToFileURL(path.join(repoRoot, "ui", "modules", "webcodecs.js")).href
);
const { $ } = await import(
  pathToFileURL(path.join(repoRoot, "ui", "modules", "ipc.js")).href
);

// ---------- Brace-matching extractor for real functions in ui/app.js ----------
function extractMatchingBrace(src, openIdx) {
  let depth = 0;
  let i = openIdx;
  let inStr = null;
  let inLineComment = false;
  let inBlockComment = false;
  while (i < src.length) {
    const ch = src[i];
    const next = src[i + 1];
    if (inLineComment) {
      if (ch === "\n") inLineComment = false;
      i++;
      continue;
    }
    if (inBlockComment) {
      if (ch === "*" && next === "/") { inBlockComment = false; i += 2; continue; }
      i++;
      continue;
    }
    if (inStr) {
      if (ch === "\\") { i += 2; continue; }
      if (ch === inStr) inStr = null;
      i++;
      continue;
    }
    if (ch === "/" && next === "/") { inLineComment = true; i += 2; continue; }
    if (ch === "/" && next === "*") { inBlockComment = true; i += 2; continue; }
    if (ch === '"' || ch === "'" || ch === "`") { inStr = ch; i++; continue; }
    if (ch === "{") depth++;
    else if (ch === "}") {
      depth--;
      if (depth === 0) return i + 1;
    }
    i++;
  }
  throw new Error(`Unmatched brace starting at ${openIdx}`);
}

function extractFunction(src, name) {
  const re = new RegExp(`^function\\s+${name}\\s*\\(`, "m");
  const m = re.exec(src);
  if (!m) return null;
  let i = m.index + m[0].length;
  let parenDepth = 1;
  while (i < src.length && parenDepth > 0) {
    if (src[i] === "(") parenDepth++;
    else if (src[i] === ")") parenDepth--;
    i++;
  }
  const openIdx = src.indexOf("{", i);
  const endIdx = extractMatchingBrace(src, openIdx);
  return src.slice(m.index, endIdx);
}

function extractDeclLine(src, name) {
  const re = new RegExp(`^(?:const|let)\\s+${name}\\s*=`, "m");
  const m = re.exec(src);
  if (!m) return null;
  // Handle single-line or braced/arrow initializer
  let i = m.index + m[0].length;
  while (i < src.length && /\s/.test(src[i])) i++;
  if (src[i] === "{" || src[i] === "new ") {
    const brace = src.indexOf("{", i);
    const semi = src.indexOf(";", i);
    if (brace !== -1 && (semi === -1 || brace < semi)) {
      const end = extractMatchingBrace(src, brace);
      return src.slice(m.index, src[end] === ";" ? end + 1 : end);
    }
  }
  const semi = src.indexOf(";", i);
  const brace = src.indexOf("{", i);
  if (brace !== -1 && brace < semi && src.slice(i, brace).includes("=>")) {
    const end = extractMatchingBrace(src, brace);
    return src.slice(m.index, src[end] === ";" ? end + 1 : end);
  }
  return src.slice(m.index, semi + 1);
}

const optionalDecls = [
  "pillOverlayCache",
  "vectorRasterKey",
  "vectorRasterImgRef",
  "vectorRasterImgSrc",
  "previewRenderRafId",
  "previewRenderNeedsSyncGrade",
  "previewBgTimer",
].map((n) => extractDeclLine(appJsSrc, n)).filter(Boolean);

const optionalFns = [
  "invalidatePillHighlightCache",
  "getPillOverlayEntry",
  "schedulePreviewRender",
].map((n) => extractFunction(appJsSrc, n)).filter(Boolean);

const requiredFns = [
  "getOffsetLeftIn",
  "syncPillHighlightOverlay",
  "renderPreviewDom",
  "disposePreviewGradeRenderer",
  "isLiveTiledCameraActive",
  "ensurePreviewGlReady",
  "applyLiveTileTransform",
  "renderLiveTileWithCurrentGrade",
  "renderPreviewGradeCanvas",
  "syncGradeUi",
].map((n) => {
  const fn = extractFunction(appJsSrc, n);
  if (!fn) throw new Error(`Missing function ${n} in ui/app.js`);
  return fn;
});

const springState = {
  aspect: { cur: 1.6, vel: 0, tgt: 1.6 },
  zoom: { cur: 1.0, vel: 0, tgt: 1.0 },
  mirror: { cur: 1.0, vel: 0, tgt: 1.0 },
  angle: { cur: 0.0, vel: 0, tgt: 0.0 },
  panX: { cur: 0.0, vel: 0, tgt: 0.0 },
  panY: { cur: 0.0, vel: 0, tgt: 0.0 },
  frontScale: { cur: 1.0, vel: 0, tgt: 1.0 },
  bri: { cur: 0.0, vel: 0, tgt: 0.0 },
  con: { cur: 0.0, vel: 0, tgt: 0.0 },
  sat: { cur: 0.0, vel: 0, tgt: 0.0 },
  cropL: { cur: 0.0, vel: 0, tgt: 0.0 },
  cropR: { cur: 0.0, vel: 0, tgt: 0.0 },
  cropT: { cur: 0.0, vel: 0, tgt: 0.0 },
  cropB: { cur: 0.0, vel: 0, tgt: 0.0 },
};

const mockVectorImg = { complete: true, naturalWidth: 540, naturalHeight: 600, src: "blob:chicken-svg" };

const sandbox = {
  $,
  store,
  DEFAULT_COLOR_GRADE,
  LUT_PRESET_LABELS,
  LUT_PRESET_INDEX,
  ensureGradeObj,
  isGradeActive,
  createWebGLGradeRenderer,
  drawGradeHistogram: (canvas) => {
    M.histogramCalls += 1;
    try {
      drawGradeHistogram(canvas);
    } catch (err) {
      if (err instanceof ReferenceError && err.message.includes("proGradeOpen")) {
        bareProGradeOpenThrew = true;
        globalThis.proGradeOpen = Boolean(store.proGradeOpen);
        drawGradeHistogram(canvas);
      } else {
        throw err;
      }
    }
  },
  updateRangeFill,
  animateReveal,
  document: globalThis.document,
  window: globalThis.window,
  performance: globalThis.performance,
  requestAnimationFrame: globalThis.requestAnimationFrame,
  cancelAnimationFrame: globalThis.cancelAnimationFrame,
  Math,
  Number,
  String,
  Boolean,
  Array,
  Map,
  Set,
  WeakMap,
  Uint8ClampedArray,
  ImageData: globalThis.ImageData,
  ResizeObserver: globalThis.ResizeObserver,
  // Shared mutable module state from app.js
  spring: springState,
  photoFitMode: "contain",
  previewCustomization: {
    has_custom_preview: false,
    custom_preview_name: "",
    custom_preview_data_url: "",
    custom_preview_bg: "#4682b4",
    use_preview_as_app_icon: false,
  },
  gradeSplitEnabled: false,
  gradeSplitPos: 0.5,
  grade3dInspect: false,
  gradeSourceOffscreen: null,
  prevSplitShown: false,
  parseOrientationDeg: (v) => parseInt(String(v || "0").replace(/^flip/, ""), 10) || 0,
  ensurePreviewGradeVectorImg: () => mockVectorImg,
  is3dPhysicallyFanned: () => false,
  sync3dOpticalClipAndMask: () => {},
  renderRawLayerCanvas: () => {},
  syncOrbModeUi: () => {},
  updateGradeColorMatchSwatches: () => {},
  updateWheelPad: () => {},
};

const wrappedFns = requiredFns.map((fn) =>
  fn.startsWith("function renderPreviewDom(")
    ? fn.replace("function renderPreviewDom(", "function __origRenderPreviewDom(") +
      "\nfunction renderPreviewDom(...a) { globalThis.__onRenderPreviewDom?.(); return __origRenderPreviewDom(...a); }"
    : fn
);

const bundleCode = `
"use strict";
${optionalDecls.join("\n")}
${optionalFns.join("\n")}
${wrappedFns.join("\n")}
globalThis.__benchExports = {
  syncPillHighlightOverlay,
  renderPreviewDom,
  renderPreviewGradeCanvas,
  renderLiveTileWithCurrentGrade,
  ensurePreviewGlReady,
  syncGradeUi,
  schedulePreviewRender: typeof schedulePreviewRender === "function" ? schedulePreviewRender : null,
  invalidatePillHighlightCache: typeof invalidatePillHighlightCache === "function" ? invalidatePillHighlightCache : null,
};
`;

const ctx = vm.createContext(sandbox);
vm.runInContext(bundleCode, ctx, { filename: "ui/app.js#extracted" });
const app = sandbox.__benchExports;
sandbox.__onRenderPreviewDom = () => { M.renderPreviewDomCalls += 1; };

// ---------- Initialize store ----------
store.boot = { is_running: false, is_recording: false, launched_without_obs: true, obs_connected: false };
store.S = {
  camera_mode: "video",
  camera_facing: "back",
  camera_sizing_mode: "ar",
  camera_ar: "16:10",
  camera_fps: 60,
  video_bitrate_mbps: 18,
  capture_orientation: "0",
  display_orientation: "0",
  audio_enabled: false,
  record_enabled: false,
  record_format: "mp4",
  angle: 0,
  color_grade: { ...DEFAULT_COLOR_GRADE, pro_mode_enabled: true, lut_preset: "teal-orange", exposure: 0.1 },
};

// ---------- Build Scenario 1 DOM: 5 tabs, 49 .tab-ch glyphs, 5 .icon-swap icons ----------
const tabLabels = ["Camera & Audio", "OBS & Framing", "Recordings", "Settings", "More"]; // 14+13+10+8+4 = 49
const tabGroup = new MockElement("div", "studio-tab-group", { offsetWidth: 680, offsetHeight: 44 });
let xCursor = 6;
let totalGlyphs = 0;
let totalIcons = 0;
for (const label of tabLabels) {
  const btnWidth = 34 + label.length * 8;
  const btn = new MockElement("button", "", { classes: ["tab-btn"], offsetLeft: xCursor, offsetWidth: btnWidth, offsetHeight: 36 });
  const iconWrap = new MockElement("span", "", { classes: ["icon-swap"], offsetLeft: 10, offsetWidth: 18, offsetHeight: 18 });
  iconWrap.appendChild(new MockElement("svg", "", { classes: ["icon-outline"], offsetWidth: 18 }));
  iconWrap.appendChild(new MockElement("svg", "", { classes: ["icon-filled"], offsetWidth: 18 }));
  btn.appendChild(iconWrap);
  totalIcons += 1;

  let chX = 32;
  for (const ch of label) {
    const chW = ch === " " ? 4 : 7.5;
    const sp = new MockElement("span", "", { classes: ["tab-ch"], textContent: ch, offsetLeft: chX, offsetWidth: chW });
    btn.appendChild(sp);
    chX += chW;
    totalGlyphs += 1;
  }
  tabGroup.appendChild(btn);
  xCursor += btnWidth + 6;
}
if (totalGlyphs !== 49 || totalIcons !== 5) {
  throw new Error(`Expected 49 glyphs and 5 icons, got ${totalGlyphs} / ${totalIcons}`);
}

// =========================================================================
// SCENARIO 1: 60 frames of syncPillHighlightOverlay gliding across 5 tabs
// =========================================================================
M = createMetrics();
// Warmup one invalidation-free frame if cache exists
let s1Start = performance.now();
const t0_1 = origPerf.now();
for (let f = 0; f < 60; f++) {
  const progress = f / 59;
  const lensLeft = 6 + progress * (xCursor - 120);
  const lensRight = lensLeft + 112;
  app.syncPillHighlightOverlay(tabGroup, ".tab-btn", lensLeft, lensRight);
}
const t1_1 = origPerf.now();
const s1 = { ...M, wallMs: +(t1_1 - t0_1).toFixed(3) };

// =========================================================================
// SCENARIO 2: 120 frames of Pro Color Grade slider drag
// =========================================================================
M = createMetrics();
store.proGradeOpen = true;
store.mirrorStreamActive = false;
store.photoStreamActive = false;
store.liveTileHasVideoFrame = false;
store.S.camera_mode = "video";
store.S.color_grade.pro_mode_enabled = true;
store.S.color_grade.bypass = false;
document.hidden = false;
rafQueue.clear();
fakeNowMs = 5000;

const t0_2 = origPerf.now();
for (let f = 0; f < 120; f++) {
  fakeNowMs += 16.67; // 60Hz drag
  store.S.color_grade.exposure = -0.5 + (f / 119) * 1.5;
  store.S.color_grade.contrast = (f / 119) * 0.4;
  // Simulate exact production wireGradeRange oninput handler:
  if (app.schedulePreviewRender) {
    app.schedulePreviewRender(true);
    // Simulate coalesced double input inside same frame every 3rd event
    if (f % 3 === 0) {
      store.S.color_grade.exposure += 0.01;
      app.schedulePreviewRender(true);
    }
    flushRaf(0);
  } else {
    app.syncGradeUi();
    app.renderPreviewDom();
    if (f % 3 === 0) {
      store.S.color_grade.exposure += 0.01;
      app.syncGradeUi();
      app.renderPreviewDom();
    }
  }
}
const t1_2 = origPerf.now();
const s2 = { ...M, wallMs: +(t1_2 - t0_2).toFixed(3), bareProGradeOpenThrew };

// =========================================================================
// SCENARIO 3: 120 frames of live WebSocket mirror + WebCodecs video bursts
// =========================================================================
M = createMetrics();
rafQueue.clear();
fakeNowMs = 10000;
store.proGradeOpen = true;
store.mirrorStreamActive = false;
store.photoStreamActive = false;
store.lastMirrorFrame = null;
store.liveTileHasVideoFrame = false;
store.mirrorWs = null;
store.mirrorWsUrl = "";
store.photoWs = null;
store.photoWsUrl = "";
store.photoDecoder = null;
store.photoGotKeyFrame = false;
store.S.camera_mode = "video";

const streamCtrl = createStreamController({
  ensurePreviewGlReady: app.ensurePreviewGlReady,
  renderLiveTileWithCurrentGrade: app.renderLiveTileWithCurrentGrade,
  renderPreviewDom: app.renderPreviewDom,
  syncSettingsUi: () => { M.syncSettingsUiCalls += 1; },
  is3dPhysicallyFanned: () => false,
  update3dStackVisuals: () => { M.update3dStackCalls += 1; },
  onTelemetry: (t) => { M.fpsDropped += t.dropped; M.fpsRendered = Math.round(t.fps); },
});

// Sub-test 3a: Idle disconnect no-op guard check (should cause zero preview/sync/3d churn)
const idlePre = {
  dom: M.renderPreviewDomCalls,
  sync: M.syncSettingsUiCalls,
  stack: M.update3dStackCalls,
};
streamCtrl.disconnectMirrorStream();
streamCtrl.disconnectPhotoStream();
const idleChurn =
  (M.renderPreviewDomCalls - idlePre.dom) +
  (M.syncSettingsUiCalls - idlePre.sync) +
  (M.update3dStackCalls - idlePre.stack);

// Build synthetic mirror RGBA packet (64x36 = 9216 bytes) + H.264 packets
const mw = 64;
const mh = 36;
const mirrorBuf = new ArrayBuffer(6 + mw * mh * 4);
{
  const b = new Uint8Array(mirrorBuf);
  b[0] = 0x52;
  const v = new DataView(mirrorBuf);
  v.setUint16(2, mw, true);
  v.setUint16(4, mh, true);
}
function makeH264Packet(isKey, ts) {
  const buf = new ArrayBuffer(24);
  const b = new Uint8Array(buf);
  b[0] = isKey ? 1 : 0;
  b[1] = 0x42; b[2] = 0x00; b[3] = 0x1f;
  const v = new DataView(buf);
  v.setUint32(4, ts >>> 0, true);
  v.setUint32(8, 0, true);
  return buf;
}

streamCtrl.connectMirrorStream("ws://127.0.0.1:9001/mirror");
const mirrorWs = mockSockets[mockSockets.length - 1];
streamCtrl.connectPhotoStream("ws://127.0.0.1:9002/photo");
const photoWs = mockSockets[mockSockets.length - 1];

const t0_3 = origPerf.now();
let tsCounter = 0;
// 120 frames:
//  - frames 0..39: visible mirror bursts (2 back-to-back mirror frames before each rAF)
//  - frames 40..79: document.hidden === true (40 mirror + 40 H.264 frames while hidden)
//  - frames 80..119: visible H.264 stream with 10 P-frames where decodeQueueSize = 5 (>3), plus 1 IDR recovery
for (let f = 0; f < 120; f++) {
  if (f < 40) {
    document.hidden = false;
    // Back-to-back mirror frames before display refresh -> 1 should supersede the other
    mirrorWs.onmessage({ data: mirrorBuf });
    mirrorWs.onmessage({ data: mirrorBuf });
    flushRaf(16.67);
  } else if (f < 80) {
    document.hidden = true;
    mirrorWs.onmessage({ data: mirrorBuf });
    photoWs.onmessage({ data: makeH264Packet(f === 40, ++tsCounter * 16666) });
    flushRaf(16.67);
  } else {
    document.hidden = false;
    if (f === 80) {
      store.mirrorStreamActive = false;
      store.lastMirrorFrame = null;
      if (lastDecoder) lastDecoder.decodeQueueSize = 0;
      photoWs.onmessage({ data: makeH264Packet(true, ++tsCounter * 16666) });
    } else if (f >= 85 && f < 95) {
      if (lastDecoder) lastDecoder.decodeQueueSize = 5;
      M.droppedPFramesInQueue += 1;
      photoWs.onmessage({ data: makeH264Packet(false, ++tsCounter * 16666) });
    } else if (f === 95) {
      // Simulate P-frame arriving right after queue drained (before next IDR!)
      if (lastDecoder) lastDecoder.decodeQueueSize = 0;
      photoWs.onmessage({ data: makeH264Packet(false, ++tsCounter * 16666) });
    } else if (f === 96) {
      if (lastDecoder) lastDecoder.decodeQueueSize = 0;
      photoWs.onmessage({ data: makeH264Packet(true, ++tsCounter * 16666) });
    } else {
      if (lastDecoder) lastDecoder.decodeQueueSize = 0;
      photoWs.onmessage({ data: makeH264Packet(false, ++tsCounter * 16666) });
    }
    flushRaf(16.67);
  }
}
// Advance past 1s telemetry window if needed so onTelemetry flushes latest fpsDropped
fakeNowMs += 1100;
photoWs.onmessage({ data: makeH264Packet(true, ++tsCounter * 16666) });
flushRaf(16.67);
const t1_3 = origPerf.now();

// Capture photoGotKeyFrame behavior check after queue-drop:
// We also directly test single queue>3 P-frame followed by P-frame while queue=0
store.photoGotKeyFrame = true;
let pFrameResyncSafe = false;
if (lastDecoder) {
  lastDecoder.decodeQueueSize = 5;
  photoWs.onmessage({ data: makeH264Packet(false, ++tsCounter * 16666) });
  pFrameResyncSafe = store.photoGotKeyFrame === false;
}

const s3 = {
  ...M,
  wallMs: +(t1_3 - t0_3).toFixed(3),
  idleDisconnectChurn: idleChurn,
  pFrameResyncSafe,
  lastDecoderConfigured: Boolean(lastDecoder),
};

console.log(JSON.stringify({
  scenario1_pill_overlay_60f: {
    forcedReflows: s1.forcedReflows,
    layoutReads: s1.layoutReads,
    styleWrites: s1.styleWrites,
    wallMs: s1.wallMs,
  },
  scenario2_grade_drag_120f: {
    forcedReflows: s2.forcedReflows,
    layoutReads: s2.layoutReads,
    styleWrites: s2.styleWrites,
    drawImage2d: s2.drawImage2d,
    texImage2D: s2.texImage2D,
    texSubImage2D: s2.texSubImage2D,
    glDrawArrays: s2.glDrawArrays,
    getImageData2d: s2.getImageData2d,
    uint32Allocs: s2.uint32Allocs,
    renderPreviewDomCalls: s2.renderPreviewDomCalls,
    bareProGradeOpenThrew: s2.bareProGradeOpenThrew,
    wallMs: s2.wallMs,
  },
  scenario3_live_stream_120f: {
    forcedReflows: s3.forcedReflows,
    texImage2D: s3.texImage2D,
    texSubImage2D: s3.texSubImage2D,
    glDrawArrays: s3.glDrawArrays,
    getImageData2d: s3.getImageData2d,
    videoDecodes: s3.videoDecodes,
    hiddenDecodes: s3.hiddenDecodes,
    fpsDropped: s3.fpsDropped,
    pFrameResyncSafe: s3.pFrameResyncSafe,
    idleDisconnectChurn: s3.idleDisconnectChurn,
    wallMs: s3.wallMs,
  },
}, null, 2));
