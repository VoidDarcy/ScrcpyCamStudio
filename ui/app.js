import { invoke, listen, $, escapeHtml, askConfirm, showCamToast } from "./modules/ipc.js";
import {
  TAB_ORDER, TAB_KEYS, NOTCH_KEYS, PHOTO_TIMERS, DEFAULT_COLOR_GRADE,
  LUT_PRESET_LABELS, LUT_PRESET_INDEX, store, ensureGradeObj,
} from "./modules/state.js";
import {
  prefersReducedMotion, M3_SPRINGS, tabSpring, animateReveal, animateHiddenToggle,
  animateCardCascade, stepM3Spring, stepSpring, updateRangeFill, clampFloatingRect,
} from "./modules/springs.js";
import {
  CHEVRON_SVG, CHECK_SVG, ICON_PATH_PLAY, ICON_PATH_STOP, ICON_PATH_VIDEOCAM,
  ICON_FOLDER_OPEN_SVG, enhancedSelects, closeAllSelects, enhanceSelect,
  refreshSelect, enhanceAllSelects, refreshAllSelects,
} from "./modules/cselect.js";
import {
  isGradeNeutral, isGradeActive, base64ToUint8, sampleCustomLut33Js, evaluateGradeRgbJs,
} from "./modules/grade-math.js";
import { createWebGLGradeRenderer, drawGradeHistogram } from "./modules/webgl-grade.js";
import { createStreamController } from "./modules/webcodecs.js";
import { createObsController } from "./modules/obs.js";
import { createMediaController } from "./modules/media.js";
import { createSettingsController } from "./modules/settings-ui.js";
import {
  wireWirelessEvents, setMdnsDiscoveryActive, handleMdnsCandidate,
  handleQrStatus, handleReconnectState, updateTelemetryPill,
} from "./modules/wireless.js";
import { createHotkeysShotsController } from "./modules/hotkeys-shots.js";

// Kick off Rust state hydration immediately when Tauri IPC is ready, catching rejections safely
let earlyBootPromise = null;
function getEarlyBootPromise() {
  if (!earlyBootPromise && window.__TAURI__?.core?.invoke) {
    earlyBootPromise = invoke("bootstrap_state").then(
      (payload) => ({ ok: true, payload }),
      (error) => ({ ok: false, error })
    );
  }
  return earlyBootPromise;
}
getEarlyBootPromise();

// Instantiate modular domain controllers sharing canonical store
const obsCtrl = createObsController({
  renderPreviewDom: (...a) => renderPreviewDom(...a),
  commitSettings: (...a) => commitSettings(...a),
});
const {
  debounceObsProGrade, renderObsSources, refreshObsScenes, syncObsOutputButtons,
  handleObsEvent, wireObsExtraControls, animateFramingTo, debounceObsFraming, debounceObsColor,
} = obsCtrl;

const mediaCtrl = createMediaController({
  syncSettingsUi: (...a) => syncSettingsUi(...a),
  commitSettings: (...a) => commitSettings(...a),
});
const {
  makeOpenFolderRow, renderRecordings, renderPhotos, openPhotoLightbox,
  closePhotoLightbox, clearCountdown, stopIntervalometer, triggerShutterFlash,
  captureCanvasAsPngBytes, executeCapturePhoto, snapPhotoWithTimer,
  handleExportProgress, wireMediaExtras,
} = mediaCtrl;

const settingsCtrl = createSettingsController({
  applyBootstrap: (...a) => applyBootstrap(...a),
  debounceObsProGrade: (...a) => debounceObsProGrade(...a),
  renderPreviewDom: (...a) => renderPreviewDom(...a),
  syncGradeUi: (...a) => syncGradeUi(...a),
  syncSettingsUi: (...a) => syncSettingsUi(...a),
});
const {
  renderDevices, renderBinaries, renderPresets, renderCommandAndLogs, appendLog,
  renderPhoneHealth, renderUpdatePill, triggerOneClickUpdate, renderSavedLooks,
  reloadCustomLutIfNeeded, populateProbedSizesForActiveCamera,
  populateProbedControls, commitSettings, debounceCommitSettings,
  syncV12SettingsControls, wireV12SettingsControls,
} = settingsCtrl;

const streamCtrl = createStreamController({
  ensurePreviewGlReady: (...a) => ensurePreviewGlReady(...a),
  renderLiveTileWithCurrentGrade: (...a) => renderLiveTileWithCurrentGrade(...a),
  renderPreviewDom: (...a) => renderPreviewDom(...a),
  syncSettingsUi: (...a) => syncSettingsUi(...a),
  is3dPhysicallyFanned: (...a) => is3dPhysicallyFanned(...a),
  update3dStackVisuals: (...a) => update3dStackVisuals(...a),
  onTelemetry: (t) => updateTelemetryPill(t, commitSettings),
});
const {
  disconnectMirrorStream, connectMirrorStream, disconnectPhotoStream,
  renderPhotoVideoFrame, ensurePhotoDecoder, connectPhotoStream,
} = streamCtrl;

const hotkeysShotsCtrl = createHotkeysShotsController({
  animateFramingTo,
  snapPhotoWithTimer,
  syncObsOutputButtons,
});

const _ctrlKeep = { makeOpenFolderRow, refreshObsScenes, triggerShutterFlash, captureCanvasAsPngBytes, renderPhotoVideoFrame, ensurePhotoDecoder, debounceCommitSettings };
void _ctrlKeep;

let toastTimer = null;
let toastCloseAnim = null;
let photoGradeCloseAnim = null;
let photoGalleryCloseAnim = null;
let cliDrawerCloseAnim = null;
let prevProSwitcherVisible = false;
let prevSafeGuideShown = false;
let prevSplitShown = false;
let activeScrubTarget = null;
let photoGuideMode = "off";
let customFramingShot = { zoom: 1.5, panX: 0, panY: 0 };
let previewEditorOpen = false;
let proGradeReturnMode = "video";
let grade3dInspect = false;
let grade3dFanTimer = null;
let stackHovered = false;
let hoverGraceTimer = null;
let orbHoldTriggered = false;
let orbHoldTimer = null;
let orbHoldOrigin = { x: 0, y: 0 };
let previewCustomization = {
  has_custom_preview: false,
  custom_preview_name: "",
  custom_preview_data_url: "",
  custom_preview_bg: "#4682b4",
  use_preview_as_app_icon: false,
};
let gradeSplitEnabled = false;
let gradeSplitPos = 0.5;
let gradeVectorImg = null;
let gradeVectorLoading = false;
let gradeSourceOffscreen = null;
let gradeHistOffscreen = null;
let gradeLastHistMs = 0;
let photoFitMode = "cover";
let modeMorphState = null;
let tabSuppressClick = false;
let notchSuppressClick = false;
let sessionTimerInterval = null;
let sessionStartedEpoch = null;
let setupPresetId = "studio-default";
void [toastTimer, toastCloseAnim, gradeHistOffscreen, gradeLastHistMs];

const _moduleKeep = { TAB_ORDER, PHOTO_TIMERS, DEFAULT_COLOR_GRADE, LUT_PRESET_LABELS, LUT_PRESET_INDEX, CHEVRON_SVG, CHECK_SVG, ICON_FOLDER_OPEN_SVG, enhancedSelects, closeAllSelects, enhanceSelect, refreshSelect, refreshAllSelects, isGradeNeutral, base64ToUint8, sampleCustomLut33Js, evaluateGradeRgbJs, drawGradeHistogram, escapeHtml, askConfirm, showCamToast };
void _moduleKeep;


function getTabButton(tabKey) {
  return document.querySelector(`#studio-tab-group .tab-btn[data-tab="${tabKey}"]`);
}

let pillOverlayCache = new WeakMap();

function invalidatePillHighlightCache(containerEl) {
  if (containerEl) {
    const entry = pillOverlayCache.get(containerEl);
    if (entry) entry.dirty = true;
    return;
  }
  const tabGroup = $("studio-tab-group");
  const modeNotch = $("mode-notch");
  if (tabGroup) {
    const entry = pillOverlayCache.get(tabGroup);
    if (entry) entry.dirty = true;
  }
  if (modeNotch) {
    const entry = pillOverlayCache.get(modeNotch);
    if (entry) entry.dirty = true;
  }
}

function initTabCharSpans() {
  document.querySelectorAll("#studio-tab-group .tab-label-live, #mode-notch .tab-label-live").forEach((live) => {
    if (live.dataset.charsReady === "1") return;
    const text = live.textContent || "";
    live.textContent = "";
    const frag = document.createDocumentFragment();
    for (const ch of text) {
      const span = document.createElement("span");
      span.className = "tab-ch";
      span.textContent = ch === " " ? "\u00A0" : ch;
      frag.appendChild(span);
    }
    live.appendChild(frag);
    live.dataset.charsReady = "1";
  });
  pillOverlayCache = new WeakMap();
}

function getOffsetLeftIn(el, ancestor) {
  let left = 0;
  let cur = el;
  while (cur && cur !== ancestor) {
    left += cur.offsetLeft || 0;
    cur = cur.offsetParent;
  }
  return left;
}

function getPillOverlayEntry(containerEl, btnSelector) {
  let entry = pillOverlayCache.get(containerEl);
  if (!entry || entry.btnSelector !== btnSelector) {
    const icons = [];
    const chars = [];
    containerEl.querySelectorAll(btnSelector).forEach((btn) => {
      const iconWrap = btn.querySelector(".icon-swap");
      if (iconWrap) {
        const outline = iconWrap.querySelector(".icon-outline");
        const filled = iconWrap.querySelector(".icon-filled");
        if (outline && filled) {
          icons.push({ el: iconWrap, outline, filled, centerX: 0, valid: false, lastEKey: -1 });
        }
      }
      btn.querySelectorAll(".tab-ch").forEach((ch) => {
        chars.push({ el: ch, centerX: 0, valid: false, lastMode: -1, lastEKey: -1, lastWght: -1 });
      });
    });
    entry = { btnSelector, dirty: true, icons, chars };
    pillOverlayCache.set(containerEl, entry);
  }
  if (entry.dirty) {
    // Batch all layout reads before any style writes so frame 0 triggers zero forced reflows.
    let allValid = true;
    for (let i = 0; i < entry.icons.length; i++) {
      const item = entry.icons[i];
      const w = item.el.offsetWidth;
      if (w > 0) {
        item.centerX = getOffsetLeftIn(item.el, containerEl) + w * 0.5;
        item.valid = true;
      } else {
        item.valid = false;
        allValid = false;
      }
    }
    for (let i = 0; i < entry.chars.length; i++) {
      const item = entry.chars[i];
      const w = item.el.offsetWidth;
      if (w > 0) {
        item.centerX = getOffsetLeftIn(item.el, containerEl) + w * 0.5;
        item.valid = true;
      } else {
        item.valid = false;
        allValid = false;
      }
    }
    if (allValid && (entry.icons.length > 0 || entry.chars.length > 0)) {
      entry.dirty = false;
    }
  }
  return entry;
}

function syncPillHighlightOverlay(containerEl, btnSelector, lensLeft, lensRight) {
  if (!containerEl) return;
  const isNotch = containerEl.id === "mode-notch";
  const baseRgb = isNotch ? [158, 158, 174] : [164, 164, 180];
  const entry = getPillOverlayEntry(containerEl, btnSelector);
  const pillFactor = (xCenter) => {
    const depth = Math.min(xCenter - lensLeft, lensRight - xCenter);
    const t = Math.max(0, Math.min(1, (depth + 10) / 24));
    return t * t * (3 - 2 * t);
  };

  for (let i = 0; i < entry.icons.length; i++) {
    const item = entry.icons[i];
    if (!item.valid) continue;
    const e = pillFactor(item.centerX);
    const eKey = Math.round(e * 1000);
    if (item.lastEKey === eKey) continue;
    item.lastEKey = eKey;
    item.outline.style.opacity = (1 - e).toFixed(3);
    item.outline.style.transform = e > 0.001 ? `scale(${(1 - 0.12 * e).toFixed(3)})` : "";
    item.filled.style.opacity = e.toFixed(3);
    item.filled.style.transform = `scale(${(0.86 + 0.18 * e).toFixed(3)})`;
  }

  for (let i = 0; i < entry.chars.length; i++) {
    const item = entry.chars[i];
    if (!item.valid) continue;
    const e = pillFactor(item.centerX);
    const ch = item.el;
    if (e <= 0.001) {
      if (item.lastMode === 0) continue;
      item.lastMode = 0;
      item.lastEKey = 0;
      item.lastWght = 420;
      ch.style.color = "";
      ch.style.transform = "scale(0.87)";
      ch.style.fontWeight = "420";
      ch.style.fontVariationSettings = '"wght" 420, "opsz" 16';
    } else if (e >= 0.999) {
      if (item.lastMode === 2) continue;
      item.lastMode = 2;
      item.lastEKey = 1000;
      item.lastWght = 620;
      ch.style.color = "#08080a";
      ch.style.transform = "scale(1)";
      ch.style.fontWeight = "620";
      ch.style.fontVariationSettings = '"wght" 620, "opsz" 16';
    } else {
      const eKey = Math.round(e * 1000);
      if (item.lastMode === 1 && item.lastEKey === eKey) continue;
      item.lastMode = 1;
      item.lastEKey = eKey;
      const sc = (0.87 + 0.13 * e).toFixed(4);
      const wght = Math.round(420 + 200 * e);
      const r = Math.round(baseRgb[0] + (8 - baseRgb[0]) * e);
      const g = Math.round(baseRgb[1] + (8 - baseRgb[1]) * e);
      const b = Math.round(baseRgb[2] + (10 - baseRgb[2]) * e);
      ch.style.color = `rgb(${r}, ${g}, ${b})`;
      ch.style.transform = `scale(${sc})`;
      if (item.lastWght !== wght) {
        item.lastWght = wght;
        ch.style.fontWeight = String(wght);
        ch.style.fontVariationSettings = `"wght" ${wght}, "opsz" 16`;
      }
    }
  }
}

function interpolateTabWidthAtX(centerX, list) {
  if (!list.length) return 140;
  if (list.length === 1) return list[0].width;
  const centers = list.map((it) => it.left + it.width * 0.5);
  if (centerX <= centers[0]) return list[0].width;
  const last = list.length - 1;
  if (centerX >= centers[last]) return list[last].width;
  for (let i = 0; i < last; i++) {
    if (centerX >= centers[i] && centerX <= centers[i + 1]) {
      const span = Math.max(1, centers[i + 1] - centers[i]);
      const t = Math.max(0, Math.min(1, (centerX - centers[i]) / span));
      const ease = t * t * (3 - 2 * t);
      return list[i].width + (list[i + 1].width - list[i].width) * ease;
    }
  }
  return list[0].width;
}

function renderTabLensDom() {
  const lens = $("tab-glide-lens");
  if (!lens || !tabSpring.initialized) return;
  const sy = 1 + 0.02 * tabSpring.lift.cur;
  const curW = Math.max(24, tabSpring.w.cur);
  lens.style.width = `${curW.toFixed(2)}px`;
  lens.style.transform = `translate3d(${tabSpring.x.cur.toFixed(2)}px, 0, 0) scaleY(${sy.toFixed(4)})`;
  syncPillHighlightOverlay($("studio-tab-group"), ".tab-btn", tabSpring.x.cur, tabSpring.x.cur + curW);
}

// Top notch spring state (Videos / Photos) synced with symmetrical expansion + smooth glide
let pendingModeTarget = null;
let notchLandToken = 0;
const notchSpring = {
  x: { cur: 4, vel: 0, tgt: 4 },
  w: { cur: 98, vel: 0, tgt: 98 },
  gliding: false,
  initialized: false,
  rafId: 0,
  lastMs: 0,
  onLand: null,
  landSafetyTimer: null,
};

function cancelPendingModeSwitch() {
  notchLandToken += 1;
  pendingModeTarget = null;
  notchSpring.onLand = null;
  if (notchSpring.landSafetyTimer) {
    clearTimeout(notchSpring.landSafetyTimer);
    notchSpring.landSafetyTimer = null;
  }
}

function fireNotchLand() {
  if (notchSpring.landSafetyTimer) {
    clearTimeout(notchSpring.landSafetyTimer);
    notchSpring.landSafetyTimer = null;
  }
  const cb = notchSpring.onLand;
  notchSpring.onLand = null;
  if (typeof cb === "function") cb();
}

function getNotchButton(mode) {
  return document.querySelector(`#mode-notch .notch-btn[data-cammode="${mode}"]`);
}

function renderNotchSliderDom() {
  const slider = document.querySelector("#mode-notch .notch-slider");
  if (!slider || !notchSpring.initialized) return;
  const curW = Math.max(24, notchSpring.w.cur);
  slider.style.width = `${curW.toFixed(2)}px`;
  slider.style.transform = `translate3d(${notchSpring.x.cur.toFixed(2)}px, 0, 0)`;
  syncPillHighlightOverlay($("mode-notch"), ".notch-btn", notchSpring.x.cur, notchSpring.x.cur + curW);
}

function kickNotchSpring() {
  if (!notchSpring.rafId) {
    notchSpring.lastMs = performance.now();
    notchSpring.rafId = requestAnimationFrame(tickNotchSpring);
  }
}

function tickNotchSpring(now) {
  const dt = Math.max(0.001, Math.min(0.025, (now - notchSpring.lastMs) / 1000));
  notchSpring.lastMs = now;
  const spatialSpec = notchSpring.gliding ? M3_SPRINGS.fastSpatial : M3_SPRINGS.notchSpatial;
  stepM3Spring(notchSpring.x, spatialSpec, dt);

  if (!notchSpring.gliding) {
    const notchBtns = NOTCH_KEYS.map((k) => {
      const el = getNotchButton(k);
      return el ? { key: k, left: el.offsetLeft, width: el.offsetWidth } : null;
    }).filter(Boolean);
    if (Math.abs(notchSpring.x.cur - notchSpring.x.tgt) > 4 && notchBtns.length > 1) {
      notchSpring.w.tgt = interpolateTabWidthAtX(notchSpring.x.cur + notchSpring.w.cur * 0.5, notchBtns);
    } else {
      const curMode = $("mode-notch")?.dataset.mode === "photo" ? "photo" : "video";
      const tgtBtn = getNotchButton(curMode);
      if (tgtBtn && tgtBtn.offsetWidth > 0) notchSpring.w.tgt = tgtBtn.offsetWidth;
    }
  }

  stepM3Spring(notchSpring.w, M3_SPRINGS.smoothWidth, dt);
  renderNotchSliderDom();

  const settled =
    !notchSpring.gliding &&
    Math.abs(notchSpring.x.cur - notchSpring.x.tgt) < 1.2 &&
    Math.abs(notchSpring.x.vel) < 28 &&
    Math.abs(notchSpring.w.cur - notchSpring.w.tgt) < 1.2 &&
    Math.abs(notchSpring.w.vel) < 28;

  if (settled) {
    notchSpring.x.cur = notchSpring.x.tgt;
    notchSpring.x.vel = 0;
    notchSpring.w.cur = notchSpring.w.tgt;
    notchSpring.w.vel = 0;
    renderNotchSliderDom();
    notchSpring.rafId = 0;
    fireNotchLand();
  } else {
    notchSpring.rafId = requestAnimationFrame(tickNotchSpring);
  }
}

function snapNotchSlider(mode, instant = false) {
  const btn = getNotchButton(mode);
  if (!btn || btn.offsetWidth <= 0) return;
  notchSpring.x.tgt = btn.offsetLeft;
  notchSpring.w.tgt = btn.offsetWidth;
  const alreadyLanded =
    notchSpring.initialized &&
    !notchSpring.gliding &&
    Math.abs(notchSpring.x.cur - notchSpring.x.tgt) < 1.2 &&
    Math.abs(notchSpring.x.vel) < 28 &&
    Math.abs(notchSpring.w.cur - notchSpring.w.tgt) < 1.2 &&
    Math.abs(notchSpring.w.vel) < 28;
  if (instant || !notchSpring.initialized || prefersReducedMotion() || alreadyLanded) {
    if (notchSpring.rafId) {
      cancelAnimationFrame(notchSpring.rafId);
      notchSpring.rafId = 0;
    }
    notchSpring.x.cur = notchSpring.x.tgt;
    notchSpring.x.vel = 0;
    notchSpring.w.cur = notchSpring.w.tgt;
    notchSpring.w.vel = 0;
    notchSpring.initialized = true;
    renderNotchSliderDom();
    fireNotchLand();
  } else {
    kickNotchSpring();
  }
}

function tickTabSpring(now) {
  const dt = Math.max(0.001, Math.min(0.025, (now - tabSpring.lastMs) / 1000));
  tabSpring.lastMs = now;
  const spatialSpec = tabSpring.gliding ? M3_SPRINGS.fastSpatial : M3_SPRINGS.smoothSpatial;
  stepM3Spring(tabSpring.x, spatialSpec, dt);

  if (!tabSpring.gliding) {
    const list = TAB_KEYS.map((k) => {
      const el = getTabButton(k);
      return el ? { key: k, left: el.offsetLeft, width: el.offsetWidth } : null;
    }).filter(Boolean);
    if (Math.abs(tabSpring.x.cur - tabSpring.x.tgt) > 4 && list.length > 1) {
      tabSpring.w.tgt = interpolateTabWidthAtX(tabSpring.x.cur + tabSpring.w.cur * 0.5, list);
    } else {
      const tgtBtn = getTabButton(store.activeTab);
      if (tgtBtn && tgtBtn.offsetWidth > 0) tabSpring.w.tgt = tgtBtn.offsetWidth;
    }
  }

  stepM3Spring(tabSpring.w, M3_SPRINGS.smoothWidth, dt);
  stepM3Spring(tabSpring.lift, M3_SPRINGS.fastSpatial, dt);
  renderTabLensDom();

  const settled =
    !tabSpring.gliding &&
    Math.abs(tabSpring.x.cur - tabSpring.x.tgt) < 0.12 &&
    Math.abs(tabSpring.x.vel) < 0.8 &&
    Math.abs(tabSpring.w.cur - tabSpring.w.tgt) < 0.12 &&
    Math.abs(tabSpring.w.vel) < 0.8 &&
    Math.abs(tabSpring.lift.cur - tabSpring.lift.tgt) < 0.01 &&
    Math.abs(tabSpring.lift.vel) < 0.1;

  if (settled) {
    tabSpring.x.cur = tabSpring.x.tgt;
    tabSpring.x.vel = 0;
    tabSpring.w.cur = tabSpring.w.tgt;
    tabSpring.w.vel = 0;
    tabSpring.lift.cur = tabSpring.lift.tgt;
    tabSpring.lift.vel = 0;
    renderTabLensDom();
    tabSpring.rafId = 0;
  } else {
    tabSpring.rafId = requestAnimationFrame(tickTabSpring);
  }
}

function kickTabSpring() {
  if (!tabSpring.rafId) {
    tabSpring.lastMs = performance.now();
    tabSpring.rafId = requestAnimationFrame(tickTabSpring);
  }
}

function snapLiquidTabTo(tabKey, instant = false) {
  const btn = getTabButton(tabKey);
  if (!btn || btn.offsetWidth <= 0) return;
  tabSpring.x.tgt = btn.offsetLeft;
  tabSpring.w.tgt = btn.offsetWidth;
  if (instant || !tabSpring.initialized || prefersReducedMotion()) {
    tabSpring.x.cur = tabSpring.x.tgt;
    tabSpring.x.vel = 0;
    tabSpring.w.cur = tabSpring.w.tgt;
    tabSpring.w.vel = 0;
    tabSpring.lift.cur = tabSpring.lift.tgt = 0;
    tabSpring.initialized = true;
    renderTabLensDom();
  } else {
    kickTabSpring();
  }
}

function hideTabHoverSheen() {
  const sheen = $("tab-hover-sheen");
  if (sheen) sheen.style.opacity = "0";
}

function initMaterialTabBar() {
  initTabCharSpans();
  const group = $("studio-tab-group");
  if (!group) return;

  const btnMetrics = () =>
    TAB_KEYS.map((k) => {
      const el = getTabButton(k);
      return el ? { key: k, el, left: el.offsetLeft, width: el.offsetWidth } : null;
    }).filter(Boolean);

  const findTabAtX = (centerX) => {
    const list = btnMetrics();
    if (!list.length) return store.activeTab;
    let best = list[0];
    let bestDist = Infinity;
    for (const item of list) {
      const c = item.left + item.width * 0.5;
      const d = Math.abs(centerX - c);
      if (d < bestDist) {
        bestDist = d;
        best = item;
      }
    }
    return best.key;
  };

  const rubberBandX = (rawX, minX, maxX) => {
    if (rawX < minX) {
      const d = minX - rawX;
      return minX - (d * 0.24) / (1 + d / 44);
    }
    if (rawX > maxX) {
      const d = rawX - maxX;
      return maxX + (d * 0.24) / (1 + d / 44);
    }
    return rawX;
  };

  let pendingPtrId = null;
  let grabFrac = 0.5;
  let startClientX = 0;
  let lastClientX = 0;
  let lastMoveMs = 0;
  let dragVx = 0;
  let didGlide = false;

  const enterGlideMode = (pointerId) => {
    if (tabSpring.gliding) return;
    tabSpring.gliding = true;
    group.classList.add("is-gliding");
    hideTabHoverSheen();
    try {
      group.setPointerCapture(pointerId);
    } catch (_) {}
    if (!prefersReducedMotion()) {
      tabSpring.lift.tgt = 0.5;
      kickTabSpring();
    }
  };

  const endGlideGesture = (clientX) => {
    const ptrId = pendingPtrId;
    pendingPtrId = null;

    if (!didGlide && !tabSpring.gliding) {
      tabSpring.lift.tgt = 0;
      return;
    }

    if (ptrId !== null) {
      try {
        if (group.hasPointerCapture?.(ptrId)) {
          group.releasePointerCapture(ptrId);
        }
      } catch (_) {}
    }

    didGlide = false;
    tabSpring.gliding = false;
    tabSpring.lift.tgt = 0;
    group.classList.remove("is-gliding");

    tabSuppressClick = true;
    setTimeout(() => {
      tabSuppressClick = false;
    }, 40);

    const list = btnMetrics();
    if (!list.length) return;
    const gRect = group.getBoundingClientRect();
    const targetKey = findTabAtX(clientX - gRect.left);
    if (targetKey !== store.activeTab) {
      switchTab(targetKey);
    } else {
      snapLiquidTabTo(store.activeTab, false);
    }
    if (!prefersReducedMotion()) {
      const clampedVel = Math.max(-900, Math.min(900, dragVx * 0.25));
      tabSpring.x.vel += clampedVel;
      kickTabSpring();
    }
  };

  group.addEventListener("pointerdown", (e) => {
    if (e.button !== 0 || e.pointerType === "touch") return;
    snapLiquidTabTo(store.activeTab, !tabSpring.initialized);
    const list = btnMetrics();
    if (!list.length) return;
    const gRect = group.getBoundingClientRect();
    const localX = e.clientX - gRect.left;
    const lensCenter = tabSpring.x.cur + tabSpring.w.cur * 0.5;
    grabFrac =
      localX >= tabSpring.x.cur && localX <= tabSpring.x.cur + tabSpring.w.cur && tabSpring.w.cur > 0
        ? (localX - tabSpring.x.cur) / tabSpring.w.cur
        : 0.5;
    if (Math.abs(localX - lensCenter) > tabSpring.w.cur * 0.5) {
      grabFrac = 0.5;
    }

    pendingPtrId = e.pointerId;
    startClientX = e.clientX;
    lastClientX = e.clientX;
    lastMoveMs = performance.now();
    dragVx = 0;
    didGlide = false;
  });

  group.addEventListener("pointermove", (e) => {
    if (pendingPtrId === e.pointerId) {
      const now = performance.now();
      const dt = Math.max(0.004, (now - lastMoveMs) / 1000);
      const instantVx = (e.clientX - lastClientX) / dt;
      dragVx = dragVx * 0.55 + instantVx * 0.45;
      lastClientX = e.clientX;
      lastMoveMs = now;

      if (!didGlide && Math.abs(e.clientX - startClientX) > 6) {
        didGlide = true;
        enterGlideMode(e.pointerId);
      }
      if (!tabSpring.gliding) return;

      const list = btnMetrics();
      if (!list.length) return;
      const gRect = group.getBoundingClientRect();
      const localX = e.clientX - gRect.left;
      const hoveredKey = findTabAtX(localX);
      const hoveredItem = list.find((it) => it.key === hoveredKey) || list[0];
      const interpW = interpolateTabWidthAtX(localX, list);
      const minX = list[0].left;
      const maxX = list[list.length - 1].left + list[list.length - 1].width - interpW;
      const desiredX = rubberBandX(localX - grabFrac * interpW, minX, Math.max(minX, maxX));

      tabSpring.x.tgt = desiredX;
      tabSpring.w.tgt = interpW;
      if (prefersReducedMotion()) {
        tabSpring.x.cur = desiredX;
        tabSpring.w.cur = hoveredItem.width;
        renderTabLensDom();
      } else {
        kickTabSpring();
      }
      if (hoveredKey !== store.activeTab) {
        switchTab(hoveredKey, { fromGlide: true });
      }
      return;
    }

    if (tabSpring.gliding) return;
    const hoverBtn = e.target.closest?.(".tab-btn");
    const sheen = $("tab-hover-sheen");
    if (!sheen || !hoverBtn || hoverBtn.dataset.tab === store.activeTab) {
      hideTabHoverSheen();
      return;
    }
    sheen.style.width = `${hoverBtn.offsetWidth}px`;
    sheen.style.transform = `translate3d(${hoverBtn.offsetLeft}px, 0, 0)`;
    sheen.style.opacity = "1";
  });

  group.addEventListener("pointerleave", () => {
    if (pendingPtrId === null) hideTabHoverSheen();
  });
  group.addEventListener("pointerup", (e) => {
    if (pendingPtrId === e.pointerId) endGlideGesture(e.clientX);
  });
  group.addEventListener("pointercancel", (e) => {
    if (pendingPtrId === e.pointerId) endGlideGesture(e.clientX);
  });

  let lastWheelMs = 0;
  group.addEventListener(
    "wheel",
    (e) => {
      const dominant = Math.abs(e.deltaX) > Math.abs(e.deltaY) ? e.deltaX : e.deltaY;
      if (Math.abs(dominant) < 4) return;
      e.preventDefault();
      const now = performance.now();
      if (now - lastWheelMs < 130) return;
      lastWheelMs = now;
      const curIdx = TAB_KEYS.indexOf(store.activeTab);
      const step = dominant > 0 ? 1 : -1;
      const nextIdx = Math.max(0, Math.min(TAB_KEYS.length - 1, curIdx + step));
      if (nextIdx !== curIdx) {
        switchTab(TAB_KEYS[nextIdx]);
      } else if (!prefersReducedMotion()) {
        tabSpring.x.vel += step * 280;
        kickTabSpring();
      }
    },
    { passive: false }
  );

  let tabRoRaf = 0;
  const tabRo = new ResizeObserver(() => {
    if (tabRoRaf) return;
    tabRoRaf = requestAnimationFrame(() => {
      tabRoRaf = 0;
      invalidatePillHighlightCache();
      if (!tabSpring.gliding) snapLiquidTabTo(store.activeTab, true);
      if (!notchSpring.gliding) {
        const curMode = $("mode-notch")?.dataset.mode === "photo" ? "photo" : "video";
        snapNotchSlider(curMode, true);
      }
    });
  });
  tabRo.observe(group);
  const notchEl = $("mode-notch");
  if (notchEl) {
    tabRo.observe(notchEl);
    initModeNotchGlide(notchEl);
  }
  document.fonts?.ready?.then(() => {
    invalidatePillHighlightCache();
    if (!tabSpring.gliding) snapLiquidTabTo(store.activeTab, true);
    if (!notchSpring.gliding) {
      const curMode = $("mode-notch")?.dataset.mode === "photo" ? "photo" : "video";
      snapNotchSlider(curMode, true);
    }
  });
}

async function commitAppModeSwitch(nextMode, prevMode) {
  if (!store.S || !store.boot) return;
  if (nextMode === "photo" && store.boot.is_running && !store.boot.launched_without_obs) {
    snapNotchSlider("video", false);
    return;
  }
  if (prevMode === "photo" && nextMode === "video" && store.proGradeFloating) {
    setProGradeOpen(false, null, true);
  } else if (prevMode === "video" && nextMode === "photo" && store.proGradeOpen && !store.proGradeFloating) {
    setProGradeOpen(false, null, true);
  }
  store.S.camera_mode = nextMode;
  syncSettingsUi();
  // Persist settings & sync backend asynchronously so disk I/O never stalls the GPU morph
  invoke("update_settings", { settings: store.S, saveDisk: true })
    .then((ack) => {
      if (!ack) return;
      animateHiddenToggle($("restart-banner"), Boolean(ack.has_pending_heavy_changes), "translate3d(0, -6px, 0) scale(0.985)", 260);
      renderCommandAndLogs(ack.command_preview, ack.output_preview);
    })
    .catch(() => {});
  if (
    prevMode === "video" &&
    nextMode === "photo" &&
    store.boot.is_running &&
    store.boot.launched_without_obs &&
    !store.photoStreamActive
  ) {
    invoke("apply_live_changes").catch(() => {});
  } else if (store.photoStreamActive) {
    // Seamless continuous WebCodecs stream across Videos <-> Photos with zero restart
    if (nextMode === "video") {
      $("photo-live-canvas")?.classList.add("hidden");
    } else {
      $("photo-live-canvas")?.classList.remove("hidden");
      $("preview-live-raw-canvas")?.classList.add("hidden");
    }
    renderPreviewDom();
    update3dStackVisuals();
  }
}

function switchAppMode(nextMode, opts = {}) {
  if (!store.S || !store.boot) return;
  if (nextMode === "photo" && store.boot.is_running && !store.boot.launched_without_obs) {
    cancelPendingModeSwitch();
    snapNotchSlider("video", false);
    return;
  }
  const curCommitted = store.S.camera_mode === "photo" ? "photo" : "video";
  const notch = $("mode-notch");
  if (notch) notch.dataset.mode = nextMode;
  document.querySelectorAll("#mode-notch .notch-btn").forEach((btn) => {
    const isAct = btn.dataset.cammode === nextMode;
    btn.classList.toggle("active", isAct);
    btn.setAttribute("aria-selected", isAct ? "true" : "false");
  });

  if (nextMode === curCommitted) {
    cancelPendingModeSwitch();
    if (!opts.fromGlide) snapNotchSlider(nextMode, false);
    return;
  }

  cancelPendingModeSwitch();
  if (opts.immediateOnRelease) {
    snapNotchSlider(nextMode, false);
    commitAppModeSwitch(nextMode, curCommitted);
    return;
  }
  pendingModeTarget = nextMode;
  const token = ++notchLandToken;
  notchSpring.onLand = () => {
    if (token !== notchLandToken) return;
    pendingModeTarget = null;
    commitAppModeSwitch(nextMode, curCommitted);
  };
  notchSpring.landSafetyTimer = setTimeout(() => {
    if (token === notchLandToken) fireNotchLand();
  }, 360);
  snapNotchSlider(nextMode, false);
}

function initModeNotchGlide(notch) {
  if (!notch) return;
  const notchMetrics = () =>
    NOTCH_KEYS.map((k) => {
      const el = getNotchButton(k);
      return el ? { key: k, el, left: el.offsetLeft, width: el.offsetWidth } : null;
    }).filter(Boolean);

  const findModeAtX = (centerX) => {
    const list = notchMetrics();
    if (!list.length) return "video";
    let best = list[0];
    let bestDist = Infinity;
    for (const item of list) {
      const d = Math.abs(centerX - (item.left + item.width * 0.5));
      if (d < bestDist) {
        bestDist = d;
        best = item;
      }
    }
    return best.key;
  };

  const rubberBandX = (rawX, minX, maxX) => {
    if (rawX < minX) {
      const d = minX - rawX;
      return minX - (d * 0.22) / (1 + d / 32);
    }
    if (rawX > maxX) {
      const d = rawX - maxX;
      return maxX + (d * 0.22) / (1 + d / 32);
    }
    return rawX;
  };

  let ptrId = null;
  let grabFrac = 0.5;
  let startX = 0;
  let lastX = 0;
  let lastMs = 0;
  let vx = 0;
  let didGlide = false;

  const endNotchGlide = (clientX) => {
    const activePtr = ptrId;
    ptrId = null;
    if (!didGlide && !notchSpring.gliding) return;

    if (activePtr !== null) {
      try {
        if (notch.hasPointerCapture?.(activePtr)) notch.releasePointerCapture(activePtr);
      } catch (_) {}
    }
    didGlide = false;
    notchSpring.gliding = false;
    notchSuppressClick = true;
    setTimeout(() => {
      notchSuppressClick = false;
    }, 40);

    const nRect = notch.getBoundingClientRect();
    let targetKey = findModeAtX(clientX - nRect.left);
    const photoBtn = getNotchButton("photo");
    if (targetKey === "photo" && photoBtn?.disabled) targetKey = "video";

    const curMode = store.S?.camera_mode === "photo" ? "photo" : "video";
    if (!prefersReducedMotion()) {
      notchSpring.x.vel += Math.max(-700, Math.min(700, vx * 0.25));
    }
    if (targetKey !== curMode) {
      switchAppMode(targetKey, { immediateOnRelease: true });
    } else {
      cancelPendingModeSwitch();
      const notchEl = $("mode-notch");
      if (notchEl) notchEl.dataset.mode = curMode;
      document.querySelectorAll("#mode-notch .notch-btn").forEach((btn) => {
        const isAct = btn.dataset.cammode === curMode;
        btn.classList.toggle("active", isAct);
        btn.setAttribute("aria-selected", isAct ? "true" : "false");
      });
      snapNotchSlider(curMode, false);
    }
  };

  notch.addEventListener("pointerdown", (e) => {
    if (e.button !== 0 || e.pointerType === "touch") return;
    const curMode = notch.dataset.mode === "photo" ? "photo" : "video";
    snapNotchSlider(curMode, !notchSpring.initialized);
    const nRect = notch.getBoundingClientRect();
    const localX = e.clientX - nRect.left;
    grabFrac =
      localX >= notchSpring.x.cur && localX <= notchSpring.x.cur + notchSpring.w.cur && notchSpring.w.cur > 0
        ? (localX - notchSpring.x.cur) / notchSpring.w.cur
        : 0.5;
    ptrId = e.pointerId;
    startX = e.clientX;
    lastX = e.clientX;
    lastMs = performance.now();
    vx = 0;
    didGlide = false;
  });

  notch.addEventListener("pointermove", (e) => {
    if (ptrId !== e.pointerId) return;
    const now = performance.now();
    const dt = Math.max(0.004, (now - lastMs) / 1000);
    vx = vx * 0.55 + ((e.clientX - lastX) / dt) * 0.45;
    lastX = e.clientX;
    lastMs = now;

    if (!didGlide && Math.abs(e.clientX - startX) > 5) {
      cancelPendingModeSwitch();
      didGlide = true;
      notchSpring.gliding = true;
      try {
        notch.setPointerCapture(e.pointerId);
      } catch (_) {}
    }
    if (!notchSpring.gliding) return;

    const list = notchMetrics();
    if (!list.length) return;
    const photoDisabled = Boolean(getNotchButton("photo")?.disabled);
    const activeList = photoDisabled ? [list[0]] : list;
    const nRect = notch.getBoundingClientRect();
    const localX = e.clientX - nRect.left;
    const interpW = interpolateTabWidthAtX(localX, activeList);
    const minX = activeList[0].left;
    const maxX = activeList[activeList.length - 1].left + activeList[activeList.length - 1].width - interpW;
    const desiredX = rubberBandX(localX - grabFrac * interpW, minX, Math.max(minX, maxX));

    notchSpring.x.tgt = desiredX;
    notchSpring.w.tgt = interpW;
    if (prefersReducedMotion()) {
      notchSpring.x.cur = desiredX;
      notchSpring.w.cur = interpW;
      renderNotchSliderDom();
    } else {
      kickNotchSpring();
    }
  });

  notch.addEventListener("pointerup", (e) => {
    if (ptrId === e.pointerId) endNotchGlide(e.clientX);
  });
  notch.addEventListener("pointercancel", (e) => {
    if (ptrId === e.pointerId) endNotchGlide(e.clientX);
  });
  let lastWheel = 0;
  notch.addEventListener(
    "wheel",
    (e) => {
      const dominant = Math.abs(e.deltaX) > Math.abs(e.deltaY) ? e.deltaX : e.deltaY;
      if (Math.abs(dominant) < 4) return;
      e.preventDefault();
      const now = performance.now();
      if (now - lastWheel < 140) return;
      lastWheel = now;
      const curMode = store.S?.camera_mode === "photo" ? "photo" : "video";
      const nextMode = dominant > 0 ? "photo" : "video";
      if (nextMode !== curMode) switchAppMode(nextMode);
    },
    { passive: false }
  );
}

function initMaterialRipples() {
  document.addEventListener("pointerdown", (e) => {
    if (e.button !== 0 || prefersReducedMotion()) return;
    const host = e.target.closest?.(".btn:not(:disabled), .chip, .list-item, .cam-tool-btn:not(:disabled), .cselect-option, .drawer-header");
    if (!host) return;
    const rect = host.getBoundingClientRect();
    if (rect.width <= 0 || rect.height <= 0) return;
    const size = Math.max(rect.width, rect.height) * 2.1;
    const ripple = document.createElement("span");
    ripple.className = "m3-ripple";
    ripple.style.width = `${size.toFixed(0)}px`;
    ripple.style.height = `${size.toFixed(0)}px`;
    ripple.style.left = `${(e.clientX - rect.left - size / 2).toFixed(1)}px`;
    ripple.style.top = `${(e.clientY - rect.top - size / 2).toFixed(1)}px`;
    host.appendChild(ripple);
    const cleanup = () => ripple.remove();
    ripple.addEventListener("animationend", cleanup, { once: true });
    setTimeout(cleanup, 600);
  });
}



const spring = {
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
  mirrorOmega: 16.5,
  angleOmega: 16.5,
  initialized: false,
  rafId: 0,
  lastMs: 0,
};



function parseOrientationDeg(val) {
  const t = String(val || "").trim().toLowerCase().replace(/^flip/, "");
  const n = parseInt(t, 10);
  return Number.isFinite(n) && (n === 90 || n === 180 || n === 270) ? n : 0;
}

function parseAspectRatio(str) {
  const t = String(str || "").trim();
  if (!t || t === "sensor") return 4 / 3;
  const parts = t.split(":");
  if (parts.length === 2) {
    const a = parseFloat(parts[0]);
    const b = parseFloat(parts[1]);
    if (a > 0 && b > 0) return a / b;
  }
  const f = parseFloat(t);
  return Number.isFinite(f) && f > 0 ? f : 16 / 10;
}

function computeTargetAspect(s) {
  let ar = 16 / 9;
  if (s.camera_sizing_mode === "ar") {
    ar = parseAspectRatio(s.camera_ar);
  } else if (s.camera_sizing_mode === "size") {
    const m = /^(\d+)\s*[xX]\s*(\d+)$/.exec((s.camera_size || "").trim());
    if (m) ar = Math.max(0.2, parseInt(m[1], 10) / Math.max(1, parseInt(m[2], 10)));
    else ar = 1.6;
  }
  const cap = parseOrientationDeg(s.capture_orientation);
  const disp = parseOrientationDeg(s.display_orientation);
  const swap = ((cap === 90 || cap === 270) !== (disp === 90 || disp === 270));
  if (swap && ar > 1 && !(s.camera_ar || "").includes("9:16")) {
    ar = 1 / ar;
  }
  return Math.max(0.35, Math.min(2.8, ar));
}

function setSpringTargets(s) {
  const aspect = computeTargetAspect(s);
  const capDeg = parseOrientationDeg(s.capture_orientation);
  const dispDeg = parseOrientationDeg(s.display_orientation);
  const totalDeg = (capDeg + dispDeg) % 360;
  const is916 = s.camera_sizing_mode === "ar" && (s.camera_ar || "").includes("9:16");
  let rot = s.angle || 0;
  if (!(is916 && totalDeg === 90)) rot += totalDeg;
  const capFlip = (s.capture_orientation || "").startsWith("flip");
  const dispFlip = (s.display_orientation || "").startsWith("flip");
  const mirror = capFlip !== dispFlip ? -1 : 1;
  const frontScale = s.camera_facing === "front" ? 1.04 : 1.0;

  const cL = Math.max(0, s.live_crop_left || 0) / 1920;
  const cR = Math.max(0, s.live_crop_right || 0) / 1920;
  const cT = Math.max(0, s.live_crop_top || 0) / 1080;
  const cB = Math.max(0, s.live_crop_bottom || 0) / 1080;

  if (!spring.initialized) {
    spring.aspect.cur = spring.aspect.tgt = aspect;
    spring.zoom.cur = spring.zoom.tgt = Math.max(1, Math.min(3, s.live_zoom || 1));
    spring.mirror.cur = spring.mirror.tgt = mirror;
    spring.angle.cur = spring.angle.tgt = rot;
    spring.panX.cur = spring.panX.tgt = Math.max(-1, Math.min(1, s.live_pan_x || 0));
    spring.panY.cur = spring.panY.tgt = Math.max(-1, Math.min(1, s.live_pan_y || 0));
    spring.frontScale.cur = spring.frontScale.tgt = frontScale;
    spring.bri.cur = spring.bri.tgt = s.obs_color_brightness || 0;
    spring.con.cur = spring.con.tgt = s.obs_color_contrast || 0;
    spring.sat.cur = spring.sat.tgt = s.obs_color_saturation || 0;
    spring.cropL.cur = spring.cropL.tgt = Math.min(0.45, cL);
    spring.cropR.cur = spring.cropR.tgt = Math.min(0.45, cR);
    spring.cropT.cur = spring.cropT.tgt = Math.min(0.45, cT);
    spring.cropB.cur = spring.cropB.tgt = Math.min(0.45, cB);
    spring.initialized = true;
    renderPreviewDom();
    return;
  }

  spring.mirrorOmega = Math.abs(mirror - spring.mirror.tgt) > 0.5 ? 16.5 : 28;
  spring.angleOmega = Math.abs(rot - spring.angle.tgt) >= 10 ? 16.5 : 28;

  spring.aspect.tgt = aspect;
  spring.zoom.tgt = Math.max(1, Math.min(3, s.live_zoom || 1));
  spring.mirror.tgt = mirror;
  spring.angle.tgt = rot;
  spring.panX.tgt = Math.max(-1, Math.min(1, s.live_pan_x || 0));
  spring.panY.tgt = Math.max(-1, Math.min(1, s.live_pan_y || 0));
  spring.frontScale.tgt = frontScale;
  spring.bri.tgt = Math.max(-0.5, Math.min(0.5, s.obs_color_brightness || 0));
  spring.con.tgt = Math.max(-1, Math.min(1, s.obs_color_contrast || 0));
  spring.sat.tgt = Math.max(-1, Math.min(1, s.obs_color_saturation || 0));
  spring.cropL.tgt = Math.min(0.45, cL);
  spring.cropR.tgt = Math.min(0.45, cR);
  spring.cropT.tgt = Math.min(0.45, cT);
  spring.cropB.tgt = Math.min(0.45, cB);

  if (!spring.rafId) {
    spring.lastMs = performance.now();
    spring.rafId = requestAnimationFrame(tickSpringFrame);
  }
}

function tickSpringFrame(now) {
  const dt = Math.max(0.001, Math.min(0.033, (now - spring.lastMs) / 1000));
  spring.lastMs = now;
  let active = false;
  active |= stepSpring(spring.aspect, 22, dt, 0.0015);
  active |= stepSpring(spring.zoom, 28, dt, 0.002);
  active |= stepSpring(spring.mirror, spring.mirrorOmega, dt, 0.005);
  active |= stepSpring(spring.angle, spring.angleOmega, dt, 0.08);
  active |= stepSpring(spring.panX, 28, dt, 0.002);
  active |= stepSpring(spring.panY, 28, dt, 0.002);
  active |= stepSpring(spring.frontScale, 20, dt, 0.002);
  active |= stepSpring(spring.bri, 28, dt, 0.002);
  active |= stepSpring(spring.con, 28, dt, 0.002);
  active |= stepSpring(spring.sat, 28, dt, 0.002);
  active |= stepSpring(spring.cropL, 28, dt, 0.001);
  active |= stepSpring(spring.cropR, 28, dt, 0.001);
  active |= stepSpring(spring.cropT, 28, dt, 0.001);
  active |= stepSpring(spring.cropB, 28, dt, 0.001);

  renderPreviewDom();
  if (active) {
    spring.rafId = requestAnimationFrame(tickSpringFrame);
  } else {
    spring.rafId = 0;
  }
}

let vectorRasterKey = "";
let vectorRasterImgRef = null;
let vectorRasterImgSrc = "";
let previewRenderRafId = 0;
let previewRenderNeedsSyncGrade = false;

function schedulePreviewRender(syncGrade = false) {
  if (syncGrade) previewRenderNeedsSyncGrade = true;
  if (previewRenderRafId) return;
  previewRenderRafId = requestAnimationFrame(() => {
    previewRenderRafId = 0;
    const doSyncGrade = previewRenderNeedsSyncGrade;
    previewRenderNeedsSyncGrade = false;
    if (doSyncGrade) syncGradeUi({ skipGlRender: true });
    renderPreviewDom();
    if (
      doSyncGrade &&
      store.gradeLastPhotoFrame &&
      store.photoGradeRenderer &&
      store.photoStreamActive &&
      store.S?.camera_mode === "photo"
    ) {
      store.photoGradeRenderer.render(ensureGradeObj(), {
        forceRaw: Boolean(store.gradeHoldRaw && store.proGradeFloating),
        zebras: Boolean(store.photoZebrasEnabled && store.S?.camera_mode === "photo"),
        splitEnabled: false,
        splitX: 0.5,
      });
      if (store.proGradeOpen) {
        drawGradeHistogram($("photo-live-canvas"));
      }
    }
  });
}

function renderPreviewDom() {
  const tile = $("preview-tile");
  if (!tile || !store.S) return;
  const isMorphing = tile.classList.contains("is-morphing");
  const isPhotoStage = tile.parentElement?.id === "photo-viewfinder-stage";
  const stage = isPhotoStage ? $("photo-viewfinder-stage") : $("preview-stage");
  if (!stage) return;
  const isPhotoFill = !isMorphing && isPhotoStage && photoFitMode === "cover";
  tile.classList.toggle("photo-fullscreen-tile", isPhotoFill);
  let tw = 0;
  let th = 0;
  if (!isMorphing) {
    if (isPhotoFill) {
      tw = Math.max(120, stage.clientWidth);
      th = Math.max(100, stage.clientHeight);
    } else {
      const padX = isPhotoStage ? 48 : 28;
      const padY = isPhotoStage ? 210 : 72;
      const sw = Math.max(120, stage.clientWidth - padX);
      const sh = Math.max(100, stage.clientHeight - padY);
      const ar = spring.aspect.cur;
      let rawW = sw;
      let rawH = rawW / ar;
      if (rawH > sh) {
        rawH = sh;
        rawW = rawH * ar;
      }
      tw = Math.round(rawW);
      th = Math.round(rawH);
    }
    const wCss = `${tw}px`;
    const hCss = `${th}px`;
    if (tile.style.width !== wCss) tile.style.width = wCss;
    if (tile.style.height !== hCss) tile.style.height = hCss;
  } else {
    const morphRect = tile.getBoundingClientRect();
    tw = Math.max(120, morphRect.width);
    th = Math.max(100, morphRect.height);
  }

  tile.classList.toggle("tally-rec", Boolean(store.boot.is_recording || store.S.record_enabled));
  tile.classList.toggle("tally-mic", !store.boot.is_recording && !store.S.record_enabled && Boolean(store.S.audio_enabled));

  const scene = $("preview-scene");
  const sceneBg = previewCustomization.custom_preview_bg || "#4682b4";
  if (scene.style.backgroundColor !== sceneBg) scene.style.backgroundColor = sceneBg;
  let sceneFilter = "none";
  if (
    Math.abs(spring.bri.cur) > 0.002 ||
    Math.abs(spring.con.cur) > 0.002 ||
    Math.abs(spring.sat.cur) > 0.002
  ) {
    const cssBri = 1 + spring.bri.cur * 0.9;
    const cssCon = 1 + spring.con.cur * 0.9;
    const cssSat = Math.max(0, 1 + spring.sat.cur);
    sceneFilter = `brightness(${cssBri.toFixed(3)}) contrast(${cssCon.toFixed(3)}) saturate(${cssSat.toFixed(3)})`;
  }
  if (scene.style.filter !== sceneFilter) scene.style.filter = sceneFilter;

  const wrap = $("preview-chicken-wrap");
  const innerW = Math.max(20, tw);
  const innerH = Math.max(20, th);
  const px = spring.panX.cur * innerW * 0.36;
  const py = spring.panY.cur * innerH * 0.36;
  const sx = spring.zoom.cur * spring.mirror.cur * spring.frontScale.cur;
  const sy = spring.zoom.cur * spring.frontScale.cur;
  const wrapTransform = `translate3d(${px.toFixed(2)}px, ${py.toFixed(2)}px, 0) rotate(${spring.angle.cur.toFixed(2)}deg) scale(${sx.toFixed(3)}, ${sy.toFixed(3)})`;
  if (wrap.style.transform !== wrapTransform) wrap.style.transform = wrapTransform;

  const cropL = $("crop-mask-left");
  const cropLVal = `${(spring.cropL.cur * 100).toFixed(2)}%`;
  if (cropL.style.width !== cropLVal) cropL.style.width = cropLVal;
  cropL.classList.toggle("hidden", spring.cropL.cur <= 0.002);
  const cropR = $("crop-mask-right");
  const cropRVal = `${(spring.cropR.cur * 100).toFixed(2)}%`;
  if (cropR.style.width !== cropRVal) cropR.style.width = cropRVal;
  cropR.classList.toggle("hidden", spring.cropR.cur <= 0.002);
  const cropT = $("crop-mask-top");
  const cropTVal = `${(spring.cropT.cur * 100).toFixed(2)}%`;
  if (cropT.style.height !== cropTVal) cropT.style.height = cropTVal;
  cropT.classList.toggle("hidden", spring.cropT.cur <= 0.002);
  const cropB = $("crop-mask-bottom");
  const cropBVal = `${(spring.cropB.cur * 100).toFixed(2)}%`;
  if (cropB.style.height !== cropBVal) cropB.style.height = cropBVal;
  cropB.classList.toggle("hidden", spring.cropB.cur <= 0.002);

  $("preview-tilt-guide").classList.toggle("hidden", Math.abs(store.S.angle || 0) < 0.2);

  // HUD Pills
  const showRec = Boolean(store.boot.is_recording || store.S.record_enabled);
  $("hud-rec-pill").classList.toggle("hidden", !showRec);
  $("hud-rec-text").textContent = `REC ${(store.S.record_format || "mp4").toUpperCase()}`;

  let lensTxt = "REAR";
  if (store.S.camera_select_mode === "id" && (store.S.camera_id || "").trim()) {
    lensTxt = `ID ${store.S.camera_id.trim()}`;
  } else if (store.S.camera_facing === "front") {
    lensTxt = "FRONT";
  } else if (store.S.camera_facing === "external") {
    lensTxt = "USB CAM";
  }
  $("hud-lens-pill").textContent = lensTxt;

  const torchOn =
    store.S.camera_facing !== "front" &&
    (store.S.camera_torch_mode === "always" ||
      (store.S.camera_torch_mode === "recording" && (store.S.record_enabled || store.S.obs_start_recording)));
  $("hud-torch-pill").classList.toggle("hidden", !torchOn);

  const parts = [];
  const cap = parseOrientationDeg(store.S.capture_orientation);
  const disp = parseOrientationDeg(store.S.display_orientation);
  const tot = (cap + disp) % 360;
  if (tot !== 0) parts.push(`${tot}°`);
  const flipped = (store.S.capture_orientation || "").startsWith("flip") !== (store.S.display_orientation || "").startsWith("flip");
  if (flipped) parts.push("MIRROR");
  if (Math.abs(store.S.angle || 0) >= 0.2) parts.push(`${store.S.angle > 0 ? "+" : ""}${store.S.angle.toFixed(1)}°`);
  if (
    Math.abs(store.S.obs_color_brightness || 0) >= 0.02 ||
    Math.abs(store.S.obs_color_contrast || 0) >= 0.02 ||
    Math.abs(store.S.obs_color_saturation || 0) >= 0.02
  ) {
    parts.push("COLOR");
  }
  const xformEl = $("hud-xform-pill");
  xformEl.classList.toggle("hidden", parts.length === 0);
  if (parts.length) xformEl.textContent = parts.join(" · ");

  const fpsTxt = store.S.camera_fps > 0 ? `${store.S.camera_fps} FPS` : "AUTO FPS";
  let arTxt = "AUTO";
  if (store.S.camera_sizing_mode === "ar" && store.S.camera_ar.trim()) arTxt = store.S.camera_ar.trim();
  else if (store.S.camera_sizing_mode === "size" && store.S.camera_size.trim()) {
    const m = /^(\d+)x(\d+)$/i.exec(store.S.camera_size.trim());
    arTxt = m ? (parseInt(m[1], 10) >= 3800 ? "4K" : `${m[2]}p`) : store.S.camera_size.trim();
  }
  $("hud-spec-pill").textContent = innerW < 305 ? `${arTxt} · ${fpsTxt}` : `${arTxt} · ${fpsTxt} · ${store.S.video_bitrate_mbps}M`;

  $("hud-mic-dot").className = `dot ${store.S.audio_enabled ? "mint" : ""}`;
  $("hud-studio-label").textContent = innerW < 215 ? "Cam" : "Studio Cam";

  const modeChip = $("hud-mode-chip");
  modeChip.classList.toggle("hidden", innerW < 265);
  const isPhoto = (store.S.camera_mode || "video") === "photo" && !(store.boot.is_running && !store.boot.launched_without_obs);
  modeChip.textContent = store.boot.is_running ? (isPhoto ? "PHOTO CAM" : "LIVE") : isPhoto ? "PHOTO" : "PREVIEW";
  modeChip.className = `hud-subchip ${innerW < 265 ? "hidden " : ""}${store.boot.is_running ? "mode-live" : "mode-preview"}`;

  const zChip = $("hud-zoom-chip");
  zChip.textContent = `${spring.zoom.cur.toFixed(2)}×`;
  zChip.classList.toggle("zoom-active", spring.zoom.cur > 1.01);
  $("hud-ar-chip").textContent = arTxt;

  // Live Hybrid Pro Color Grading GPU canvas + live RAW bottom layer inside preview
  renderPreviewGradeCanvas(tw, th, px, py, sx, sy, spring.angle.cur);
  renderRawLayerCanvas(tw, th, px, py, sx, sy, spring.angle.cur);
}



function ensurePreviewGradeVectorImg() {
  const customImg = $("custom-mascot-img");
  if (customImg && !customImg.classList.contains("hidden") && customImg.complete && customImg.naturalWidth > 0) {
    return customImg;
  }
  if (gradeVectorImg && gradeVectorImg.complete && gradeVectorImg.naturalWidth > 0) {
    return gradeVectorImg;
  }
  if (!gradeVectorLoading) {
    const svgEl = $("chicken-svg");
    if (svgEl) {
      gradeVectorLoading = true;
      const xml = new XMLSerializer().serializeToString(svgEl);
      const blob = new Blob([xml], { type: "image/svg+xml;charset=utf-8" });
      const url = URL.createObjectURL(blob);
      const img = new Image();
      img.onload = () => {
        gradeVectorImg = img;
        gradeVectorLoading = false;
        URL.revokeObjectURL(url);
        renderPreviewDom();
      };
      img.onerror = () => {
        gradeVectorLoading = false;
        URL.revokeObjectURL(url);
      };
      img.src = url;
    }
  }
  return null;
}



function disposePreviewGradeRenderer() {
  vectorRasterKey = "";
  vectorRasterImgRef = null;
  vectorRasterImgSrc = "";
  if (store.previewGradeRenderer) {
    store.previewGradeRenderer.dispose();
    store.previewGradeRenderer = null;
  }
  const glCanvas = $("preview-grade-canvas");
  if (glCanvas) {
    glCanvas.width = 1;
    glCanvas.height = 1;
    glCanvas.style.clipPath = "";
    glCanvas.classList.add("hidden");
  }
}

function isLiveTiledCameraActive() {
  return Boolean((store.mirrorStreamActive || (store.photoStreamActive && store.liveTileHasVideoFrame)) && store.S?.camera_mode !== "photo");
}

function ensurePreviewGlReady(w, h) {
  const glCanvas = $("preview-grade-canvas");
  if (!glCanvas) return null;
  if (w > 0 && h > 0 && (glCanvas.width !== w || glCanvas.height !== h)) {
    glCanvas.width = w;
    glCanvas.height = h;
  }
  if (store.previewGradeRenderer?.isDisposed?.()) {
    store.previewGradeRenderer = null;
  }
  if (!store.previewGradeRenderer) {
    store.previewGradeRenderer = createWebGLGradeRenderer(glCanvas);
    if (store.previewGradeRenderer && store.gradeCustomLutRgb33) {
      store.previewGradeRenderer.setCustomLut(store.gradeCustomLutRgb33);
    }
  }
  return store.previewGradeRenderer;
}

function applyLiveTileTransform(el, includeMirror, cachedTw, cachedTh) {
  if (!el || !store.S) return;
  let tw = cachedTw;
  let th = cachedTh;
  if (!(tw > 0 && th > 0)) {
    const tile = $("preview-tile");
    tw = tile?.clientWidth || 320;
    th = tile?.clientHeight || 200;
  }
  const px = spring.panX.cur * tw * 0.36;
  const py = spring.panY.cur * th * 0.36;
  const mirrorSign = includeMirror && (store.S.capture_orientation || "").startsWith("flip") ? -1 : 1;
  const sx = spring.zoom.cur * mirrorSign;
  const sy = spring.zoom.cur;
  const nextTransform =
    Math.abs(px) > 0.2 || Math.abs(py) > 0.2 || Math.abs(sx - 1) > 0.002 || Math.abs(sy - 1) > 0.002
      ? `translate3d(${px.toFixed(2)}px, ${py.toFixed(2)}px, 0) scale(${sx.toFixed(3)}, ${sy.toFixed(3)})`
      : "";
  if (el.style.transform !== nextTransform) el.style.transform = nextTransform;
}

function renderLiveTileWithCurrentGrade(cachedTw, cachedTh) {
  if (document.hidden || !isLiveTiledCameraActive() || !store.S) return;
  const glCanvas = $("preview-grade-canvas");
  const rawCanvas = $("preview-live-raw-canvas");
  const vecWrap = $("preview-chicken-wrap");
  if (!glCanvas || !vecWrap) return;

  const g = ensureGradeObj();
  const in3dOptical = Boolean(is3dPhysicallyFanned() && store.S?.camera_mode !== "photo");
  const useMirrorFlip = Boolean(store.photoStreamActive && !store.mirrorStreamActive);
  let rendered = false;

  if (store.mirrorStreamActive && store.lastMirrorFrame) {
    const { w, h, rgba } = store.lastMirrorFrame;
    const renderer = ensurePreviewGlReady(w, h);
    if (renderer) {
      renderer.uploadRgbaPixels(w, h, rgba);
      renderer.render(g, {
        forceRaw: Boolean(store.gradeHoldRaw && store.proGradeFloating),
        zebras: false,
        splitEnabled: gradeSplitEnabled && store.proGradeOpen && !store.proGradeFloating && !in3dOptical,
        splitX: gradeSplitPos,
      });
      rendered = true;
    }
    if (rawCanvas && in3dOptical) {
      if (rawCanvas.width !== w || rawCanvas.height !== h) {
        rawCanvas.width = w;
        rawCanvas.height = h;
      }
      const rctx = rawCanvas.getContext("2d", { alpha: false });
      if (rctx) {
        rctx.putImageData(new ImageData(new Uint8ClampedArray(rgba.buffer, rgba.byteOffset, rgba.byteLength), w, h), 0, 0);
      }
    }
  } else if (store.photoStreamActive && store.liveTileHasVideoFrame && store.previewGradeRenderer) {
    store.previewGradeRenderer.render(g, {
      forceRaw: Boolean(store.gradeHoldRaw && store.proGradeFloating),
      zebras: false,
      splitEnabled: gradeSplitEnabled && store.proGradeOpen && !store.proGradeFloating && !in3dOptical,
      splitX: gradeSplitPos,
    });
    rendered = true;
  }

  vecWrap.classList.add("grade-hidden-vec");
  applyLiveTileTransform(glCanvas, useMirrorFlip, cachedTw, cachedTh);
  if (rawCanvas) {
    applyLiveTileTransform(rawCanvas, useMirrorFlip, cachedTw, cachedTh);
    rawCanvas.classList.toggle("hidden", !in3dOptical);
  }

  if (in3dOptical) {
    if (isGradeActive(g)) {
      glCanvas.classList.remove("hidden");
    } else {
      if (glCanvas.style.clipPath !== "") glCanvas.style.clipPath = "";
      glCanvas.classList.add("hidden");
    }
    sync3dOpticalClipAndMask();
  } else {
    if (glCanvas.style.clipPath !== "") glCanvas.style.clipPath = "";
    glCanvas.classList.remove("hidden");
    sync3dOpticalClipAndMask();
  }
  if (rendered && store.proGradeOpen) {
    drawGradeHistogram(glCanvas);
  }
}

function renderPreviewGradeCanvas(tw, th, px, py, sx, sy, angleDeg) {
  if (document.hidden) return;
  const glCanvas = $("preview-grade-canvas");
  const rawCanvas = $("preview-live-raw-canvas");
  const vecWrap = $("preview-chicken-wrap");
  if (!glCanvas || !vecWrap || !store.S) return;
  if (isLiveTiledCameraActive()) {
    renderLiveTileWithCurrentGrade(tw, th);
    return;
  }
  if (rawCanvas) {
    rawCanvas.classList.add("hidden");
    if (rawCanvas.style.transform !== "") rawCanvas.style.transform = "";
  }
  if (glCanvas.style.transform !== "") glCanvas.style.transform = "";
  const g = ensureGradeObj();
  const useGl = Boolean(g.pro_mode_enabled && (!g.bypass || gradeSplitEnabled || store.proGradeOpen));
  if (!useGl) {
    disposePreviewGradeRenderer();
    vecWrap.classList.remove("grade-hidden-vec");
    sync3dOpticalClipAndMask();
    return;
  }
  if (store.previewGradeRenderer?.isDisposed?.()) {
    store.previewGradeRenderer = null;
  }
  let rendererCreated = false;
  if (!store.previewGradeRenderer) {
    store.previewGradeRenderer = createWebGLGradeRenderer(glCanvas);
    rendererCreated = Boolean(store.previewGradeRenderer);
    if (store.previewGradeRenderer && store.gradeCustomLutRgb33) {
      store.previewGradeRenderer.setCustomLut(store.gradeCustomLutRgb33);
    }
  }
  if (!store.previewGradeRenderer) {
    if (glCanvas.style.clipPath !== "") glCanvas.style.clipPath = "";
    glCanvas.classList.add("hidden");
    vecWrap.classList.remove("grade-hidden-vec");
    sync3dOpticalClipAndMask();
    return;
  }
  const img = ensurePreviewGradeVectorImg();
  if (!img) {
    if (glCanvas.style.clipPath !== "") glCanvas.style.clipPath = "";
    glCanvas.classList.add("hidden");
    vecWrap.classList.remove("grade-hidden-vec");
    sync3dOpticalClipAndMask();
    return;
  }

  const dpr = Math.min(2, window.devicePixelRatio || 1);
  const rw = Math.max(64, Math.round(tw * dpr));
  const rh = Math.max(48, Math.round(th * dpr));
  let canvasResized = false;
  if (glCanvas.width !== rw || glCanvas.height !== rh) {
    glCanvas.width = rw;
    glCanvas.height = rh;
    canvasResized = true;
  }
  let offscreenResized = false;
  if (!gradeSourceOffscreen) {
    gradeSourceOffscreen = document.createElement("canvas");
    offscreenResized = true;
  }
  if (gradeSourceOffscreen.width !== rw || gradeSourceOffscreen.height !== rh) {
    gradeSourceOffscreen.width = rw;
    gradeSourceOffscreen.height = rh;
    offscreenResized = true;
  }

  const bg = previewCustomization.custom_preview_bg || "#4682b4";
  const isCustomVec = Boolean(previewCustomization.has_custom_preview && img === $("custom-mascot-img"));
  const imgSrc = img.currentSrc || img.src || "";
  const nextRasterKey = `${rw}|${rh}|${bg}|${isCustomVec ? 1 : 0}|${img.naturalWidth || 0}x${img.naturalHeight || 0}|${px.toFixed(1)}|${py.toFixed(1)}|${sx.toFixed(3)}|${sy.toFixed(3)}|${angleDeg.toFixed(2)}`;
  const needsRaster =
    rendererCreated ||
    canvasResized ||
    offscreenResized ||
    img !== vectorRasterImgRef ||
    imgSrc !== vectorRasterImgSrc ||
    nextRasterKey !== vectorRasterKey;

  if (needsRaster) {
    const sctx = gradeSourceOffscreen.getContext("2d", { alpha: false });
    if (!sctx) return;

    sctx.fillStyle = bg;
    sctx.fillRect(0, 0, rw, rh);

    sctx.save();
    if (isCustomVec) {
      sctx.translate(rw * 0.5 + px * dpr, rh * 0.5 + py * dpr);
      sctx.rotate((angleDeg * Math.PI) / 180);
      sctx.scale(sx, sy);
      const natW = img.naturalWidth || 512;
      const natH = img.naturalHeight || 512;
      const fitScale = Math.min((rw * 0.86) / natW, (rh * 0.86) / natH);
      const drawW = natW * fitScale;
      const drawH = natH * fitScale;
      sctx.drawImage(img, -drawW * 0.5, -drawH * 0.5, drawW, drawH);
    } else {
      sctx.translate(rw * 0.5 + px * dpr, rh + py * dpr);
      sctx.rotate((angleDeg * Math.PI) / 180);
      sctx.scale(sx, sy);
      const natW = img.naturalWidth || 540;
      const natH = img.naturalHeight || 600;
      const fitScale = Math.min(rw / natW, rh / natH);
      const drawW = natW * fitScale;
      const drawH = natH * fitScale;
      sctx.drawImage(img, -drawW * 0.5, -drawH, drawW, drawH);
    }
    sctx.restore();

    store.previewGradeRenderer.uploadFrame(gradeSourceOffscreen);
    vectorRasterKey = nextRasterKey;
    vectorRasterImgRef = img;
    vectorRasterImgSrc = imgSrc;
  }

  const in3dOptical = Boolean(is3dPhysicallyFanned() && store.S?.camera_mode !== "photo");
  store.previewGradeRenderer.render(g, {
    forceRaw: Boolean(store.gradeHoldRaw && store.proGradeFloating),
    zebras: Boolean(store.photoZebrasEnabled && store.S?.camera_mode === "photo"),
    splitEnabled: gradeSplitEnabled && store.proGradeOpen && !store.proGradeFloating && !in3dOptical,
    splitX: gradeSplitPos,
  });
  if (in3dOptical) {
    vecWrap.classList.remove("grade-hidden-vec");
    if (isGradeActive(g)) {
      glCanvas.classList.remove("hidden");
    } else {
      if (glCanvas.style.clipPath !== "") glCanvas.style.clipPath = "";
      glCanvas.classList.add("hidden");
    }
    sync3dOpticalClipAndMask();
  } else {
    if (glCanvas.style.clipPath !== "") glCanvas.style.clipPath = "";
    glCanvas.classList.remove("hidden");
    vecWrap.classList.add("grade-hidden-vec");
    sync3dOpticalClipAndMask();
  }
  if (store.proGradeOpen) {
    drawGradeHistogram(glCanvas);
  }
}

// Frame-locked non-linear spring state for the 3D optical layer stack
const stack3dSpring = {
  ty: { cur: 0, vel: 0, tgt: 0 },
  rx: { cur: 0, vel: 0, tgt: 0 },
  ry: { cur: 0, vel: 0, tgt: 0 },
  rz: { cur: 0, vel: 0, tgt: 0 },
  scale: { cur: 1, vel: 0, tgt: 1 },
  zTop: { cur: 0, vel: 0, tgt: 0 },
  zMid: { cur: 0, vel: 0, tgt: 0 },
  zBot: { cur: 0, vel: 0, tgt: 0 },
  fxOp: { cur: 0, vel: 0, tgt: 0 },
  backOp: { cur: 0, vel: 0, tgt: 0 },
  rafId: 0,
  lastMs: 0,
  scrubbing: false,
  active: false,
  targetVisible: false,
  tiltActive: false,
};

function is3dLayerVisible() {
  return Boolean(
    store.orbHolding ||
    grade3dInspect ||
    store.grade3dIntroActive ||
    store.layerPickerPinned ||
    ((store.orbHovered || stackHovered) && !store.orbIgnoreHoverUntilLeave)
  );
}

function is3dPhysicallyFanned() {
  return Boolean(
    stack3dSpring.active ||
    Math.abs(stack3dSpring.zTop.cur - stack3dSpring.zMid.cur) > 0.35 ||
    stack3dSpring.fxOp.cur > 0.01
  );
}

function sampleRoundedRectPoints(hw, hh, rad) {
  const r = Math.max(0, Math.min(rad, hw * 0.45, hh * 0.45));
  const corners = [
    { cx: hw - r, cy: -hh + r, a0: -Math.PI * 0.5, a1: 0 },
    { cx: hw - r, cy: hh - r, a0: 0, a1: Math.PI * 0.5 },
    { cx: -hw + r, cy: hh - r, a0: Math.PI * 0.5, a1: Math.PI },
    { cx: -hw + r, cy: -hh + r, a0: Math.PI, a1: Math.PI * 1.5 },
  ];
  const pts = [];
  for (const c of corners) {
    for (let i = 0; i < 4; i++) {
      const ang = c.a0 + ((c.a1 - c.a0) * i) / 3;
      pts.push([c.cx + Math.cos(ang) * r, c.cy + Math.sin(ang) * r]);
    }
  }
  return pts;
}

function compute3dOpticalMasks() {
  const stack = $("grade-3d-stack");
  const tile = $("preview-tile");
  if (!stack || !tile) return { gradeClip: "", overhangPoints: "" };
  const W = stack.offsetWidth;
  const H = stack.offsetHeight;
  const Win = tile.clientWidth;
  const Hin = tile.clientHeight;
  const zTop = stack3dSpring.zTop.cur;
  const zMid = stack3dSpring.zMid.cur;
  if (W < 10 || H < 10 || Win < 10 || Hin < 10 || Math.abs(zTop - zMid) < 0.05) {
    return { gradeClip: "", overhangPoints: "" };
  }
  if (typeof DOMMatrix === "undefined" || typeof DOMPoint === "undefined") {
    return { gradeClip: "", overhangPoints: "" };
  }

  const mStack = new DOMMatrix()
    .translate(0, stack3dSpring.ty.cur, 0)
    .rotateAxisAngle(1, 0, 0, stack3dSpring.rx.cur)
    .rotateAxisAngle(0, 1, 0, stack3dSpring.ry.cur)
    .rotateAxisAngle(0, 0, 1, stack3dSpring.rz.cur)
    .scale(stack3dSpring.scale.cur, stack3dSpring.scale.cur, 1);
  const cam = mStack.inverse().transformPoint(new DOMPoint(0, 0, 1120, 1));
  if (Math.abs(zTop - cam.z) < 1 || Math.abs(zMid - cam.z) < 1) {
    return { gradeClip: "", overhangPoints: "" };
  }

  // Project top glass tile perimeter onto preview plane (common area receives true graded output)
  const t = (zMid - cam.z) / (zTop - cam.z);
  const fxPts = sampleRoundedRectPoints(W * 0.5 - 1, H * 0.5 - 1, 11);
  const clipCoords = fxPts.map(([ex, ey]) => {
    const px = cam.x + t * (ex - cam.x);
    const py = cam.y + t * (ey - cam.y);
    const u = (px / Win + 0.5) * 100;
    const v = (py / Hin + 0.5) * 100;
    return `${u.toFixed(2)}% ${v.toFixed(2)}%`;
  });

  // Project preview tile perimeter onto top glass plane (SVG mask punches out common area so gel shows strictly in overhang)
  const tInv = (zTop - cam.z) / (zMid - cam.z);
  const mainPts = sampleRoundedRectPoints(W * 0.5, H * 0.5, 8);
  const maskCoords = mainPts.map(([mx, my]) => {
    const qx = cam.x + tInv * (mx - cam.x);
    const qy = cam.y + tInv * (my - cam.y);
    const u = (qx / W + 0.5) * 100;
    const v = (qy / H + 0.5) * 100;
    return `${u.toFixed(2)},${v.toFixed(2)}`;
  });

  return {
    gradeClip: `polygon(${clipCoords.join(", ")})`,
    overhangPoints: maskCoords.join(" "),
  };
}

function sync3dOpticalClipAndMask() {
  const glCanvas = $("preview-grade-canvas");
  const cutout = $("grade-overhang-cutout");
  const in3dOptical = Boolean(is3dPhysicallyFanned() && store.S?.camera_mode !== "photo");
  if (!in3dOptical) {
    if (glCanvas && glCanvas.style.clipPath) glCanvas.style.clipPath = "";
    if (cutout && cutout.getAttribute("points")) cutout.setAttribute("points", "");
    return;
  }
  const { gradeClip, overhangPoints } = compute3dOpticalMasks();
  const g = store.S ? ensureGradeObj() : DEFAULT_COLOR_GRADE;
  if (glCanvas) {
    if (isGradeActive(g) && gradeClip) {
      glCanvas.style.clipPath = gradeClip;
    } else {
      glCanvas.style.clipPath = "";
    }
  }
  if (cutout) {
    cutout.setAttribute("points", overhangPoints);
  }
}

function apply3dStackDom() {
  const stack = $("grade-3d-stack");
  const fxLayer = $("grade-layer-effects");
  const mainLayer = $("grade-layer-main");
  const backLayer = $("grade-layer-backdrop");
  if (!stack) return;
  if (!stack3dSpring.active) {
    stack.style.transform = "";
    if (fxLayer) {
      fxLayer.style.transform = "";
      fxLayer.style.opacity = "0";
    }
    if (mainLayer) mainLayer.style.transform = "";
    if (backLayer) {
      backLayer.style.transform = "";
      backLayer.style.opacity = "0";
    }
    sync3dOpticalClipAndMask();
    return;
  }
  stack.style.transform = `translate3d(0, ${stack3dSpring.ty.cur.toFixed(2)}px, 0) rotateX(${stack3dSpring.rx.cur.toFixed(2)}deg) rotateY(${stack3dSpring.ry.cur.toFixed(2)}deg) rotateZ(${stack3dSpring.rz.cur.toFixed(2)}deg) scale(${stack3dSpring.scale.cur.toFixed(4)})`;
  if (fxLayer) {
    fxLayer.style.transform = `translate3d(0, 0, ${stack3dSpring.zTop.cur.toFixed(2)}px)`;
    fxLayer.style.opacity = Math.max(0, Math.min(1, stack3dSpring.fxOp.cur)).toFixed(3);
  }
  if (mainLayer) {
    mainLayer.style.transform = `translate3d(0, 0, ${stack3dSpring.zMid.cur.toFixed(2)}px)`;
  }
  if (backLayer) {
    backLayer.style.transform = `translate3d(0, 0, ${stack3dSpring.zBot.cur.toFixed(2)}px)`;
    backLayer.style.opacity = Math.max(0, Math.min(1, stack3dSpring.backOp.cur)).toFixed(3);
  }
  sync3dOpticalClipAndMask();
}

function snapStack3dToTargets() {
  const keys = ["ty", "rx", "ry", "rz", "scale", "zTop", "zMid", "zBot", "fxOp", "backOp"];
  for (const k of keys) {
    stack3dSpring[k].cur = stack3dSpring[k].tgt;
    stack3dSpring[k].vel = 0;
  }
  stack3dSpring.active = stack3dSpring.targetVisible;
  apply3dStackDom();
}

function tick3dStackSpring(now) {
  const dt = Math.max(0.001, Math.min(0.025, (now - stack3dSpring.lastMs) / 1000));
  stack3dSpring.lastMs = now;
  const spatialSpec = stack3dSpring.scrubbing ? M3_SPRINGS.stack3dScrub : M3_SPRINGS.stack3dSpatial;
  const spatialKeys = ["ty", "rx", "ry", "rz", "scale", "zTop", "zMid", "zBot"];
  for (const k of spatialKeys) stepM3Spring(stack3dSpring[k], spatialSpec, dt);
  stepM3Spring(stack3dSpring.fxOp, M3_SPRINGS.stack3dEffects, dt);
  stepM3Spring(stack3dSpring.backOp, M3_SPRINGS.stack3dEffects, dt);

  stack3dSpring.active = true;
  apply3dStackDom();

  let settled = true;
  for (const k of spatialKeys) {
    const ax = stack3dSpring[k];
    const posTol = k === "scale" ? 0.002 : 0.08;
    const velTol = k === "scale" ? 0.02 : 0.45;
    if (Math.abs(ax.cur - ax.tgt) > posTol || Math.abs(ax.vel) > velTol) {
      settled = false;
      break;
    }
  }
  if (settled) {
    for (const k of ["fxOp", "backOp"]) {
      const ax = stack3dSpring[k];
      if (Math.abs(ax.cur - ax.tgt) > 0.006 || Math.abs(ax.vel) > 0.04) {
        settled = false;
        break;
      }
    }
  }

  if (settled) {
    stack3dSpring.rafId = 0;
    const wasActive = stack3dSpring.active;
    snapStack3dToTargets();
    if (wasActive && !stack3dSpring.targetVisible) {
      renderPreviewDom();
    }
  } else {
    stack3dSpring.rafId = requestAnimationFrame(tick3dStackSpring);
  }
}

function kick3dStackSpring() {
  if (prefersReducedMotion()) {
    if (stack3dSpring.rafId) {
      cancelAnimationFrame(stack3dSpring.rafId);
      stack3dSpring.rafId = 0;
    }
    snapStack3dToTargets();
    return;
  }
  stack3dSpring.active = true;
  if (!stack3dSpring.rafId) {
    stack3dSpring.lastMs = performance.now();
    stack3dSpring.rafId = requestAnimationFrame(tick3dStackSpring);
  }
}

function setStack3dBaseTargets(isCamActive) {
  if (!stack3dSpring.targetVisible) {
    stack3dSpring.ty.tgt = 0;
    stack3dSpring.rx.tgt = 0;
    stack3dSpring.ry.tgt = 0;
    stack3dSpring.rz.tgt = 0;
    stack3dSpring.scale.tgt = 1;
    stack3dSpring.zTop.tgt = 0;
    stack3dSpring.zMid.tgt = 0;
    stack3dSpring.zBot.tgt = 0;
    stack3dSpring.fxOp.tgt = 0;
    stack3dSpring.backOp.tgt = 0;
  } else if (!stack3dSpring.tiltActive) {
    stack3dSpring.ty.tgt = -4;
    stack3dSpring.rx.tgt = 48;
    stack3dSpring.ry.tgt = 0;
    stack3dSpring.rz.tgt = 30;
    stack3dSpring.scale.tgt = isCamActive ? 0.60 : 0.65;
    stack3dSpring.zTop.tgt = isCamActive ? 46 : 38;
    stack3dSpring.zMid.tgt = isCamActive ? 0 : -18;
    stack3dSpring.zBot.tgt = -46;
    stack3dSpring.fxOp.tgt = 1;
    stack3dSpring.backOp.tgt = isCamActive ? 1 : 0;
  }
}

function reset3dMouseTiltVars() {
  const stack = $("grade-3d-stack");
  if (!stack) return;
  stack3dSpring.scrubbing = false;
  stack3dSpring.tiltActive = false;
  const isCamActive = Boolean(store.boot?.is_running || stack.classList.contains("cam-active"));
  setStack3dBaseTargets(isCamActive);
  if (stack3dSpring.targetVisible || stack3dSpring.active) {
    kick3dStackSpring();
  }
}

// Unified mouse-reactive isometric 3D tilt (normal for hover/3D-stack/preview, intense for hold)
function apply3dMouseTilt(nx, ny, intense = false) {
  const stack = $("grade-3d-stack");
  if (!stack || prefersReducedMotion()) return;
  const cx = Math.max(-1.25, Math.min(1.25, nx));
  const cy = Math.max(-1.25, Math.min(1.25, ny));
  const dist = Math.min(1.4, Math.hypot(cx, cy));
  const isCamActive = Boolean(store.boot?.is_running || stack.classList.contains("cam-active"));

  const rx = intense
    ? Math.max(28, Math.min(66, 50 - cy * 15))
    : Math.max(36, Math.min(58, 48 - cy * 8));
  const ry = intense ? cx * 16 : cx * 7;
  const rz = intense ? 30 + cx * 14 : 30 + cx * 8;
  const baseScale = intense ? (isCamActive ? 0.56 : 0.60) : (isCamActive ? 0.60 : 0.65);
  const scale = Math.max(0.50, baseScale - (intense ? dist * 0.025 : 0));
  const ty = intense ? -6 + cy * 4 : -4 + cy * 2;

  const zTop = intense
    ? Math.round((isCamActive ? 74 : 68) + dist * 12)
    : Math.round((isCamActive ? 46 : 38) + dist * 5);
  const zMid = isCamActive
    ? 0
    : intense
    ? -Math.round(32 + dist * 6)
    : -Math.round(18 + dist * 3);
  const zBot = intense
    ? -Math.round(74 + dist * 12)
    : -Math.round(46 + dist * 5);

  stack3dSpring.scrubbing = true;
  stack3dSpring.tiltActive = true;
  stack3dSpring.targetVisible = true;
  stack3dSpring.ty.tgt = ty;
  stack3dSpring.rx.tgt = rx;
  stack3dSpring.ry.tgt = ry;
  stack3dSpring.rz.tgt = rz;
  stack3dSpring.scale.tgt = scale;
  stack3dSpring.zTop.tgt = zTop;
  stack3dSpring.zMid.tgt = zMid;
  stack3dSpring.zBot.tgt = zBot;
  stack3dSpring.fxOp.tgt = 1;
  stack3dSpring.backOp.tgt = isCamActive ? 1 : 0;
  kick3dStackSpring();
}

function apply3dMouseFromClient(clientX, clientY, intense = false) {
  const stageEl = $("preview-stage");
  if (!stageEl) return;
  const r = stageEl.getBoundingClientRect();
  const nx = ((clientX - r.left) / Math.max(1, r.width) - 0.5) * 2;
  const ny = ((clientY - r.top) / Math.max(1, r.height) - 0.5) * 2;
  apply3dMouseTilt(nx, ny, intense);
}

function applyOrbHoldMotion(clientX, clientY) {
  if (!store.orbHolding) return;
  const dx = (clientX - orbHoldOrigin.x) / 56;
  const dy = (clientY - orbHoldOrigin.y) / 56;
  apply3dMouseTilt(dx, dy, true);
}

function syncOrbModeUi() {
  const orb = $("btn-grade-orb");
  const orbLbl = $("grade-orb-label");
  const tray = $("layer-picker-tray");
  const tb = $("grade-preview-toolbar");
  const btnBase = $("btn-pick-layer-base");
  const btnGrade = $("btn-pick-layer-grade");
  const btnPrev = $("btn-pick-layer-preview");
  const g = store.S ? ensureGradeObj() : DEFAULT_COLOR_GRADE;
  const active = isGradeActive(g);
  const presetKey = (g.lut_preset || "none").toLowerCase();

  if (orb) {
    let mode = "layers";
    if (previewEditorOpen) mode = "preview";
    else if (store.proGradeOpen) mode = "wheel";
    orb.dataset.orbMode = mode;
    const expanded = Boolean(store.proGradeOpen || previewEditorOpen);
    orb.classList.toggle("expanded", expanded);
    orb.setAttribute("aria-expanded", expanded || store.layerPickerPinned ? "true" : "false");
  }
  if (orbLbl) {
    if (previewEditorOpen) {
      orbLbl.textContent = "Preview";
    } else if (store.proGradeOpen) {
      orbLbl.textContent =
        active && presetKey !== "none"
          ? LUT_PRESET_LABELS[presetKey] || g.custom_lut_name || "Color Grade"
          : "Color Grade";
    } else {
      orbLbl.textContent = "Layers";
    }
  }
  const showProSwitcher = Boolean(store.proGradeOpen && store.layerPickerPinned && !store.orbHolding);
  const switcherSwapped = showProSwitcher !== prevProSwitcherVisible;
  prevProSwitcherVisible = showProSwitcher;
  if (tb) {
    tb.classList.toggle("hidden", !store.proGradeOpen || showProSwitcher);
  }
  if (btnBase) {
    const showBase = Boolean(store.proGradeOpen || previewEditorOpen);
    btnBase.classList.toggle("hidden", !showBase);
    const baseSpan = btnBase.querySelector("span");
    if (baseSpan) {
      baseSpan.textContent =
        store.proGradeOpen && proGradeReturnMode === "photo" ? "Back to Photos" : "Base Tabs";
    }
  }
  if (btnGrade) {
    btnGrade.classList.toggle("hidden", store.proGradeOpen);
  }
  if (btnPrev) {
    btnPrev.classList.toggle("hidden", previewEditorOpen);
  }
  if (tray) {
    tray.classList.toggle("pro-swap", Boolean(store.proGradeOpen));
    const showTray = Boolean(
      !store.orbHolding &&
        (showProSwitcher ||
          previewEditorOpen ||
          (!store.proGradeOpen &&
            (store.layerPickerPinned || ((store.orbHovered || stackHovered) && !store.orbIgnoreHoverUntilLeave))))
    );
    tray.classList.toggle("open", showTray);
    if (store.proGradeOpen && switcherSwapped) {
      const revealedBar = showProSwitcher ? tray : tb;
      if (revealedBar && !revealedBar.classList.contains("hidden")) {
        animateReveal(revealedBar, "translate3d(-6px, 0, 0) scale(0.96)", 220);
      }
    }
  }
}

function update3dStackVisuals() {
  const stack = $("grade-3d-stack");
  if (!stack) return;
  const reduced = prefersReducedMotion();
  const isCamActive = Boolean(store.boot?.is_running || stack.dataset.simCam === "1");
  stack.classList.toggle("cam-active", isCamActive);
  const mainTag = $("grade-layer-main-tag");
  if (mainTag) {
    mainTag.textContent = isCamActive ? "LIVE CAMERA" : "PREVIEW";
  }

  const isDeep = !reduced && store.orbHolding;
  const isFanned =
    !reduced &&
    !isDeep &&
    (grade3dInspect ||
      store.grade3dIntroActive ||
      store.layerPickerPinned ||
      ((store.orbHovered || stackHovered) && !store.orbIgnoreHoverUntilLeave));

  const was3d =
    stack.classList.contains("is-3d-deep") || stack.classList.contains("is-3d-fanned");
  stack.classList.toggle("is-3d-deep", isDeep);
  stack.classList.toggle("is-3d-fanned", isFanned);

  stack3dSpring.targetVisible = isDeep || isFanned;
  if (!stack3dSpring.targetVisible) {
    stack3dSpring.scrubbing = false;
    stack3dSpring.tiltActive = false;
  } else if (isFanned && !store.orbHolding && !stack3dSpring.tiltActive) {
    stack3dSpring.scrubbing = false;
  }
  setStack3dBaseTargets(isCamActive);
  if (stack3dSpring.targetVisible || was3d || stack3dSpring.active) {
    kick3dStackSpring();
  }
  syncOrbModeUi();
  if (isDeep || isFanned || was3d) {
    renderPreviewDom();
  }
}

function renderRawLayerCanvas(tw, th, px, py, sx, sy, angleDeg) {
  const stack = $("grade-3d-stack");
  const isCamActive = Boolean(store.boot?.is_running || stack?.dataset?.simCam === "1");
  if (!is3dLayerVisible() || !isCamActive) return;
  const rawCanvas = $("grade-backdrop-preview-canvas");
  if (!rawCanvas) return;
  const img = ensurePreviewGradeVectorImg();
  if (!img) return;
  const dpr = Math.min(2, window.devicePixelRatio || 1);
  const rw = Math.max(64, Math.round(tw * dpr));
  const rh = Math.max(48, Math.round(th * dpr));
  if (rawCanvas.width !== rw || rawCanvas.height !== rh) {
    rawCanvas.width = rw;
    rawCanvas.height = rh;
  }
  const ctx = rawCanvas.getContext("2d", { alpha: false });
  if (!ctx) return;
  ctx.fillStyle = previewCustomization.custom_preview_bg || "#4682b4";
  ctx.fillRect(0, 0, rw, rh);
  ctx.save();
  const isCustomVec = Boolean(previewCustomization.has_custom_preview && img === $("custom-mascot-img"));
  if (isCustomVec) {
    ctx.translate(rw * 0.5 + px * dpr, rh * 0.5 + py * dpr);
    ctx.rotate((angleDeg * Math.PI) / 180);
    ctx.scale(sx, sy);
    const natW = img.naturalWidth || 512;
    const natH = img.naturalHeight || 512;
    const fitScale = Math.min((rw * 0.86) / natW, (rh * 0.86) / natH);
    const drawW = natW * fitScale;
    const drawH = natH * fitScale;
    ctx.drawImage(img, -drawW * 0.5, -drawH * 0.5, drawW, drawH);
  } else {
    ctx.translate(rw * 0.5 + px * dpr, rh + py * dpr);
    ctx.rotate((angleDeg * Math.PI) / 180);
    ctx.scale(sx, sy);
    const natW = img.naturalWidth || 540;
    const natH = img.naturalHeight || 600;
    const fitScale = Math.min(rw / natW, rh / natH);
    const drawW = natW * fitScale;
    const drawH = natH * fitScale;
    ctx.drawImage(img, -drawW * 0.5, -drawH, drawW, drawH);
  }
  ctx.restore();
}



function updateGradeColorMatchSwatches(g) {
  const stage = $("preview-stage");
  if (!stage) return;
  const toCss = (c, alpha = 1) => {
    const r = Math.round(Math.max(0, Math.min(1, c[0])) * 255);
    const gr = Math.round(Math.max(0, Math.min(1, c[1])) * 255);
    const b = Math.round(Math.max(0, Math.min(1, c[2])) * 255);
    return alpha >= 0.999 ? `rgb(${r}, ${gr}, ${b})` : `rgba(${r}, ${gr}, ${b}, ${alpha})`;
  };
  const boostChroma = (c, mult) => {
    const l = 0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2];
    return [
      Math.max(0.08, Math.min(1, l + (c[0] - l) * mult)),
      Math.max(0.08, Math.min(1, l + (c[1] - l) * mult)),
      Math.max(0.08, Math.min(1, l + (c[2] - l) * mult)),
    ];
  };

  let sA;
  let sB;
  let sC;
  if (!g || !g.pro_mode_enabled || isGradeNeutral(g)) {
    sA = [1.0, 0.52, 0.27];
    sB = [1.0, 0.66, 0.36];
    sC = [0.76, 0.44, 0.96];
  } else if ((g.lut_preset || "").toLowerCase() === "bw-silver" && (g.lut_intensity ?? 1) > 0.55) {
    sA = [0.88, 0.90, 0.94];
    sB = [0.58, 0.60, 0.65];
    sC = [0.28, 0.30, 0.34];
  } else {
    const preset = (g.lut_preset || "none").toLowerCase();
    const baseA = preset === "teal-orange" ? [0.95, 0.58, 0.26] : [0.86, 0.56, 0.34];
    const baseB = [0.56, 0.54, 0.54];
    const baseC = preset === "teal-orange" ? [0.16, 0.62, 0.72] : [0.28, 0.52, 0.80];
    sA = boostChroma(evaluateGradeRgbJs(baseA, g, store.gradeCustomLutRgb33), 1.32);
    sB = boostChroma(evaluateGradeRgbJs(baseB, g, store.gradeCustomLutRgb33), 1.45);
    sC = boostChroma(evaluateGradeRgbJs(baseC, g, store.gradeCustomLutRgb33), 1.32);
  }

  const cssA = toCss(sA, 0.92);
  const cssB = toCss(sB, 0.86);
  const cssC = toCss(sC, 0.92);
  const glow = toCss(sA, 0.56);
  stage.style.setProperty("--grade-swatch-a", cssA);
  stage.style.setProperty("--grade-swatch-b", cssB);
  stage.style.setProperty("--grade-swatch-c", cssC);
  stage.style.setProperty("--grade-glow", glow);

  const active = isGradeActive(g);
  const fxTile = $("grade-layer-effects");
  if (fxTile) fxTile.dataset.gradeActive = active ? "1" : "0";
  const stopA = $("grade-gel-stop-a");
  const stopB = $("grade-gel-stop-b");
  const stopC = $("grade-gel-stop-c");
  if (stopA && stopB && stopC) {
    if (active) {
      stopA.setAttribute("stop-color", toCss(sA, 1));
      stopA.setAttribute("stop-opacity", "0.34");
      stopB.setAttribute("stop-color", toCss(sB, 1));
      stopB.setAttribute("stop-opacity", "0.22");
      stopC.setAttribute("stop-color", toCss(sC, 1));
      stopC.setAttribute("stop-opacity", "0.30");
    } else {
      stopA.setAttribute("stop-color", "#ffffff");
      stopA.setAttribute("stop-opacity", "0.18");
      stopB.setAttribute("stop-color", "#dce4f2");
      stopB.setAttribute("stop-opacity", "0.09");
      stopC.setAttribute("stop-color", "#ffffff");
      stopC.setAttribute("stop-opacity", "0.14");
    }
  }

  const miniOrb = $("cam-open-grade-btn");
  if (miniOrb) {
    miniOrb.style.setProperty("--grade-swatch-a", toCss(sA, 1));
    miniOrb.style.setProperty("--grade-swatch-b", toCss(sB, 1));
  }
}


function setPreviewEditorOpen(open) {
  const next = Boolean(open);
  if (previewEditorOpen === next) return;
  if (next && store.proGradeOpen) {
    setProGradeOpen(false, null, true);
  }
  previewEditorOpen = next;
  store.layerPickerPinned = false;
  const previewPanel = $("panel-preview-editor");

  if (previewEditorOpen) {
    if (store.S?.camera_mode === "photo") {
      store.S.camera_mode = "video";
      commitSettings(false);
    }
    TAB_KEYS.forEach((k) => $(`panel-${k}`)?.classList.add("hidden"));
    $("panel-pro-grade")?.classList.add("hidden");
    previewPanel?.classList.remove("hidden");
    animateReveal(previewPanel, "translate3d(20px, 0, 0) scale(0.988)", 360);
    animateCardCascade(previewPanel);
    $("right-col").scrollTop = 0;
    syncPreviewEditorUi();
  } else {
    previewPanel?.classList.add("hidden");
    if (!store.proGradeOpen) {
      const basePanel = $(`panel-${store.activeTab}`);
      basePanel?.classList.remove("hidden");
      animateReveal(basePanel, "translate3d(-14px, 0, 0) scale(0.992)", 320);
    }
  }
  update3dStackVisuals();
  requestAnimationFrame(() => {
    renderPreviewDom();
    scheduleStageRectSync();
  });
}

function endGradeScrubSolo() {
  if (activeScrubTarget) {
    activeScrubTarget.classList.remove("scrub-active");
    activeScrubTarget = null;
  }
  document.querySelectorAll(".scrub-active").forEach((el) => el.classList.remove("scrub-active"));
  document.querySelectorAll(".scrub-active-card").forEach((el) => el.classList.remove("scrub-active-card"));
  $("photo-grade-floating-host")?.classList.remove("is-scrubbing");
  $("panel-pro-grade")?.classList.remove("is-scrubbing");
  $("photo-app-shell")?.classList.remove("grade-scrubbing");
}

let hideTooltipFn = () => {};

function initStudioTooltips() {
  const tipEl = $("studio-tooltip");
  if (!tipEl) return;
  let activeTarget = null;
  let showTimer = null;
  let hideTimer = null;
  let lastHideMs = 0;

  const extractTipText = (el) => {
    if (!el) return "";
    if (el.hasAttribute("title")) {
      const raw = (el.getAttribute("title") || "").trim();
      if (raw) el.dataset.tip = raw;
      el.removeAttribute("title");
    }
    return (el.dataset.tip || "").trim();
  };

  const positionTip = (target, text) => {
    tipEl.textContent = text;
    tipEl.classList.remove("hidden", "visible", "placement-top", "placement-bottom");
    const tr = target.getBoundingClientRect();
    const tipRect = tipEl.getBoundingClientRect();
    const pad = 10;
    const gap = 9;
    const fitsBelow = tr.bottom + gap + tipRect.height <= window.innerHeight - pad;
    const placeTop = !fitsBelow && tr.top - gap - tipRect.height >= pad;
    const top = placeTop
      ? Math.max(pad, tr.top - tipRect.height - gap)
      : Math.min(window.innerHeight - tipRect.height - pad, tr.bottom + gap);
    const rawLeft = tr.left + tr.width * 0.5 - tipRect.width * 0.5;
    const left = Math.max(pad, Math.min(window.innerWidth - tipRect.width - pad, rawLeft));
    const arrowX = Math.max(12, Math.min(tipRect.width - 12, tr.left + tr.width * 0.5 - left));
    tipEl.style.left = `${Math.round(left)}px`;
    tipEl.style.top = `${Math.round(top)}px`;
    tipEl.style.setProperty("--tip-arrow-x", `${Math.round(arrowX)}px`);
    tipEl.classList.add(placeTop ? "placement-top" : "placement-bottom");
    requestAnimationFrame(() => {
      if (activeTarget === target) {
        tipEl.classList.add("visible");
      }
    });
  };

  const hideStudioTooltip = (immediate = false) => {
    clearTimeout(showTimer);
    showTimer = null;
    clearTimeout(hideTimer);
    hideTimer = null;
    if (activeTarget) lastHideMs = performance.now();
    activeTarget = null;
    tipEl.classList.remove("visible");
    if (immediate || prefersReducedMotion()) {
      tipEl.classList.add("hidden");
    } else {
      hideTimer = setTimeout(() => {
        if (!activeTarget) tipEl.classList.add("hidden");
      }, 180);
    }
  };
  hideTooltipFn = hideStudioTooltip;

  document.addEventListener("pointerover", (e) => {
    if ($("photo-app-shell")?.classList.contains("grade-scrubbing")) {
      hideStudioTooltip(true);
      return;
    }
    const target = e.target?.closest?.("[data-tip], [title]");
    if (!target) return;
    if (target === activeTarget) return;
    const text = extractTipText(target);
    if (!text) return;
    clearTimeout(showTimer);
    clearTimeout(hideTimer);
    activeTarget = target;
    const delay = performance.now() - lastHideMs < 350 ? 70 : 260;
    showTimer = setTimeout(() => {
      if (activeTarget === target && !$("photo-app-shell")?.classList.contains("grade-scrubbing")) {
        positionTip(target, text);
      }
    }, delay);
  });

  document.addEventListener("pointerout", (e) => {
    if (!activeTarget) return;
    if (!e.relatedTarget || !activeTarget.contains(e.relatedTarget)) {
      hideStudioTooltip(false);
    }
  });

  document.addEventListener("pointerdown", () => hideStudioTooltip(true), true);
  document.addEventListener("wheel", () => hideStudioTooltip(true), { passive: true });
  window.addEventListener("blur", () => hideStudioTooltip(true));
}

function beginGradeScrubSolo(targetEl) {
  if (!store.proGradeFloating || !store.proGradeOpen || !targetEl) return;
  hideTooltipFn(true);
  endGradeScrubSolo();
  activeScrubTarget = targetEl;
  targetEl.classList.add("scrub-active");
  targetEl.closest(".glass-card")?.classList.add("scrub-active-card");
  $("photo-grade-floating-host")?.classList.add("is-scrubbing");
  $("panel-pro-grade")?.classList.add("is-scrubbing");
  $("photo-app-shell")?.classList.add("grade-scrubbing");
}

window.addEventListener("pointerup", endGradeScrubSolo);
window.addEventListener("pointercancel", endGradeScrubSolo);
window.addEventListener("blur", endGradeScrubSolo);

function setProGradeOpen(open, returnMode = null, immediate = false) {
  const next = Boolean(open);
  const wantFloating = next && (returnMode === "photo" || store.S?.camera_mode === "photo");
  if (next && returnMode) {
    proGradeReturnMode = returnMode;
  }
  if (store.proGradeOpen === next && (!next || store.proGradeFloating === wantFloating)) return;
  if (next && previewEditorOpen) {
    previewEditorOpen = false;
    $("panel-preview-editor")?.classList.add("hidden");
  }

  if (photoGradeCloseAnim) {
    photoGradeCloseAnim.cancel();
    photoGradeCloseAnim = null;
  }

  const mainEl = $("studio-main");
  const rightCol = $("right-col");
  const proPanel = $("panel-pro-grade");
  const photoHost = $("photo-grade-floating-host");
  const photoShell = $("photo-app-shell");
  const miniOrb = $("cam-open-grade-btn");

  const restorePanelToRightCol = () => {
    if (!proPanel || !rightCol || proPanel.parentElement === rightCol) return;
    const previewPanel = $("panel-preview-editor");
    if (previewPanel && previewPanel.parentElement === rightCol) {
      rightCol.insertBefore(proPanel, previewPanel);
    } else {
      rightCol.appendChild(proPanel);
    }
  };

  const finalizeFloatingClose = () => {
    photoGradeCloseAnim = null;
    photoHost?.classList.add("hidden");
    photoShell?.classList.remove("photo-grade-open");
    miniOrb?.classList.remove("active");
    proPanel?.classList.remove("floating-photo-grade");
    proPanel?.classList.add("hidden");
    restorePanelToRightCol();
  };

  if (next && wantFloating) {
    store.proGradeOpen = true;
    store.proGradeFloating = true;
    proGradeReturnMode = "photo";
    store.orbPrimaryLayer = "grade";
    store.layerPickerPinned = false;
    grade3dInspect = false;
    store.grade3dIntroActive = false;
    store.orbHolding = false;
    clearTimeout(grade3dFanTimer);

    setPhotoGalleryOpen(false, true);
    mainEl?.classList.remove("pro-grade-open");
    if (photoHost && proPanel) {
      if (proPanel.parentElement !== photoHost) {
        photoHost.appendChild(proPanel);
      }
      proPanel.classList.add("floating-photo-grade");
      proPanel.classList.remove("hidden");
      photoHost.classList.remove("hidden");
      photoHost.scrollTop = 0;
      if (!prefersReducedMotion()) {
        photoHost.getAnimations?.().forEach((a) => a.cancel());
        photoHost.animate(
          [
            { opacity: 0, transform: "translate3d(0, -16px, 0) scale(0.92)" },
            { opacity: 1, transform: "translate3d(0, 0, 0) scale(1)" },
          ],
          { duration: 420, easing: "cubic-bezier(0.22, 1, 0.36, 1)" }
        );
      }
    }
    photoShell?.classList.add("photo-grade-open");
    miniOrb?.classList.add("active");
    gradeLastHistMs = 0;
  } else if (next) {
    endGradeScrubSolo();
    const wasFloating = store.proGradeFloating;
    store.proGradeOpen = true;
    store.proGradeFloating = false;
    store.orbPrimaryLayer = "grade";
    store.layerPickerPinned = false;

    if (wasFloating) {
      photoHost?.classList.add("hidden");
      photoShell?.classList.remove("photo-grade-open");
      miniOrb?.classList.remove("active");
      proPanel?.classList.remove("floating-photo-grade");
      restorePanelToRightCol();
    }
    if (store.S?.camera_mode === "photo") {
      store.S.camera_mode = "video";
      commitSettings(false);
    }
    mainEl?.classList.add("pro-grade-open");
    TAB_KEYS.forEach((k) => $(`panel-${k}`)?.classList.add("hidden"));
    proPanel?.classList.remove("hidden");
    animateReveal(proPanel, "translate3d(20px, 0, 0) scale(0.988)", 380);
    animateCardCascade(proPanel);
    if (rightCol) rightCol.scrollTop = 0;

    // Brief 3D stack showcase on enter -> settles flat to 2D for grading
    clearTimeout(grade3dFanTimer);
    if (!prefersReducedMotion()) {
      store.grade3dIntroActive = true;
      update3dStackVisuals();
      grade3dFanTimer = setTimeout(() => {
        store.grade3dIntroActive = false;
        update3dStackVisuals();
      }, 950);
    }
    gradeLastHistMs = 0;
  } else {
    endGradeScrubSolo();
    const wasFloating = store.proGradeFloating;
    store.proGradeOpen = false;
    store.proGradeFloating = false;
    grade3dInspect = false;
    store.grade3dIntroActive = false;
    store.orbHolding = false;
    clearTimeout(grade3dFanTimer);

    if (wasFloating) {
      if (store.orbPrimaryLayer === "grade") {
        store.orbPrimaryLayer = "layers";
      }
      proGradeReturnMode = "video";
      if (!immediate && photoHost && !prefersReducedMotion()) {
        photoHost.getAnimations?.().forEach((a) => a.cancel());
        const anim = photoHost.animate(
          [
            { opacity: 1, transform: "translate3d(0, 0, 0) scale(1)" },
            { opacity: 0, transform: "translate3d(0, -14px, 0) scale(0.93)" },
          ],
          { duration: 280, easing: "cubic-bezier(0.4, 0, 0.2, 1)" }
        );
        photoGradeCloseAnim = anim;
        anim.onfinish = () => {
          if (photoGradeCloseAnim === anim) finalizeFloatingClose();
        };
        anim.oncancel = () => {
          if (photoGradeCloseAnim === anim) photoGradeCloseAnim = null;
        };
      } else {
        finalizeFloatingClose();
      }
    } else {
      mainEl?.classList.remove("pro-grade-open");
      update3dStackVisuals();
      proPanel?.classList.add("hidden");
      if (!previewEditorOpen) {
        const basePanel = $(`panel-${store.activeTab}`);
        basePanel?.classList.remove("hidden");
        animateReveal(basePanel, "translate3d(-14px, 0, 0) scale(0.992)", 320);
      }
      if (proGradeReturnMode === "photo") {
        proGradeReturnMode = "video";
        switchAppMode("photo", { immediateOnRelease: true });
      }
    }
  }

  syncGradeUi();
  syncOrbModeUi();
  requestAnimationFrame(() => {
    renderPreviewDom();
    scheduleStageRectSync();
  });
}

async function renderPreviewIconPngDataUrl() {
  const bg = previewCustomization.custom_preview_bg || "#4682b4";
  let srcUrl = "";
  let isCustom = false;
  if (previewCustomization.has_custom_preview && previewCustomization.custom_preview_data_url) {
    srcUrl = previewCustomization.custom_preview_data_url;
    isCustom = true;
  } else {
    const svgEl = $("chicken-svg");
    if (!svgEl) return null;
    const xml = new XMLSerializer().serializeToString(svgEl);
    srcUrl = `data:image/svg+xml;charset=utf-8,${encodeURIComponent(xml)}`;
  }
  return new Promise((resolve) => {
    const img = new Image();
    img.onload = () => {
      const size = 256;
      const c = document.createElement("canvas");
      c.width = size;
      c.height = size;
      const ctx = c.getContext("2d");
      if (!ctx) {
        resolve(null);
        return;
      }
      const rad = 52;
      ctx.beginPath();
      ctx.moveTo(rad, 0);
      ctx.arcTo(size, 0, size, size, rad);
      ctx.arcTo(size, size, 0, size, rad);
      ctx.arcTo(0, size, 0, 0, rad);
      ctx.arcTo(0, 0, size, 0, rad);
      ctx.closePath();
      ctx.clip();

      ctx.fillStyle = bg;
      ctx.fillRect(0, 0, size, size);

      const nw = img.naturalWidth || (isCustom ? 512 : 540);
      const nh = img.naturalHeight || (isCustom ? 512 : 600);
      if (isCustom) {
        const pad = size * 0.12;
        const fit = Math.min((size - pad * 2) / nw, (size - pad * 2) / nh);
        const dw = nw * fit;
        const dh = nh * fit;
        ctx.drawImage(img, (size - dw) * 0.5, (size - dh) * 0.5, dw, dh);
      } else {
        const fit = Math.min(size / nw, size / nh);
        const dw = nw * fit;
        const dh = nh * fit;
        ctx.drawImage(img, (size - dw) * 0.5, size - dh, dw, dh);
      }
      resolve(c.toDataURL("image/png"));
    };
    img.onerror = () => resolve(null);
    img.src = srcUrl;
  });
}

function applyBrandIcons(customPngOrNull) {
  const src = customPngOrNull || "./assets/app_icon_512.png";
  const mainIcon = $("brand-icon-main");
  const setupIcon = $("setup-brand-icon");
  const livePreview = $("img-live-app-icon-preview");
  if (mainIcon) mainIcon.src = src;
  if (setupIcon) setupIcon.src = src;
  if (livePreview) livePreview.src = src;
}

async function syncAppIconFromPreview(persistBackend = false) {
  const useIcon = Boolean(previewCustomization.use_preview_as_app_icon);
  const lbl = $("lbl-app-icon-status");
  if (!useIcon) {
    applyBrandIcons(null);
    if (lbl) lbl.textContent = "Default Icon";
    if (persistBackend) {
      invoke("apply_custom_app_icon", { pngBase64: null, useAsIcon: false }).catch(() => {});
    }
    return;
  }
  const pngDataUrl = await renderPreviewIconPngDataUrl();
  if (pngDataUrl) {
    applyBrandIcons(pngDataUrl);
    if (lbl) lbl.textContent = "Synced to Preview";
    if (persistBackend) {
      invoke("apply_custom_app_icon", { pngBase64: pngDataUrl, useAsIcon: true }).catch(() => {});
    }
  }
}

function applyPreviewCustomization(pc, syncIconBackend = false) {
  if (!pc) return;
  previewCustomization = {
    has_custom_preview: Boolean(pc.has_custom_preview),
    custom_preview_name: pc.custom_preview_name || "",
    custom_preview_data_url: pc.custom_preview_data_url || "",
    custom_preview_bg: pc.custom_preview_bg || "#4682b4",
    use_preview_as_app_icon: Boolean(pc.use_preview_as_app_icon),
  };
  document.documentElement.style.setProperty("--preview-bg", previewCustomization.custom_preview_bg);

  const chickenSvg = $("chicken-svg");
  const customImg = $("custom-mascot-img");
  if (previewCustomization.has_custom_preview && previewCustomization.custom_preview_data_url) {
    chickenSvg?.classList.add("hidden");
    if (customImg) {
      customImg.onload = () => renderPreviewDom();
      customImg.src = previewCustomization.custom_preview_data_url;
      customImg.classList.remove("hidden");
    }
  } else {
    chickenSvg?.classList.remove("hidden");
    if (customImg) {
      customImg.classList.add("hidden");
      customImg.removeAttribute("src");
    }
  }

  syncPreviewEditorUi();
  syncAppIconFromPreview(syncIconBackend);
  renderPreviewDom();
}

function syncPreviewEditorUi() {
  const hasCustom = Boolean(previewCustomization.has_custom_preview && previewCustomization.custom_preview_data_url);
  $("btn-preview-builtin")?.classList.toggle("selected", !hasCustom);
  const builtinBadge = $("badge-preview-builtin");
  if (builtinBadge) builtinBadge.textContent = hasCustom ? "Available" : "Active";

  const customBadge = $("lbl-custom-svg-badge");
  if (customBadge) customBadge.textContent = hasCustom ? "Active" : "None";

  $("preview-dropzone-empty")?.classList.toggle("hidden", hasCustom);
  $("preview-dropzone-loaded")?.classList.toggle("hidden", !hasCustom);
  $("btn-remove-svg")?.classList.toggle("hidden", !hasCustom);

  if (hasCustom) {
    const thumb = $("img-uploaded-svg-thumb");
    if (thumb) thumb.src = previewCustomization.custom_preview_data_url;
    const nameEl = $("lbl-uploaded-svg-name");
    if (nameEl) nameEl.textContent = previewCustomization.custom_preview_name || "custom_preview.svg";
  }

  const chk = $("chk-preview-as-icon");
  if (chk) chk.checked = Boolean(previewCustomization.use_preview_as_app_icon);

  const bg = (previewCustomization.custom_preview_bg || "#4682b4").toLowerCase();
  const bgLbl = $("lbl-preview-bg-hex");
  if (bgLbl) bgLbl.textContent = bg;
  const bgInput = $("input-preview-bg");
  if (bgInput) bgInput.value = bg;
  document.querySelectorAll("#preview-bg-swatches .bg-swatch").forEach((sw) => {
    sw.classList.toggle("active", (sw.dataset.bg || "").toLowerCase() === bg);
  });
}

function updateWheelPad(prefix, rVal, gVal, bVal) {
  const puck = $(`puck-${prefix}`);
  const lbl = $(`lbl-wheel-${prefix}`);
  const maxOffset = 0.3;
  const dx = ((rVal - bVal * 0.5) / maxOffset) * 38;
  const dy = ((bVal * 0.866 - gVal * 0.65) / maxOffset) * 38;
  const mag = Math.hypot(dx, dy);
  const lim = 40;
  const cx = mag > lim ? (dx / mag) * lim : dx;
  const cy = mag > lim ? (dy / mag) * lim : dy;
  if (puck) {
    puck.style.transform = `translate(calc(-50% + ${cx.toFixed(1)}px), calc(-50% + ${cy.toFixed(1)}px))`;
  }
  if (lbl) {
    lbl.textContent = `${Math.round(rVal * 100)}, ${Math.round(gVal * 100)}, ${Math.round(bVal * 100)}`;
  }
}

function syncGradeUi(opts = {}) {
  if (!store.S) return;
  const g = ensureGradeObj();
  const active = isGradeActive(g);

  $("chk-pro-grade-enabled").checked = Boolean(g.pro_mode_enabled);
  $("hud-grade-pill")?.classList.toggle("hidden", !active);

  const presetKey = (g.lut_preset || "none").toLowerCase();
  const lutName = presetKey === "custom" ? (g.custom_lut_name || "CUSTOM LUT").toUpperCase() : (LUT_PRESET_LABELS[presetKey] || "NEUTRAL");
  const effectsLbl = $("grade-layer-effects-label");
  if (effectsLbl) effectsLbl.textContent = active ? `EFFECTS · ${lutName}` : "EFFECTS · COLOR GRADE";
  syncOrbModeUi();
  updateGradeColorMatchSwatches(g);

  document.querySelectorAll("#grade-lut-chips [data-lut]").forEach((btn) => {
    btn.classList.toggle("active", btn.dataset.lut === presetKey);
  });
  const customChip = $("chip-custom-lut");
  const hasCustom = Boolean((g.custom_lut_path || "").trim());
  if (customChip) {
    customChip.classList.toggle("hidden", !hasCustom);
    customChip.textContent = g.custom_lut_name || "Custom LUT";
  }
  $("btn-clear-lut")?.classList.toggle("hidden", !hasCustom);

  const setGradeSlider = (id, lblId, val, fmt) => {
    const strVal = String(val);
    const el = $(id);
    if (el && (el.value !== strVal || !el.style.getPropertyValue("--pct"))) {
      el.value = strVal;
      updateRangeFill(el);
    }
    const lbl = $(lblId);
    if (lbl) {
      const nextTxt = fmt(Number(val) || 0);
      if (lbl.textContent !== nextTxt) lbl.textContent = nextTxt;
    }
  };
  setGradeSlider("slider-grade-lut-int", "lbl-grade-lut-int", g.lut_intensity ?? 1, (v) => `${Math.round(v * 100)}%`);
  setGradeSlider("slider-grade-exp", "lbl-grade-exp", g.exposure || 0, (v) => `${v > 0 ? "+" : ""}${v.toFixed(2)}`);
  setGradeSlider("slider-grade-con", "lbl-grade-con", g.contrast || 0, (v) => v.toFixed(2));
  setGradeSlider("slider-grade-hi", "lbl-grade-hi", g.highlights || 0, (v) => v.toFixed(2));
  setGradeSlider("slider-grade-sh", "lbl-grade-sh", g.shadows || 0, (v) => v.toFixed(2));
  setGradeSlider("slider-grade-temp", "lbl-grade-temp", g.temperature || 0, (v) => v.toFixed(2));
  setGradeSlider("slider-grade-tint", "lbl-grade-tint", g.tint || 0, (v) => v.toFixed(2));
  setGradeSlider("slider-grade-sat", "lbl-grade-sat", g.saturation || 0, (v) => v.toFixed(2));
  setGradeSlider("slider-grade-vib", "lbl-grade-vib", g.vibrance || 0, (v) => v.toFixed(2));

  updateWheelPad("lift", g.lift_r || 0, g.lift_g || 0, g.lift_b || 0);
  updateWheelPad("gamma", g.gamma_r || 0, g.gamma_g || 0, g.gamma_b || 0);
  updateWheelPad("gain", g.gain_r || 0, g.gain_g || 0, g.gain_b || 0);

  const bypassBtn = $("btn-grade-bypass");
  if (bypassBtn) {
    bypassBtn.classList.toggle("bypass-on", Boolean(g.bypass));
    $("lbl-grade-bypass").textContent = g.bypass ? "Bypassed (Original)" : "Before / After";
  }
  $("btn-grade-split")?.classList.toggle("active", gradeSplitEnabled);
  $("btn-grade-3d")?.classList.toggle("active", grade3dInspect);

  const splitHandle = $("grade-split-handle");
  if (splitHandle) {
    const showSplit = Boolean(store.proGradeOpen && gradeSplitEnabled && g.pro_mode_enabled && !g.bypass);
    splitHandle.classList.toggle("hidden", !showSplit);
    const splitLeft = `${(gradeSplitPos * 100).toFixed(1)}%`;
    if (splitHandle.style.left !== splitLeft) splitHandle.style.left = splitLeft;
    splitHandle.setAttribute("aria-valuenow", String(Math.round(gradeSplitPos * 100)));
    if (showSplit && !prevSplitShown) {
      animateReveal(splitHandle, "translate3d(0, 0, 0) scale(0.96)", 260);
    }
    prevSplitShown = showSplit;
  }

  $("badge-route-obs")?.classList.toggle("active", Boolean(active && store.boot?.obs_connected));
  $("badge-route-photo")?.classList.toggle("active", active);
  $("badge-route-rec")?.classList.toggle("active", active);
  const hint = $("grade-active-hint");
  if (hint) {
    hint.textContent = g.bypass
      ? "Bypass active — showing ungraded original feed."
      : active
      ? `Live on preview, Photos${store.boot?.obs_connected ? ", and OBS LUT" : " & Recording exports"}.`
      : "Enable Pro Output or pick a look to grade live.";
  }

  const gradeRecBtn = $("btn-grade-rec");
  if (gradeRecBtn) {
    gradeRecBtn.disabled = !(Boolean(store.selectedRecPath) && active);
  }

  if (opts?.skipGlRender) return;

  if (store.gradeLastPhotoFrame && store.photoGradeRenderer && store.photoStreamActive && store.S?.camera_mode === "photo") {
    store.photoGradeRenderer.render(g, {
      forceRaw: Boolean(store.gradeHoldRaw && store.proGradeFloating),
      zebras: Boolean(store.photoZebrasEnabled && store.S?.camera_mode === "photo"),
      splitEnabled: false,
      splitX: 0.5,
    });
    if (store.proGradeOpen) {
      drawGradeHistogram($("photo-live-canvas"));
    }
  }
  if (isLiveTiledCameraActive()) {
    renderLiveTileWithCurrentGrade();
  }
}


function finishModeMorph(immediate = false) {
  if (!modeMorphState) return;
  const st = modeMorphState;
  modeMorphState = null;
  if (st.rafId) cancelAnimationFrame(st.rafId);
  if (st.safetyTimer) clearTimeout(st.safetyTimer);

  const tile = $("preview-tile");
  const portal = $("mode-transition-portal");
  const frame = $("mode-transition-frame");
  const scrim = $("mode-transition-scrim");
  const camTop = document.querySelector(".cam-app-topbar");
  const camDeck = document.querySelector(".cam-app-deck");

  if (tile) {
    tile.classList.remove("is-morphing");
    tile.style.transform = "";
    if (st.targetStage && tile.parentElement !== st.targetStage) {
      st.targetStage.prepend(tile);
    }
  }
  if (portal) portal.classList.add("hidden");
  if (frame) {
    frame.style.transform = "";
    frame.style.width = "";
    frame.style.height = "";
    frame.style.borderRadius = "";
  }
  if (scrim) {
    scrim.classList.add("hidden");
    scrim.style.opacity = "";
  }
  if (camTop) {
    camTop.style.opacity = "";
    if (st.effectivePhoto && !immediate && !st.hudRevealed && !prefersReducedMotion()) {
      camTop.animate(
        [
          { opacity: 0, transform: "translate3d(-50%, -12px, 0)" },
          { opacity: 1, transform: "translate3d(-50%, 0, 0)" },
        ],
        { duration: 300, easing: "cubic-bezier(0.22, 1, 0.36, 1)" }
      );
    }
  }
  if (camDeck) {
    camDeck.style.opacity = "";
    if (st.effectivePhoto && !immediate && !st.hudRevealed && !prefersReducedMotion()) {
      camDeck.animate(
        [
          { opacity: 0, transform: "translate3d(0, 14px, 0)" },
          { opacity: 1, transform: "translate3d(0, 0, 0)" },
        ],
        { duration: 300, easing: "cubic-bezier(0.22, 1, 0.36, 1)" }
      );
    }
  }

  if (!immediate && !st.effectivePhoto && tile && !prefersReducedMotion()) {
    const hudTop = tile.querySelector(".preview-hud-top");
    const hudBot = tile.querySelector(".preview-hud-bot");
    hudTop?.animate([{ opacity: 0 }, { opacity: 1 }], { duration: 130, easing: "cubic-bezier(0.2, 0, 0, 1)" });
    hudBot?.animate([{ opacity: 0 }, { opacity: 1 }], { duration: 130, easing: "cubic-bezier(0.2, 0, 0, 1)" });
  }

  renderPreviewDom();
  scheduleStageRectSync();
}

function syncPreviewTileHost(effectivePhoto, prevTileRect = null) {
  const targetStage = effectivePhoto ? $("photo-viewfinder-stage") : ($("grade-layer-main") || $("preview-stage"));
  const tile = $("preview-tile");
  if (!targetStage || !tile) return;
  if (modeMorphState && modeMorphState.targetStage === targetStage) {
    return;
  }
  if (tile.parentElement !== targetStage) {
    if (effectivePhoto && store.photoStreamActive) {
      disposePreviewGradeRenderer();
    }
    targetStage.prepend(tile);
    renderPreviewDom();
    scheduleStageRectSync();

    const portal = $("mode-transition-portal");
    const frame = $("mode-transition-frame");
    const scrim = $("mode-transition-scrim");
    const nextRect = tile.getBoundingClientRect();

    if (
      portal &&
      frame &&
      scrim &&
      prevTileRect &&
      prevTileRect.width > 40 &&
      prevTileRect.height > 40 &&
      nextRect.width > 40 &&
      nextRect.height > 40 &&
      !prefersReducedMotion()
    ) {
      // Pure GPU FLIP Container Transform: size portal frame ONCE at the larger rect,
      // then animate ONLY GPU transforms + opacity (zero per-frame layout/paint/WebGL resize!)
      const baseW = Math.max(prevTileRect.width, nextRect.width);
      const baseH = Math.max(prevTileRect.height, nextRect.height);
      const camTop = document.querySelector(".cam-app-topbar");
      const camDeck = document.querySelector(".cam-app-deck");
      if (effectivePhoto) {
        if (camTop) camTop.style.opacity = "0";
        if (camDeck) camDeck.style.opacity = "0";
      }

      frame.style.width = `${baseW.toFixed(1)}px`;
      frame.style.height = `${baseH.toFixed(1)}px`;
      frame.style.borderRadius = effectivePhoto ? "0px" : "8px";
      tile.classList.add("is-morphing");
      frame.appendChild(tile);
      scrim.classList.remove("hidden");
      portal.classList.remove("hidden");
      // Render preview ONCE at crisp high-res portal dimensions before starting GPU flight
      renderPreviewDom();

      const st = {
        targetStage,
        effectivePhoto,
        hudRevealed: false,
        lastMs: performance.now(),
        rafId: 0,
        safetyTimer: null,
        p: { cur: 0, vel: 0, tgt: 1 },
        scrimAx: effectivePhoto
          ? { cur: 0, vel: 0, tgt: 1 }
          : { cur: 1, vel: 0, tgt: 0 },
      };
      modeMorphState = st;

      const applyFrame = () => {
        const p = Math.max(0, Math.min(1.04, st.p.cur));
        const x = prevTileRect.left + (nextRect.left - prevTileRect.left) * p;
        const y = prevTileRect.top + (nextRect.top - prevTileRect.top) * p;
        const w = Math.max(80, prevTileRect.width + (nextRect.width - prevTileRect.width) * p);
        const h = Math.max(60, prevTileRect.height + (nextRect.height - prevTileRect.height) * p);
        const sx = w / baseW;
        const sy = h / baseH;
        // Counter-scale inner tile uniformly (cover) so chicken/vector NEVER stretches and fills 100% edge-to-edge
        const uni = Math.max(sx, sy);
        const invX = uni / Math.max(0.05, sx);
        const invY = uni / Math.max(0.05, sy);
        frame.style.transform = `translate3d(${x.toFixed(2)}px, ${y.toFixed(2)}px, 0) scale(${sx.toFixed(4)}, ${sy.toFixed(4)})`;
        tile.style.transform = `scale(${invX.toFixed(4)}, ${invY.toFixed(4)})`;
        scrim.style.opacity = Math.max(0, Math.min(1, st.scrimAx.cur)).toFixed(3);
      };

      applyFrame();

      const tickMorph = (now) => {
        if (modeMorphState !== st) return;
        const dt = Math.max(0.001, Math.min(0.024, (now - st.lastMs) / 1000));
        st.lastMs = now;

        stepM3Spring(st.p, M3_SPRINGS.fastModeMorph, dt);
        stepM3Spring(st.scrimAx, M3_SPRINGS.scrimFast, dt);
        applyFrame();

        const settled =
          Math.abs(st.p.cur - st.p.tgt) < 0.004 &&
          Math.abs(st.p.vel) < 0.05 &&
          Math.abs(st.scrimAx.cur - st.scrimAx.tgt) < 0.01 &&
          Math.abs(st.scrimAx.vel) < 0.05;

        if (settled) {
          finishModeMorph(false);
        } else {
          st.rafId = requestAnimationFrame(tickMorph);
        }
      };

      st.safetyTimer = setTimeout(() => {
        if (modeMorphState === st) finishModeMorph(false);
      }, 460);
      st.rafId = requestAnimationFrame(tickMorph);
    } else if (effectivePhoto && !prefersReducedMotion()) {
      const camTop = document.querySelector(".cam-app-topbar");
      const camDeck = document.querySelector(".cam-app-deck");
      camTop?.animate(
        [
          { opacity: 0, transform: "translate3d(-50%, -12px, 0)" },
          { opacity: 1, transform: "translate3d(-50%, 0, 0)" },
        ],
        { duration: 300, easing: "cubic-bezier(0.22, 1, 0.36, 1)" }
      );
      camDeck?.animate(
        [
          { opacity: 0, transform: "translate3d(0, 14px, 0)" },
          { opacity: 1, transform: "translate3d(0, 0, 0)" },
        ],
        { duration: 300, easing: "cubic-bezier(0.22, 1, 0.36, 1)" }
      );
    }
  }
}



function setPhotoGalleryOpen(open, immediate = false) {
  const drawer = $("photo-gallery-drawer");
  if (!drawer) return;
  if (photoGalleryCloseAnim) {
    photoGalleryCloseAnim.cancel();
    photoGalleryCloseAnim = null;
  }
  if (open) {
    drawer.classList.remove("hidden");
    animateReveal(drawer, "translate3d(0, 16px, 0) scale(0.94)", 340);
  } else if (!drawer.classList.contains("hidden")) {
    if (!immediate && !prefersReducedMotion()) {
      drawer.getAnimations?.().forEach((a) => a.cancel());
      const anim = drawer.animate(
        [
          { opacity: 1, transform: "translate3d(0, 0, 0) scale(1)" },
          { opacity: 0, transform: "translate3d(0, 12px, 0) scale(0.95)" },
        ],
        { duration: 220, easing: "cubic-bezier(0.4, 0, 0.2, 1)" }
      );
      photoGalleryCloseAnim = anim;
      anim.onfinish = () => {
        if (photoGalleryCloseAnim === anim) {
          photoGalleryCloseAnim = null;
          drawer.classList.add("hidden");
        }
      };
      anim.oncancel = () => {
        if (photoGalleryCloseAnim === anim) photoGalleryCloseAnim = null;
      };
    } else {
      drawer.classList.add("hidden");
    }
  }
}

function setCliDrawerOpen(open) {
  const panel = $("cli-drawer-panel");
  if (!panel) return;
  if (cliDrawerCloseAnim) {
    cliDrawerCloseAnim.cancel();
    cliDrawerCloseAnim = null;
  }
  if (open) {
    panel.classList.remove("hidden");
    animateReveal(panel, "translate3d(0, 10px, 0)", 320);
  } else if (!panel.classList.contains("hidden")) {
    if (!prefersReducedMotion()) {
      panel.getAnimations?.().forEach((a) => a.cancel());
      const anim = panel.animate(
        [
          { opacity: 1, transform: "translate3d(0, 0, 0)" },
          { opacity: 0, transform: "translate3d(0, 8px, 0)" },
        ],
        { duration: 200, easing: "cubic-bezier(0.4, 0, 0.2, 1)" }
      );
      cliDrawerCloseAnim = anim;
      anim.onfinish = () => {
        if (cliDrawerCloseAnim === anim) {
          cliDrawerCloseAnim = null;
          panel.classList.add("hidden");
        }
      };
      anim.oncancel = () => {
        if (cliDrawerCloseAnim === anim) cliDrawerCloseAnim = null;
      };
    } else {
      panel.classList.add("hidden");
    }
  }
}

function syncSettingsUi() {
  if (!store.S || !store.boot) return;

  // Action card summary
  const lensWord = store.S.camera_facing === "front" ? "front" : store.S.camera_facing === "external" ? "USB" : "rear";
  const arWord = store.S.camera_sizing_mode === "ar" ? store.S.camera_ar : store.S.camera_sizing_mode === "size" ? store.S.camera_size : "sensor";
  const fpsWord = store.S.camera_fps > 0 ? `${store.S.camera_fps} fps` : "Auto FPS";
  const dockWord = store.S.camera_window_mode === "embed" ? "Docked in Studio" : store.S.camera_window_mode === "tuck" ? "Tucked behind Studio" : store.S.camera_window_mode === "minimize" ? "Minimized" : "Floating window";
  const runningWithObs = Boolean(store.boot.is_running && !store.boot.launched_without_obs);
  const effectivePhoto = (store.S.camera_mode || "video") === "photo" && !runningWithObs;
  const obsWord = store.S.auto_open_obs ? " · Opens OBS Studio" : "";
  const micWord = store.S.audio_enabled ? " · Phone mic live" : " · Phone mic muted";
  const recWord = store.S.record_enabled ? ` · Saving ${(store.S.record_format || "mp4").toUpperCase()}` : "";
  $("left-headline").textContent = `${store.boot.is_running ? "Live" : "Ready to launch"} ${lensWord} camera (${arWord})`;
  $("left-plan").textContent = `${lensWord[0].toUpperCase()}${lensWord.slice(1)} camera · ${arWord} @ ${fpsWord} · ${dockWord}${obsWord}${micWord}${recWord}`;

  // Top notch & shell switching
  if (runningWithObs && pendingModeTarget === "photo") {
    cancelPendingModeSwitch();
  }
  const notchDisplayMode = pendingModeTarget || (effectivePhoto ? "photo" : "video");
  $("mode-notch").dataset.mode = notchDisplayMode;
  document.querySelectorAll("#mode-notch .notch-btn").forEach((b) => {
    const m = b.dataset.cammode;
    const isAct = m === notchDisplayMode;
    b.classList.toggle("active", isAct);
    b.setAttribute("aria-selected", isAct ? "true" : "false");
    if (m === "photo") {
      b.disabled = runningWithObs;
      b.title = runningWithObs ? "Disabled while OBS is active — stop and launch Start Camera without OBS" : "Photos Camera App (standalone without OBS)";
    }
  });
  if (!store.boot.show_setup) {
    requestAnimationFrame(() => {
      if (!notchSpring.gliding) snapNotchSlider(notchDisplayMode, !notchSpring.initialized);
    });
  }

  const tile = $("preview-tile");
  const destStageId = effectivePhoto ? "photo-viewfinder-stage" : "grade-layer-main";
  let prevTileRect = null;
  if (modeMorphState && modeMorphState.targetStage?.id !== destStageId) {
    const activeFrame = $("mode-transition-frame");
    prevTileRect = activeFrame ? activeFrame.getBoundingClientRect() : null;
    finishModeMorph(true);
  } else if (tile && tile.parentElement && tile.parentElement.id !== destStageId && !modeMorphState) {
    if (tile.parentElement.id === "photo-viewfinder-stage" && store.photoStreamActive) {
      prevTileRect = $("photo-viewfinder-stage")?.getBoundingClientRect() || null;
    } else {
      prevTileRect = tile.getBoundingClientRect();
    }
  }

  $("studio-tab-bar").classList.toggle("hidden", effectivePhoto);
  $("studio-main").classList.toggle("hidden", effectivePhoto);
  $("studio-bottom-bar").classList.toggle("hidden", effectivePhoto);
  $("photo-app-shell").classList.toggle("hidden", !effectivePhoto);
  if (!effectivePhoto) setPhotoGalleryOpen(false, true);

  document.querySelector(".oled-pill")?.classList.toggle("hidden", effectivePhoto);
  document.querySelector(".tools-pill")?.classList.toggle("hidden", effectivePhoto);
  $("photo-top-actions").classList.toggle("hidden", !effectivePhoto);

  // Primary buttons (Videos tab bar + Photos top bar)
  if (!store.boot.is_running) {
    $("label-primary-action").textContent = store.S.auto_open_obs ? "Start Camera & OBS" : "Start Camera";
  }
  const photoTopBtn = $("btn-photo-top-action");
  photoTopBtn.className = `btn ${store.boot.is_running ? "btn-coral" : "btn-primary"}`;
  $("icon-photo-top-action").innerHTML = store.boot.is_running ? ICON_PATH_STOP : ICON_PATH_VIDEOCAM;
  $("label-photo-top-action").textContent = store.boot.is_running ? "Stop Camera" : "Start Photo Camera";

  animateHiddenToggle($("photo-obs-note"), runningWithObs, "translate3d(0, -6px, 0) scale(0.985)", 240);
  animateHiddenToggle($("viewfinder-grid"), effectivePhoto && store.showViewfinderGrid && !store.photoStreamActive, "scale(1.01)", 220);
  animateHiddenToggle($("photo-live-grid"), effectivePhoto && store.showViewfinderGrid && store.photoStreamActive, "scale(1.01)", 220);

  syncPreviewTileHost(effectivePhoto, prevTileRect);
  if (!effectivePhoto && !store.boot.show_setup) {
    requestAnimationFrame(() => {
      if (!tabSpring.gliding) snapLiquidTabTo(store.activeTab, !tabSpring.initialized);
    });
  }

  // Camera App UI sync (Photos Mode)
  const isFront = store.S.camera_facing === "front";
  const flashOn = !isFront && store.S.camera_torch_mode === "always";
  const torchBtn = $("cam-torch-btn");
  torchBtn.disabled = isFront;
  torchBtn.classList.toggle("amber-active", flashOn);
  $("cam-torch-label").textContent = isFront ? "No Flash" : flashOn ? "Flash On" : "Flash Off";

  $("cam-timer-btn").classList.toggle("active", store.photoTimerSec > 0);
  $("cam-timer-label").textContent = store.photoTimerSec > 0 ? `${store.photoTimerSec}s Timer` : "Timer Off";

  document.querySelectorAll("[data-cam-ar]").forEach((b) => {
    const targetAr = b.dataset.camAr;
    const isMatch =
      store.S.camera_sizing_mode === "ar" &&
      (store.S.camera_ar || "").trim().toLowerCase() === targetAr.toLowerCase();
    b.classList.toggle("active", isMatch);
  });

  $("cam-grid-btn").classList.toggle("active", store.showViewfinderGrid);
  const isMirrored = (store.S.capture_orientation || "").startsWith("flip");
  $("cam-mirror-btn").classList.toggle("active", isMirrored);
  const fitBtn = $("cam-fit-toggle-btn");
  if (fitBtn) {
    fitBtn.classList.toggle("active", photoFitMode === "cover");
    $("cam-fit-label").textContent = photoFitMode === "cover" ? "Fill" : "Fit";
  }
  const liveCanvas = $("photo-live-canvas");
  if (liveCanvas) {
    liveCanvas.classList.toggle("mirrored", isMirrored);
    liveCanvas.classList.toggle("fit-contain", photoFitMode !== "cover");
  }
  $("photo-app-shell").classList.toggle("stream-live", effectivePhoto && store.photoStreamActive);

  const hasExternalCam =
    (store.boot.probed_cameras || []).some((c) => c.facing === "external") ||
    store.S.camera_facing === "external";
  document.querySelectorAll("[data-cam-lens]").forEach((b) => {
    if (b.dataset.camLens === "external") {
      b.classList.toggle("hidden", !hasExternalCam);
    }
    b.classList.toggle("active", b.dataset.camLens === (store.S.camera_facing || "back"));
  });

  animateHiddenToggle($("cam-apply-pill"), effectivePhoto && store.boot.is_running && store.boot.has_pending_heavy_changes, "translate3d(0, -6px, 0) scale(0.94)", 260);

  const canSnapNow = Boolean(store.boot.is_running && store.boot.launched_without_obs && !store.S.no_playback);
  $("cam-shutter-btn").disabled = !canSnapNow;
  $("cam-shutter-hint").textContent = canSnapNow
    ? "Click shutter or press Space"
    : store.boot.is_running
    ? "Disable Headless preview to snap photos"
    : "Start camera to take pictures";

  if (store.latestPhoto && store.latestPhotoDataUrl) {
    $("cam-gallery-thumb").src = store.latestPhotoDataUrl;
    $("cam-gallery-thumb").classList.remove("hidden");
    $("cam-gallery-empty-icon").classList.add("hidden");
    $("cam-latest-label").textContent = store.latestPhoto.name;
    $("cam-latest-sub").textContent = `${store.latestPhoto.width}×${store.latestPhoto.height} px`;
  } else {
    $("cam-gallery-thumb").classList.add("hidden");
    $("cam-gallery-empty-icon").classList.remove("hidden");
    $("cam-latest-label").textContent = "Photos";
    $("cam-latest-sub").textContent = "Pictures\\ScrcpyCamStudio";
  }

  // Quick Frame & Quick FPS chips
  document.querySelectorAll("[data-qframe]").forEach((b) => {
    const t = b.dataset.qframe;
    const active =
      t === "ar:16:10"
        ? store.S.camera_sizing_mode === "ar" && store.S.camera_ar === "16:10"
        : t.startsWith("size:") && store.S.camera_sizing_mode === "size" && store.S.camera_size === t.slice(5);
    b.classList.toggle("active", active);
  });
  document.querySelectorAll("[data-qfps]").forEach((b) => {
    b.classList.toggle("active", parseInt(b.dataset.qfps, 10) === store.S.camera_fps);
  });

  // Top Preset select
  const topSel = $("top-preset-select");
  if (topSel.options.length !== store.boot.all_presets.length) {
    topSel.innerHTML = "";
    store.boot.all_presets.forEach((p) => {
      const opt = document.createElement("option");
      opt.value = p.id;
      opt.textContent = p.name;
      opt.dataset.badge = p.badge;
      topSel.appendChild(opt);
    });
  }
  topSel.value = store.boot.active_preset_id;

  // Camera & Audio
  $("cam-facing").value = store.S.camera_facing;
  $("cam-sizing-mode").value = store.S.camera_sizing_mode;
  animateHiddenToggle($("cam-ar-block"), store.S.camera_sizing_mode === "ar", "translate3d(0, 6px, 0) scale(0.99)", 240);
  animateHiddenToggle($("cam-size-block"), store.S.camera_sizing_mode === "size", "translate3d(0, 6px, 0) scale(0.99)", 240);

  document.querySelectorAll("[data-ar]").forEach((b) => b.classList.toggle("active", b.dataset.ar === store.S.camera_ar));
  $("cam-ar-input").value = store.S.camera_ar;

  document.querySelectorAll("[data-res]").forEach((b) => b.classList.toggle("active", b.dataset.res === store.S.camera_size));
  $("cam-size-input").value = store.S.camera_size;

  document.querySelectorAll("[data-fps]").forEach((b) => b.classList.toggle("active", parseInt(b.dataset.fps, 10) === store.S.camera_fps));
  $("cam-fps-input").value = String(store.S.camera_fps);

  const deg = parseOrientationDeg(store.S.capture_orientation);
  $("cam-rotation").value = String(deg);
  $("cam-mirror").checked = (store.S.capture_orientation || "").startsWith("flip");
  $("cam-lock-orient").checked = Boolean(store.S.capture_orientation_lock);

  $("torch-seg").dataset.mode = store.S.camera_torch_mode;
  document.querySelectorAll(".torch-btn").forEach((b) => b.classList.toggle("active", b.dataset.torch === store.S.camera_torch_mode));

  $("audio-enabled").checked = Boolean(store.S.audio_enabled);
  $("mic-subpanel").classList.toggle("muted", !store.S.audio_enabled);
  $("audio-source").disabled = !store.S.audio_enabled;
  $("audio-source").value = store.S.audio_source;
  $("audio-no-playback").disabled = !store.S.audio_enabled;
  $("audio-no-playback").checked = Boolean(store.S.no_audio_playback);
  $("audio-noplayback-row").classList.toggle("disabled", !store.S.audio_enabled);

  // Pro Camera
  document.querySelectorAll("[data-codec]").forEach((b) => b.classList.toggle("active", b.dataset.codec === store.S.video_codec));
  $("slider-bitrate").value = store.S.video_bitrate_mbps;
  updateRangeFill($("slider-bitrate"));
  $("input-bitrate").value = store.S.video_bitrate_mbps;
  $("lbl-bitrate").textContent = `${store.S.video_bitrate_mbps} Mbps`;

  document.querySelectorAll("[data-gop]").forEach((b) => b.classList.toggle("active", parseInt(b.dataset.gop, 10) === store.S.gop_seconds));
  $("input-max-fps").value = String(store.S.max_fps || 0);
  $("input-video-buf").value = String(store.S.video_buffer_ms || 0);
  $("chk-h264-high").checked = Boolean(store.S.h264_high_profile);
  $("chk-high-speed").checked = Boolean(store.S.camera_high_speed);
  $("chk-ignore-enc").checked = Boolean(store.S.ignore_encoder_constraints);
  $("chk-print-fps").checked = Boolean(store.S.print_fps);

  document.querySelectorAll("[data-camsel]").forEach((b) => b.classList.toggle("active", b.dataset.camsel === store.S.camera_select_mode));
  $("input-camera-id").value = store.S.camera_id || "";
  $("slider-angle").value = store.S.angle || 0;
  updateRangeFill($("slider-angle"));
  $("input-angle").value = Number(store.S.angle || 0).toFixed(1);
  $("lbl-angle").textContent = `${Number(store.S.angle || 0).toFixed(1)}°`;
  $("chk-crop-enabled").checked = Boolean(store.S.crop_enabled);
  $("input-hw-crop").value = store.S.crop || "1920:1080:0:0";
  $("audio-codec").value = store.S.audio_codec || "opus";
  document.querySelectorAll("[data-ab]").forEach((b) => b.classList.toggle("active", parseInt(b.dataset.ab, 10) === store.S.audio_bitrate_kbps));

  // OBS & Framing
  $("slider-zoom").value = store.S.live_zoom;
  updateRangeFill($("slider-zoom"));
  $("lbl-zoom").textContent = `${Number(store.S.live_zoom).toFixed(2)}x`;
  $("slider-pan-x").value = store.S.live_pan_x;
  updateRangeFill($("slider-pan-x"));
  $("lbl-pan-x").textContent = `${Math.round(store.S.live_pan_x * 100)}%`;
  $("slider-pan-y").value = store.S.live_pan_y;
  updateRangeFill($("slider-pan-y"));
  $("lbl-pan-y").textContent = `${Math.round(store.S.live_pan_y * 100)}%`;

  $("crop-left").value = String(store.S.live_crop_left || 0);
  $("crop-right").value = String(store.S.live_crop_right || 0);
  $("crop-top").value = String(store.S.live_crop_top || 0);
  $("crop-bottom").value = String(store.S.live_crop_bottom || 0);

  $("slider-bri").value = store.S.obs_color_brightness;
  updateRangeFill($("slider-bri"));
  $("lbl-bri").textContent = Number(store.S.obs_color_brightness).toFixed(2);
  $("slider-con").value = store.S.obs_color_contrast;
  updateRangeFill($("slider-con"));
  $("lbl-con").textContent = Number(store.S.obs_color_contrast).toFixed(2);
  $("slider-sat").value = store.S.obs_color_saturation;
  updateRangeFill($("slider-sat"));
  $("lbl-sat").textContent = Number(store.S.obs_color_saturation).toFixed(2);

  $("obs-source-input").value = store.S.obs_target_source || "";
  $("chk-auto-obs").checked = Boolean(store.S.auto_open_obs);
  $("chk-hide-term").checked = Boolean(store.S.hide_terminal_window);
  $("obs-window-mode").value = store.S.camera_window_mode;
  $("obs-win-title").value = store.S.window_title || "ScrcpyCam-OBS";
  $("lbl-obs-exe-title").textContent = `[scrcpy.exe]: ${store.S.window_title || "ScrcpyCam-OBS"}`;

  $("obs-scene-name").value = store.S.obs_scene_name || "";
  $("chk-obs-vcam").checked = Boolean(store.S.obs_start_virtual_cam);
  $("chk-obs-rec").checked = Boolean(store.S.obs_start_recording);
  if ($("chk-obs-remote")) $("chk-obs-remote").checked = Boolean(store.S.obs_use_remote);
  if ($("input-obs-host")) $("input-obs-host").value = store.S.obs_host || "127.0.0.1";
  if ($("input-obs-port")) $("input-obs-port").value = String(store.S.obs_port || 4455);
  if ($("input-obs-password")) $("input-obs-password").value = store.S.obs_password || "";
  if ($("chk-obs-wss")) $("chk-obs-wss").checked = Boolean(store.S.obs_use_wss);
  if ($("remote-obs-details") && store.S.obs_use_remote) $("remote-obs-details").open = true;
  $("chk-keep-active").checked = Boolean(store.S.keep_active);
  $("chk-borderless").checked = Boolean(store.S.window_borderless);
  $("chk-aot").checked = Boolean(store.S.always_on_top);
  $("chk-fullscreen").checked = Boolean(store.S.fullscreen);
  $("win-w").value = String(store.S.window_width || 0);
  $("win-h").value = String(store.S.window_height || 0);
  const rd = (store.S.render_driver || "").trim().toLowerCase();
  $("render-driver").value = rd === "auto" ? "" : rd;
  $("bg-color").value = store.S.background_color || "#08080A";

  // Recordings
  $("rec-enabled").checked = Boolean(store.S.record_enabled);
  $("rec-format").value = store.S.record_format || "mp4";
  $("rec-orientation").value = store.S.record_orientation || "0";
  $("rec-template").value = store.S.record_filename_template || "YT_{date}_{time}_{preset}";
  $("rec-time-limit").value = String(store.S.time_limit_sec || 0);
  $("rec-no-playback").checked = Boolean(store.S.no_playback);

  // Settings
  $("conn-mode").value = store.S.connection_mode || "usb";
  $("input-extra-args").value = store.S.extra_args || "";

  refreshAllSelects();
  setSpringTargets(store.S);
  syncGradeUi();
}



function applySessionState(sess) {
  store.boot.is_running = sess.is_running;
  store.boot.is_recording = sess.is_recording;
  store.boot.launched_without_obs = Boolean(sess.launched_without_obs);
  if (!sess.is_running || !sess.launched_without_obs) {
    clearCountdown();
    stopIntervalometer();
  }
  if (!sess.is_running) {
    updateTelemetryPill({ fps: 0, dropped: 0 }, commitSettings);
  }
  $("session-status-text").textContent = sess.status_text || (sess.is_running ? "Live" : "Ready");
  $("tally-pill").classList.toggle("coral-live", sess.is_running);
  $("tally-dot").className = `dot ${sess.is_running ? "coral pulse" : ""}`;
  $("photo-status-text").textContent = sess.status_text || (sess.is_running ? "Photo Ready" : "Ready");
  $("photo-tally-pill").classList.toggle("coral-live", sess.is_running);
  $("photo-tally-dot").className = `dot ${sess.is_running ? "coral pulse" : ""}`;
  $("btn-start-cam-only").classList.toggle("hidden", sess.is_running);
  const prim = $("btn-primary-action");
  prim.className = `btn ${sess.is_running ? "btn-coral" : "btn-primary"}`;
  const primIcon = $("icon-primary-action");
  primIcon.setAttribute("viewBox", sess.is_running ? "200 -760 560 560" : "260 -743 520 520");
  primIcon.innerHTML = sess.is_running ? ICON_PATH_STOP : ICON_PATH_PLAY;
  $("label-primary-action").textContent = sess.is_running
    ? "Stop Camera"
    : store.S.auto_open_obs
    ? "Start Camera & OBS"
    : "Start Camera";

  animateHiddenToggle($("restart-banner"), Boolean(sess.has_pending_heavy_changes), "translate3d(0, -6px, 0) scale(0.985)", 260);

  const timerEl = $("session-timer");
  if (sess.is_running) {
    if (!sessionStartedEpoch) sessionStartedEpoch = Date.now();
    timerEl.classList.remove("hidden");
    if (!sessionTimerInterval) {
      sessionTimerInterval = setInterval(() => {
        const secs = Math.floor((Date.now() - sessionStartedEpoch) / 1000);
        const h = String(Math.floor(secs / 3600)).padStart(2, "0");
        const m = String(Math.floor((secs % 3600) / 60)).padStart(2, "0");
        const s = String(secs % 60).padStart(2, "0");
        timerEl.textContent = `${h}:${m}:${s}`;
      }, 1000);
    }
  } else {
    sessionStartedEpoch = null;
    timerEl.classList.add("hidden");
    if (sessionTimerInterval) {
      clearInterval(sessionTimerInterval);
      sessionTimerInterval = null;
    }
  }
  syncSettingsUi();
  update3dStackVisuals();
}


function renderSafeFrameGuide() {
  const overlay = $("photo-safe-guide");
  const stage = $("photo-viewfinder-stage");
  const frame = overlay?.querySelector(".safe-guide-frame");
  const tag = $("safe-guide-tag");
  const btn = $("cam-guide-btn");
  const lbl = $("cam-guide-label");
  if (btn) btn.classList.toggle("active", photoGuideMode !== "off");
  if (lbl) lbl.textContent = photoGuideMode === "off" ? "Guide" : photoGuideMode;
  if (!overlay || !stage || !frame) return;
  if (photoGuideMode === "off" || store.S?.camera_mode !== "photo") {
    overlay.classList.add("hidden");
    prevSafeGuideShown = false;
    return;
  }
  const ratios = { "9:16": 9 / 16, "4:5": 4 / 5, "1:1": 1, "2.39:1": 2.39 };
  const ratio = ratios[photoGuideMode];
  if (!ratio) {
    overlay.classList.add("hidden");
    prevSafeGuideShown = false;
    return;
  }
  const sw = Math.max(120, stage.clientWidth - 24);
  const sh = Math.max(120, stage.clientHeight - 160);
  let fw = sw;
  let fh = fw / ratio;
  if (fh > sh) {
    fh = sh;
    fw = fh * ratio;
  }
  frame.style.width = `${Math.round(fw)}px`;
  frame.style.height = `${Math.round(fh)}px`;
  if (tag) tag.textContent = photoGuideMode;
  overlay.classList.remove("hidden");
  if (!prevSafeGuideShown) {
    animateReveal(frame, "translate3d(0, 0, 0) scale(0.96)", 260);
  }
  prevSafeGuideShown = true;
}


function applyBootstrap(payload) {
  store.boot = payload;
  store.S = payload.settings;
  const verEl = $("lbl-app-version");
  if (verEl && payload.app_version) verEl.textContent = `v${payload.app_version}`;
  ensureGradeObj();
  reloadCustomLutIfNeeded();
  $("setup-overlay").classList.toggle("hidden", !payload.show_setup);
  $("app-shell").classList.toggle("hidden", payload.show_setup);
  if (payload.show_setup) {
    animateReveal($("setup-overlay"), "translate3d(0, 10px, 0) scale(0.992)", 320);
    animateCardCascade($("setup-overlay"));
  }

  if (payload.preview_customization) {
    applyPreviewCustomization(payload.preview_customization, false);
  } else if (payload.custom_mascot_data_url) {
    applyPreviewCustomization(
      {
        has_custom_preview: true,
        custom_preview_name: "Custom Mascot",
        custom_preview_data_url: payload.custom_mascot_data_url,
        custom_preview_bg: "#4682b4",
        use_preview_as_app_icon: false,
      },
      false
    );
  }

  $("rec-dir").value = payload.config.record_dir || "";
  $("probe-summary").textContent = payload.probe_summary;
  if (payload.raw_probe_output) $("raw-probe-output").textContent = payload.raw_probe_output;

  renderDevices(payload.devices, payload.phone_status_label);
  renderBinaries(payload.binaries, payload.tools_status_label);
  populateProbedControls(
    payload.probed_cameras || [],
    payload.probed_video_encoders || [],
    payload.probed_audio_encoders || []
  );
  renderPhoneHealth(payload.phone_health);
  renderSavedLooks(payload.saved_looks || []);
  hotkeysShotsCtrl.renderFramingShots(payload.config?.named_framing_shots);
  hotkeysShotsCtrl.syncHotkeyInputs(payload.config?.hotkeys);
  syncV12SettingsControls();
  const remDev = $("chk-remember-per-device");
  if (remDev) remDev.checked = payload.remember_per_device !== false;
  renderObsSources(payload.obs_sources);
  syncObsOutputButtons(Boolean(payload.obs_connected));
  renderRecordings(payload.recordings);
  renderPhotos(payload.photos || []);
  renderPresets(payload.all_presets, payload.custom_preset_ids, payload.active_preset_id);
  renderCommandAndLogs(payload.command_preview, payload.output_preview);
  renderSafeFrameGuide();

  $("obs-dot").className = `dot ${payload.obs_connected ? "mint" : ""}`;
  $("obs-status-text").textContent = payload.obs_status_label;

  const consoleWell = $("console-well");
  consoleWell.innerHTML = "";
  (payload.logs || []).forEach(appendLog);

  if (payload.is_running && payload.elapsed_seconds > 0) {
    sessionStartedEpoch = Date.now() - payload.elapsed_seconds * 1000;
  }
  applySessionState({
    is_running: payload.is_running,
    is_recording: payload.is_recording,
    launched_without_obs: payload.launched_without_obs,
    status_text: payload.session_status_text,
    has_pending_heavy_changes: payload.has_pending_heavy_changes,
  });
  if (payload.photo_stream_ws_url) {
    connectPhotoStream(payload.photo_stream_ws_url);
  } else {
    disconnectPhotoStream();
  }
  if (payload.mirror_stream_ws_url) {
    connectMirrorStream(payload.mirror_stream_ws_url);
  } else {
    disconnectMirrorStream();
  }
  scheduleStageRectSync();
}


function switchTab(nextTab, opts = {}) {
  if (store.proGradeOpen) {
    setProGradeOpen(false);
  }
  if (previewEditorOpen) {
    setPreviewEditorOpen(false);
  }
  if (nextTab === store.activeTab) {
    if (!opts.fromGlide) snapLiquidTabTo(store.activeTab, false);
    return;
  }
  const dir = (TAB_ORDER[nextTab] || 0) - (TAB_ORDER[store.activeTab] || 0) >= 0 ? 1 : -1;
  store.activeTab = nextTab;
  setMdnsDiscoveryActive(nextTab === "settings");
  const shell = $("app-shell");
  if (shell) shell.dataset.activeTab = nextTab;
  document.querySelectorAll("#studio-tab-group .tab-btn").forEach((b) => {
    const isAct = b.dataset.tab === nextTab;
    b.classList.toggle("active", isAct);
    b.setAttribute("aria-selected", isAct ? "true" : "false");
  });

  if (!opts.fromGlide) {
    snapLiquidTabTo(nextTab, false);
    hideTabHoverSheen();
  }

  TAB_KEYS.forEach((t) => {
    const p = $(`panel-${t}`);
    p.getAnimations?.().forEach((a) => a.cancel());
    if (t === nextTab) {
      p.classList.remove("hidden");
      if (!prefersReducedMotion()) {
        p.animate(
          [
            { opacity: 0, transform: `translate3d(${dir * 22}px, 0, 0) scale(0.992)` },
            { opacity: 1, transform: "translate3d(0, 0, 0) scale(1)" },
          ],
          {
            duration: 320,
            easing: "cubic-bezier(0.22, 1, 0.36, 1)",
          }
        );
        animateCardCascade(p);
      }
    } else {
      p.classList.add("hidden");
    }
  });
  $("right-col").scrollTop = 0;
}

let rectTimer = null;
function scheduleStageRectSync() {
  if (!store.boot || store.boot.show_setup) return;
  clearTimeout(rectTimer);
  rectTimer = setTimeout(() => {
    const runningWithObs = Boolean(store.boot.is_running && !store.boot.launched_without_obs);
    const effectivePhoto = store.S && (store.S.camera_mode || "video") === "photo" && !runningWithObs;
    const stage = effectivePhoto ? $("photo-viewfinder-stage") : $("preview-stage");
    if (!stage) return;
    const r = stage.getBoundingClientRect();
    const dpr = window.devicePixelRatio || 1;
    invoke("sync_stage_rect", {
      x: Math.round(r.left * dpr),
      y: Math.round(r.top * dpr),
      w: Math.round(r.width * dpr),
      h: Math.round(r.height * dpr),
      visible: !document.hidden && !store.boot.show_setup,
    }).catch(() => {});
  }, 24);
}

function wireEvents() {
  // Setup wizard
  document.querySelectorAll("#setup-preset-grid .preset-card").forEach((card) => {
    card.onclick = () => {
      setupPresetId = card.dataset.preset;
      document.querySelectorAll("#setup-preset-grid .preset-card").forEach((c) => c.classList.toggle("selected", c === card));
    };
  });
  $("btn-setup-skip").onclick = async () => applyBootstrap(await invoke("skip_setup"));
  $("btn-setup-enter").onclick = async () => {
    const payload = await invoke("complete_setup", {
      presetId: setupPresetId,
      dock: $("setup-dock").checked,
      autoObs: $("setup-auto-obs").checked,
      muteMic: $("setup-mute-mic").checked,
      hideTerm: $("setup-hide-term").checked,
      createShortcut: $("setup-shortcut").checked,
      autoDownloadScrcpy: $("setup-auto-scrcpy").checked,
    });
    if (!payload?.tour_dir && !prefersReducedMotion()) {
      const ov = $("setup-overlay");
      if (ov && !ov.classList.contains("hidden")) {
        const anim = ov.animate(
          [
            { opacity: 1, transform: "scale(1)" },
            { opacity: 0, transform: "scale(0.985)" },
          ],
          { duration: 280, easing: "cubic-bezier(0.22, 1, 0.36, 1)" }
        );
        await anim.finished.catch(() => {});
      }
    }
    applyBootstrap(payload);
  };

  // Frameless window controls, titlebar dragging & F11 fullscreen
  $("btn-win-min").onclick = () => invoke("win_minimize").catch(() => {});
  $("btn-win-max").onclick = () => invoke("win_toggle_maximize").catch(() => {});
  $("btn-win-close").onclick = () => invoke("win_close").catch(() => {});

  document.querySelectorAll(".top-bar, .setup-header").forEach((bar) => {
    bar.addEventListener("mousedown", (e) => {
      if (e.button !== 0) return;
      if (e.target.closest("button, input, select, a, .cselect, .mode-notch, .win-controls")) return;
      if (e.detail === 2) {
        invoke("win_toggle_maximize").catch(() => {});
      } else if (e.detail === 1) {
        invoke("win_start_drag").catch(() => {});
      }
    });
  });

  window.addEventListener("keydown", (e) => {
    if (e.key === "F11") {
      e.preventDefault();
      invoke("win_toggle_fullscreen").catch(() => {});
    }
  });

  // Top bar & Tabs
  const onStartSessionErr = (err) => {
    const msg = String(err || "Could not start camera — see CLI & Logs.");
    showCamToast(msg);
    setCliDrawerOpen(true);
  };
  $("btn-rescan").onclick = () => invoke("scan_devices").catch(() => {});
  $("btn-start-cam-only").onclick = () => invoke("start_session", { skipObs: true }).catch(onStartSessionErr);
  $("btn-open-obs").onclick = () => invoke("open_obs_now").catch((err) => showCamToast(String(err || "OBS Studio not found")));
  $("btn-primary-action").onclick = () =>
    store.boot.is_running ? invoke("stop_session").catch(() => {}) : invoke("start_session", { skipObs: false }).catch(onStartSessionErr);
  $("btn-photo-top-action").onclick = () =>
    store.boot.is_running ? invoke("stop_session").catch(() => {}) : invoke("start_session", { skipObs: true }).catch(onStartSessionErr);
  document.querySelectorAll("#studio-tab-group .tab-btn").forEach((b) => {
    b.onclick = () => {
      if (tabSuppressClick) {
        tabSuppressClick = false;
        return;
      }
      switchTab(b.dataset.tab);
    };
  });
  initMaterialTabBar();
  initMaterialRipples();
  initStudioTooltips();
  $("top-preset-select").onchange = async (e) => applyBootstrap(await invoke("apply_preset", { presetId: e.target.value }));

  $("btn-download-scrcpy-top").onclick = () => invoke("download_latest_scrcpy").catch(() => {});
  $("btn-download-scrcpy-settings").onclick = () => invoke("download_latest_scrcpy").catch(() => {});

  // Top Notch Mode Switcher & Stage Actions
  document.querySelectorAll("#mode-notch [data-cammode]").forEach((b) => {
    b.onclick = () => {
      if (notchSuppressClick) {
        notchSuppressClick = false;
        return;
      }
      switchAppMode(b.dataset.cammode);
    };
  });

  // Photos Camera App UI Controls
  $("cam-shutter-btn").onclick = snapPhotoWithTimer;
  $("cam-torch-btn").onclick = async () => {
    if (store.S.camera_facing === "front") return;
    store.S.camera_torch_mode = store.S.camera_torch_mode === "always" ? "off" : "always";
    await commitSettings(true);
    if (store.boot.is_running && store.boot.launched_without_obs) {
      invoke("apply_live_changes").catch(() => {});
    }
  };
  $("cam-timer-btn").onclick = () => {
    const idx = PHOTO_TIMERS.indexOf(store.photoTimerSec);
    store.photoTimerSec = PHOTO_TIMERS[(idx + 1) % PHOTO_TIMERS.length];
    syncSettingsUi();
  };
  document.querySelectorAll("[data-cam-ar]").forEach((b) => {
    b.onclick = async () => {
      if (store.S.camera_sizing_mode === "ar" && store.S.camera_ar === b.dataset.camAr) return;
      store.S.camera_sizing_mode = "ar";
      store.S.camera_ar = b.dataset.camAr;
      await commitSettings(true);
      if (store.boot.is_running && store.boot.launched_without_obs) {
        invoke("apply_live_changes").catch(() => {});
      }
    };
  });
  $("cam-grid-btn").onclick = () => {
    store.showViewfinderGrid = !store.showViewfinderGrid;
    syncSettingsUi();
  };
  $("cam-mirror-btn").onclick = () => {
    const deg = parseOrientationDeg(store.S.capture_orientation);
    const flipped = (store.S.capture_orientation || "").startsWith("flip");
    store.S.capture_orientation = flipped ? String(deg) : `flip${deg}`;
    commitSettings(true);
  };
  $("cam-fit-toggle-btn").onclick = () => {
    photoFitMode = photoFitMode === "cover" ? "contain" : "cover";
    syncSettingsUi();
    renderPreviewDom();
  };
  document.querySelectorAll("[data-cam-lens]").forEach((b) => {
    b.onclick = async () => {
      const nextLens = b.dataset.camLens;
      if (store.S.camera_facing === nextLens) return;
      store.S.camera_facing = nextLens;
      await commitSettings(true);
      if (store.boot.is_running && store.boot.launched_without_obs) {
        invoke("apply_live_changes").catch(() => {});
      }
    };
  });
  $("cam-flip-btn").onclick = async () => {
    store.S.camera_facing = store.S.camera_facing === "front" ? "back" : "front";
    await commitSettings(true);
    if (store.boot.is_running && store.boot.launched_without_obs) {
      invoke("apply_live_changes").catch(() => {});
    }
  };
  $("btn-cam-apply-now").onclick = () => invoke("apply_live_changes").catch(() => {});
  $("cam-gallery-btn").onclick = () => {
    if (store.proGradeFloating) setProGradeOpen(false);
    const isClosed = $("photo-gallery-drawer")?.classList.contains("hidden");
    setPhotoGalleryOpen(Boolean(isClosed));
  };
  $("cam-folder-btn").onclick = () => invoke("open_photos_dir").catch(() => {});
  $("btn-cam-drawer-folder").onclick = () => invoke("open_photos_dir").catch(() => {});
  $("btn-cam-drawer-close").onclick = () => setPhotoGalleryOpen(false);

  $("btn-dock-cam").onclick = () => invoke("dock_camera_now").then(() => scheduleStageRectSync());
  $("btn-undock-cam").onclick = () => invoke("undock_camera_now");
  $("btn-apply-live").onclick = () => invoke("apply_live_changes").catch(() => {});
  $("btn-revert-live").onclick = async () => applyBootstrap(await invoke("revert_live_changes"));

  document.addEventListener("keydown", (e) => {
    if (e.code === "Space" && !e.repeat) {
      const tag = (document.activeElement?.tagName || "").toLowerCase();
      if (tag === "input" || tag === "textarea" || tag === "select" || tag === "button") return;
      if (store.S && store.S.camera_mode === "photo" && store.boot?.is_running && store.boot?.launched_without_obs) {
        e.preventDefault();
        snapPhotoWithTimer();
      }
    }
  });

  document.querySelectorAll("[data-qframe]").forEach((b) => {
    b.onclick = () => {
      const t = b.dataset.qframe;
      if (t === "ar:16:10") {
        store.S.camera_sizing_mode = "ar";
        store.S.camera_ar = "16:10";
      } else if (t.startsWith("size:")) {
        store.S.camera_sizing_mode = "size";
        store.S.camera_size = t.slice(5);
      }
      commitSettings(true);
    };
  });
  document.querySelectorAll("[data-qfps]").forEach((b) => {
    b.onclick = () => {
      store.S.camera_fps = parseInt(b.dataset.qfps, 10);
      commitSettings(true);
    };
  });

  // Camera & Audio
  $("cam-facing").onchange = (e) => { store.S.camera_facing = e.target.value; commitSettings(true); };
  $("cam-sizing-mode").onchange = (e) => { store.S.camera_sizing_mode = e.target.value; commitSettings(true); };
  document.querySelectorAll("[data-ar]").forEach((b) => {
    b.onclick = () => { store.S.camera_sizing_mode = "ar"; store.S.camera_ar = b.dataset.ar; commitSettings(true); };
  });
  $("cam-ar-input").oninput = (e) => { store.S.camera_ar = e.target.value; commitSettings(false); };
  $("cam-ar-input").onchange = () => commitSettings(true);
  document.querySelectorAll("[data-res]").forEach((b) => {
    b.onclick = () => { store.S.camera_sizing_mode = "size"; store.S.camera_size = b.dataset.res; commitSettings(true); };
  });
  $("cam-size-input").oninput = (e) => { store.S.camera_size = e.target.value; commitSettings(false); };
  $("cam-size-input").onchange = () => commitSettings(true);
  document.querySelectorAll("[data-fps]").forEach((b) => {
    b.onclick = () => { store.S.camera_fps = parseInt(b.dataset.fps, 10); commitSettings(true); };
  });
  $("cam-fps-input").onchange = (e) => { store.S.camera_fps = parseInt(e.target.value || "0", 10) || 0; commitSettings(true); };

  const updateCaptureOrient = () => {
    const deg = $("cam-rotation").value;
    const flip = $("cam-mirror").checked;
    store.S.capture_orientation = flip ? `flip${deg}` : deg;
    commitSettings(true);
  };
  $("cam-rotation").onchange = updateCaptureOrient;
  $("cam-mirror").onchange = updateCaptureOrient;
  $("cam-lock-orient").onchange = (e) => { store.S.capture_orientation_lock = e.target.checked; commitSettings(true); };

  document.querySelectorAll(".torch-btn").forEach((b) => {
    b.onclick = () => { store.S.camera_torch_mode = b.dataset.torch; commitSettings(true); };
  });
  $("audio-enabled").onchange = (e) => { store.S.audio_enabled = e.target.checked; commitSettings(true); };
  $("audio-source").onchange = (e) => { store.S.audio_source = e.target.value; commitSettings(true); };
  $("audio-no-playback").onchange = (e) => { store.S.no_audio_playback = e.target.checked; commitSettings(true); };

  // Pro Camera Drawer
  document.querySelectorAll("[data-codec]").forEach((b) => {
    b.onclick = () => { store.S.video_codec = b.dataset.codec; commitSettings(true); };
  });
  $("slider-bitrate").oninput = (e) => {
    store.S.video_bitrate_mbps = parseInt(e.target.value, 10);
    $("input-bitrate").value = store.S.video_bitrate_mbps;
    $("lbl-bitrate").textContent = `${store.S.video_bitrate_mbps} Mbps`;
    updateRangeFill(e.target);
    debounceCommitSettings(false);
  };
  $("slider-bitrate").onchange = () => commitSettings(true);
  $("input-bitrate").onchange = (e) => { store.S.video_bitrate_mbps = Math.max(2, Math.min(120, parseInt(e.target.value || "16", 10) || 16)); commitSettings(true); };
  document.querySelectorAll("[data-gop]").forEach((b) => { b.onclick = () => { store.S.gop_seconds = parseInt(b.dataset.gop, 10); commitSettings(true); }; });
  $("input-max-fps").onchange = (e) => { store.S.max_fps = parseInt(e.target.value || "0", 10) || 0; commitSettings(true); };
  $("input-video-buf").onchange = (e) => { store.S.video_buffer_ms = parseInt(e.target.value || "0", 10) || 0; commitSettings(true); };
  $("chk-h264-high").onchange = (e) => { store.S.h264_high_profile = e.target.checked; commitSettings(true); };
  $("chk-high-speed").onchange = (e) => { store.S.camera_high_speed = e.target.checked; commitSettings(true); };
  $("chk-ignore-enc").onchange = (e) => { store.S.ignore_encoder_constraints = e.target.checked; commitSettings(true); };
  $("chk-print-fps").onchange = (e) => { store.S.print_fps = e.target.checked; commitSettings(true); };
  document.querySelectorAll("[data-camsel]").forEach((b) => { b.onclick = () => { store.S.camera_select_mode = b.dataset.camsel; populateProbedSizesForActiveCamera(store.lastProbedCameras); commitSettings(true); }; });
  $("input-camera-id").onchange = (e) => { store.S.camera_id = e.target.value.trim(); populateProbedSizesForActiveCamera(store.lastProbedCameras); commitSettings(true); };
  if ($("probed-camera-select")) {
    $("probed-camera-select").onchange = (e) => {
      const id = (e.target.value || "").trim();
      if (id) {
        store.S.camera_select_mode = "id";
        store.S.camera_id = id;
      } else {
        store.S.camera_select_mode = "facing";
      }
      populateProbedSizesForActiveCamera(store.lastProbedCameras);
      commitSettings(true);
    };
  }
  if ($("cam-probed-sizes")) {
    $("cam-probed-sizes").onchange = (e) => {
      const sz = (e.target.value || "").trim();
      if (!sz) return;
      store.S.camera_sizing_mode = "size";
      store.S.camera_size = sz;
      commitSettings(true);
    };
  }
  if ($("probed-video-encoder")) {
    $("probed-video-encoder").onchange = (e) => {
      store.S.video_encoder = (e.target.value || "").trim();
      commitSettings(true);
    };
  }
  if ($("probed-audio-encoder")) {
    $("probed-audio-encoder").onchange = (e) => {
      store.S.audio_encoder = (e.target.value || "").trim();
      commitSettings(true);
    };
  }
  $("slider-angle").oninput = (e) => {
    store.S.angle = parseFloat(e.target.value);
    $("input-angle").value = Number(store.S.angle || 0).toFixed(1);
    $("lbl-angle").textContent = `${Number(store.S.angle || 0).toFixed(1)}°`;
    updateRangeFill(e.target);
    setSpringTargets(store.S);
    debounceCommitSettings(false);
  };
  $("slider-angle").onchange = () => commitSettings(true);
  $("input-angle").onchange = (e) => { store.S.angle = Math.max(-15, Math.min(15, parseFloat(e.target.value || "0") || 0)); commitSettings(true); };
  $("btn-reset-angle").onclick = () => { store.S.angle = 0; commitSettings(true); };
  $("chk-crop-enabled").onchange = (e) => { store.S.crop_enabled = e.target.checked; commitSettings(true); };
  $("input-hw-crop").onchange = (e) => { store.S.crop = e.target.value; commitSettings(true); };
  $("audio-codec").onchange = (e) => { store.S.audio_codec = e.target.value; commitSettings(true); };
  document.querySelectorAll("[data-ab]").forEach((b) => { b.onclick = () => { store.S.audio_bitrate_kbps = parseInt(b.dataset.ab, 10); commitSettings(true); }; });

  // OBS & Framing
  const updateObsRangeReadout = (id, val) => {
    if (id === "slider-zoom") $("lbl-zoom").textContent = `${Number(val).toFixed(2)}x`;
    else if (id === "slider-pan-x") $("lbl-pan-x").textContent = `${Math.round(val * 100)}%`;
    else if (id === "slider-pan-y") $("lbl-pan-y").textContent = `${Math.round(val * 100)}%`;
    else if (id === "slider-bri") $("lbl-bri").textContent = Number(val).toFixed(2);
    else if (id === "slider-con") $("lbl-con").textContent = Number(val).toFixed(2);
    else if (id === "slider-sat") $("lbl-sat").textContent = Number(val).toFixed(2);
  };
  const wireObsRange = (id, key, onDrag) => {
    const el = $(id);
    el.oninput = (e) => {
      store.S[key] = parseFloat(e.target.value);
      updateObsRangeReadout(id, store.S[key]);
      updateRangeFill(e.target);
      setSpringTargets(store.S);
      onDrag();
      debounceCommitSettings(false);
    };
    el.onchange = () => { commitSettings(true); onDrag(); };
  };
  wireObsRange("slider-zoom", "live_zoom", debounceObsFraming);
  wireObsRange("slider-pan-x", "live_pan_x", debounceObsFraming);
  wireObsRange("slider-pan-y", "live_pan_y", debounceObsFraming);
  wireObsRange("slider-bri", "obs_color_brightness", debounceObsColor);
  wireObsRange("slider-con", "obs_color_contrast", debounceObsColor);
  wireObsRange("slider-sat", "obs_color_saturation", debounceObsColor);

  $("btn-reset-framing").onclick = () => {
    store.S.live_zoom = 1; store.S.live_pan_x = 0; store.S.live_pan_y = 0;
    store.S.live_crop_left = 0; store.S.live_crop_right = 0; store.S.live_crop_top = 0; store.S.live_crop_bottom = 0;
    commitSettings(true); debounceObsFraming();
  };
  $("btn-reset-color").onclick = () => {
    store.S.obs_color_brightness = 0; store.S.obs_color_contrast = 0; store.S.obs_color_saturation = 0;
    commitSettings(true); debounceObsColor();
  };
  document.querySelectorAll("[data-qcrop]").forEach((b) => {
    b.onclick = async () => {
      document.querySelectorAll("[data-qcrop]").forEach((x) => x.classList.toggle("active", x === b));
      const k = b.dataset.qcrop;
      const aspect =
        k === "16:9" ? 16 / 9 :
        k === "4:3" ? 4 / 3 :
        k === "1:1" ? 1.0 :
        k === "4:5" ? 0.8 :
        0.0;
      try {
        const updated = await invoke("obs_apply_aspect_crop", { aspectRatio: aspect });
        if (updated) {
          store.S.live_crop_left = updated.live_crop_left;
          store.S.live_crop_right = updated.live_crop_right;
          store.S.live_crop_top = updated.live_crop_top;
          store.S.live_crop_bottom = updated.live_crop_bottom;
          syncSettingsUi();
        }
      } catch (err) {
        showCamToast(String(err || "Could not apply aspect crop"));
      }
    };
  });
  const wireCropEdge = (id, key) => {
    $(id).onchange = (e) => { store.S[key] = Math.max(0, parseInt(e.target.value || "0", 10) || 0); commitSettings(true); debounceObsFraming(); };
  };
  wireCropEdge("crop-left", "live_crop_left");
  wireCropEdge("crop-right", "live_crop_right");
  wireCropEdge("crop-top", "live_crop_top");
  wireCropEdge("crop-bottom", "live_crop_bottom");

  $("btn-obs-connect").onclick = async () => {
    renderObsSources(await invoke("obs_connect"));
    syncObsOutputButtons(true);
  };
  $("btn-obs-refresh").onclick = async () => renderObsSources(await invoke("obs_refresh_sources"));
  $("btn-obs-vcam-toggle").onclick = async () => {
    try {
      await invoke("obs_toggle_virtual_cam");
      syncObsOutputButtons(true);
    } catch (_) {}
  };
  $("btn-obs-rec-toggle").onclick = async () => {
    try {
      await invoke("obs_toggle_record");
      syncObsOutputButtons(true);
    } catch (_) {}
  };
  wireObsExtraControls();
  hotkeysShotsCtrl.wireHotkeysAndShotsEvents();
  wireMediaExtras();
  wireV12SettingsControls();
  $("obs-source-select").onchange = (e) => {
    store.S.obs_target_source = e.target.value;
    commitSettings(true);
    invoke("obs_select_source", { sourceName: e.target.value }).catch(() => {});
  };
  $("obs-source-input").onchange = (e) => {
    store.S.obs_target_source = e.target.value;
    commitSettings(true);
    invoke("obs_select_source", { sourceName: e.target.value }).catch(() => {});
  };
  if ($("chk-obs-remote")) {
    $("chk-obs-remote").onchange = (e) => { store.S.obs_use_remote = e.target.checked; commitSettings(true); };
  }
  if ($("input-obs-host")) {
    $("input-obs-host").onchange = (e) => { store.S.obs_host = e.target.value.trim() || "127.0.0.1"; commitSettings(true); };
  }
  if ($("input-obs-port")) {
    $("input-obs-port").onchange = (e) => {
      const p = parseInt(e.target.value || "4455", 10);
      store.S.obs_port = p >= 1 && p <= 65535 ? p : 4455;
      commitSettings(true);
    };
  }
  if ($("input-obs-password")) {
    $("input-obs-password").onchange = (e) => { store.S.obs_password = e.target.value; commitSettings(true); };
  }
  if ($("chk-obs-wss")) {
    $("chk-obs-wss").onchange = (e) => { store.S.obs_use_wss = e.target.checked; commitSettings(true); };
  }
  $("chk-auto-obs").onchange = (e) => { store.S.auto_open_obs = e.target.checked; commitSettings(true); };
  $("chk-hide-term").onchange = (e) => { store.S.hide_terminal_window = e.target.checked; commitSettings(true); };
  $("obs-window-mode").onchange = (e) => { store.S.camera_window_mode = e.target.value; commitSettings(true); scheduleStageRectSync(); };
  $("obs-win-title").onchange = (e) => { store.S.window_title = e.target.value; commitSettings(true); };
  $("btn-copy-title").onclick = () => navigator.clipboard?.writeText(store.S.window_title || "ScrcpyCam-OBS");

  $("obs-scene-name").onchange = (e) => { store.S.obs_scene_name = e.target.value; commitSettings(true); };
  $("chk-obs-vcam").onchange = (e) => { store.S.obs_start_virtual_cam = e.target.checked; commitSettings(true); };
  $("chk-obs-rec").onchange = (e) => { store.S.obs_start_recording = e.target.checked; commitSettings(true); };
  $("chk-keep-active").onchange = (e) => { store.S.keep_active = e.target.checked; commitSettings(true); };
  $("chk-borderless").onchange = (e) => { store.S.window_borderless = e.target.checked; commitSettings(true); };
  $("chk-aot").onchange = (e) => { store.S.always_on_top = e.target.checked; commitSettings(true); };
  $("chk-fullscreen").onchange = (e) => { store.S.fullscreen = e.target.checked; commitSettings(true); };
  $("win-w").onchange = (e) => { store.S.window_width = parseInt(e.target.value || "0", 10) || 0; commitSettings(true); };
  $("win-h").onchange = (e) => { store.S.window_height = parseInt(e.target.value || "0", 10) || 0; commitSettings(true); };
  $("render-driver").onchange = (e) => {
    const v = (e.target.value || "").trim().toLowerCase();
    store.S.render_driver = v === "auto" ? "" : v;
    commitSettings(true);
  };
  $("bg-color").onchange = (e) => { store.S.background_color = e.target.value; commitSettings(true); };

  // Recordings
  $("rec-enabled").onchange = (e) => { store.S.record_enabled = e.target.checked; commitSettings(true); };
  $("btn-browse-rec").onclick = async () => {
    const dir = await invoke("pick_record_dir");
    if (dir) { $("rec-dir").value = dir; store.boot.config.record_dir = dir; commitSettings(false); }
  };
  $("btn-open-rec-dir").onclick = () => invoke("open_record_dir").catch(() => {});
  $("rec-format").onchange = (e) => { store.S.record_format = e.target.value; commitSettings(true); };
  $("rec-orientation").onchange = (e) => { store.S.record_orientation = e.target.value; commitSettings(true); };
  $("rec-template").oninput = (e) => { store.S.record_filename_template = e.target.value; commitSettings(false); };
  $("rec-template").onchange = () => commitSettings(true);
  document.querySelectorAll("[data-token]").forEach((b) => {
    b.onclick = () => { store.S.record_filename_template = `${store.S.record_filename_template || "YT"}${b.dataset.token}`; commitSettings(true); };
  });
  $("rec-time-limit").onchange = (e) => { store.S.time_limit_sec = parseInt(e.target.value || "0", 10) || 0; commitSettings(true); };
  $("rec-no-playback").onchange = (e) => { store.S.no_playback = e.target.checked; commitSettings(true); };
  $("btn-refresh-recs").onclick = async () => renderRecordings(await invoke("list_recordings"));
  $("btn-remux-rec").onclick = async () => store.selectedRecPath && renderRecordings(await invoke("remux_recording", { path: store.selectedRecPath }));
  $("btn-grade-rec").onclick = async () => {
    if (!store.selectedRecPath) return;
    const btn = $("btn-grade-rec");
    btn.disabled = true;
    btn.textContent = "Exporting...";
    try {
      renderRecordings(await invoke("export_graded_recording", { path: store.selectedRecPath }));
    } catch (_) {
    } finally {
      btn.textContent = "Export Graded MP4";
      syncGradeUi();
    }
  };
  $("btn-open-rec-file").onclick = () => store.selectedRecPath && invoke("reveal_in_explorer", { path: store.selectedRecPath }).catch(() => {});
  $("btn-del-rec").onclick = async () => {
    if (!store.selectedRecPath) return;
    const name = store.selectedRecPath.split(/[/\\]/).pop() || store.selectedRecPath;
    if (!(await askConfirm("Move recording to Recycle Bin?", `Move "${name}" to the Recycle Bin? You can restore it later.`))) return;
    try {
      renderRecordings(await invoke("delete_recording", { path: store.selectedRecPath }));
    } catch (err) {
      showCamToast(String(err || "Could not delete recording"));
    }
  };

  // Settings
  $("btn-reopen-setup").onclick = async () => {
    await invoke("reopen_setup");
    store.boot.show_setup = true;
    const ov = $("setup-overlay");
    ov.classList.remove("hidden");
    $("app-shell").classList.add("hidden");
    animateReveal(ov, "translate3d(0, 10px, 0) scale(0.99)", 300);
  };
  $("conn-mode").onchange = (e) => { store.S.connection_mode = e.target.value; commitSettings(true); };
  $("target-device").onchange = (e) => { store.S.serial = e.target.value; commitSettings(true); };
  $("btn-scan-dev").onclick = () => invoke("scan_devices").catch(() => {});
  $("btn-probe-phone").onclick = async () => {
    const res = await invoke("probe_phone_full");
    if (res.raw_output) $("raw-probe-output").textContent = res.raw_output;
    $("probe-summary").textContent = res.ok ? `Loaded ${res.cameras.length} lens(es) cleanly.` : (res.error_message || "Probe failed.");
    if (res.ok) {
      populateProbedControls(res.cameras || [], res.video_encoders || [], res.audio_encoders || []);
    }
  };
  $("btn-save-preset").onclick = async () => {
    const name = $("new-preset-name").value.trim();
    if (!name) return;
    const next = await invoke("save_custom_preset", { name, settings: store.S });
    $("new-preset-name").value = "";
    applyBootstrap(next);
  };
  $("btn-del-preset").onclick = async () => {
    try {
      const next = await invoke("delete_custom_preset", { presetId: store.boot.active_preset_id });
      applyBootstrap(next);
    } catch (_) {}
  };
  $("chk-remember-per-device").onchange = (e) => {
    invoke("set_remember_per_device", { enabled: e.target.checked }).catch(() => {});
  };
  wireWirelessEvents({ commitSettings });
  window.addEventListener("beforeunload", () => setMdnsDiscoveryActive(false));
  window.addEventListener("resize", () => clampFloatingRect($("photo-grade-floating-host")));
  document.addEventListener("keydown", (e) => {
    if (e.key !== "Tab") return;
    const modalIds = ["confirm-modal", "wifi-qr-modal", "photo-lightbox", "photo-grade-floating-host", "setup-overlay"];
    const activeModal = modalIds.map((id) => $(id)).find((el) => el && !el.classList.contains("hidden"));
    if (!activeModal) return;
    const focusables = Array.from(
      activeModal.querySelectorAll('button:not([disabled]), input:not([disabled]), select:not([disabled]), textarea:not([disabled]), [tabindex="0"]')
    ).filter((el) => el.offsetParent !== null);
    if (!focusables.length) return;
    const first = focusables[0];
    const last = focusables[focusables.length - 1];
    if (e.shiftKey && document.activeElement === first) {
      e.preventDefault();
      last.focus();
    } else if (!e.shiftKey && document.activeElement === last) {
      e.preventDefault();
      first.focus();
    }
  });

  $("btn-check-updates").onclick = async () => {
    const btn = $("btn-check-updates");
    btn.textContent = "Checking...";
    try {
      const info = await invoke("check_app_update");
      renderUpdatePill(info);
      $("shortcut-status").textContent = info.check_error
        ? `Update check failed: ${info.check_error}`
        : info.has_update
          ? info.can_self_update
            ? `Update available: v${info.latest_version} (current v${info.current_version}) — click 'Update to v${info.latest_version}' for 1-click install.`
            : `Update available: v${info.latest_version} (current v${info.current_version}). Click the top-bar badge to open GitHub Releases.`
          : `You are up to date (v${info.current_version}).`;
    } catch (_) {
      $("shortcut-status").textContent = "Could not check GitHub Releases right now.";
    } finally {
      btn.textContent = "Check Updates";
    }
  };
  $("btn-update-pill").onclick = triggerOneClickUpdate;
  $("btn-install-update")?.addEventListener("click", triggerOneClickUpdate);
  $("cam-guide-btn").onclick = () => {
    const order = ["off", "9:16", "4:5", "1:1", "2.39:1"];
    const next = order[(order.indexOf(photoGuideMode) + 1) % order.length];
    photoGuideMode = next;
    renderSafeFrameGuide();
  };
  $("cam-zebra-btn").onclick = () => {
    store.photoZebrasEnabled = !store.photoZebrasEnabled;
    $("cam-zebra-btn").classList.toggle("active", store.photoZebrasEnabled);
    schedulePreviewRender(true);
  };
  $("btn-lightbox-close").onclick = closePhotoLightbox;
  $("btn-lightbox-open").onclick = () => store.lightboxPhotoItem && invoke("open_path", { path: store.lightboxPhotoItem.full_path }).catch(() => {});
  $("btn-lightbox-del").onclick = async () => {
    if (!store.lightboxPhotoItem) return;
    if (!(await askConfirm("Move photo to Recycle Bin?", `Move "${store.lightboxPhotoItem.name}" to the Recycle Bin? You can restore it later.`))) return;
    try {
      const list = await invoke("delete_photo", { path: store.lightboxPhotoItem.full_path });
      renderPhotos(list);
      closePhotoLightbox();
    } catch (err) {
      showCamToast(String(err || "Could not delete photo"));
    }
  };
  $("btn-lightbox-copy").onclick = async () => {
    const img = $("lightbox-img");
    if (!img?.src || !navigator.clipboard?.write) return;
    try {
      const res = await fetch(img.src);
      const blob = await res.blob();
      await navigator.clipboard.write([new ClipboardItem({ [blob.type || "image/png"]: blob })]);
      showCamToast("Copied image to clipboard");
    } catch (_) {
      showCamToast("Clipboard copy unavailable");
    }
  };
  $("photo-lightbox").addEventListener("click", (e) => {
    if (e.target === $("photo-lightbox")) closePhotoLightbox();
  });
  const holdRawBtn = $("btn-grade-hold-raw");
  if (holdRawBtn) {
    const setRaw = (on) => {
      if (store.gradeHoldRaw === on) return;
      store.gradeHoldRaw = on;
      holdRawBtn.classList.toggle("is-raw", on);
      schedulePreviewRender(true);
    };
    holdRawBtn.addEventListener("pointerdown", (e) => { if (e.button === 0) setRaw(true); });
    ["pointerup", "pointercancel", "pointerleave"].forEach((ev) => holdRawBtn.addEventListener(ev, () => setRaw(false)));
  }
  $("btn-save-look").onclick = () => {
    const bar = $("save-look-bar");
    const openNow = bar.classList.contains("hidden");
    animateHiddenToggle(bar, openNow, "translate3d(0, -8px, 0) scale(0.98)", 240);
    if (openNow) $("input-look-name").focus();
  };
  $("btn-save-look-cancel").onclick = () => {
    $("save-look-bar").classList.add("hidden");
    $("input-look-name").value = "";
  };
  $("btn-save-look-confirm").onclick = async () => {
    const name = ($("input-look-name").value || "").trim();
    if (!name) return;
    try {
      const next = await invoke("save_color_look", { name, grade: ensureGradeObj() });
      renderSavedLooks(next);
      const lastChip = $("grade-saved-looks")?.lastElementChild;
      if (lastChip) animateReveal(lastChip, "scale(0.86)", 240);
      $("input-look-name").value = "";
      $("save-look-bar").classList.add("hidden");
    } catch (_) {}
  };
  $("btn-install-shortcuts").onclick = async () => {
    const msg = await invoke("install_shortcuts");
    $("shortcut-status").textContent = msg;
  };
  document.querySelectorAll("[data-browse]").forEach((b) => {
    b.onclick = async () => {
      const path = await invoke("pick_tool_path", { kind: b.dataset.browse });
      if (path) $(`path-${b.dataset.browse}`).value = path;
    };
  });
  $("btn-autodetect-tools").onclick = async () => {
    const res = await invoke("auto_detect_tools");
    renderBinaries(res.binaries, res.tools_status_label);
  };
  $("btn-save-tools").onclick = async () => {
    const res = await invoke("save_tool_paths", {
      scrcpy: $("path-scrcpy").value,
      obs: $("path-obs").value,
      adb: $("path-adb").value,
      ffmpeg: $("path-ffmpeg").value,
    });
    renderBinaries(res.binaries, res.tools_status_label);
  };
  $("input-extra-args").onchange = (e) => { store.S.extra_args = e.target.value; commitSettings(true); };

  $("btn-open-photos-dir").onclick = () => invoke("open_photos_dir").catch(() => {});
  $("btn-refresh-photos").onclick = async () => renderPhotos(await invoke("list_photos"));
  $("btn-open-photo").onclick = () => {
    if (store.selectedPhotoPath) invoke("open_path", { path: store.selectedPhotoPath }).catch(() => {});
  };
  $("btn-del-photo").onclick = async () => {
    if (!store.selectedPhotoPath) return;
    const name = store.selectedPhotoPath.split(/[/\\]/).pop() || store.selectedPhotoPath;
    if (!(await askConfirm("Move photo to Recycle Bin?", `Move "${name}" to the Recycle Bin? You can restore it later.`))) return;
    try {
      renderPhotos(await invoke("delete_photo", { path: store.selectedPhotoPath }));
    } catch (err) {
      showCamToast(String(err || "Could not delete photo"));
    }
  };

  // Expandable Drawers & Bottom CLI Drawer
  document.querySelectorAll(".drawer-header").forEach((btn) => {
    btn.onclick = () => $(btn.dataset.drawer).classList.toggle("open");
  });
  $("btn-toggle-cli").onclick = () => {
    const isClosed = $("cli-drawer-panel")?.classList.contains("hidden");
    setCliDrawerOpen(Boolean(isClosed));
  };
  $("btn-clear-logs").onclick = () => { $("console-well").innerHTML = ""; invoke("clear_logs").catch(() => {}); };
  $("btn-focus-cam").onclick = () => invoke("focus_camera_window").catch(() => {});
  $("btn-copy-cli").onclick = () => navigator.clipboard?.writeText($("cli-preview-input").value || "");
  $("btn-export-bat").onclick = () => invoke("export_bat_script").catch(() => {});

  // Pro Color Grade & Interactive Layer / Color Wheel Orb
  $("btn-open-pro-grade").onclick = () => {
    store.orbPrimaryLayer = "grade";
    setProGradeOpen(true, "video");
  };
  $("btn-grade-close").onclick = () => setProGradeOpen(false);
  $("cam-open-grade-btn").onclick = () => {
    if (store.proGradeOpen && store.proGradeFloating) {
      setProGradeOpen(false);
    } else {
      store.orbPrimaryLayer = "grade";
      setProGradeOpen(true, "photo");
    }
  };

  const pickBaseTabs = () => {
    store.layerPickerPinned = false;
    store.orbIgnoreHoverUntilLeave = true;
    if (store.proGradeOpen) setProGradeOpen(false);
    if (previewEditorOpen) setPreviewEditorOpen(false);
    update3dStackVisuals();
  };
  const pickColorGradeLayer = () => {
    store.orbPrimaryLayer = "grade";
    store.layerPickerPinned = false;
    store.orbIgnoreHoverUntilLeave = true;
    setProGradeOpen(true, "video");
  };
  const pickPreviewLayer = () => {
    store.layerPickerPinned = false;
    store.orbIgnoreHoverUntilLeave = true;
    setPreviewEditorOpen(true);
  };

  $("btn-pick-layer-base")?.addEventListener("click", (e) => {
    e.stopPropagation();
    pickBaseTabs();
  });
  $("btn-pick-layer-grade")?.addEventListener("click", (e) => {
    e.stopPropagation();
    pickColorGradeLayer();
  });
  $("btn-pick-layer-preview")?.addEventListener("click", (e) => {
    e.stopPropagation();
    pickPreviewLayer();
  });

  // Direct clicks on the floating 3D stacked tiles
  $("grade-layer-effects")?.addEventListener("click", (e) => {
    if (!is3dLayerVisible()) return;
    e.stopPropagation();
    pickColorGradeLayer();
  });
  $("grade-layer-main")?.addEventListener("click", (e) => {
    if (!is3dLayerVisible()) return;
    if (e.target.closest("#grade-split-handle")) return;
    const stack = $("grade-3d-stack");
    const isCamActive = Boolean(store.boot?.is_running || stack?.dataset?.simCam === "1");
    if (isCamActive) return;
    e.stopPropagation();
    pickPreviewLayer();
  });
  $("grade-layer-backdrop")?.addEventListener("click", (e) => {
    if (!is3dLayerVisible()) return;
    const stack = $("grade-3d-stack");
    const isCamActive = Boolean(store.boot?.is_running || stack?.dataset?.simCam === "1");
    if (!isCamActive) return;
    e.stopPropagation();
    pickPreviewLayer();
  });

  // Smooth hover bridge strictly between orb/picker-tray and floating 3D tiles
  // (NEVER triggered when hovering Before/After, Split, or 3D Stack toolbar!)
  const scheduleHoverRelease = () => {
    clearTimeout(hoverGraceTimer);
    hoverGraceTimer = setTimeout(() => {
      if (!store.orbHovered && !stackHovered && !store.orbHolding) {
        store.orbIgnoreHoverUntilLeave = false;
        update3dStackVisuals();
      }
    }, 210);
  };

  const gradeOrb = $("btn-grade-orb");
  const layerTray = $("layer-picker-tray");
  const gradeToolbar = $("grade-preview-toolbar");

  if (gradeOrb) {
    gradeOrb.addEventListener("pointerenter", () => {
      clearTimeout(hoverGraceTimer);
      store.orbHovered = true;
      store.orbIgnoreHoverUntilLeave = false;
      update3dStackVisuals();
    });
    gradeOrb.addEventListener("pointerleave", () => {
      store.orbHovered = false;
      scheduleHoverRelease();
    });
  }

  if (layerTray) {
    layerTray.addEventListener("pointerenter", () => {
      if (!layerTray.classList.contains("open")) return;
      clearTimeout(hoverGraceTimer);
      store.orbHovered = true;
      update3dStackVisuals();
    });
    layerTray.addEventListener("pointerleave", () => {
      store.orbHovered = false;
      scheduleHoverRelease();
    });
  }

  if (gradeToolbar) {
    gradeToolbar.addEventListener("pointerenter", () => {
      clearTimeout(hoverGraceTimer);
      store.orbHovered = false;
      stackHovered = false;
      update3dStackVisuals();
    });
  }

  document.addEventListener("pointerdown", (e) => {
    if (!store.layerPickerPinned) return;
    if (e.target.closest("#grade-orb-dock, #grade-3d-stack")) return;
    store.layerPickerPinned = false;
    update3dStackVisuals();
  });

  const stack3d = $("grade-3d-stack");
  if (stack3d) {
    stack3d.addEventListener("pointerenter", () => {
      if (!is3dLayerVisible() && !previewEditorOpen) return;
      clearTimeout(hoverGraceTimer);
      stackHovered = true;
      store.orbIgnoreHoverUntilLeave = false;
      update3dStackVisuals();
    });
    stack3d.addEventListener("pointerleave", () => {
      stackHovered = false;
      scheduleHoverRelease();
    });
  }

  // Orb interactions:
  // - Hover (orb only): fans isometric 3D stack + unified mouse-reactive tilt
  // - Tap (< 420ms & < 14px drag): NEVER twitches into hold!
  //     * on Pro Color Grade -> cleanly swaps dock to [Base Tabs | Preview] (tap again restores toolbar)
  //     * on Preview Canvas -> returns cleanly to Base Tabs
  //     * on Base Tabs -> pins/unpins [Color Grade | Preview] + 3D tiles
  // - Press & Hold (>= 420ms) OR Press & Drag (>= 14px): engages intense mouse-reactive 3D tilt;
  //   release eases back and leaves current page unchanged!
  if (gradeOrb) {
    const ORB_HOLD_DELAY_MS = 420;
    const ORB_DRAG_THRESHOLD_PX = 14;
    let orbPress = null;

    const enterOrbHold = (clientX, clientY) => {
      if (!orbPress || orbHoldTriggered) return;
      clearTimeout(orbHoldTimer);
      orbHoldTimer = null;
      orbHoldTriggered = true;
      store.orbHolding = true;
      gradeOrb.classList.add("is-holding");
      try { gradeOrb.setPointerCapture(orbPress.pointerId); } catch (_) {}
      update3dStackVisuals();
      applyOrbHoldMotion(clientX, clientY);
    };

    const onWindowOrbMove = (e) => {
      if (!orbPress || e.pointerId !== orbPress.pointerId) return;
      orbPress.lastX = e.clientX;
      orbPress.lastY = e.clientY;
      if (store.orbHolding) {
        applyOrbHoldMotion(e.clientX, e.clientY);
        return;
      }
      const dist = Math.hypot(e.clientX - orbPress.startX, e.clientY - orbPress.startY);
      if (dist >= ORB_DRAG_THRESHOLD_PX) {
        enterOrbHold(e.clientX, e.clientY);
      } else if (is3dLayerVisible()) {
        apply3dMouseFromClient(e.clientX, e.clientY, false);
      }
    };

    const finishOrbPointer = (e, isCancel) => {
      if (!orbPress || e.pointerId !== orbPress.pointerId) return;
      const pressedId = orbPress.pointerId;
      orbPress = null;
      window.removeEventListener("pointermove", onWindowOrbMove);
      window.removeEventListener("pointerup", onWindowOrbUp);
      window.removeEventListener("pointercancel", onWindowOrbCancel);
      clearTimeout(orbHoldTimer);
      orbHoldTimer = null;
      try {
        if (gradeOrb.hasPointerCapture?.(pressedId)) gradeOrb.releasePointerCapture(pressedId);
      } catch (_) {}
      gradeOrb.classList.remove("is-holding");

      if (orbHoldTriggered || isCancel) {
        // Released after press & hold / drag -> ease intense 3D stack back, keep current page untouched!
        store.orbHolding = false;
        orbHoldTriggered = false;
        reset3dMouseTiltVars();
        update3dStackVisuals();
        return;
      }

      // Clean tap behavior
      if (store.proGradeOpen) {
        // Toggle [Base Tabs | Preview] switcher right beside the Color Wheel!
        store.layerPickerPinned = !store.layerPickerPinned;
        store.orbIgnoreHoverUntilLeave = false;
        update3dStackVisuals();
      } else if (previewEditorOpen) {
        store.orbIgnoreHoverUntilLeave = true;
        store.layerPickerPinned = false;
        setPreviewEditorOpen(false);
        update3dStackVisuals();
      } else {
        store.layerPickerPinned = !store.layerPickerPinned;
        store.orbIgnoreHoverUntilLeave = !store.layerPickerPinned;
        update3dStackVisuals();
      }
    };

    const onWindowOrbUp = (e) => finishOrbPointer(e, false);
    const onWindowOrbCancel = (e) => finishOrbPointer(e, true);

    gradeOrb.addEventListener("pointerdown", (e) => {
      if (e.button !== 0) return;
      e.preventDefault();
      window.removeEventListener("pointermove", onWindowOrbMove);
      window.removeEventListener("pointerup", onWindowOrbUp);
      window.removeEventListener("pointercancel", onWindowOrbCancel);
      clearTimeout(orbHoldTimer);
      orbHoldTriggered = false;
      const r = gradeOrb.getBoundingClientRect();
      orbHoldOrigin = { x: r.left + r.width * 0.5, y: r.top + r.height * 0.5 };
      orbPress = {
        pointerId: e.pointerId,
        startX: e.clientX,
        startY: e.clientY,
        lastX: e.clientX,
        lastY: e.clientY,
      };
      window.addEventListener("pointermove", onWindowOrbMove);
      window.addEventListener("pointerup", onWindowOrbUp);
      window.addEventListener("pointercancel", onWindowOrbCancel);
      orbHoldTimer = setTimeout(() => {
        if (!orbPress) return;
        enterOrbHold(orbPress.lastX, orbPress.lastY);
      }, ORB_HOLD_DELAY_MS);
    });

    gradeOrb.addEventListener("pointermove", (e) => {
      if (orbPress || store.orbHolding) return;
      if (is3dLayerVisible()) {
        apply3dMouseFromClient(e.clientX, e.clientY, false);
      }
    });

    gradeOrb.addEventListener("keydown", (e) => {
      if (e.key === "Enter" || e.key === " ") {
        e.preventDefault();
        if (store.proGradeOpen) {
          store.layerPickerPinned = !store.layerPickerPinned;
          update3dStackVisuals();
        } else if (previewEditorOpen) {
          store.layerPickerPinned = false;
          setPreviewEditorOpen(false);
          update3dStackVisuals();
        } else {
          store.layerPickerPinned = !store.layerPickerPinned;
          store.orbIgnoreHoverUntilLeave = !store.layerPickerPinned;
          update3dStackVisuals();
        }
      }
    });
  }

  // Preview Canvas Editor Page wiring
  $("btn-preview-done")?.addEventListener("click", () => setPreviewEditorOpen(false));
  const resetPreviewNow = async () => {
    try {
      const res = await invoke("reset_preview_vector");
      applyPreviewCustomization(res, false);
    } catch (_) {}
  };
  $("btn-preview-reset")?.addEventListener("click", resetPreviewNow);
  $("btn-preview-builtin")?.addEventListener("click", resetPreviewNow);
  $("btn-remove-svg")?.addEventListener("click", resetPreviewNow);

  const pickSvgNow = async () => {
    try {
      const res = await invoke("pick_preview_vector");
      if (res) {
        applyPreviewCustomization(res, Boolean(res.use_preview_as_app_icon));
      }
    } catch (_) {}
  };
  $("btn-upload-svg")?.addEventListener("click", pickSvgNow);

  const svgDrop = $("preview-svg-dropzone");
  if (svgDrop) {
    svgDrop.addEventListener("click", pickSvgNow);
    svgDrop.addEventListener("keydown", (e) => {
      if (e.key === "Enter" || e.key === " ") {
        e.preventDefault();
        pickSvgNow();
      }
    });
    svgDrop.addEventListener("dragover", (e) => {
      e.preventDefault();
      svgDrop.classList.add("drag-over");
    });
    svgDrop.addEventListener("dragleave", () => {
      svgDrop.classList.remove("drag-over");
    });
    svgDrop.addEventListener("drop", async (e) => {
      e.preventDefault();
      svgDrop.classList.remove("drag-over");
      const file = e.dataTransfer?.files?.[0];
      if (!file) return;
      try {
        const text = await file.text();
        const res = await invoke("upload_preview_vector_content", {
          fileName: file.name || "custom_preview.svg",
          svgContent: text,
        });
        applyPreviewCustomization(res, Boolean(res.use_preview_as_app_icon));
      } catch (_) {}
    });
  }

  $("chk-preview-as-icon")?.addEventListener("change", (e) => {
    previewCustomization.use_preview_as_app_icon = Boolean(e.target.checked);
    syncPreviewEditorUi();
    syncAppIconFromPreview(true);
  });

  const applyPreviewBg = (hex) => {
    previewCustomization.custom_preview_bg = hex;
    document.documentElement.style.setProperty("--preview-bg", hex);
    syncPreviewEditorUi();
    renderPreviewDom();
    invoke("save_preview_customization", {
      customPreviewBg: hex,
      usePreviewAsAppIcon: Boolean(previewCustomization.use_preview_as_app_icon),
    }).catch(() => {});
    if (previewCustomization.use_preview_as_app_icon) {
      syncAppIconFromPreview(true);
    }
  };
  document.querySelectorAll("#preview-bg-swatches .bg-swatch").forEach((sw) => {
    sw.addEventListener("click", () => {
      if (sw.dataset.bg) applyPreviewBg(sw.dataset.bg);
    });
  });
  let previewBgTimer = null;
  $("input-preview-bg")?.addEventListener("input", (e) => {
    const hex = e.target.value;
    previewCustomization.custom_preview_bg = hex;
    document.documentElement.style.setProperty("--preview-bg", hex);
    schedulePreviewRender(false);
    clearTimeout(previewBgTimer);
    previewBgTimer = setTimeout(() => {
      previewBgTimer = null;
      applyPreviewBg(hex);
    }, 50);
  });
  $("input-preview-bg")?.addEventListener("change", (e) => {
    if (previewBgTimer) {
      clearTimeout(previewBgTimer);
      previewBgTimer = null;
    }
    applyPreviewBg(e.target.value);
  });

  $("chk-pro-grade-enabled").onchange = (e) => {
    ensureGradeObj().pro_mode_enabled = e.target.checked;
    commitSettings(true);
    debounceObsProGrade();
  };
  $("btn-grade-bypass").onclick = () => {
    const g = ensureGradeObj();
    g.bypass = !g.bypass;
    commitSettings(true);
    debounceObsProGrade();
  };
  $("btn-grade-split").onclick = () => {
    const g = ensureGradeObj();
    if (!g.pro_mode_enabled) g.pro_mode_enabled = true;
    g.bypass = false;
    gradeSplitEnabled = !gradeSplitEnabled;
    schedulePreviewRender(true);
  };
  $("btn-grade-3d").onclick = () => {
    grade3dInspect = !grade3dInspect;
    store.grade3dIntroActive = false;
    clearTimeout(grade3dFanTimer);
    update3dStackVisuals();
    syncGradeUi();
  };
  const stageEl = $("preview-stage");
  stageEl?.addEventListener("pointermove", (e) => {
    if (store.orbHolding) return;
    if (!is3dLayerVisible()) return;
    apply3dMouseFromClient(e.clientX, e.clientY, false);
  });
  stageEl?.addEventListener("pointerleave", () => {
    if (store.orbHolding) return;
    reset3dMouseTiltVars();
  });

  // Split wipe handle dragging
  const splitHandle = $("grade-split-handle");
  if (splitHandle) {
    let splitDragging = false;
    const updateSplitFromClientX = (cx) => {
      const tileRect = $("preview-tile")?.getBoundingClientRect();
      if (!tileRect || tileRect.width <= 0) return;
      gradeSplitPos = Math.max(0.05, Math.min(0.95, (cx - tileRect.left) / tileRect.width));
      schedulePreviewRender(true);
    };
    splitHandle.addEventListener("pointerdown", (e) => {
      if (e.button !== 0) return;
      e.stopPropagation();
      splitDragging = true;
      splitHandle.classList.add("is-dragging");
      try { splitHandle.setPointerCapture(e.pointerId); } catch (_) {}
      updateSplitFromClientX(e.clientX);
    });
    splitHandle.addEventListener("pointermove", (e) => {
      if (splitDragging) updateSplitFromClientX(e.clientX);
    });
    const stopSplitDrag = (e) => {
      if (!splitDragging) return;
      splitDragging = false;
      splitHandle.classList.remove("is-dragging");
      try { splitHandle.releasePointerCapture(e.pointerId); } catch (_) {}
    };
    splitHandle.addEventListener("pointerup", stopSplitDrag);
    splitHandle.addEventListener("pointercancel", stopSplitDrag);
  }

  // LUT presets + import/clear/export
  document.querySelectorAll("#grade-lut-chips [data-lut]").forEach((btn) => {
    btn.onclick = () => {
      const g = ensureGradeObj();
      g.lut_preset = btn.dataset.lut;
      if (g.lut_preset !== "none" && !g.pro_mode_enabled) {
        g.pro_mode_enabled = true;
      }
      g.bypass = false;
      commitSettings(true);
      debounceObsProGrade();
    };
  });
  $("btn-import-lut").onclick = async () => {
    try {
      const picked = await invoke("pick_lut_file");
      if (!picked) return;
      const g = ensureGradeObj();
      g.pro_mode_enabled = true;
      g.bypass = false;
      g.lut_preset = "custom";
      g.custom_lut_path = picked.path;
      g.custom_lut_name = picked.name;
      store.gradeCustomLutLoadedPath = picked.path;
      store.gradeCustomLutRgb33 = base64ToUint8(picked.rgb33_b64);
      store.previewGradeRenderer?.setCustomLut(store.gradeCustomLutRgb33);
      store.photoGradeRenderer?.setCustomLut(store.gradeCustomLutRgb33);
      commitSettings(true);
      debounceObsProGrade();
    } catch (_) {}
  };
  $("btn-clear-lut").onclick = () => {
    const g = ensureGradeObj();
    g.custom_lut_path = "";
    g.custom_lut_name = "";
    if (g.lut_preset === "custom") g.lut_preset = "none";
    store.gradeCustomLutRgb33 = null;
    store.gradeCustomLutLoadedPath = "";
    store.previewGradeRenderer?.setCustomLut(null);
    store.photoGradeRenderer?.setCustomLut(null);
    commitSettings(true);
    debounceObsProGrade();
  };
  $("btn-grade-export-cube").onclick = () => {
    invoke("export_cube_lut", { settings: store.S }).catch(() => {});
  };

  const wireGradeRange = (id, key, defVal = 0) => {
    const el = $(id);
    if (!el) return;
    el.addEventListener("pointerdown", (e) => {
      if (e.button === 0) beginGradeScrubSolo(el.closest(".field"));
    });
    ["pointerup", "pointercancel", "lostpointercapture"].forEach((evName) => {
      el.addEventListener(evName, endGradeScrubSolo);
    });
    el.oninput = (e) => {
      const g = ensureGradeObj();
      g[key] = parseFloat(e.target.value);
      if (!g.pro_mode_enabled && Math.abs(g[key] - defVal) > 0.005) g.pro_mode_enabled = true;
      if (g.bypass) g.bypass = false;
      schedulePreviewRender(true);
      debounceCommitSettings(false);
      debounceObsProGrade();
    };
    el.onchange = () => {
      endGradeScrubSolo();
      commitSettings(true);
      debounceObsProGrade();
    };
    el.ondblclick = () => {
      ensureGradeObj()[key] = defVal;
      commitSettings(true);
      debounceObsProGrade();
    };
  };
  wireGradeRange("slider-grade-lut-int", "lut_intensity", 1);
  wireGradeRange("slider-grade-exp", "exposure", 0);
  wireGradeRange("slider-grade-con", "contrast", 0);
  wireGradeRange("slider-grade-hi", "highlights", 0);
  wireGradeRange("slider-grade-sh", "shadows", 0);
  wireGradeRange("slider-grade-temp", "temperature", 0);
  wireGradeRange("slider-grade-tint", "tint", 0);
  wireGradeRange("slider-grade-sat", "saturation", 0);
  wireGradeRange("slider-grade-vib", "vibrance", 0);

  // 3-Way Color Balance Wheels
  ["lift", "gamma", "gain"].forEach((prefix) => {
    const pad = $(`wheel-${prefix}`);
    if (!pad) return;
    let dragging = false;
    const applyFromPointer = (clientX, clientY) => {
      const rect = pad.getBoundingClientRect();
      const cx = rect.left + rect.width * 0.5;
      const cy = rect.top + rect.height * 0.5;
      const maxR = Math.max(12, rect.width * 0.42);
      let dx = (clientX - cx) / maxR;
      let dy = (clientY - cy) / maxR;
      const len = Math.hypot(dx, dy);
      if (len > 1) { dx /= len; dy /= len; }
      const r = Math.max(-0.3, Math.min(0.3, dx * 0.28));
      const b = Math.max(-0.3, Math.min(0.3, (dy * 0.866 - dx * 0.5) * 0.28));
      const gCh = Math.max(-0.3, Math.min(0.3, (-dy * 0.866 - dx * 0.5) * 0.28));
      const gr = ensureGradeObj();
      if (!gr.pro_mode_enabled) gr.pro_mode_enabled = true;
      if (gr.bypass) gr.bypass = false;
      gr[`${prefix}_r`] = Number(r.toFixed(4));
      gr[`${prefix}_g`] = Number(gCh.toFixed(4));
      gr[`${prefix}_b`] = Number(b.toFixed(4));
      schedulePreviewRender(true);
      debounceObsProGrade();
    };
    pad.addEventListener("pointerdown", (e) => {
      if (e.button !== 0) return;
      dragging = true;
      pad.classList.add("is-dragging");
      beginGradeScrubSolo(pad.closest(".color-wheel-item"));
      try { pad.setPointerCapture(e.pointerId); } catch (_) {}
      applyFromPointer(e.clientX, e.clientY);
    });
    pad.addEventListener("pointermove", (e) => {
      if (dragging) applyFromPointer(e.clientX, e.clientY);
    });
    const endWheel = (e) => {
      if (!dragging) return;
      dragging = false;
      pad.classList.remove("is-dragging");
      endGradeScrubSolo();
      try { pad.releasePointerCapture(e.pointerId); } catch (_) {}
      commitSettings(true);
      debounceObsProGrade();
    };
    pad.addEventListener("pointerup", endWheel);
    pad.addEventListener("pointercancel", endWheel);
    pad.addEventListener("dblclick", () => {
      const gr = ensureGradeObj();
      gr[`${prefix}_r`] = 0; gr[`${prefix}_g`] = 0; gr[`${prefix}_b`] = 0;
      pad.setAttribute("aria-valuetext", "0, 0, 0");
      commitSettings(true);
      debounceObsProGrade();
    });
    pad.addEventListener("keydown", (e) => {
      const gr = ensureGradeObj();
      const step = e.shiftKey ? 0.04 : 0.01;
      let handled = true;
      if (e.key === "ArrowRight") {
        gr[`${prefix}_r`] = Number(Math.min(0.3, (gr[`${prefix}_r`] || 0) + step).toFixed(4));
        gr[`${prefix}_g`] = Number(Math.max(-0.3, (gr[`${prefix}_g`] || 0) - step * 0.5).toFixed(4));
        gr[`${prefix}_b`] = Number(Math.max(-0.3, (gr[`${prefix}_b`] || 0) - step * 0.5).toFixed(4));
      } else if (e.key === "ArrowLeft") {
        gr[`${prefix}_r`] = Number(Math.max(-0.3, (gr[`${prefix}_r`] || 0) - step).toFixed(4));
        gr[`${prefix}_g`] = Number(Math.min(0.3, (gr[`${prefix}_g`] || 0) + step * 0.5).toFixed(4));
        gr[`${prefix}_b`] = Number(Math.min(0.3, (gr[`${prefix}_b`] || 0) + step * 0.5).toFixed(4));
      } else if (e.key === "ArrowUp") {
        gr[`${prefix}_g`] = Number(Math.min(0.3, (gr[`${prefix}_g`] || 0) + step * 0.866).toFixed(4));
        gr[`${prefix}_b`] = Number(Math.max(-0.3, (gr[`${prefix}_b`] || 0) - step * 0.866).toFixed(4));
      } else if (e.key === "ArrowDown") {
        gr[`${prefix}_g`] = Number(Math.max(-0.3, (gr[`${prefix}_g`] || 0) - step * 0.866).toFixed(4));
        gr[`${prefix}_b`] = Number(Math.min(0.3, (gr[`${prefix}_b`] || 0) + step * 0.866).toFixed(4));
      } else if (e.key === "Backspace" || e.key === "Delete" || e.key === "0") {
        gr[`${prefix}_r`] = 0; gr[`${prefix}_g`] = 0; gr[`${prefix}_b`] = 0;
      } else {
        handled = false;
      }
      if (!handled) return;
      e.preventDefault();
      if (!gr.pro_mode_enabled) gr.pro_mode_enabled = true;
      if (gr.bypass) gr.bypass = false;
      pad.setAttribute(
        "aria-valuetext",
        `${Math.round((gr[`${prefix}_r`] || 0) * 100)}, ${Math.round((gr[`${prefix}_g`] || 0) * 100)}, ${Math.round((gr[`${prefix}_b`] || 0) * 100)}`
      );
      schedulePreviewRender(true);
      debounceObsProGrade();
      debounceCommitSettings(true);
    });
  });

  $("btn-reset-grade-tone").onclick = () => {
    const g = ensureGradeObj();
    g.exposure = 0; g.contrast = 0; g.highlights = 0; g.shadows = 0;
    commitSettings(true); debounceObsProGrade();
  };
  $("btn-reset-grade-wb").onclick = () => {
    const g = ensureGradeObj();
    g.temperature = 0; g.tint = 0; g.saturation = 0; g.vibrance = 0;
    commitSettings(true); debounceObsProGrade();
  };
  $("btn-reset-grade-wheels").onclick = () => {
    const g = ensureGradeObj();
    g.lift_r = g.lift_g = g.lift_b = 0;
    g.gamma_r = g.gamma_g = g.gamma_b = 0;
    g.gain_r = g.gain_g = g.gain_b = 0;
    commitSettings(true); debounceObsProGrade();
  };
  $("btn-grade-reset-all").onclick = () => {
    const prevCustom = ensureGradeObj();
    store.S.color_grade = {
      ...DEFAULT_COLOR_GRADE,
      pro_mode_enabled: prevCustom.pro_mode_enabled,
      custom_lut_path: prevCustom.custom_lut_path,
      custom_lut_name: prevCustom.custom_lut_name,
    };
    commitSettings(true); debounceObsProGrade();
  };

  // Keyboard shortcut 'B' toggles Before/After bypass when Pro Grade is open; Escape closes lightbox / floating Photo Grade
  document.addEventListener("keydown", (e) => {
    if (e.key === "Escape" && !$("photo-lightbox")?.classList.contains("hidden")) {
      e.preventDefault();
      closePhotoLightbox();
      return;
    }
    if (e.key === "Escape" && store.proGradeOpen && store.proGradeFloating) {
      e.preventDefault();
      setProGradeOpen(false);
      return;
    }
    if ((e.key === "b" || e.key === "B") && !e.repeat && !e.ctrlKey && !e.altKey && !e.metaKey) {
      const tag = (document.activeElement?.tagName || "").toLowerCase();
      if (tag === "input" || tag === "textarea" || tag === "select") return;
      if (store.proGradeOpen && store.S?.color_grade) {
        e.preventDefault();
        store.S.color_grade.bypass = !store.S.color_grade.bypass;
        commitSettings(true);
        debounceObsProGrade();
      }
    }
  });

  // Resize / minimize / focus docking synchronization (rAF-coalesced to prevent ResizeObserver loops)
  let roRaf = 0;
  const ro = new ResizeObserver(() => {
    if (roRaf) return;
    roRaf = requestAnimationFrame(() => {
      roRaf = 0;
      renderPreviewDom();
      scheduleStageRectSync();
    });
  });
  ro.observe($("preview-stage"));
  ro.observe($("photo-viewfinder-stage"));
  window.addEventListener("resize", () => {
    invalidatePillHighlightCache();
    schedulePreviewRender(false);
    renderSafeFrameGuide();
    scheduleStageRectSync();
    if (!tabSpring.gliding) snapLiquidTabTo(store.activeTab, true);
    if (!notchSpring.gliding) {
      snapNotchSlider($("mode-notch")?.dataset.mode === "photo" ? "photo" : "video", true);
    }
  });
  document.addEventListener("visibilitychange", () => {
    scheduleStageRectSync();
    if (!document.hidden) {
      renderPreviewDom();
    }
  });
}

async function wireBackendEvents() {
  const isReady = () => Boolean(store.boot && store.S);
  await Promise.all([
    listen("studio://session", (e) => {
      if (!isReady() || !e.payload) return;
      applySessionState(e.payload);
    }),
    listen("studio://log", (e) => {
      if (!e.payload) return;
      appendLog(e.payload);
    }),
    listen("studio://obs", (e) => {
      if (!isReady() || !e.payload) return;
      store.boot.obs_connected = Boolean(e.payload.connected);
      const obsDot = $("obs-dot");
      if (obsDot) obsDot.className = `dot ${e.payload.connected ? "mint" : ""}`;
      const obsLbl = $("obs-status-text");
      if (obsLbl) obsLbl.textContent = e.payload.label;
      syncObsOutputButtons(Boolean(e.payload.connected));
      syncGradeUi();
    }),
    listen("studio://obs-sources", (e) => {
      if (!isReady()) return;
      renderObsSources(e.payload || []);
    }),
    listen("studio://phone-health", (e) => {
      if (!isReady()) return;
      renderPhoneHealth(e.payload);
    }),
    listen("studio://preview-customization", (e) => {
      if (!isReady() || !e.payload) return;
      applyPreviewCustomization(e.payload, false);
    }),
    listen("studio://settings-sync", (e) => {
      if (!isReady() || !e.payload) return;
      store.S = e.payload;
      reloadCustomLutIfNeeded();
      syncSettingsUi();
      syncGradeUi({ skipGlRender: true });
      renderPreviewDom();
    }),
    listen("studio://devices", (e) => {
      if (!isReady() || !e.payload) return;
      renderDevices(e.payload.devices, e.payload.phone_status_label);
    }),
    listen("studio://binaries", (e) => {
      if (!isReady() || !e.payload) return;
      renderBinaries(e.payload.binaries, e.payload.tools_status_label);
    }),
    listen("studio://cameras", (e) => {
      if (!isReady() || !e.payload) return;
      const sum = $("probe-summary");
      if (sum) sum.textContent = e.payload.summary;
      populateProbedControls(
        e.payload.cameras || [],
        e.payload.video_encoders,
        e.payload.audio_encoders
      );
    }),
    listen("studio://recordings", (e) => {
      if (!isReady()) return;
      renderRecordings(e.payload || []);
    }),
    listen("studio://photos", (e) => {
      if (!isReady()) return;
      renderPhotos(e.payload || []);
    }),
    listen("studio://download", (e) => {
      if (!e.payload) return;
      $("missing-scrcpy-banner")?.classList.remove("hidden");
      $("dl-progress-wrap")?.classList.remove("hidden");
      const stageEl = $("dl-stage-text");
      if (stageEl) stageEl.textContent = e.payload.stage;
      if (e.payload.total_bytes > 0) {
        const pct = Math.min(100, (e.payload.downloaded_bytes / e.payload.total_bytes) * 100);
        const fill = $("dl-progress-fill");
        if (fill) fill.style.width = `${pct.toFixed(1)}%`;
      }
    }),
    listen("studio://download-done", (e) => {
      if (!isReady() || !e.payload) return;
      renderBinaries(e.payload.binaries, e.payload.tools_status_label);
    }),
    listen("studio://window-state", (e) => {
      document.body.classList.toggle("win-maximized", Boolean(e.payload?.maximized));
      document.body.classList.toggle("win-fullscreen", Boolean(e.payload?.fullscreen));
      scheduleStageRectSync();
    }),
    listen("studio://photo-stream", (e) => {
      if (!isReady()) return;
      if (e.payload?.active && e.payload?.ws_url) {
        connectPhotoStream(e.payload.ws_url);
      } else {
        disconnectPhotoStream();
      }
    }),
    listen("studio://mirror-stream", (e) => {
      if (!isReady()) return;
      if (e.payload?.active && e.payload?.ws_url) {
        connectMirrorStream(e.payload.ws_url);
      } else {
        disconnectMirrorStream();
      }
    }),
    listen("studio://app-update-progress", (e) => {
      const stage = e.payload?.stage || "Updating...";
      const lbl = $("lbl-update-pill");
      const installBtn = $("btn-install-update");
      const status = $("shortcut-status");
      if (lbl) lbl.textContent = stage;
      if (installBtn) installBtn.textContent = stage;
      if (status) status.textContent = stage;
    }),
    listen("studio://obs-event", (e) => {
      if (!isReady() || !e.payload) return;
      handleObsEvent(e.payload);
    }),
    listen("studio://wifi-mdns-candidate", (e) => {
      if (!isReady() || !e.payload) return;
      handleMdnsCandidate(e.payload);
    }),
    listen("studio://wifi-qr-status", (e) => {
      if (!isReady() || !e.payload) return;
      handleQrStatus(e.payload);
    }),
    listen("studio://reconnect-state", (e) => {
      if (!isReady() || !e.payload) return;
      handleReconnectState(e.payload);
    }),
    listen("studio://export-progress", (e) => {
      if (!isReady() || !e.payload) return;
      handleExportProgress(e.payload);
    }),
    listen("studio://hotkey-action", (e) => {
      if (!isReady() || !e.payload) return;
      hotkeysShotsCtrl.handleHotkeyAction(e.payload);
    }),
  ]);
}

function showStartupErrorOverlay(err) {
  const detail = String(err?.stack || err?.message || err || "Unknown startup error");
  console.error("Scrcpy Cam Studio fatal startup error:", err);
  let overlay = $("studio-startup-error");
  if (!overlay) {
    overlay = document.createElement("div");
    overlay.id = "studio-startup-error";
    overlay.style.cssText =
      "position:fixed;inset:0;z-index:99999;display:flex;align-items:center;justify-content:center;" +
      "background:#0a0a0d;color:#f5f5f7;font-family:system-ui,-apple-system,sans-serif;padding:24px;";
    const card = document.createElement("div");
    card.style.cssText =
      "max-width:560px;width:100%;background:#16161b;border:1px solid rgba(255,255,255,0.14);" +
      "border-radius:16px;padding:24px;box-shadow:0 24px 64px rgba(0,0,0,0.65);";
    const heading = document.createElement("h2");
    heading.textContent = "Scrcpy Cam Studio failed to initialize";
    heading.style.cssText = "margin:0 0 10px;font-size:18px;font-weight:600;color:#ff6b6b;";
    const desc = document.createElement("p");
    desc.textContent =
      "A startup error prevented the studio interface from loading. You can reload below or inspect crash.log in the app data folder.";
    desc.style.cssText = "margin:0 0 14px;font-size:13px;line-height:1.5;color:#b8b8c2;";
    const pre = document.createElement("pre");
    pre.id = "studio-startup-error-detail";
    pre.style.cssText =
      "margin:0 0 16px;padding:12px;border-radius:10px;background:#0d0d11;color:#ffd2d2;" +
      "font-size:12px;line-height:1.45;white-space:pre-wrap;word-break:break-word;max-height:220px;overflow:auto;";
    const reloadBtn = document.createElement("button");
    reloadBtn.type = "button";
    reloadBtn.textContent = "Reload Studio";
    reloadBtn.style.cssText =
      "padding:9px 18px;border-radius:999px;border:none;background:#f5f5f7;color:#0a0a0d;" +
      "font-size:13px;font-weight:600;cursor:pointer;";
    reloadBtn.onclick = () => window.location?.reload?.();
    card.appendChild(heading);
    card.appendChild(desc);
    card.appendChild(pre);
    card.appendChild(reloadBtn);
    overlay.appendChild(card);
    document.body?.appendChild(overlay);
  }
  const detailEl = $("studio-startup-error-detail");
  if (detailEl) detailEl.textContent = detail;
}

let initStarted = false;
async function init() {
  if (initStarted) return;
  initStarted = true;
  try {
    enhanceAllSelects();
    wireEvents();
    const bootPromise = getEarlyBootPromise();
    if (!bootPromise) {
      throw new Error("Tauri IPC bridge (window.__TAURI__) is unavailable.");
    }
    const bootResult = await bootPromise;
    if (!bootResult.ok) {
      throw bootResult.error || new Error("bootstrap_state IPC call failed.");
    }
    const payload = bootResult.payload;
    applyBootstrap(payload);
    await wireBackendEvents();
    if (payload.tour_dir) {
      import("./modules/tour.js")
        .then(({ runTour }) =>
          runTour({
            applyPreviewCustomization,
            getTabButton,
            renderTabLensDom,
            renderUpdatePill,
            setPreviewEditorOpen,
            setProGradeOpen,
            snapLiquidTabTo,
            tabSpring,
            update3dStackVisuals,
          })
        )
        .catch((err) => {
          console.error("Tour failed:", err);
          invoke("tour_signal", {
            stageName: "TOUR_ERR_" + String(err?.message || err).replace(/[^a-zA-Z0-9_-]+/g, "_").slice(0, 80),
            done: false,
          }).catch(() => {});
        });
    } else {
      setTimeout(() => {
        invoke("check_app_update").then(renderUpdatePill).catch(() => {});
      }, 2400);
    }
  } catch (err) {
    showStartupErrorOverlay(err);
  }
}

if (document.readyState === "loading") {
  window.addEventListener("DOMContentLoaded", init);
} else {
  init();
}
