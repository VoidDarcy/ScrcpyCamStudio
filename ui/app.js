(() => {
  const { invoke } = window.__TAURI__.core;
  const { listen } = window.__TAURI__.event;
  // Kick off Rust state hydration immediately while HTML/DOM finishes parsing
  const earlyBootPromise = invoke("bootstrap_state");

  const TAB_ORDER = { camera: 0, obs: 1, recordings: 2, settings: 3 };

  let boot = null;
  let S = null;
  let activeTab = "camera";
  let selectedRecPath = null;
  let selectedPhotoPath = null;
  let latestPhoto = null;
  let latestPhotoDataUrl = null;
  let photoTimerSec = 0;
  let showViewfinderGrid = false;
  let toastTimer = null;
  let countdownInterval = null;
  const PHOTO_TIMERS = [0, 3, 5, 10];
  let setupPresetId = "studio-default";
  let obsFramingTimer = null;
  let obsColorTimer = null;
  let sessionTimerInterval = null;
  let sessionStartedEpoch = null;

  // Fullscreen WebCodecs H.264 stream state (Photos Mode)
  let photoWs = null;
  let photoWsUrl = "";
  let photoDecoder = null;
  let photoDecoderCodec = "";
  let photoGotKeyFrame = false;
  let photoStreamActive = false;
  let photoUseSoftDecode = false;
  let photoFitMode = "cover";
  // Live tiled mirror stream state (Videos Mode when scrcpy.exe runs for OBS/Rec)
  let mirrorWs = null;
  let mirrorWsUrl = "";
  let mirrorStreamActive = false;
  let lastMirrorFrame = null; // { w, h, rgba }
  let liveTileHasVideoFrame = false;
  let modeMorphState = null;
  let tabSuppressClick = false;
  let notchSuppressClick = false;

  // Hybrid Pro Color Grading state (Option C: WebGL2 + OBS .cube LUT + Photos + FFmpeg)
  const DEFAULT_COLOR_GRADE = {
    pro_mode_enabled: false,
    bypass: false,
    lut_preset: "none",
    custom_lut_path: "",
    custom_lut_name: "",
    lut_intensity: 1.0,
    exposure: 0.0,
    contrast: 0.0,
    highlights: 0.0,
    shadows: 0.0,
    temperature: 0.0,
    tint: 0.0,
    saturation: 0.0,
    vibrance: 0.0,
    lift_r: 0.0,
    lift_g: 0.0,
    lift_b: 0.0,
    gamma_r: 0.0,
    gamma_g: 0.0,
    gamma_b: 0.0,
    gain_r: 0.0,
    gain_g: 0.0,
    gain_b: 0.0,
  };
  const LUT_PRESET_LABELS = {
    none: "NEUTRAL",
    "studio-clean": "STUDIO CLEAN",
    "warm-film": "WARM FILM",
    "teal-orange": "TEAL & ORANGE",
    "moody-oled": "MOODY OLED",
    "crisp-daylight": "CRISP DAYLIGHT",
    "bw-silver": "B&W SILVER",
    custom: "CUSTOM LUT",
  };
  const LUT_PRESET_INDEX = {
    none: 0,
    "studio-clean": 1,
    "warm-film": 2,
    "teal-orange": 3,
    "moody-oled": 4,
    "crisp-daylight": 5,
    "bw-silver": 6,
    custom: 7,
  };
  let proGradeOpen = false;
  let proGradeFloating = false;
  let photoGradeCloseAnim = null;
  let photoGalleryCloseAnim = null;
  let lightboxCloseAnim = null;
  let cliDrawerCloseAnim = null;
  let toastCloseAnim = null;
  let prevProSwitcherVisible = false;
  let prevSafeGuideShown = false;
  let prevSplitShown = false;
  let activeScrubTarget = null;
  let gradeHoldRaw = false;
  let photoGuideMode = "off"; // "off" | "9:16" | "4:5" | "1:1" | "2.39:1"
  let photoZebrasEnabled = false;
  let lightboxPhotoItem = null;
  let savedLooks = [];
  let framingAnimRaf = 0;
  let customFramingShot = { zoom: 1.5, panX: 0, panY: 0 };
  let latestUpdateUrl = "";
  let latestUpdateInfo = null;
  let isInstallingUpdate = false;
  let previewEditorOpen = false;
  let proGradeReturnMode = "video";
  let orbPrimaryLayer = "layers"; // "layers" | "grade"
  let layerPickerPinned = false;
  let grade3dInspect = false;
  let grade3dIntroActive = false;
  let grade3dFanTimer = null;
  let orbHovered = false;
  let stackHovered = false;
  let hoverGraceTimer = null;
  let orbHolding = false;
  let orbHoldTriggered = false;
  let orbHoldTimer = null;
  let orbHoldOrigin = { x: 0, y: 0 };
  let orbIgnoreHoverUntilLeave = false;
  let previewCustomization = {
    has_custom_preview: false,
    custom_preview_name: "",
    custom_preview_data_url: "",
    custom_preview_bg: "#4682b4",
    use_preview_as_app_icon: false,
  };
  let gradeSplitEnabled = false;
  let gradeSplitPos = 0.5;
  let obsProGradeTimer = null;
  let gradeCustomLutRgb33 = null;
  let gradeCustomLutLoadedPath = "";
  let previewGradeRenderer = null;
  let photoGradeRenderer = null;
  let photoUse2dFallback = false;
  let gradeVectorImg = null;
  let gradeVectorLoading = false;
  let gradeSourceOffscreen = null;
  let gradeHistOffscreen = null;
  let gradeLastHistMs = 0;
  let gradeLastPhotoFrame = null;

  const TAB_KEYS = ["camera", "obs", "recordings", "settings"];
  const NOTCH_KEYS = ["video", "photo"];
  const prefersReducedMotion = () =>
    Boolean(window.matchMedia?.("(prefers-reduced-motion: reduce)")?.matches);

  // Material 3 Expressive Spring Physics Tokens (k = stiffness, zeta = damping ratio)
  const M3_SPRINGS = {
    fastSpatial: { k: 800, zeta: 0.72 },
    smoothSpatial: { k: 340, zeta: 0.90 },
    smoothWidth: { k: 500, zeta: 1.0 },
    notchSpatial: { k: 520, zeta: 0.92 },
    fastModeMorph: { k: 620, zeta: 0.92 },
    scrimFast: { k: 1500, zeta: 1.0 },
    stack3dSpatial: { k: 135, zeta: 0.88 },
    stack3dScrub: { k: 240, zeta: 0.90 },
    stack3dEffects: { k: 210, zeta: 1.0 },
    defaultSpatial: { k: 380, zeta: 0.80 },
    slowSpatial: { k: 260, zeta: 0.86 },
    defaultEffects: { k: 1200, zeta: 1.0 },
    slowEffects: { k: 520, zeta: 1.0 },
  };

  function animateReveal(el, fromTransform, duration = 340) {
    if (!el || prefersReducedMotion()) return;
    el.getAnimations?.().forEach((a) => a.cancel());
    el.animate(
      [
        { opacity: 0, transform: fromTransform },
        { opacity: 1, transform: "translate3d(0, 0, 0) scale(1)" },
      ],
      { duration, easing: "cubic-bezier(0.22, 1, 0.36, 1)" }
    );
  }

  function animateHiddenToggle(el, shouldShow, fromTransform = "translate3d(0, -6px, 0) scale(0.985)", duration = 240) {
    if (!el) return;
    const wasHidden = el.classList.contains("hidden");
    el.classList.toggle("hidden", !shouldShow);
    if (shouldShow && wasHidden) {
      animateReveal(el, fromTransform, duration);
    }
  }

  function animateCardCascade(container) {
    if (!container || prefersReducedMotion()) return;
    const cards = Array.from(container.querySelectorAll(".glass-card, .drawer-card"))
      .filter((el) => !el.classList.contains("hidden") && el.offsetParent !== null)
      .slice(0, 4);
    cards.forEach((card, idx) => {
      card.getAnimations?.().forEach((a) => a.cancel());
      card.animate(
        [
          { opacity: 0.72, transform: "translate3d(0, 9px, 0) scale(0.992)" },
          { opacity: 1, transform: "translate3d(0, 0, 0) scale(1)" },
        ],
        {
          duration: 280,
          delay: idx * 26,
          easing: "cubic-bezier(0.22, 1, 0.36, 1)",
          fill: "backwards",
        }
      );
    });
  }

  function stepM3Spring(ax, spec, dt) {
    const c = 2 * spec.zeta * Math.sqrt(spec.k);
    const acc = -spec.k * (ax.cur - ax.tgt) - c * ax.vel;
    ax.vel += acc * dt;
    ax.cur += ax.vel * dt;
  }

  // Material 3 Expressive connected-pill spring state for Studio tab bar
  const tabSpring = {
    x: { cur: 4, vel: 0, tgt: 4 },
    w: { cur: 140, vel: 0, tgt: 140 },
    lift: { cur: 0, vel: 0, tgt: 0 },
    gliding: false,
    initialized: false,
    rafId: 0,
    lastMs: 0,
  };

  function getTabButton(tabKey) {
    return document.querySelector(`#studio-tab-group .tab-btn[data-tab="${tabKey}"]`);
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

  function syncPillHighlightOverlay(containerEl, btnSelector, lensLeft, lensRight) {
    if (!containerEl) return;
    const isNotch = containerEl.id === "mode-notch";
    const baseRgb = isNotch ? [158, 158, 174] : [164, 164, 180];
    const pillFactor = (xCenter) => {
      const depth = Math.min(xCenter - lensLeft, lensRight - xCenter);
      const t = Math.max(0, Math.min(1, (depth + 10) / 24));
      return t * t * (3 - 2 * t);
    };

    containerEl.querySelectorAll(btnSelector).forEach((btn) => {
      const iconWrap = btn.querySelector(".icon-swap");
      if (iconWrap) {
        const outline = iconWrap.querySelector(".icon-outline");
        const filled = iconWrap.querySelector(".icon-filled");
        const w = iconWrap.offsetWidth;
        if (w > 0 && outline && filled) {
          const e = pillFactor(getOffsetLeftIn(iconWrap, containerEl) + w * 0.5);
          outline.style.opacity = (1 - e).toFixed(3);
          outline.style.transform = e > 0.001 ? `scale(${(1 - 0.12 * e).toFixed(3)})` : "";
          filled.style.opacity = e.toFixed(3);
          filled.style.transform = `scale(${(0.86 + 0.18 * e).toFixed(3)})`;
        }
      }

      btn.querySelectorAll(".tab-ch").forEach((ch) => {
        const w = ch.offsetWidth;
        if (w <= 0) return;
        const e = pillFactor(getOffsetLeftIn(ch, containerEl) + w * 0.5);
        if (e <= 0.001) {
          ch.style.color = "";
          ch.style.transform = "scale(0.87)";
          ch.style.fontWeight = "420";
          ch.style.fontVariationSettings = '"wght" 420, "opsz" 16';
        } else if (e >= 0.999) {
          ch.style.color = "#08080a";
          ch.style.transform = "scale(1)";
          ch.style.fontWeight = "620";
          ch.style.fontVariationSettings = '"wght" 620, "opsz" 16';
        } else {
          const sc = (0.87 + 0.13 * e).toFixed(4);
          const wght = Math.round(420 + 200 * e);
          const r = Math.round(baseRgb[0] + (8 - baseRgb[0]) * e);
          const g = Math.round(baseRgb[1] + (8 - baseRgb[1]) * e);
          const b = Math.round(baseRgb[2] + (10 - baseRgb[2]) * e);
          ch.style.color = `rgb(${r}, ${g}, ${b})`;
          ch.style.transform = `scale(${sc})`;
          ch.style.fontWeight = String(wght);
          ch.style.fontVariationSettings = `"wght" ${wght}, "opsz" 16`;
        }
      });
    });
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
        const tgtBtn = getTabButton(activeTab);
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
      if (!list.length) return activeTab;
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
      if (targetKey !== activeTab) {
        switchTab(targetKey);
      } else {
        snapLiquidTabTo(activeTab, false);
      }
      if (!prefersReducedMotion()) {
        const clampedVel = Math.max(-900, Math.min(900, dragVx * 0.25));
        tabSpring.x.vel += clampedVel;
        kickTabSpring();
      }
    };

    group.addEventListener("pointerdown", (e) => {
      if (e.button !== 0 || e.pointerType === "touch") return;
      snapLiquidTabTo(activeTab, !tabSpring.initialized);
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
        if (hoveredKey !== activeTab) {
          switchTab(hoveredKey, { fromGlide: true });
        }
        return;
      }

      if (tabSpring.gliding) return;
      const hoverBtn = e.target.closest?.(".tab-btn");
      const sheen = $("tab-hover-sheen");
      if (!sheen || !hoverBtn || hoverBtn.dataset.tab === activeTab) {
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
        const curIdx = TAB_KEYS.indexOf(activeTab);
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
        if (!tabSpring.gliding) snapLiquidTabTo(activeTab, true);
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
      if (!tabSpring.gliding) snapLiquidTabTo(activeTab, true);
      if (!notchSpring.gliding) {
        const curMode = $("mode-notch")?.dataset.mode === "photo" ? "photo" : "video";
        snapNotchSlider(curMode, true);
      }
    });
  }

  async function commitAppModeSwitch(nextMode, prevMode) {
    if (!S || !boot) return;
    if (nextMode === "photo" && boot.is_running && !boot.launched_without_obs) {
      snapNotchSlider("video", false);
      return;
    }
    if (prevMode === "photo" && nextMode === "video" && proGradeFloating) {
      setProGradeOpen(false, null, true);
    } else if (prevMode === "video" && nextMode === "photo" && proGradeOpen && !proGradeFloating) {
      setProGradeOpen(false, null, true);
    }
    S.camera_mode = nextMode;
    syncSettingsUi();
    // Persist settings & sync backend asynchronously so disk I/O never stalls the GPU morph
    invoke("update_settings", { settings: S, saveDisk: true })
      .then((ack) => {
        if (!ack) return;
        animateHiddenToggle($("restart-banner"), Boolean(ack.has_pending_heavy_changes), "translate3d(0, -6px, 0) scale(0.985)", 260);
        renderCommandAndLogs(ack.command_preview, ack.output_preview);
      })
      .catch(() => {});
    if (
      prevMode === "video" &&
      nextMode === "photo" &&
      boot.is_running &&
      boot.launched_without_obs &&
      !photoStreamActive
    ) {
      invoke("apply_live_changes").catch(() => {});
    } else if (photoStreamActive) {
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
    if (!S || !boot) return;
    if (nextMode === "photo" && boot.is_running && !boot.launched_without_obs) {
      cancelPendingModeSwitch();
      snapNotchSlider("video", false);
      return;
    }
    const curCommitted = S.camera_mode === "photo" ? "photo" : "video";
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

      const curMode = S?.camera_mode === "photo" ? "photo" : "video";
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
        const curMode = S?.camera_mode === "photo" ? "photo" : "video";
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

  const $ = (id) => document.getElementById(id);

  const CHEVRON_SVG = '<svg class="cselect-chevron" viewBox="0 -960 960 960"><path fill="currentColor" d="M469-358q-5-2-10-7L261-563q-9-9-8.5-21.5T262-606q9-9 21.5-9t21.5 9l175 176 176-176q9-9 21-8.5t21 9.5q9 9 9 21.5t-9 21.5L501-365q-5 5-10 7t-11 2q-6 0-11-2Z"/></svg>';
  const CHECK_SVG = '<svg class="cselect-check" viewBox="0 -960 960 960"><path fill="currentColor" d="m378-332 363-363q9-9 21.5-9t21.5 9q9 9 9 21.5t-9 21.5L399-267q-9 9-21 9t-21-9L175-449q-9-9-8.5-21.5T176-492q9-9 21.5-9t21.5 9l159 160Z"/></svg>';
  const ICON_PATH_PLAY = '<path fill="currentColor" d="M320-258v-450q0-14 9-22t21-8q4 0 8 1t8 3l354 226q7 5 10.5 11t3.5 14q0 8-3.5 14T720-458L366-232q-4 2-8 3t-8 1q-12 0-21-8t-9-22Z"/>';
  const ICON_PATH_STOP = '<path fill="currentColor" d="M240-300v-360q0-24.75 17.63-42.38Q275.25-720 300-720h360q24.75 0 42.38 17.62Q720-684.75 720-660v360q0 24.75-17.62 42.37Q684.75-240 660-240H300q-24.75 0-42.37-17.63Q240-275.25 240-300Z"/>';
  const ICON_PATH_VIDEOCAM = '<path fill="currentColor" d="M140-160q-24 0-42-18t-18-42v-520q0-24 18-42t42-18h520q24 0 42 18t18 42v215l134-134q7-7 16.5-3.46T880-649v338q0 9.92-9.5 13.46Q861-294 854-301L720-435v215q0 24-18 42t-42 18H140Z"/>';
  const ICON_FOLDER_OPEN_SVG = '<svg class="folder-icon" viewBox="0 -960 960 960" aria-hidden="true"><path fill="currentColor" d="M140-160q-23 0-41.5-18.5T80-220v-520q0-23 18.5-41.5T140-800h256q12.44 0 23.72 5t19.37 13.09L481-740h369q12.75 0 21.38 8.68 8.62 8.67 8.62 21.5 0 12.82-8.62 21.32-8.63 8.5-21.38 8.5H455l-60-60H140v520l90-355q5-20 21.83-32.5Q268.65-620 289-620h574q29 0 47.5 23t10.5 52l-88 339q-6 24-22 35t-41 11H140Zm63-60h572l84-340H287l-84 340Zm-63-353v-167 167Zm63 353 84-340-84 340Z"/></svg>';
  const enhancedSelects = new Map();
  let selectGlobalsBound = false;

  function closeAllSelects(exceptWrap = null) {
    enhancedSelects.forEach((wrap) => {
      if (wrap !== exceptWrap) {
        wrap.classList.remove("open", "drop-up");
        wrap.querySelector(".cselect-trigger")?.setAttribute("aria-expanded", "false");
      }
    });
  }

  function enhanceSelect(sel) {
    if (!sel || enhancedSelects.has(sel)) return;
    sel.classList.add("cselect-native");

    const wrap = document.createElement("div");
    wrap.className = "cselect";
    if (sel.id) wrap.dataset.for = sel.id;

    const trigger = document.createElement("button");
    trigger.type = "button";
    trigger.className = "cselect-trigger";
    trigger.setAttribute("aria-haspopup", "listbox");
    trigger.setAttribute("aria-expanded", "false");
    trigger.innerHTML = `<span class="cselect-label"></span><span class="cselect-trigger-meta">${CHEVRON_SVG}</span>`;

    const menu = document.createElement("div");
    menu.className = "cselect-menu";
    menu.setAttribute("role", "listbox");

    wrap.appendChild(trigger);
    wrap.appendChild(menu);
    sel.insertAdjacentElement("afterend", wrap);
    enhancedSelects.set(sel, wrap);

    const toggleOpen = () => {
      if (sel.disabled) return;
      const opening = !wrap.classList.contains("open");
      closeAllSelects(wrap);
      if (!opening) {
        wrap.classList.remove("open", "drop-up");
        trigger.setAttribute("aria-expanded", "false");
        return;
      }
      const rect = trigger.getBoundingClientRect();
      const spaceBelow = window.innerHeight - rect.bottom;
      const shouldFlip =
        wrap.dataset.for === "top-preset-select" ||
        (spaceBelow < 310 && rect.top > spaceBelow);
      wrap.classList.toggle("drop-up", shouldFlip);
      wrap.classList.add("open");
      trigger.setAttribute("aria-expanded", "true");
      const activeOpt = menu.querySelector(".cselect-option.selected");
      if (activeOpt) activeOpt.scrollIntoView({ block: "nearest" });
    };

    trigger.addEventListener("click", (e) => {
      e.stopPropagation();
      toggleOpen();
    });

    trigger.addEventListener("keydown", (e) => {
      if (sel.disabled) return;
      if (e.key === "ArrowDown" || e.key === "ArrowUp") {
        e.preventDefault();
        const opts = Array.from(sel.options);
        if (!opts.length) return;
        const delta = e.key === "ArrowDown" ? 1 : -1;
        const nextIdx = Math.max(0, Math.min(opts.length - 1, sel.selectedIndex + delta));
        if (nextIdx !== sel.selectedIndex) {
          sel.selectedIndex = nextIdx;
          refreshSelect(sel);
          sel.dispatchEvent(new Event("change", { bubbles: true }));
        }
      } else if (e.key === "Enter" || e.key === " ") {
        e.preventDefault();
        toggleOpen();
      } else if (e.key === "Escape") {
        closeAllSelects();
      }
    });

    if (!selectGlobalsBound) {
      selectGlobalsBound = true;
      document.addEventListener("click", (e) => {
        const targetWrap = e.target.closest?.(".cselect");
        if (!targetWrap) closeAllSelects();
      });
      document.addEventListener("keydown", (e) => {
        if (e.key === "Escape") closeAllSelects();
      });
      window.addEventListener("blur", () => closeAllSelects());
    }

    refreshSelect(sel);
  }

  function refreshSelect(sel) {
    const wrap = enhancedSelects.get(sel);
    if (!wrap) return;
    const trigger = wrap.querySelector(".cselect-trigger");
    const labelEl = wrap.querySelector(".cselect-label");
    const metaEl = wrap.querySelector(".cselect-trigger-meta");
    const menu = wrap.querySelector(".cselect-menu");

    wrap.classList.toggle("hidden", sel.classList.contains("hidden"));
    wrap.classList.toggle("disabled", Boolean(sel.disabled));
    trigger.disabled = Boolean(sel.disabled);

    const selectedOpt = sel.options[sel.selectedIndex] || sel.options[0] || null;
    labelEl.textContent = selectedOpt ? selectedOpt.textContent : "";

    const badgeText = selectedOpt?.dataset?.badge || "";
    const existingBadge = metaEl.querySelector(".cselect-badge");
    if (badgeText) {
      if (existingBadge) {
        existingBadge.textContent = badgeText;
      } else {
        const b = document.createElement("span");
        b.className = "cselect-badge";
        b.textContent = badgeText;
        metaEl.insertBefore(b, metaEl.firstChild);
      }
    } else if (existingBadge) {
      existingBadge.remove();
    }

    const opts = Array.from(sel.options);
    const existingBtns = Array.from(menu.querySelectorAll(".cselect-option"));
    const canReuse =
      existingBtns.length === opts.length &&
      opts.every((opt, i) => {
        const btn = existingBtns[i];
        return (
          btn.dataset.value === opt.value &&
          (btn.querySelector(".cselect-option-text")?.textContent || "") === opt.textContent &&
          (btn.querySelector(".cselect-badge")?.textContent || "") === (opt.dataset?.badge || "")
        );
      });

    if (canReuse) {
      opts.forEach((opt, i) => {
        const isSel = opt.value === sel.value;
        const btn = existingBtns[i];
        btn.classList.toggle("selected", isSel);
        btn.setAttribute("aria-selected", isSel ? "true" : "false");
      });
      return;
    }

    menu.innerHTML = "";
    opts.forEach((opt) => {
      const btn = document.createElement("button");
      btn.type = "button";
      btn.dataset.value = opt.value;
      btn.className = `cselect-option${opt.value === sel.value ? " selected" : ""}`;
      btn.setAttribute("role", "option");
      btn.setAttribute("aria-selected", opt.value === sel.value ? "true" : "false");

      const textSpan = document.createElement("span");
      textSpan.className = "cselect-option-text";
      textSpan.textContent = opt.textContent;

      const rightSpan = document.createElement("span");
      rightSpan.className = "cselect-option-right";
      if (opt.dataset?.badge) {
        const b = document.createElement("span");
        b.className = "cselect-badge";
        b.textContent = opt.dataset.badge;
        rightSpan.appendChild(b);
      }
      rightSpan.insertAdjacentHTML("beforeend", CHECK_SVG);

      btn.appendChild(textSpan);
      btn.appendChild(rightSpan);
      btn.onclick = (e) => {
        e.stopPropagation();
        const changed = sel.value !== opt.value;
        sel.value = opt.value;
        closeAllSelects();
        refreshSelect(sel);
        if (changed) {
          sel.dispatchEvent(new Event("change", { bubbles: true }));
        }
      };
      menu.appendChild(btn);
    });
  }

  function enhanceAllSelects() {
    document.querySelectorAll("select").forEach(enhanceSelect);
  }

  function refreshAllSelects() {
    enhancedSelects.forEach((_, sel) => refreshSelect(sel));
  }

  // Critically damped spring engine for 4K vector preview (sleeps at 0% CPU once settled)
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

  function stepSpring(axis, omega, dt, eps) {
    const diff = axis.cur - axis.tgt;
    if (Math.abs(diff) <= eps && Math.abs(axis.vel) <= eps * 4) {
      axis.cur = axis.tgt;
      axis.vel = 0;
      return false;
    }
    const exp = Math.exp(-omega * dt);
    const term = axis.vel + omega * diff;
    axis.cur = axis.tgt + (diff + term * dt) * exp;
    axis.vel = (axis.vel - term * omega * dt) * exp;
    return true;
  }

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

  function renderPreviewDom() {
    const tile = $("preview-tile");
    if (!tile || !S) return;
    const isMorphing = tile.classList.contains("is-morphing");
    const isPhotoStage = tile.parentElement?.id === "photo-viewfinder-stage";
    const stage = isPhotoStage ? $("photo-viewfinder-stage") : $("preview-stage");
    if (!stage) return;
    const isPhotoFill = !isMorphing && isPhotoStage && photoFitMode === "cover";
    tile.classList.toggle("photo-fullscreen-tile", isPhotoFill);
    if (!isMorphing) {
      if (isPhotoFill) {
        tile.style.width = `${Math.max(120, stage.clientWidth)}px`;
        tile.style.height = `${Math.max(100, stage.clientHeight)}px`;
      } else {
        const padX = isPhotoStage ? 48 : 28;
        const padY = isPhotoStage ? 210 : 72;
        const sw = Math.max(120, stage.clientWidth - padX);
        const sh = Math.max(100, stage.clientHeight - padY);
        const ar = spring.aspect.cur;
        let tw = sw;
        let th = tw / ar;
        if (th > sh) {
          th = sh;
          tw = th * ar;
        }
        tile.style.width = `${Math.round(tw)}px`;
        tile.style.height = `${Math.round(th)}px`;
      }
    }
    const morphRect = isMorphing ? tile.getBoundingClientRect() : null;
    const tw = isMorphing ? Math.max(120, morphRect.width) : tile.clientWidth || Math.max(120, stage.clientWidth);
    const th = isMorphing ? Math.max(100, morphRect.height) : tile.clientHeight || Math.max(100, stage.clientHeight);

    tile.classList.toggle("tally-rec", Boolean(boot.is_recording || S.record_enabled));
    tile.classList.toggle("tally-mic", !boot.is_recording && !S.record_enabled && Boolean(S.audio_enabled));

    const scene = $("preview-scene");
    scene.style.backgroundColor = previewCustomization.custom_preview_bg || "#4682b4";
    if (
      Math.abs(spring.bri.cur) > 0.002 ||
      Math.abs(spring.con.cur) > 0.002 ||
      Math.abs(spring.sat.cur) > 0.002
    ) {
      const cssBri = 1 + spring.bri.cur * 0.9;
      const cssCon = 1 + spring.con.cur * 0.9;
      const cssSat = Math.max(0, 1 + spring.sat.cur);
      scene.style.filter = `brightness(${cssBri.toFixed(3)}) contrast(${cssCon.toFixed(3)}) saturate(${cssSat.toFixed(3)})`;
    } else {
      scene.style.filter = "none";
    }

    const wrap = $("preview-chicken-wrap");
    const innerW = Math.max(20, tw);
    const innerH = Math.max(20, th);
    const px = spring.panX.cur * innerW * 0.36;
    const py = spring.panY.cur * innerH * 0.36;
    const sx = spring.zoom.cur * spring.mirror.cur * spring.frontScale.cur;
    const sy = spring.zoom.cur * spring.frontScale.cur;
    wrap.style.transform = `translate3d(${px.toFixed(2)}px, ${py.toFixed(2)}px, 0) rotate(${spring.angle.cur.toFixed(2)}deg) scale(${sx.toFixed(3)}, ${sy.toFixed(3)})`;

    $("crop-mask-left").style.width = `${(spring.cropL.cur * 100).toFixed(2)}%`;
    $("crop-mask-left").classList.toggle("hidden", spring.cropL.cur <= 0.002);
    $("crop-mask-right").style.width = `${(spring.cropR.cur * 100).toFixed(2)}%`;
    $("crop-mask-right").classList.toggle("hidden", spring.cropR.cur <= 0.002);
    $("crop-mask-top").style.height = `${(spring.cropT.cur * 100).toFixed(2)}%`;
    $("crop-mask-top").classList.toggle("hidden", spring.cropT.cur <= 0.002);
    $("crop-mask-bottom").style.height = `${(spring.cropB.cur * 100).toFixed(2)}%`;
    $("crop-mask-bottom").classList.toggle("hidden", spring.cropB.cur <= 0.002);

    $("preview-tilt-guide").classList.toggle("hidden", Math.abs(S.angle || 0) < 0.2);

    // HUD Pills
    const showRec = Boolean(boot.is_recording || S.record_enabled);
    $("hud-rec-pill").classList.toggle("hidden", !showRec);
    $("hud-rec-text").textContent = `REC ${(S.record_format || "mp4").toUpperCase()}`;

    let lensTxt = "REAR";
    if (S.camera_select_mode === "id" && (S.camera_id || "").trim()) {
      lensTxt = `ID ${S.camera_id.trim()}`;
    } else if (S.camera_facing === "front") {
      lensTxt = "FRONT";
    } else if (S.camera_facing === "external") {
      lensTxt = "USB CAM";
    }
    $("hud-lens-pill").textContent = lensTxt;

    const torchOn =
      S.camera_facing !== "front" &&
      (S.camera_torch_mode === "always" ||
        (S.camera_torch_mode === "recording" && (S.record_enabled || S.obs_start_recording)));
    $("hud-torch-pill").classList.toggle("hidden", !torchOn);

    const parts = [];
    const cap = parseOrientationDeg(S.capture_orientation);
    const disp = parseOrientationDeg(S.display_orientation);
    const tot = (cap + disp) % 360;
    if (tot !== 0) parts.push(`${tot}°`);
    const flipped = (S.capture_orientation || "").startsWith("flip") !== (S.display_orientation || "").startsWith("flip");
    if (flipped) parts.push("MIRROR");
    if (Math.abs(S.angle || 0) >= 0.2) parts.push(`${S.angle > 0 ? "+" : ""}${S.angle.toFixed(1)}°`);
    if (
      Math.abs(S.obs_color_brightness || 0) >= 0.02 ||
      Math.abs(S.obs_color_contrast || 0) >= 0.02 ||
      Math.abs(S.obs_color_saturation || 0) >= 0.02
    ) {
      parts.push("COLOR");
    }
    const xformEl = $("hud-xform-pill");
    xformEl.classList.toggle("hidden", parts.length === 0);
    if (parts.length) xformEl.textContent = parts.join(" · ");

    const fpsTxt = S.camera_fps > 0 ? `${S.camera_fps} FPS` : "AUTO FPS";
    let arTxt = "AUTO";
    if (S.camera_sizing_mode === "ar" && S.camera_ar.trim()) arTxt = S.camera_ar.trim();
    else if (S.camera_sizing_mode === "size" && S.camera_size.trim()) {
      const m = /^(\d+)x(\d+)$/i.exec(S.camera_size.trim());
      arTxt = m ? (parseInt(m[1], 10) >= 3800 ? "4K" : `${m[2]}p`) : S.camera_size.trim();
    }
    $("hud-spec-pill").textContent = innerW < 305 ? `${arTxt} · ${fpsTxt}` : `${arTxt} · ${fpsTxt} · ${S.video_bitrate_mbps}M`;

    $("hud-mic-dot").className = `dot ${S.audio_enabled ? "mint" : ""}`;
    $("hud-studio-label").textContent = innerW < 215 ? "Cam" : "Studio Cam";

    const modeChip = $("hud-mode-chip");
    modeChip.classList.toggle("hidden", innerW < 265);
    const isPhoto = (S.camera_mode || "video") === "photo" && !(boot.is_running && !boot.launched_without_obs);
    modeChip.textContent = boot.is_running ? (isPhoto ? "PHOTO CAM" : "LIVE") : isPhoto ? "PHOTO" : "PREVIEW";
    modeChip.className = `hud-subchip ${innerW < 265 ? "hidden " : ""}${boot.is_running ? "mode-live" : "mode-preview"}`;

    const zChip = $("hud-zoom-chip");
    zChip.textContent = `${spring.zoom.cur.toFixed(2)}×`;
    zChip.classList.toggle("zoom-active", spring.zoom.cur > 1.01);
    $("hud-ar-chip").textContent = arTxt;

    // Live Hybrid Pro Color Grading GPU canvas + live RAW bottom layer inside preview
    renderPreviewGradeCanvas(tw, th, px, py, sx, sy, spring.angle.cur);
    renderRawLayerCanvas(tw, th, px, py, sx, sy, spring.angle.cur);
  }

  function ensureGradeObj() {
    if (!S) return { ...DEFAULT_COLOR_GRADE };
    if (!S.color_grade || typeof S.color_grade !== "object") {
      S.color_grade = { ...DEFAULT_COLOR_GRADE };
    } else {
      S.color_grade = { ...DEFAULT_COLOR_GRADE, ...S.color_grade };
    }
    return S.color_grade;
  }

  function isGradeNeutral(g) {
    if (!g) return true;
    const eps = 0.001;
    const hasPreset =
      g.lut_preset && g.lut_preset !== "none" && Math.abs(Number(g.lut_intensity) || 0) > eps;
    if (hasPreset && g.lut_preset !== "custom") return false;
    if (hasPreset && g.lut_preset === "custom" && (g.custom_lut_path || "").trim()) return false;
    const keys = [
      "exposure", "contrast", "highlights", "shadows",
      "temperature", "tint", "saturation", "vibrance",
      "lift_r", "lift_g", "lift_b",
      "gamma_r", "gamma_g", "gamma_b",
      "gain_r", "gain_g", "gain_b",
    ];
    return keys.every((k) => Math.abs(Number(g[k]) || 0) <= eps);
  }

  function isGradeActive(g) {
    return Boolean(g && g.pro_mode_enabled && !g.bypass && !isGradeNeutral(g));
  }

  function base64ToUint8(b64) {
    const bin = atob(b64);
    const arr = new Uint8Array(bin.length);
    for (let i = 0; i < bin.length; i++) arr[i] = bin.charCodeAt(i);
    return arr;
  }

  function createWebGLGradeRenderer(canvas) {
    if (!canvas) return null;
    const gl = canvas.getContext("webgl2", {
      alpha: false,
      antialias: false,
      preserveDrawingBuffer: true,
      premultipliedAlpha: false,
    });
    if (!gl) return null;

    const vsSrc = `#version 300 es
      in vec2 a_pos;
      out vec2 v_uv;
      void main() {
        v_uv = a_pos * 0.5 + 0.5;
        gl_Position = vec4(a_pos, 0.0, 1.0);
      }
    `;

    const fsSrc = `#version 300 es
      precision highp float;
      precision highp sampler3D;
      in vec2 v_uv;
      out vec4 fragColor;

      uniform sampler2D u_tex;
      uniform sampler3D u_customLut;
      uniform int u_hasCustomLut;
      uniform int u_bypass;
      uniform int u_zebras;
      uniform int u_splitEnabled;
      uniform float u_splitX;
      uniform int u_lutPreset;
      uniform float u_lutIntensity;

      uniform float u_exposure;
      uniform float u_contrast;
      uniform float u_highlights;
      uniform float u_shadows;
      uniform float u_temperature;
      uniform float u_tint;
      uniform float u_saturation;
      uniform float u_vibrance;
      uniform vec3 u_lift;
      uniform vec3 u_gamma;
      uniform vec3 u_gain;

      vec3 applyBal(vec3 c, vec3 lift, vec3 gamma, vec3 gain) {
        vec3 li = clamp(lift, -0.3, 0.3);
        vec3 ga = clamp(gamma, -0.3, 0.3);
        vec3 gn = clamp(gain, -0.3, 0.3);
        vec3 lifted = c + li * (1.0 - clamp(c, 0.0, 1.0));
        vec3 gained = lifted * (1.0 + gn);
        return pow(max(gained, 0.0), 1.0 / max(1.0 + ga, 0.25));
      }

      vec3 applyPresetLook(vec3 rgb, int preset) {
        float r = rgb.r;
        float g = rgb.g;
        float b = rgb.b;
        if (preset == 1) { // studio-clean
          r = ((r - 0.5) * 1.07 + 0.5) * 1.015;
          g = (g - 0.5) * 1.07 + 0.5;
          b = ((b - 0.5) * 1.07 + 0.5) * 0.99;
          float l = 0.2126 * r + 0.7152 * g + 0.0722 * b;
          return vec3(l) + (vec3(r, g, b) - vec3(l)) * 1.08;
        } else if (preset == 2) { // warm-film
          r = 0.03 + r * 0.955;
          g = 0.015 + g * 0.955;
          b = 0.025 + b * 0.91;
          float l = clamp(0.2126 * r + 0.7152 * g + 0.0722 * b, 0.0, 1.0);
          r += 0.055 * l;
          g += 0.022 * l;
          b -= 0.035 * l;
          return (vec3(r, g, b) - 0.5) * 1.06 + 0.5;
        } else if (preset == 3) { // teal-orange
          float l = clamp(0.2126 * r + 0.7152 * g + 0.0722 * b, 0.0, 1.0);
          float sh = pow(max(1.0 - l, 0.0), 1.6);
          float hi = pow(max(l, 0.0), 1.4);
          r += hi * 0.085 - sh * 0.055;
          g += hi * 0.015 + sh * 0.022;
          b += sh * 0.085 - hi * 0.075;
          return (vec3(r, g, b) - 0.5) * 1.12 + 0.5;
        } else if (preset == 4) { // moody-oled
          r = pow(max(r, 0.0), 1.18) * 0.97;
          g = pow(max(g, 0.0), 1.16) * 0.98;
          b = pow(max(b, 0.0), 1.14) * 1.02;
          float l = 0.2126 * r + 0.7152 * g + 0.0722 * b;
          vec3 d = vec3(l) + (vec3(r, g, b) - vec3(l)) * 0.84;
          return (d - 0.5) * 1.15 + 0.5;
        } else if (preset == 5) { // crisp-daylight
          vec3 c = (vec3(r, g, b) - 0.5) * 1.12 + vec3(0.51, 0.51, 0.525);
          float l = 0.2126 * c.r + 0.7152 * c.g + 0.0722 * c.b;
          return vec3(l) + (c - vec3(l)) * 1.16;
        } else if (preset == 6) { // bw-silver
          float l = clamp(0.299 * r + 0.587 * g + 0.114 * b, 0.0, 1.0);
          float s = (l - 0.5) * 1.24 + 0.5;
          return vec3(s);
        } else if (preset == 7 && u_hasCustomLut == 1) {
          vec3 coord = (clamp(rgb, 0.0, 1.0) * 32.0 + 0.5) / 33.0;
          return texture(u_customLut, coord).rgb;
        }
        return rgb;
      }

      void main() {
        vec4 src = texture(u_tex, v_uv);
        bool showRaw = (u_bypass == 1) || (u_splitEnabled == 1 && v_uv.x < u_splitX);
        if (showRaw) {
          fragColor = vec4(src.rgb, 1.0);
          return;
        }

        vec3 c = src.rgb;
        c *= exp2(clamp(u_exposure, -2.0, 2.0));

        float temp = clamp(u_temperature, -1.0, 1.0);
        float tint = clamp(u_tint, -1.0, 1.0);
        c.r *= 1.0 + temp * 0.22 + tint * 0.08;
        c.g *= 1.0 - tint * 0.14;
        c.b *= 1.0 - temp * 0.22 + tint * 0.08;

        c = applyBal(c, u_lift, u_gamma, u_gain);

        float luma = clamp(0.2126 * c.r + 0.7152 * c.g + 0.0722 * c.b, 0.0, 1.0);
        float shMask = pow(max(1.0 - luma, 0.0), 2.2);
        float hiMask = pow(max(luma, 0.0), 2.2);
        float sh = clamp(u_shadows, -1.0, 1.0);
        float hi = clamp(u_highlights, -1.0, 1.0);
        c = c + c * (sh * 0.65 * shMask) + vec3(sh * 0.08 * shMask);
        c = c + vec3((hi * 0.45 * hiMask) * (1.0 - 0.35 * hiMask));

        float conMult = 1.0 + clamp(u_contrast, -1.0, 1.0) * 0.85;
        c = (c - 0.5) * conMult + 0.5;

        float luma2 = 0.2126 * c.r + 0.7152 * c.g + 0.0722 * c.b;
        float maxC = max(c.r, max(c.g, c.b));
        float minC = min(c.r, min(c.g, c.b));
        float satLvl = clamp(maxC - minC, 0.0, 1.0);
        float factor = max(0.0, 1.0 + clamp(u_saturation, -1.0, 1.0) + clamp(u_vibrance, -1.0, 1.0) * (1.0 - satLvl) * 0.85);
        c = vec3(luma2) + (c - vec3(luma2)) * factor;

        float intensity = clamp(u_lutIntensity, 0.0, 1.0);
        if (intensity > 0.001 && u_lutPreset > 0) {
          vec3 baseC = clamp(c, 0.0, 1.0);
          vec3 lutC = applyPresetLook(baseC, u_lutPreset);
          c = mix(baseC, lutC, intensity);
        }

        vec3 outRgb = clamp(c, 0.0, 1.0);
        if (u_zebras == 1) {
          float yl = dot(outRgb, vec3(0.2126, 0.7152, 0.0722));
          if (yl > 0.94 && mod(gl_FragCoord.x + gl_FragCoord.y, 12.0) < 5.0) {
            outRgb = mix(outRgb, vec3(1.0, 0.35, 0.22), 0.78);
          }
        }
        fragColor = vec4(outRgb, 1.0);
      }
    `;

    const compile = (type, src) => {
      const sh = gl.createShader(type);
      gl.shaderSource(sh, src);
      gl.compileShader(sh);
      if (!gl.getShaderParameter(sh, gl.COMPILE_STATUS)) {
        gl.deleteShader(sh);
        return null;
      }
      return sh;
    };
    const vs = compile(gl.VERTEX_SHADER, vsSrc);
    const fs = compile(gl.FRAGMENT_SHADER, fsSrc);
    if (!vs || !fs) {
      if (vs) gl.deleteShader(vs);
      if (fs) gl.deleteShader(fs);
      return null;
    }
    const prog = gl.createProgram();
    gl.attachShader(prog, vs);
    gl.attachShader(prog, fs);
    gl.linkProgram(prog);
    gl.deleteShader(vs);
    gl.deleteShader(fs);
    if (!gl.getProgramParameter(prog, gl.LINK_STATUS)) {
      gl.deleteProgram(prog);
      return null;
    }
    gl.useProgram(prog);

    const buf = gl.createBuffer();
    gl.bindBuffer(gl.ARRAY_BUFFER, buf);
    gl.bufferData(gl.ARRAY_BUFFER, new Float32Array([-1, -1, 1, -1, -1, 1, 1, 1]), gl.STATIC_DRAW);
    const aPos = gl.getAttribLocation(prog, "a_pos");
    gl.enableVertexAttribArray(aPos);
    gl.vertexAttribPointer(aPos, 2, gl.FLOAT, false, 0, 0);

    const frameTex = gl.createTexture();
    gl.activeTexture(gl.TEXTURE0);
    gl.bindTexture(gl.TEXTURE_2D, frameTex);
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MIN_FILTER, gl.LINEAR);
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MAG_FILTER, gl.LINEAR);
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_S, gl.CLAMP_TO_EDGE);
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_T, gl.CLAMP_TO_EDGE);

    const lutTex = gl.createTexture();
    gl.activeTexture(gl.TEXTURE1);
    gl.bindTexture(gl.TEXTURE_3D, lutTex);
    gl.texParameteri(gl.TEXTURE_3D, gl.TEXTURE_MIN_FILTER, gl.LINEAR);
    gl.texParameteri(gl.TEXTURE_3D, gl.TEXTURE_MAG_FILTER, gl.LINEAR);
    gl.texParameteri(gl.TEXTURE_3D, gl.TEXTURE_WRAP_S, gl.CLAMP_TO_EDGE);
    gl.texParameteri(gl.TEXTURE_3D, gl.TEXTURE_WRAP_T, gl.CLAMP_TO_EDGE);
    gl.texParameteri(gl.TEXTURE_3D, gl.TEXTURE_WRAP_R, gl.CLAMP_TO_EDGE);
    gl.pixelStorei(gl.UNPACK_ALIGNMENT, 1);
    gl.texImage3D(gl.TEXTURE_3D, 0, gl.RGB8, 33, 33, 33, 0, gl.RGB, gl.UNSIGNED_BYTE, null);

    let hasCustomLut = false;
    let disposed = false;
    const onContextLost = (ev) => {
      ev.preventDefault();
      disposed = true;
    };
    canvas.addEventListener("webglcontextlost", onContextLost);
    const loc = (n) => gl.getUniformLocation(prog, n);
    const u = {
      tex: loc("u_tex"),
      customLut: loc("u_customLut"),
      hasCustomLut: loc("u_hasCustomLut"),
      bypass: loc("u_bypass"),
      zebras: loc("u_zebras"),
      splitEnabled: loc("u_splitEnabled"),
      splitX: loc("u_splitX"),
      lutPreset: loc("u_lutPreset"),
      lutIntensity: loc("u_lutIntensity"),
      exposure: loc("u_exposure"),
      contrast: loc("u_contrast"),
      highlights: loc("u_highlights"),
      shadows: loc("u_shadows"),
      temperature: loc("u_temperature"),
      tint: loc("u_tint"),
      saturation: loc("u_saturation"),
      vibrance: loc("u_vibrance"),
      lift: loc("u_lift"),
      gamma: loc("u_gamma"),
      gain: loc("u_gain"),
    };
    gl.uniform1i(u.tex, 0);
    gl.uniform1i(u.customLut, 1);

    return {
      isDisposed() {
        return disposed || gl.isContextLost();
      },
      setCustomLut(rgb33) {
        if (disposed || gl.isContextLost()) return;
        if (!rgb33 || rgb33.length !== 33 * 33 * 33 * 3) {
          hasCustomLut = false;
          return;
        }
        gl.activeTexture(gl.TEXTURE1);
        gl.bindTexture(gl.TEXTURE_3D, lutTex);
        gl.pixelStorei(gl.UNPACK_ALIGNMENT, 1);
        gl.texSubImage3D(gl.TEXTURE_3D, 0, 0, 0, 0, 33, 33, 33, gl.RGB, gl.UNSIGNED_BYTE, rgb33);
        hasCustomLut = true;
      },
      uploadFrame(source) {
        if (disposed || gl.isContextLost()) return;
        gl.activeTexture(gl.TEXTURE0);
        gl.bindTexture(gl.TEXTURE_2D, frameTex);
        gl.pixelStorei(gl.UNPACK_FLIP_Y_WEBGL, true);
        gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA, gl.RGBA, gl.UNSIGNED_BYTE, source);
      },
      uploadRgbaPixels(width, height, rgbaBytes) {
        if (disposed || gl.isContextLost() || !rgbaBytes || width <= 0 || height <= 0) return;
        gl.activeTexture(gl.TEXTURE0);
        gl.bindTexture(gl.TEXTURE_2D, frameTex);
        gl.pixelStorei(gl.UNPACK_FLIP_Y_WEBGL, true);
        gl.pixelStorei(gl.UNPACK_ALIGNMENT, 4);
        gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA, width, height, 0, gl.RGBA, gl.UNSIGNED_BYTE, rgbaBytes);
      },
      render(grade, opts = {}) {
        if (disposed || gl.isContextLost()) return;
        const g = grade || DEFAULT_COLOR_GRADE;
        gl.viewport(0, 0, canvas.width, canvas.height);
        gl.useProgram(prog);
        gl.uniform1i(u.hasCustomLut, hasCustomLut ? 1 : 0);
        gl.uniform1i(u.bypass, opts.forceRaw || !g.pro_mode_enabled || g.bypass ? 1 : 0);
        gl.uniform1i(u.zebras, opts.zebras ? 1 : 0);
        gl.uniform1i(u.splitEnabled, opts.splitEnabled && g.pro_mode_enabled && !g.bypass ? 1 : 0);
        gl.uniform1f(u.splitX, Math.max(0.05, Math.min(0.95, opts.splitX ?? 0.5)));
        const presetIdx = LUT_PRESET_INDEX[(g.lut_preset || "none").toLowerCase()] || 0;
        gl.uniform1i(u.lutPreset, presetIdx);
        gl.uniform1f(u.lutIntensity, Number(g.lut_intensity ?? 1.0));
        gl.uniform1f(u.exposure, Number(g.exposure) || 0);
        gl.uniform1f(u.contrast, Number(g.contrast) || 0);
        gl.uniform1f(u.highlights, Number(g.highlights) || 0);
        gl.uniform1f(u.shadows, Number(g.shadows) || 0);
        gl.uniform1f(u.temperature, Number(g.temperature) || 0);
        gl.uniform1f(u.tint, Number(g.tint) || 0);
        gl.uniform1f(u.saturation, Number(g.saturation) || 0);
        gl.uniform1f(u.vibrance, Number(g.vibrance) || 0);
        gl.uniform3f(u.lift, Number(g.lift_r) || 0, Number(g.lift_g) || 0, Number(g.lift_b) || 0);
        gl.uniform3f(u.gamma, Number(g.gamma_r) || 0, Number(g.gamma_g) || 0, Number(g.gamma_b) || 0);
        gl.uniform3f(u.gain, Number(g.gain_r) || 0, Number(g.gain_g) || 0, Number(g.gain_b) || 0);
        gl.drawArrays(gl.TRIANGLE_STRIP, 0, 4);
      },
      dispose() {
        if (disposed) return;
        disposed = true;
        canvas.removeEventListener("webglcontextlost", onContextLost);
        try {
          gl.bindTexture(gl.TEXTURE_2D, null);
          gl.bindTexture(gl.TEXTURE_3D, null);
          gl.bindBuffer(gl.ARRAY_BUFFER, null);
          gl.useProgram(null);
          gl.deleteTexture(frameTex);
          gl.deleteTexture(lutTex);
          gl.deleteBuffer(buf);
          gl.deleteProgram(prog);
        } catch (_) {}
      },
    };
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

  function drawGradeHistogram(sourceCanvas) {
    const histCanvas = $("grade-histogram-canvas");
    if (!histCanvas || !sourceCanvas || !proGradeOpen) return;
    const now = performance.now();
    if (now - gradeLastHistMs < 48) return;
    gradeLastHistMs = now;
    if (!gradeHistOffscreen) {
      gradeHistOffscreen = document.createElement("canvas");
      gradeHistOffscreen.width = 64;
      gradeHistOffscreen.height = 36;
    }
    const octx = gradeHistOffscreen.getContext("2d", { willReadFrequently: true });
    const hctx = histCanvas.getContext("2d");
    if (!octx || !hctx) return;
    octx.clearRect(0, 0, 64, 36);
    octx.drawImage(sourceCanvas, 0, 0, 64, 36);
    const data = octx.getImageData(0, 0, 64, 36).data;
    const bins = 48;
    const rBins = new Uint32Array(bins);
    const gBins = new Uint32Array(bins);
    const bBins = new Uint32Array(bins);
    for (let i = 0; i < data.length; i += 4) {
      rBins[Math.min(bins - 1, (data[i] * bins) >> 8)]++;
      gBins[Math.min(bins - 1, (data[i + 1] * bins) >> 8)]++;
      bBins[Math.min(bins - 1, (data[i + 2] * bins) >> 8)]++;
    }
    let maxVal = 1;
    for (let i = 0; i < bins; i++) {
      if (rBins[i] > maxVal) maxVal = rBins[i];
      if (gBins[i] > maxVal) maxVal = gBins[i];
      if (bBins[i] > maxVal) maxVal = bBins[i];
    }
    const W = histCanvas.width;
    const H = histCanvas.height;
    hctx.clearRect(0, 0, W, H);
    hctx.globalCompositeOperation = "screen";
    const drawCh = (arr, color) => {
      hctx.beginPath();
      hctx.moveTo(0, H);
      for (let i = 0; i < bins; i++) {
        const x = (i / (bins - 1)) * W;
        const y = H - (Math.min(1, Math.sqrt(arr[i] / maxVal))) * (H - 3);
        hctx.lineTo(x, y);
      }
      hctx.lineTo(W, H);
      hctx.closePath();
      hctx.fillStyle = color;
      hctx.fill();
    };
    drawCh(rBins, "rgba(255, 92, 92, 0.55)");
    drawCh(gBins, "rgba(92, 224, 132, 0.55)");
    drawCh(bBins, "rgba(92, 168, 255, 0.55)");
    hctx.globalCompositeOperation = "source-over";
  }

  function disposePreviewGradeRenderer() {
    if (previewGradeRenderer) {
      previewGradeRenderer.dispose();
      previewGradeRenderer = null;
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
    return Boolean((mirrorStreamActive || (photoStreamActive && liveTileHasVideoFrame)) && S?.camera_mode !== "photo");
  }

  function ensurePreviewGlReady(w, h) {
    const glCanvas = $("preview-grade-canvas");
    if (!glCanvas) return null;
    if (w > 0 && h > 0 && (glCanvas.width !== w || glCanvas.height !== h)) {
      glCanvas.width = w;
      glCanvas.height = h;
    }
    if (previewGradeRenderer?.isDisposed?.()) {
      previewGradeRenderer = null;
    }
    if (!previewGradeRenderer) {
      previewGradeRenderer = createWebGLGradeRenderer(glCanvas);
      if (previewGradeRenderer && gradeCustomLutRgb33) {
        previewGradeRenderer.setCustomLut(gradeCustomLutRgb33);
      }
    }
    return previewGradeRenderer;
  }

  function applyLiveTileTransform(el, includeMirror) {
    if (!el || !S) return;
    const tile = $("preview-tile");
    const tw = tile?.clientWidth || 320;
    const th = tile?.clientHeight || 200;
    const px = spring.panX.cur * tw * 0.36;
    const py = spring.panY.cur * th * 0.36;
    const mirrorSign = includeMirror && (S.capture_orientation || "").startsWith("flip") ? -1 : 1;
    const sx = spring.zoom.cur * mirrorSign;
    const sy = spring.zoom.cur;
    if (Math.abs(px) > 0.2 || Math.abs(py) > 0.2 || Math.abs(sx - 1) > 0.002 || Math.abs(sy - 1) > 0.002) {
      el.style.transform = `translate3d(${px.toFixed(2)}px, ${py.toFixed(2)}px, 0) scale(${sx.toFixed(3)}, ${sy.toFixed(3)})`;
    } else {
      el.style.transform = "";
    }
  }

  function renderLiveTileWithCurrentGrade() {
    if (document.hidden || !isLiveTiledCameraActive() || !S) return;
    const glCanvas = $("preview-grade-canvas");
    const rawCanvas = $("preview-live-raw-canvas");
    const vecWrap = $("preview-chicken-wrap");
    if (!glCanvas || !vecWrap) return;

    const g = ensureGradeObj();
    const in3dOptical = Boolean(is3dPhysicallyFanned() && S?.camera_mode !== "photo");
    const useMirrorFlip = Boolean(photoStreamActive && !mirrorStreamActive);

    if (mirrorStreamActive && lastMirrorFrame) {
      const { w, h, rgba } = lastMirrorFrame;
      const renderer = ensurePreviewGlReady(w, h);
      if (renderer) {
        renderer.uploadRgbaPixels(w, h, rgba);
        renderer.render(g, {
          forceRaw: Boolean(gradeHoldRaw && proGradeFloating),
          zebras: false,
          splitEnabled: gradeSplitEnabled && proGradeOpen && !proGradeFloating && !in3dOptical,
          splitX: gradeSplitPos,
        });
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
    } else if (photoStreamActive && liveTileHasVideoFrame && previewGradeRenderer) {
      previewGradeRenderer.render(g, {
        forceRaw: Boolean(gradeHoldRaw && proGradeFloating),
        zebras: false,
        splitEnabled: gradeSplitEnabled && proGradeOpen && !proGradeFloating && !in3dOptical,
        splitX: gradeSplitPos,
      });
    }

    vecWrap.classList.add("grade-hidden-vec");
    applyLiveTileTransform(glCanvas, useMirrorFlip);
    if (rawCanvas) {
      applyLiveTileTransform(rawCanvas, useMirrorFlip);
      rawCanvas.classList.toggle("hidden", !in3dOptical);
    }

    if (in3dOptical) {
      if (isGradeActive(g)) {
        glCanvas.classList.remove("hidden");
      } else {
        glCanvas.style.clipPath = "";
        glCanvas.classList.add("hidden");
      }
      sync3dOpticalClipAndMask();
    } else {
      glCanvas.style.clipPath = "";
      glCanvas.classList.remove("hidden");
      sync3dOpticalClipAndMask();
    }
    if (proGradeOpen) {
      drawGradeHistogram(glCanvas);
    }
  }

  function renderPreviewGradeCanvas(tw, th, px, py, sx, sy, angleDeg) {
    if (document.hidden) return;
    const glCanvas = $("preview-grade-canvas");
    const rawCanvas = $("preview-live-raw-canvas");
    const vecWrap = $("preview-chicken-wrap");
    if (!glCanvas || !vecWrap || !S) return;
    if (isLiveTiledCameraActive()) {
      renderLiveTileWithCurrentGrade();
      return;
    }
    if (rawCanvas) {
      rawCanvas.classList.add("hidden");
      rawCanvas.style.transform = "";
    }
    glCanvas.style.transform = "";
    const g = ensureGradeObj();
    const useGl = Boolean(g.pro_mode_enabled && (!g.bypass || gradeSplitEnabled || proGradeOpen));
    if (!useGl) {
      disposePreviewGradeRenderer();
      vecWrap.classList.remove("grade-hidden-vec");
      sync3dOpticalClipAndMask();
      return;
    }
    if (previewGradeRenderer?.isDisposed?.()) {
      previewGradeRenderer = null;
    }
    if (!previewGradeRenderer) {
      previewGradeRenderer = createWebGLGradeRenderer(glCanvas);
      if (previewGradeRenderer && gradeCustomLutRgb33) {
        previewGradeRenderer.setCustomLut(gradeCustomLutRgb33);
      }
    }
    if (!previewGradeRenderer) {
      glCanvas.style.clipPath = "";
      glCanvas.classList.add("hidden");
      vecWrap.classList.remove("grade-hidden-vec");
      sync3dOpticalClipAndMask();
      return;
    }
    const img = ensurePreviewGradeVectorImg();
    if (!img) {
      glCanvas.style.clipPath = "";
      glCanvas.classList.add("hidden");
      vecWrap.classList.remove("grade-hidden-vec");
      sync3dOpticalClipAndMask();
      return;
    }

    const dpr = Math.min(2, window.devicePixelRatio || 1);
    const rw = Math.max(64, Math.round(tw * dpr));
    const rh = Math.max(48, Math.round(th * dpr));
    if (glCanvas.width !== rw || glCanvas.height !== rh) {
      glCanvas.width = rw;
      glCanvas.height = rh;
    }
    if (!gradeSourceOffscreen) {
      gradeSourceOffscreen = document.createElement("canvas");
    }
    if (gradeSourceOffscreen.width !== rw || gradeSourceOffscreen.height !== rh) {
      gradeSourceOffscreen.width = rw;
      gradeSourceOffscreen.height = rh;
    }
    const sctx = gradeSourceOffscreen.getContext("2d", { alpha: false });
    if (!sctx) return;

    sctx.fillStyle = previewCustomization.custom_preview_bg || "#4682b4";
    sctx.fillRect(0, 0, rw, rh);

    sctx.save();
    const isCustomVec = Boolean(previewCustomization.has_custom_preview && img === $("custom-mascot-img"));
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

    const in3dOptical = Boolean(is3dPhysicallyFanned() && S?.camera_mode !== "photo");
    previewGradeRenderer.uploadFrame(gradeSourceOffscreen);
    previewGradeRenderer.render(g, {
      forceRaw: Boolean(gradeHoldRaw && proGradeFloating),
      zebras: Boolean(photoZebrasEnabled && S?.camera_mode === "photo"),
      splitEnabled: gradeSplitEnabled && proGradeOpen && !proGradeFloating && !in3dOptical,
      splitX: gradeSplitPos,
    });
    if (in3dOptical) {
      vecWrap.classList.remove("grade-hidden-vec");
      if (isGradeActive(g)) {
        glCanvas.classList.remove("hidden");
      } else {
        glCanvas.style.clipPath = "";
        glCanvas.classList.add("hidden");
      }
      sync3dOpticalClipAndMask();
    } else {
      glCanvas.style.clipPath = "";
      glCanvas.classList.remove("hidden");
      vecWrap.classList.add("grade-hidden-vec");
      sync3dOpticalClipAndMask();
    }
    if (proGradeOpen) {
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
      orbHolding ||
      grade3dInspect ||
      grade3dIntroActive ||
      layerPickerPinned ||
      ((orbHovered || stackHovered) && !orbIgnoreHoverUntilLeave)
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
    const in3dOptical = Boolean(is3dPhysicallyFanned() && S?.camera_mode !== "photo");
    if (!in3dOptical) {
      if (glCanvas && glCanvas.style.clipPath) glCanvas.style.clipPath = "";
      if (cutout && cutout.getAttribute("points")) cutout.setAttribute("points", "");
      return;
    }
    const { gradeClip, overhangPoints } = compute3dOpticalMasks();
    const g = S ? ensureGradeObj() : DEFAULT_COLOR_GRADE;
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
    const isCamActive = Boolean(boot?.is_running || stack.classList.contains("cam-active"));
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
    const isCamActive = Boolean(boot?.is_running || stack.classList.contains("cam-active"));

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
    if (!orbHolding) return;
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
    const g = S ? ensureGradeObj() : DEFAULT_COLOR_GRADE;
    const active = isGradeActive(g);
    const presetKey = (g.lut_preset || "none").toLowerCase();

    if (orb) {
      let mode = "layers";
      if (previewEditorOpen) mode = "preview";
      else if (proGradeOpen) mode = "wheel";
      orb.dataset.orbMode = mode;
      const expanded = Boolean(proGradeOpen || previewEditorOpen);
      orb.classList.toggle("expanded", expanded);
      orb.setAttribute("aria-expanded", expanded || layerPickerPinned ? "true" : "false");
    }
    if (orbLbl) {
      if (previewEditorOpen) {
        orbLbl.textContent = "Preview";
      } else if (proGradeOpen) {
        orbLbl.textContent =
          active && presetKey !== "none"
            ? LUT_PRESET_LABELS[presetKey] || g.custom_lut_name || "Color Grade"
            : "Color Grade";
      } else {
        orbLbl.textContent = "Layers";
      }
    }
    const showProSwitcher = Boolean(proGradeOpen && layerPickerPinned && !orbHolding);
    const switcherSwapped = showProSwitcher !== prevProSwitcherVisible;
    prevProSwitcherVisible = showProSwitcher;
    if (tb) {
      tb.classList.toggle("hidden", !proGradeOpen || showProSwitcher);
    }
    if (btnBase) {
      const showBase = Boolean(proGradeOpen || previewEditorOpen);
      btnBase.classList.toggle("hidden", !showBase);
      const baseSpan = btnBase.querySelector("span");
      if (baseSpan) {
        baseSpan.textContent =
          proGradeOpen && proGradeReturnMode === "photo" ? "Back to Photos" : "Base Tabs";
      }
    }
    if (btnGrade) {
      btnGrade.classList.toggle("hidden", proGradeOpen);
    }
    if (btnPrev) {
      btnPrev.classList.toggle("hidden", previewEditorOpen);
    }
    if (tray) {
      tray.classList.toggle("pro-swap", Boolean(proGradeOpen));
      const showTray = Boolean(
        !orbHolding &&
          (showProSwitcher ||
            previewEditorOpen ||
            (!proGradeOpen &&
              (layerPickerPinned || ((orbHovered || stackHovered) && !orbIgnoreHoverUntilLeave))))
      );
      tray.classList.toggle("open", showTray);
      if (proGradeOpen && switcherSwapped) {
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
    const isCamActive = Boolean(boot?.is_running || stack.dataset.simCam === "1");
    stack.classList.toggle("cam-active", isCamActive);
    const mainTag = $("grade-layer-main-tag");
    if (mainTag) {
      mainTag.textContent = isCamActive ? "LIVE CAMERA" : "PREVIEW";
    }

    const isDeep = !reduced && orbHolding;
    const isFanned =
      !reduced &&
      !isDeep &&
      (grade3dInspect ||
        grade3dIntroActive ||
        layerPickerPinned ||
        ((orbHovered || stackHovered) && !orbIgnoreHoverUntilLeave));

    const was3d =
      stack.classList.contains("is-3d-deep") || stack.classList.contains("is-3d-fanned");
    stack.classList.toggle("is-3d-deep", isDeep);
    stack.classList.toggle("is-3d-fanned", isFanned);

    stack3dSpring.targetVisible = isDeep || isFanned;
    if (!stack3dSpring.targetVisible) {
      stack3dSpring.scrubbing = false;
      stack3dSpring.tiltActive = false;
    } else if (isFanned && !orbHolding && !stack3dSpring.tiltActive) {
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
    const isCamActive = Boolean(boot?.is_running || stack?.dataset?.simCam === "1");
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

  function sampleCustomLut33Js(rgb) {
    if (!gradeCustomLutRgb33 || gradeCustomLutRgb33.length !== 33 * 33 * 33 * 3) return rgb;
    const clamp01 = (v) => Math.max(0, Math.min(1, v));
    const rx = clamp01(rgb[0]) * 32;
    const gy = clamp01(rgb[1]) * 32;
    const bz = clamp01(rgb[2]) * 32;
    const r0 = Math.min(32, Math.floor(rx));
    const g0 = Math.min(32, Math.floor(gy));
    const b0 = Math.min(32, Math.floor(bz));
    const r1 = Math.min(32, r0 + 1);
    const g1 = Math.min(32, g0 + 1);
    const b1 = Math.min(32, b0 + 1);
    const fr = rx - r0;
    const fg = gy - g0;
    const fb = bz - b0;
    const at = (r, g, b) => {
      const idx = ((b * 33 + g) * 33 + r) * 3;
      return [
        gradeCustomLutRgb33[idx] / 255,
        gradeCustomLutRgb33[idx + 1] / 255,
        gradeCustomLutRgb33[idx + 2] / 255,
      ];
    };
    const mix = (a, b, t) => [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t, a[2] + (b[2] - a[2]) * t];
    const c00 = mix(at(r0, g0, b0), at(r1, g0, b0), fr);
    const c10 = mix(at(r0, g1, b0), at(r1, g1, b0), fr);
    const c01 = mix(at(r0, g0, b1), at(r1, g0, b1), fr);
    const c11 = mix(at(r0, g1, b1), at(r1, g1, b1), fr);
    return mix(mix(c00, c10, fg), mix(c01, c11, fg), fb);
  }

  function evaluateGradeRgbJs(rgb, g) {
    const cl = (v, lo, hi) => Math.max(lo, Math.min(hi, v));
    const expMult = Math.pow(2, cl(Number(g.exposure) || 0, -2, 2));
    let r = rgb[0] * expMult;
    let gr = rgb[1] * expMult;
    let b = rgb[2] * expMult;

    const temp = cl(Number(g.temperature) || 0, -1, 1);
    const tint = cl(Number(g.tint) || 0, -1, 1);
    r *= 1 + temp * 0.22 + tint * 0.08;
    gr *= 1 - tint * 0.14;
    b *= 1 - temp * 0.22 + tint * 0.08;

    const bal = (c, li, ga, gn) => {
      const lifted = c + cl(li, -0.3, 0.3) * (1 - cl(c, 0, 1));
      const gained = lifted * (1 + cl(gn, -0.3, 0.3));
      return Math.pow(Math.max(0, gained), 1 / Math.max(0.25, 1 + cl(ga, -0.3, 0.3)));
    };
    r = bal(r, Number(g.lift_r) || 0, Number(g.gamma_r) || 0, Number(g.gain_r) || 0);
    gr = bal(gr, Number(g.lift_g) || 0, Number(g.gamma_g) || 0, Number(g.gain_g) || 0);
    b = bal(b, Number(g.lift_b) || 0, Number(g.gamma_b) || 0, Number(g.gain_b) || 0);

    const luma = cl(0.2126 * r + 0.7152 * gr + 0.0722 * b, 0, 1);
    const shM = Math.pow(1 - luma, 2.2);
    const hiM = Math.pow(luma, 2.2);
    const sh = cl(Number(g.shadows) || 0, -1, 1);
    const hi = cl(Number(g.highlights) || 0, -1, 1);
    const tone = (c) => c + c * (sh * 0.65 * shM) + sh * 0.08 * shM + hi * 0.45 * hiM * (1 - 0.35 * hiM);
    r = tone(r);
    gr = tone(gr);
    b = tone(b);

    const conMult = 1 + cl(Number(g.contrast) || 0, -1, 1) * 0.85;
    r = (r - 0.5) * conMult + 0.5;
    gr = (gr - 0.5) * conMult + 0.5;
    b = (b - 0.5) * conMult + 0.5;

    const l2 = 0.2126 * r + 0.7152 * gr + 0.0722 * b;
    const satLvl = cl(Math.max(r, gr, b) - Math.min(r, gr, b), 0, 1);
    const factor = Math.max(0, 1 + cl(Number(g.saturation) || 0, -1, 1) + cl(Number(g.vibrance) || 0, -1, 1) * (1 - satLvl) * 0.85);
    r = l2 + (r - l2) * factor;
    gr = l2 + (gr - l2) * factor;
    b = l2 + (b - l2) * factor;

    const intensity = cl(Number(g.lut_intensity ?? 1), 0, 1);
    const preset = (g.lut_preset || "none").toLowerCase();
    if (intensity > 0.001 && preset !== "none") {
      const base = [cl(r, 0, 1), cl(gr, 0, 1), cl(b, 0, 1)];
      let lr = base[0];
      let lg = base[1];
      let lb = base[2];
      if (preset === "studio-clean") {
        lr = ((lr - 0.5) * 1.07 + 0.5) * 1.015;
        lg = (lg - 0.5) * 1.07 + 0.5;
        lb = ((lb - 0.5) * 1.07 + 0.5) * 0.99;
        const l = 0.2126 * lr + 0.7152 * lg + 0.0722 * lb;
        lr = l + (lr - l) * 1.08; lg = l + (lg - l) * 1.08; lb = l + (lb - l) * 1.08;
      } else if (preset === "warm-film") {
        lr = 0.03 + lr * 0.955; lg = 0.015 + lg * 0.955; lb = 0.025 + lb * 0.91;
        const l = cl(0.2126 * lr + 0.7152 * lg + 0.0722 * lb, 0, 1);
        lr = (lr + 0.055 * l - 0.5) * 1.06 + 0.5;
        lg = (lg + 0.022 * l - 0.5) * 1.06 + 0.5;
        lb = (lb - 0.035 * l - 0.5) * 1.06 + 0.5;
      } else if (preset === "teal-orange") {
        const l = cl(0.2126 * lr + 0.7152 * lg + 0.0722 * lb, 0, 1);
        const sm = Math.pow(1 - l, 1.6);
        const hm = Math.pow(l, 1.4);
        lr = (lr + hm * 0.085 - sm * 0.055 - 0.5) * 1.12 + 0.5;
        lg = (lg + hm * 0.015 + sm * 0.022 - 0.5) * 1.12 + 0.5;
        lb = (lb + sm * 0.085 - hm * 0.075 - 0.5) * 1.12 + 0.5;
      } else if (preset === "moody-oled") {
        lr = Math.pow(Math.max(0, lr), 1.18) * 0.97;
        lg = Math.pow(Math.max(0, lg), 1.16) * 0.98;
        lb = Math.pow(Math.max(0, lb), 1.14) * 1.02;
        const l = 0.2126 * lr + 0.7152 * lg + 0.0722 * lb;
        lr = (l + (lr - l) * 0.84 - 0.5) * 1.15 + 0.5;
        lg = (l + (lg - l) * 0.84 - 0.5) * 1.15 + 0.5;
        lb = (l + (lb - l) * 0.84 - 0.5) * 1.15 + 0.5;
      } else if (preset === "crisp-daylight") {
        lr = (lr - 0.5) * 1.12 + 0.51; lg = (lg - 0.5) * 1.12 + 0.51; lb = (lb - 0.5) * 1.12 + 0.525;
        const l = 0.2126 * lr + 0.7152 * lg + 0.0722 * lb;
        lr = l + (lr - l) * 1.16; lg = l + (lg - l) * 1.16; lb = l + (lb - l) * 1.16;
      } else if (preset === "bw-silver") {
        const l = cl(0.299 * lr + 0.587 * lg + 0.114 * lb, 0, 1);
        const s = (l - 0.5) * 1.24 + 0.5;
        lr = s; lg = s; lb = s;
      } else if (preset === "custom" && gradeCustomLutRgb33) {
        [lr, lg, lb] = sampleCustomLut33Js(base);
      }
      r = base[0] + (lr - base[0]) * intensity;
      gr = base[1] + (lg - base[1]) * intensity;
      b = base[2] + (lb - base[2]) * intensity;
    }
    return [cl(r, 0, 1), cl(gr, 0, 1), cl(b, 0, 1)];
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
      sA = boostChroma(evaluateGradeRgbJs(baseA, g), 1.32);
      sB = boostChroma(evaluateGradeRgbJs(baseB, g), 1.45);
      sC = boostChroma(evaluateGradeRgbJs(baseC, g), 1.32);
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

  function debounceObsProGrade() {
    clearTimeout(obsProGradeTimer);
    obsProGradeTimer = setTimeout(() => {
      invoke("obs_apply_pro_grade", { settings: S }).then((res) => {
        const obsBadge = $("badge-route-obs");
        if (obsBadge) {
          obsBadge.classList.toggle("active", Boolean(isGradeActive(S?.color_grade) && res?.obs_synced));
        }
      }).catch(() => {});
    }, 65);
  }

  function setPreviewEditorOpen(open) {
    const next = Boolean(open);
    if (previewEditorOpen === next) return;
    if (next && proGradeOpen) {
      setProGradeOpen(false, null, true);
    }
    previewEditorOpen = next;
    layerPickerPinned = false;
    const previewPanel = $("panel-preview-editor");

    if (previewEditorOpen) {
      if (S?.camera_mode === "photo") {
        S.camera_mode = "video";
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
      if (!proGradeOpen) {
        const basePanel = $(`panel-${activeTab}`);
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
    if (!proGradeFloating || !proGradeOpen || !targetEl) return;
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
    const wantFloating = next && (returnMode === "photo" || S?.camera_mode === "photo");
    if (next && returnMode) {
      proGradeReturnMode = returnMode;
    }
    if (proGradeOpen === next && (!next || proGradeFloating === wantFloating)) return;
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
      proGradeOpen = true;
      proGradeFloating = true;
      proGradeReturnMode = "photo";
      orbPrimaryLayer = "grade";
      layerPickerPinned = false;
      grade3dInspect = false;
      grade3dIntroActive = false;
      orbHolding = false;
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
      const wasFloating = proGradeFloating;
      proGradeOpen = true;
      proGradeFloating = false;
      orbPrimaryLayer = "grade";
      layerPickerPinned = false;

      if (wasFloating) {
        photoHost?.classList.add("hidden");
        photoShell?.classList.remove("photo-grade-open");
        miniOrb?.classList.remove("active");
        proPanel?.classList.remove("floating-photo-grade");
        restorePanelToRightCol();
      }
      if (S?.camera_mode === "photo") {
        S.camera_mode = "video";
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
        grade3dIntroActive = true;
        update3dStackVisuals();
        grade3dFanTimer = setTimeout(() => {
          grade3dIntroActive = false;
          update3dStackVisuals();
        }, 950);
      }
      gradeLastHistMs = 0;
    } else {
      endGradeScrubSolo();
      const wasFloating = proGradeFloating;
      proGradeOpen = false;
      proGradeFloating = false;
      grade3dInspect = false;
      grade3dIntroActive = false;
      orbHolding = false;
      clearTimeout(grade3dFanTimer);

      if (wasFloating) {
        if (orbPrimaryLayer === "grade") {
          orbPrimaryLayer = "layers";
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
          const basePanel = $(`panel-${activeTab}`);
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

  function syncGradeUi() {
    if (!S) return;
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
      const el = $(id);
      if (el) {
        el.value = String(val);
        updateRangeFill(el);
      }
      const lbl = $(lblId);
      if (lbl) lbl.textContent = fmt(Number(val) || 0);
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
      const showSplit = Boolean(proGradeOpen && gradeSplitEnabled && g.pro_mode_enabled && !g.bypass);
      splitHandle.classList.toggle("hidden", !showSplit);
      splitHandle.style.left = `${(gradeSplitPos * 100).toFixed(1)}%`;
      splitHandle.setAttribute("aria-valuenow", String(Math.round(gradeSplitPos * 100)));
      if (showSplit && !prevSplitShown) {
        animateReveal(splitHandle, "translate3d(0, 0, 0) scale(0.96)", 260);
      }
      prevSplitShown = showSplit;
    }

    $("badge-route-obs")?.classList.toggle("active", Boolean(active && boot?.obs_connected));
    $("badge-route-photo")?.classList.toggle("active", active);
    $("badge-route-rec")?.classList.toggle("active", active);
    const hint = $("grade-active-hint");
    if (hint) {
      hint.textContent = g.bypass
        ? "Bypass active — showing ungraded original feed."
        : active
        ? `Live on preview, Photos${boot?.obs_connected ? ", and OBS LUT" : " & Recording exports"}.`
        : "Enable Pro Output or pick a look to grade live.";
    }

    const gradeRecBtn = $("btn-grade-rec");
    if (gradeRecBtn) {
      gradeRecBtn.disabled = !(Boolean(selectedRecPath) && active);
    }

    if (gradeLastPhotoFrame && photoGradeRenderer && photoStreamActive && S?.camera_mode === "photo") {
      photoGradeRenderer.render(g, {
        forceRaw: Boolean(gradeHoldRaw && proGradeFloating),
        zebras: Boolean(photoZebrasEnabled && S?.camera_mode === "photo"),
        splitEnabled: false,
        splitX: 0.5,
      });
      if (proGradeOpen) {
        drawGradeHistogram($("photo-live-canvas"));
      }
    }
    if (isLiveTiledCameraActive()) {
      renderLiveTileWithCurrentGrade();
    }
  }

  function updateRangeFill(input) {
    const min = parseFloat(input.min);
    const max = parseFloat(input.max);
    const val = parseFloat(input.value);
    const pct = max > min ? ((val - min) / (max - min)) * 100 : 0;
    input.style.setProperty("--pct", `${Math.max(0, Math.min(100, pct)).toFixed(2)}%`);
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
      if (effectivePhoto && photoStreamActive) {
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

  function askConfirm(title, message, okLabel = "Move to Recycle Bin") {
    const modal = $("confirm-modal");
    const tEl = $("confirm-modal-title");
    const mEl = $("confirm-modal-message");
    const okBtn = $("btn-confirm-ok");
    const cancelBtn = $("btn-confirm-cancel");
    if (!modal || !okBtn || !cancelBtn) {
      return Promise.resolve(true);
    }
    if (tEl) tEl.textContent = title || "Confirm";
    if (mEl) mEl.textContent = message || "";
    okBtn.textContent = okLabel;
    modal.classList.remove("hidden");
    okBtn.focus();
    return new Promise((resolve) => {
      const finish = (val) => {
        modal.classList.add("hidden");
        okBtn.onclick = null;
        cancelBtn.onclick = null;
        modal.onclick = null;
        document.removeEventListener("keydown", onKey);
        resolve(val);
      };
      const onKey = (e) => {
        if (e.key === "Escape") {
          e.preventDefault();
          finish(false);
        }
      };
      okBtn.onclick = () => finish(true);
      cancelBtn.onclick = () => finish(false);
      modal.onclick = (e) => { if (e.target === modal) finish(false); };
      document.addEventListener("keydown", onKey);
    });
  }

  function showCamToast(msg) {
    const el = $("cam-toast");
    if (!el) return;
    clearTimeout(toastTimer);
    if (toastCloseAnim) {
      toastCloseAnim.cancel();
      toastCloseAnim = null;
    }
    el.getAnimations?.().forEach((a) => a.cancel());
    el.textContent = msg;
    el.classList.remove("hidden");
    animateReveal(el, "translate3d(0, -10px, 0) scale(0.94)", 280);
    toastTimer = setTimeout(() => {
      if (!prefersReducedMotion()) {
        const anim = el.animate(
          [
            { opacity: 1, transform: "translate3d(0, 0, 0) scale(1)" },
            { opacity: 0, transform: "translate3d(0, -6px, 0) scale(0.96)" },
          ],
          { duration: 200, easing: "cubic-bezier(0.4, 0, 0.2, 1)" }
        );
        toastCloseAnim = anim;
        anim.onfinish = () => {
          if (toastCloseAnim === anim) {
            toastCloseAnim = null;
            el.classList.add("hidden");
          }
        };
        anim.oncancel = () => {
          if (toastCloseAnim === anim) toastCloseAnim = null;
        };
      } else {
        el.classList.add("hidden");
      }
    }, 2600);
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
    if (!S || !boot) return;

    // Action card summary
    const lensWord = S.camera_facing === "front" ? "front" : S.camera_facing === "external" ? "USB" : "rear";
    const arWord = S.camera_sizing_mode === "ar" ? S.camera_ar : S.camera_sizing_mode === "size" ? S.camera_size : "sensor";
    const fpsWord = S.camera_fps > 0 ? `${S.camera_fps} fps` : "Auto FPS";
    const dockWord = S.camera_window_mode === "embed" ? "Docked in Studio" : S.camera_window_mode === "tuck" ? "Tucked behind Studio" : S.camera_window_mode === "minimize" ? "Minimized" : "Floating window";
    const runningWithObs = Boolean(boot.is_running && !boot.launched_without_obs);
    const effectivePhoto = (S.camera_mode || "video") === "photo" && !runningWithObs;
    const obsWord = S.auto_open_obs ? " · Opens OBS Studio" : "";
    const micWord = S.audio_enabled ? " · Phone mic live" : " · Phone mic muted";
    const recWord = S.record_enabled ? ` · Saving ${(S.record_format || "mp4").toUpperCase()}` : "";
    $("left-headline").textContent = `${boot.is_running ? "Live" : "Ready to launch"} ${lensWord} camera (${arWord})`;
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
    if (!boot.show_setup) {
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
      if (tile.parentElement.id === "photo-viewfinder-stage" && photoStreamActive) {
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
    if (!boot.is_running) {
      $("label-primary-action").textContent = S.auto_open_obs ? "Start Camera & OBS" : "Start Camera";
    }
    const photoTopBtn = $("btn-photo-top-action");
    photoTopBtn.className = `btn ${boot.is_running ? "btn-coral" : "btn-primary"}`;
    $("icon-photo-top-action").innerHTML = boot.is_running ? ICON_PATH_STOP : ICON_PATH_VIDEOCAM;
    $("label-photo-top-action").textContent = boot.is_running ? "Stop Camera" : "Start Photo Camera";

    animateHiddenToggle($("photo-obs-note"), runningWithObs, "translate3d(0, -6px, 0) scale(0.985)", 240);
    animateHiddenToggle($("viewfinder-grid"), effectivePhoto && showViewfinderGrid && !photoStreamActive, "scale(1.01)", 220);
    animateHiddenToggle($("photo-live-grid"), effectivePhoto && showViewfinderGrid && photoStreamActive, "scale(1.01)", 220);

    syncPreviewTileHost(effectivePhoto, prevTileRect);
    if (!effectivePhoto && !boot.show_setup) {
      requestAnimationFrame(() => {
        if (!tabSpring.gliding) snapLiquidTabTo(activeTab, !tabSpring.initialized);
      });
    }

    // Camera App UI sync (Photos Mode)
    const isFront = S.camera_facing === "front";
    const flashOn = !isFront && S.camera_torch_mode === "always";
    const torchBtn = $("cam-torch-btn");
    torchBtn.disabled = isFront;
    torchBtn.classList.toggle("amber-active", flashOn);
    $("cam-torch-label").textContent = isFront ? "No Flash" : flashOn ? "Flash On" : "Flash Off";

    $("cam-timer-btn").classList.toggle("active", photoTimerSec > 0);
    $("cam-timer-label").textContent = photoTimerSec > 0 ? `${photoTimerSec}s Timer` : "Timer Off";

    document.querySelectorAll("[data-cam-ar]").forEach((b) => {
      const targetAr = b.dataset.camAr;
      const isMatch =
        S.camera_sizing_mode === "ar" &&
        (S.camera_ar || "").trim().toLowerCase() === targetAr.toLowerCase();
      b.classList.toggle("active", isMatch);
    });

    $("cam-grid-btn").classList.toggle("active", showViewfinderGrid);
    const isMirrored = (S.capture_orientation || "").startsWith("flip");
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
    $("photo-app-shell").classList.toggle("stream-live", effectivePhoto && photoStreamActive);

    const hasExternalCam =
      (boot.probed_cameras || []).some((c) => c.facing === "external") ||
      S.camera_facing === "external";
    document.querySelectorAll("[data-cam-lens]").forEach((b) => {
      if (b.dataset.camLens === "external") {
        b.classList.toggle("hidden", !hasExternalCam);
      }
      b.classList.toggle("active", b.dataset.camLens === (S.camera_facing || "back"));
    });

    animateHiddenToggle($("cam-apply-pill"), effectivePhoto && boot.is_running && boot.has_pending_heavy_changes, "translate3d(0, -6px, 0) scale(0.94)", 260);

    const canSnapNow = Boolean(boot.is_running && boot.launched_without_obs && !S.no_playback);
    $("cam-shutter-btn").disabled = !canSnapNow;
    $("cam-shutter-hint").textContent = canSnapNow
      ? "Click shutter or press Space"
      : boot.is_running
      ? "Disable Headless preview to snap photos"
      : "Start camera to take pictures";

    if (latestPhoto && latestPhotoDataUrl) {
      $("cam-gallery-thumb").src = latestPhotoDataUrl;
      $("cam-gallery-thumb").classList.remove("hidden");
      $("cam-gallery-empty-icon").classList.add("hidden");
      $("cam-latest-label").textContent = latestPhoto.name;
      $("cam-latest-sub").textContent = `${latestPhoto.width}×${latestPhoto.height} px`;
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
          ? S.camera_sizing_mode === "ar" && S.camera_ar === "16:10"
          : t.startsWith("size:") && S.camera_sizing_mode === "size" && S.camera_size === t.slice(5);
      b.classList.toggle("active", active);
    });
    document.querySelectorAll("[data-qfps]").forEach((b) => {
      b.classList.toggle("active", parseInt(b.dataset.qfps, 10) === S.camera_fps);
    });

    // Top Preset select
    const topSel = $("top-preset-select");
    if (topSel.options.length !== boot.all_presets.length) {
      topSel.innerHTML = "";
      boot.all_presets.forEach((p) => {
        const opt = document.createElement("option");
        opt.value = p.id;
        opt.textContent = p.name;
        opt.dataset.badge = p.badge;
        topSel.appendChild(opt);
      });
    }
    topSel.value = boot.active_preset_id;

    // Camera & Audio
    $("cam-facing").value = S.camera_facing;
    $("cam-sizing-mode").value = S.camera_sizing_mode;
    animateHiddenToggle($("cam-ar-block"), S.camera_sizing_mode === "ar", "translate3d(0, 6px, 0) scale(0.99)", 240);
    animateHiddenToggle($("cam-size-block"), S.camera_sizing_mode === "size", "translate3d(0, 6px, 0) scale(0.99)", 240);

    document.querySelectorAll("[data-ar]").forEach((b) => b.classList.toggle("active", b.dataset.ar === S.camera_ar));
    $("cam-ar-input").value = S.camera_ar;

    document.querySelectorAll("[data-res]").forEach((b) => b.classList.toggle("active", b.dataset.res === S.camera_size));
    $("cam-size-input").value = S.camera_size;

    document.querySelectorAll("[data-fps]").forEach((b) => b.classList.toggle("active", parseInt(b.dataset.fps, 10) === S.camera_fps));
    $("cam-fps-input").value = String(S.camera_fps);

    const deg = parseOrientationDeg(S.capture_orientation);
    $("cam-rotation").value = String(deg);
    $("cam-mirror").checked = (S.capture_orientation || "").startsWith("flip");
    $("cam-lock-orient").checked = Boolean(S.capture_orientation_lock);

    $("torch-seg").dataset.mode = S.camera_torch_mode;
    document.querySelectorAll(".torch-btn").forEach((b) => b.classList.toggle("active", b.dataset.torch === S.camera_torch_mode));

    $("audio-enabled").checked = Boolean(S.audio_enabled);
    $("mic-subpanel").classList.toggle("muted", !S.audio_enabled);
    $("audio-source").disabled = !S.audio_enabled;
    $("audio-source").value = S.audio_source;
    $("audio-no-playback").disabled = !S.audio_enabled;
    $("audio-no-playback").checked = Boolean(S.no_audio_playback);
    $("audio-noplayback-row").classList.toggle("disabled", !S.audio_enabled);

    // Pro Camera
    document.querySelectorAll("[data-codec]").forEach((b) => b.classList.toggle("active", b.dataset.codec === S.video_codec));
    $("slider-bitrate").value = S.video_bitrate_mbps;
    updateRangeFill($("slider-bitrate"));
    $("input-bitrate").value = S.video_bitrate_mbps;
    $("lbl-bitrate").textContent = `${S.video_bitrate_mbps} Mbps`;

    document.querySelectorAll("[data-gop]").forEach((b) => b.classList.toggle("active", parseInt(b.dataset.gop, 10) === S.gop_seconds));
    $("input-max-fps").value = String(S.max_fps || 0);
    $("input-video-buf").value = String(S.video_buffer_ms || 0);
    $("chk-h264-high").checked = Boolean(S.h264_high_profile);
    $("chk-high-speed").checked = Boolean(S.camera_high_speed);
    $("chk-ignore-enc").checked = Boolean(S.ignore_encoder_constraints);
    $("chk-print-fps").checked = Boolean(S.print_fps);

    document.querySelectorAll("[data-camsel]").forEach((b) => b.classList.toggle("active", b.dataset.camsel === S.camera_select_mode));
    $("input-camera-id").value = S.camera_id || "";
    $("slider-angle").value = S.angle || 0;
    updateRangeFill($("slider-angle"));
    $("input-angle").value = Number(S.angle || 0).toFixed(1);
    $("lbl-angle").textContent = `${Number(S.angle || 0).toFixed(1)}°`;
    $("chk-crop-enabled").checked = Boolean(S.crop_enabled);
    $("input-hw-crop").value = S.crop || "1920:1080:0:0";
    $("audio-codec").value = S.audio_codec || "opus";
    document.querySelectorAll("[data-ab]").forEach((b) => b.classList.toggle("active", parseInt(b.dataset.ab, 10) === S.audio_bitrate_kbps));

    // OBS & Framing
    $("slider-zoom").value = S.live_zoom;
    updateRangeFill($("slider-zoom"));
    $("lbl-zoom").textContent = `${Number(S.live_zoom).toFixed(2)}x`;
    $("slider-pan-x").value = S.live_pan_x;
    updateRangeFill($("slider-pan-x"));
    $("lbl-pan-x").textContent = `${Math.round(S.live_pan_x * 100)}%`;
    $("slider-pan-y").value = S.live_pan_y;
    updateRangeFill($("slider-pan-y"));
    $("lbl-pan-y").textContent = `${Math.round(S.live_pan_y * 100)}%`;

    $("crop-left").value = String(S.live_crop_left || 0);
    $("crop-right").value = String(S.live_crop_right || 0);
    $("crop-top").value = String(S.live_crop_top || 0);
    $("crop-bottom").value = String(S.live_crop_bottom || 0);

    $("slider-bri").value = S.obs_color_brightness;
    updateRangeFill($("slider-bri"));
    $("lbl-bri").textContent = Number(S.obs_color_brightness).toFixed(2);
    $("slider-con").value = S.obs_color_contrast;
    updateRangeFill($("slider-con"));
    $("lbl-con").textContent = Number(S.obs_color_contrast).toFixed(2);
    $("slider-sat").value = S.obs_color_saturation;
    updateRangeFill($("slider-sat"));
    $("lbl-sat").textContent = Number(S.obs_color_saturation).toFixed(2);

    $("obs-source-input").value = S.obs_target_source || "";
    $("chk-auto-obs").checked = Boolean(S.auto_open_obs);
    $("chk-hide-term").checked = Boolean(S.hide_terminal_window);
    $("obs-window-mode").value = S.camera_window_mode;
    $("obs-win-title").value = S.window_title || "ScrcpyCam-OBS";
    $("lbl-obs-exe-title").textContent = `[scrcpy.exe]: ${S.window_title || "ScrcpyCam-OBS"}`;

    $("obs-scene-name").value = S.obs_scene_name || "";
    $("chk-obs-vcam").checked = Boolean(S.obs_start_virtual_cam);
    $("chk-obs-rec").checked = Boolean(S.obs_start_recording);
    if ($("chk-obs-remote")) $("chk-obs-remote").checked = Boolean(S.obs_use_remote);
    if ($("input-obs-host")) $("input-obs-host").value = S.obs_host || "127.0.0.1";
    if ($("input-obs-port")) $("input-obs-port").value = String(S.obs_port || 4455);
    if ($("input-obs-password")) $("input-obs-password").value = S.obs_password || "";
    if ($("chk-obs-wss")) $("chk-obs-wss").checked = Boolean(S.obs_use_wss);
    if ($("remote-obs-details") && S.obs_use_remote) $("remote-obs-details").open = true;
    $("chk-keep-active").checked = Boolean(S.keep_active);
    $("chk-borderless").checked = Boolean(S.window_borderless);
    $("chk-aot").checked = Boolean(S.always_on_top);
    $("chk-fullscreen").checked = Boolean(S.fullscreen);
    $("win-w").value = String(S.window_width || 0);
    $("win-h").value = String(S.window_height || 0);
    const rd = (S.render_driver || "").trim().toLowerCase();
    $("render-driver").value = rd === "auto" ? "" : rd;
    $("bg-color").value = S.background_color || "#08080A";

    // Recordings
    $("rec-enabled").checked = Boolean(S.record_enabled);
    $("rec-format").value = S.record_format || "mp4";
    $("rec-orientation").value = S.record_orientation || "0";
    $("rec-template").value = S.record_filename_template || "YT_{date}_{time}_{preset}";
    $("rec-time-limit").value = String(S.time_limit_sec || 0);
    $("rec-no-playback").checked = Boolean(S.no_playback);

    // Settings
    $("conn-mode").value = S.connection_mode || "usb";
    $("input-extra-args").value = S.extra_args || "";

    refreshAllSelects();
    setSpringTargets(S);
    syncGradeUi();
  }

  function renderDevices(devices, label) {
    if (boot) {
      boot.devices = devices;
      boot.phone_status_label = label;
    }
    const ready = devices.some((d) => d.state === "device");
    $("phone-dot").className = `dot ${ready ? "mint" : ""}`;
    $("phone-status-text").textContent = label || "No phone plugged in";
    const setupPhone = $("setup-phone-val");
    setupPhone.textContent = label || "Plug USB & enable USB Debugging";
    setupPhone.classList.toggle("warn", !ready);

    const sel = $("target-device");
    sel.innerHTML = "";
    const autoOpt = document.createElement("option");
    autoOpt.value = "";
    autoOpt.textContent = "Auto (use connection mode)";
    sel.appendChild(autoOpt);
    devices.forEach((d) => {
      const o = document.createElement("option");
      o.value = d.serial;
      o.textContent = `${d.model} (${d.connection_type.toUpperCase()}) · ${d.serial}`;
      sel.appendChild(o);
    });
    if (S) sel.value = S.serial || "";
    refreshSelect(sel);
  }

  function renderBinaries(bins, label) {
    if (boot) {
      boot.binaries = bins;
      boot.tools_status_label = label;
    }
    $("tools-status-text").textContent = label || "Checking tools...";
    animateHiddenToggle($("missing-scrcpy-banner"), !bins.scrcpy_path, "translate3d(0, -8px, 0) scale(0.985)", 280);
    $("path-scrcpy").value = bins.scrcpy_path || "";
    $("path-adb").value = bins.adb_path || "";
    $("path-obs").value = bins.obs_path || "";
    $("path-ffmpeg").value = bins.ffmpeg_path || "";

    const scSetup = $("setup-scrcpy-val");
    scSetup.textContent = bins.scrcpy_path ? `Ready (${bins.scrcpy_version || "v4.1"})` : "Will auto-download";
    scSetup.classList.toggle("warn", !bins.scrcpy_path);
    $("setup-auto-scrcpy-row")?.classList.toggle("hidden", Boolean(bins.scrcpy_path));

    const obsSetup = $("setup-obs-val");
    obsSetup.textContent = bins.obs_path ? "OBS Studio Ready" : "Not detected (optional)";
    obsSetup.classList.toggle("warn", !bins.obs_path);
  }

  function renderObsSources(sources) {
    const sel = $("obs-source-select");
    sel.innerHTML = "";
    sources.forEach((n) => {
      const o = document.createElement("option");
      o.value = n;
      o.textContent = n;
      sel.appendChild(o);
    });
    if (S && sources.includes(S.obs_target_source)) sel.value = S.obs_target_source;
    refreshSelect(sel);
  }

  const MAX_MEDIA_ITEMS = 10;

  function makeOpenFolderRow(title, subtitle, onOpen) {
    const row = document.createElement("button");
    row.type = "button";
    row.className = "list-item list-item-open-folder";
    row.innerHTML = `${ICON_FOLDER_OPEN_SVG}<div class="folder-copy"><div class="top"><span>${escapeHtml(title)}</span></div><div class="sub">${escapeHtml(subtitle)}</div></div>`;
    row.onclick = onOpen;
    return row;
  }

  function renderRecordings(items) {
    if (boot) boot.recordings = items;
    const well = $("recordings-list");
    well.innerHTML = "";
    const visible = items.slice(0, MAX_MEDIA_ITEMS);
    if (!visible.length) {
      const hint = document.createElement("div");
      hint.className = "hint";
      hint.style.padding = "8px";
      hint.textContent = "No recordings saved yet.";
      well.appendChild(hint);
      selectedRecPath = null;
    } else {
      if (selectedRecPath && !visible.some((r) => r.full_path === selectedRecPath)) {
        selectedRecPath = null;
      }
      visible.forEach((r) => {
        const b = document.createElement("button");
        b.type = "button";
        b.className = `list-item ${r.full_path === selectedRecPath ? "selected" : ""}`;
        const mb = (r.size_bytes / (1024 * 1024)).toFixed(1);
        b.innerHTML = `<div class="top"><span>${escapeHtml(r.name)}</span><span class="pill-val">${escapeHtml(r.extension.toUpperCase())}</span></div><div class="sub">${mb} MB</div>`;
        b.onclick = () => {
          selectedRecPath = r.full_path;
          renderRecordings(items);
        };
        well.appendChild(b);
      });
    }
    const subText =
      items.length > MAX_MEDIA_ITEMS
        ? `Showing 10 of ${items.length} clips · Open folder to view all`
        : "Open recordings folder in Explorer";
    well.appendChild(makeOpenFolderRow("Open File Location", subText, () => invoke("open_record_dir").catch(() => {})));

    const hasSel = Boolean(selectedRecPath);
    $("btn-remux-rec").disabled = !hasSel;
    $("btn-grade-rec").disabled = !(hasSel && isGradeActive(S?.color_grade));
    $("btn-open-rec-file").disabled = !hasSel;
    $("btn-del-rec").disabled = !hasSel;
  }

  function renderPhotos(items) {
    if (boot) boot.photos = items;
    const well = $("photos-list");
    well.innerHTML = "";
    const visible = items.slice(0, MAX_MEDIA_ITEMS);
    if (!visible.length) {
      const hint = document.createElement("div");
      hint.className = "hint";
      hint.style.padding = "8px";
      hint.textContent = "No clicked pictures yet. Switch to Photo mode and launch Start Photo Camera.";
      well.appendChild(hint);
      selectedPhotoPath = null;
    } else {
      if (selectedPhotoPath && !visible.some((p) => p.full_path === selectedPhotoPath)) {
        selectedPhotoPath = null;
      }
      visible.forEach((p) => {
        const b = document.createElement("button");
        b.type = "button";
        b.className = `list-item ${p.full_path === selectedPhotoPath ? "selected" : ""}`;
        const kb = Math.max(1, Math.round(p.size_bytes / 1024));
        const dim = p.width && p.height ? `${p.width}×${p.height} · ` : "";
        b.innerHTML = `<div class="top"><span>${escapeHtml(p.name)}</span><span class="pill-val">${escapeHtml(p.extension.toUpperCase())}</span></div><div class="sub">${dim}${kb} KB</div>`;
        b.onclick = () => {
          selectedPhotoPath = p.full_path;
          renderPhotos(items);
        };
        well.appendChild(b);
      });
    }
    const photoSubText =
      items.length > MAX_MEDIA_ITEMS
        ? `Showing 10 of ${items.length} photos · Open folder to view all`
        : "Open pictures folder in Explorer";
    well.appendChild(makeOpenFolderRow("Open File Location", photoSubText, () => invoke("open_photos_dir").catch(() => {})));

    const hasSel = Boolean(selectedPhotoPath);
    $("btn-open-photo").disabled = !hasSel;
    $("btn-del-photo").disabled = !hasSel;

    // Sync Camera App Gallery Count & Drawer Roll
    const countEl = $("cam-gallery-count");
    if (items.length > 0) {
      countEl.textContent = String(items.length);
      countEl.classList.remove("hidden");
    } else {
      countEl.classList.add("hidden");
    }

    const drawerWell = $("cam-gallery-list");
    drawerWell.innerHTML = "";
    if (!visible.length) {
      const hint = document.createElement("div");
      hint.className = "hint";
      hint.style.padding = "10px";
      hint.textContent = "No clicked pictures yet. Launch Start Photo Camera and press the shutter button.";
      drawerWell.appendChild(hint);
    } else {
      visible.forEach((p) => {
        const row = document.createElement("div");
        row.className = "list-item";
        const kb = Math.max(1, Math.round(p.size_bytes / 1024));
        const dim = p.width && p.height ? `${p.width}×${p.height} · ` : "";
        row.innerHTML = `<div class="top"><span>${escapeHtml(p.name)}</span><span class="pill-val">${escapeHtml(p.extension.toUpperCase())}</span></div><div class="sub">${dim}${kb} KB</div>`;
        row.style.cursor = "pointer";
        row.onclick = () => openPhotoLightbox(p);
        drawerWell.appendChild(row);
      });
    }
    drawerWell.appendChild(makeOpenFolderRow("Open File Location", photoSubText, () => invoke("open_photos_dir").catch(() => {})));
  }

  function renderPresets(allPresets, customIds, activeId) {
    const well = $("presets-list");
    well.innerHTML = "";
    allPresets.forEach((p) => {
      const isCustom = customIds.includes(p.id);
      const b = document.createElement("button");
      b.type = "button";
      b.className = `list-item ${p.id === activeId ? "selected" : ""}`;
      b.innerHTML = `<div class="top"><span>${escapeHtml(p.name)}</span><span class="mono-badge">${escapeHtml(p.badge)}${isCustom ? " · Custom" : ""}</span></div><div class="sub">${escapeHtml(p.description)}</div>`;
      b.onclick = async () => {
        const next = await invoke("apply_preset", { presetId: p.id });
        applyBootstrap(next);
      };
      well.appendChild(b);
    });
  }

  function renderCommandAndLogs(cmd, outPrev) {
    if (cmd) {
      $("cli-preview-input").value = cmd.full_command_line || "";
      const w = $("cli-warnings");
      if (cmd.warnings && cmd.warnings.length) {
        w.textContent = cmd.warnings.join("  •  ");
        w.classList.remove("hidden");
      } else {
        w.classList.add("hidden");
      }
    }
    if (outPrev) {
      $("rec-output-preview").textContent = `Output: ${outPrev}`;
    }
  }

  function appendLog(entry) {
    const well = $("console-well");
    const div = document.createElement("div");
    div.className = `log-line ${entry.level || "info"}`;
    div.textContent = `[${entry.timestamp}] ${entry.message}`;
    well.appendChild(div);
    while (well.children.length > 180) well.removeChild(well.firstChild);
    well.scrollTop = well.scrollHeight;
  }

  function escapeHtml(s) {
    return String(s).replace(/[&<>"']/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;", "'": "&#39;" }[c]));
  }

  function applySessionState(sess) {
    boot.is_running = sess.is_running;
    boot.is_recording = sess.is_recording;
    boot.launched_without_obs = Boolean(sess.launched_without_obs);
    if (!sess.is_running || !sess.launched_without_obs) {
      clearCountdown();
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
      : S.auto_open_obs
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

  function renderPhoneHealth(health) {
    const pill = $("phone-health-pill");
    const txt = $("phone-health-text");
    const dot = $("phone-health-dot");
    if (!pill || !txt || !dot) return;
    if (!health || (health.battery_pct == null && health.temp_c == null)) {
      pill.classList.add("hidden");
      return;
    }
    const parts = [];
    if (health.battery_pct != null) parts.push(`${health.battery_pct}%${health.plugged ? "⚡" : ""}`);
    if (health.temp_c != null) parts.push(`${Math.round(health.temp_c)}°C`);
    txt.textContent = parts.join(" · ");
    const tc = Number(health.temp_c || 0);
    const wasHidden = pill.classList.contains("hidden");
    pill.classList.remove("hidden", "warm", "hot");
    if (wasHidden) animateReveal(pill, "translate3d(0, -4px, 0) scale(0.94)", 240);
    dot.className = "dot mint";
    if (tc >= 44) {
      pill.classList.add("hot");
      dot.className = "dot crimson";
    } else if (tc >= 40) {
      pill.classList.add("warm");
      dot.className = "dot amber";
    }
  }

  function renderUpdatePill(info) {
    const pill = $("btn-update-pill");
    const lbl = $("lbl-update-pill");
    const installBtn = $("btn-install-update");
    if (!pill || !lbl) return;
    latestUpdateInfo = info || null;
    if (isInstallingUpdate) return;
    if (info && info.has_update && info.release_url) {
      latestUpdateUrl = info.release_url;
      const canSelf = Boolean(info.can_self_update);
      lbl.textContent = canSelf ? `Update to v${info.latest_version}` : `v${info.latest_version} available`;
      pill.title = canSelf
        ? `Click to download, install v${info.latest_version}, and restart automatically (old files cleaned up)`
        : `Open GitHub Releases to download v${info.latest_version}`;
      pill.disabled = false;
      animateHiddenToggle(pill, true, "translate3d(0, -5px, 0) scale(0.94)", 260);
      if (installBtn) {
        installBtn.textContent = `Update to v${info.latest_version}`;
        installBtn.disabled = false;
        animateHiddenToggle(installBtn, canSelf, "translate3d(0, -4px, 0) scale(0.96)", 240);
      }
    } else {
      latestUpdateUrl = "";
      pill.classList.add("hidden");
      installBtn?.classList.add("hidden");
    }
  }

  async function triggerOneClickUpdate() {
    if (isInstallingUpdate || !latestUpdateInfo?.has_update) return;
    if (!latestUpdateInfo.can_self_update) {
      if (latestUpdateUrl) invoke("open_path", { path: latestUpdateUrl }).catch(() => {});
      return;
    }
    const pill = $("btn-update-pill");
    const lbl = $("lbl-update-pill");
    const installBtn = $("btn-install-update");
    const status = $("shortcut-status");
    isInstallingUpdate = true;
    if (pill) pill.disabled = true;
    if (installBtn) {
      installBtn.disabled = true;
      installBtn.textContent = "Starting update...";
    }
    if (lbl) lbl.textContent = "Starting update...";
    if (status) status.textContent = `Downloading v${latestUpdateInfo.latest_version}...`;
    try {
      await invoke("install_app_update");
    } catch (err) {
      isInstallingUpdate = false;
      const msg = String(err || "Update failed.");
      showCamToast(msg);
      if (status) status.textContent = `Update failed: ${msg}`;
      if (latestUpdateInfo) renderUpdatePill(latestUpdateInfo);
    }
  }

  function renderSavedLooks(list) {
    savedLooks = Array.isArray(list) ? list : [];
    const wrap = $("grade-saved-looks");
    if (!wrap) return;
    wrap.innerHTML = "";
    if (!savedLooks.length) {
      wrap.classList.add("hidden");
      return;
    }
    wrap.classList.remove("hidden");
    savedLooks.forEach((look) => {
      const chip = document.createElement("span");
      chip.className = "chip saved-look-chip";
      const label = document.createElement("span");
      label.textContent = look.name;
      label.style.cursor = "pointer";
      label.onclick = () => {
        S.color_grade = { ...DEFAULT_COLOR_GRADE, ...look.grade, pro_mode_enabled: true, bypass: false };
        reloadCustomLutIfNeeded();
        syncGradeUi();
        renderPreviewDom();
        commitSettings(true);
        debounceObsProGrade();
      };
      const del = document.createElement("button");
      del.type = "button";
      del.className = "saved-look-del";
      del.title = `Delete ${look.name}`;
      del.textContent = "×";
      del.onclick = async (e) => {
        e.stopPropagation();
        try {
          const next = await invoke("delete_color_look", { id: look.id });
          renderSavedLooks(next);
        } catch (_) {}
      };
      chip.appendChild(label);
      chip.appendChild(del);
      wrap.appendChild(chip);
    });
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
    if (photoGuideMode === "off" || S?.camera_mode !== "photo") {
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

  async function openPhotoLightbox(item) {
    const box = $("photo-lightbox");
    const card = box?.querySelector(".photo-lightbox-card");
    const img = $("lightbox-img");
    if (!box || !img || !item) return;
    if (lightboxCloseAnim) {
      lightboxCloseAnim.cancel();
      lightboxCloseAnim = null;
    }
    lightboxPhotoItem = item;
    $("lightbox-name").textContent = item.name || "Photo";
    const kb = Math.max(1, Math.round((item.size_bytes || 0) / 1024));
    const dim = item.width && item.height ? `${item.width}×${item.height} · ` : "";
    $("lightbox-sub").textContent = `${dim}${kb} KB`;
    try {
      const dataUrl = await invoke("read_photo_data_url", { path: item.full_path });
      img.src = dataUrl;
      box.classList.remove("hidden");
      if (!prefersReducedMotion()) {
        box.getAnimations?.().forEach((a) => a.cancel());
        box.animate([{ opacity: 0 }, { opacity: 1 }], { duration: 300, easing: "cubic-bezier(0.22, 1, 0.36, 1)" });
        animateReveal(card, "translate3d(0, 14px, 0) scale(0.93)", 340);
      }
    } catch (_) {
      showCamToast("Could not load photo preview");
    }
  }

  function closePhotoLightbox() {
    const box = $("photo-lightbox");
    const card = box?.querySelector(".photo-lightbox-card");
    const img = $("lightbox-img");
    if (lightboxCloseAnim) {
      lightboxCloseAnim.cancel();
      lightboxCloseAnim = null;
    }
    const finalize = () => {
      lightboxCloseAnim = null;
      if (box) box.classList.add("hidden");
      if (img) img.removeAttribute("src");
      lightboxPhotoItem = null;
    };
    if (box && !box.classList.contains("hidden") && !prefersReducedMotion()) {
      box.getAnimations?.().forEach((a) => a.cancel());
      card?.getAnimations?.().forEach((a) => a.cancel());
      const anim = box.animate([{ opacity: 1 }, { opacity: 0 }], { duration: 210, easing: "cubic-bezier(0.4, 0, 0.2, 1)" });
      card?.animate(
        [
          { opacity: 1, transform: "translate3d(0, 0, 0) scale(1)" },
          { opacity: 0, transform: "translate3d(0, 10px, 0) scale(0.95)" },
        ],
        { duration: 210, easing: "cubic-bezier(0.4, 0, 0.2, 1)" }
      );
      lightboxCloseAnim = anim;
      anim.onfinish = () => {
        if (lightboxCloseAnim === anim) finalize();
      };
      anim.oncancel = () => {
        if (lightboxCloseAnim === anim) lightboxCloseAnim = null;
      };
    } else {
      finalize();
    }
  }

  async function syncObsOutputButtons(connected) {
    const vBtn = $("btn-obs-vcam-toggle");
    const rBtn = $("btn-obs-rec-toggle");
    if (!vBtn || !rBtn) return;
    vBtn.disabled = !connected;
    rBtn.disabled = !connected;
    if (!connected) {
      vBtn.classList.remove("vcam-on");
      rBtn.classList.remove("active");
      vBtn.textContent = "Virtual Cam";
      rBtn.textContent = "OBS Rec";
      return;
    }
    try {
      const st = await invoke("obs_get_output_status");
      vBtn.classList.toggle("vcam-on", Boolean(st?.virtual_cam));
      vBtn.textContent = st?.virtual_cam ? "VCam On" : "Virtual Cam";
      rBtn.classList.toggle("active", Boolean(st?.recording));
      rBtn.textContent = st?.recording ? "OBS Rec ●" : "OBS Rec";
    } catch (_) {}
  }

  function animateFramingTo(targetZoom, targetPanX, targetPanY) {
    if (framingAnimRaf) cancelAnimationFrame(framingAnimRaf);
    const startZoom = Number(S.live_zoom || 1);
    const startX = Number(S.live_pan_x || 0);
    const startY = Number(S.live_pan_y || 0);
    const t0 = performance.now();
    const dur = prefersReducedMotion() ? 1 : 300;
    const tick = (now) => {
      const p = Math.min(1, (now - t0) / dur);
      const e = 1 - Math.pow(1 - p, 3);
      S.live_zoom = Number((startZoom + (targetZoom - startZoom) * e).toFixed(2));
      S.live_pan_x = Number((startX + (targetPanX - startX) * e).toFixed(2));
      S.live_pan_y = Number((startY + (targetPanY - startY) * e).toFixed(2));
      $("slider-zoom").value = String(S.live_zoom);
      $("slider-pan-x").value = String(S.live_pan_x);
      $("slider-pan-y").value = String(S.live_pan_y);
      $("lbl-zoom").textContent = `${S.live_zoom.toFixed(2)}x`;
      $("lbl-pan-x").textContent = `${Math.round(S.live_pan_x * 100)}%`;
      $("lbl-pan-y").textContent = `${Math.round(S.live_pan_y * 100)}%`;
      updateRangeFill($("slider-zoom"));
      updateRangeFill($("slider-pan-x"));
      updateRangeFill($("slider-pan-y"));
      renderPreviewDom();
      debounceObsFraming();
      if (p < 1) {
        framingAnimRaf = requestAnimationFrame(tick);
      } else {
        framingAnimRaf = 0;
        commitSettings(true);
      }
    };
    framingAnimRaf = requestAnimationFrame(tick);
  }

  let lastProbedCameras = [];

  function reloadCustomLutIfNeeded() {
    ensureGradeObj();
    const p = (S.color_grade?.custom_lut_path || "").trim();
    if (!p || p === gradeCustomLutLoadedPath) return;
    gradeCustomLutLoadedPath = p;
    invoke("get_custom_lut_texture", { path: p }).then((b64) => {
      if (b64) {
        gradeCustomLutRgb33 = base64ToUint8(b64);
        previewGradeRenderer?.setCustomLut(gradeCustomLutRgb33);
        photoGradeRenderer?.setCustomLut(gradeCustomLutRgb33);
        renderPreviewDom();
      }
    }).catch(() => {});
  }

  function populateProbedSizesForActiveCamera(cams) {
    const sel = $("cam-probed-sizes");
    if (!sel) return;
    const list = Array.isArray(cams) ? cams : [];
    let cam = null;
    if (S?.camera_select_mode === "id" && S.camera_id) {
      cam = list.find((c) => c.id === S.camera_id) || null;
    }
    if (!cam && S?.camera_facing) {
      cam = list.find((c) => (c.facing || "").toLowerCase() === S.camera_facing.toLowerCase()) || null;
    }
    if (!cam && list.length > 0) cam = list[0];

    const entries = cam
      ? [...(cam.standard_sizes || []), ...(cam.high_speed_sizes || [])]
      : [];
    sel.innerHTML = "";
    if (!entries.length) {
      sel.classList.add("hidden");
      refreshSelect(sel);
      return;
    }
    const placeholder = document.createElement("option");
    placeholder.value = "";
    placeholder.textContent = "Pick probed camera size...";
    sel.appendChild(placeholder);
    const seen = new Set();
    entries.forEach((e) => {
      const sz = e.size || `${e.width}x${e.height}`;
      if (!sz || seen.has(sz)) return;
      seen.add(sz);
      const o = document.createElement("option");
      o.value = sz;
      o.textContent = e.is_high_speed ? `${sz} (High Speed)` : sz;
      sel.appendChild(o);
    });
    if (S?.camera_size && seen.has(S.camera_size)) sel.value = S.camera_size;
    sel.classList.remove("hidden");
    refreshSelect(sel);
  }

  function populateProbedControls(cams, vEncs, aEncs) {
    if (Array.isArray(cams)) lastProbedCameras = cams;
    const camSel = $("probed-camera-select");
    if (camSel) {
      camSel.innerHTML = "";
      if (!lastProbedCameras.length) {
        camSel.classList.add("hidden");
      } else {
        const autoOpt = document.createElement("option");
        autoOpt.value = "";
        autoOpt.textContent = "Auto by facing";
        camSel.appendChild(autoOpt);
        lastProbedCameras.forEach((c) => {
          const o = document.createElement("option");
          o.value = c.id;
          const sz = c.sensor_size ? ` · ${c.sensor_size}` : "";
          o.textContent = `ID ${c.id} (${c.facing || "cam"}${sz})`;
          camSel.appendChild(o);
        });
        if (S?.camera_id) camSel.value = S.camera_id;
        camSel.classList.remove("hidden");
      }
      refreshSelect(camSel);
    }
    populateProbedSizesForActiveCamera(lastProbedCameras);

    const vSel = $("probed-video-encoder");
    if (vSel && Array.isArray(vEncs)) {
      vSel.innerHTML = "";
      if (!vEncs.length) {
        vSel.classList.add("hidden");
      } else {
        const defOpt = document.createElement("option");
        defOpt.value = "";
        defOpt.textContent = "Default hardware video encoder";
        vSel.appendChild(defOpt);
        vEncs.forEach((enc) => {
          const o = document.createElement("option");
          o.value = enc.encoder;
          o.textContent = `${enc.encoder} (${enc.codec})`;
          vSel.appendChild(o);
        });
        if (S?.video_encoder) vSel.value = S.video_encoder;
        vSel.classList.remove("hidden");
      }
      refreshSelect(vSel);
    }

    const aSel = $("probed-audio-encoder");
    if (aSel && Array.isArray(aEncs)) {
      aSel.innerHTML = "";
      if (!aEncs.length) {
        aSel.classList.add("hidden");
      } else {
        const defOpt = document.createElement("option");
        defOpt.value = "";
        defOpt.textContent = "Default audio encoder";
        aSel.appendChild(defOpt);
        aEncs.forEach((enc) => {
          const o = document.createElement("option");
          o.value = enc.encoder;
          o.textContent = `${enc.encoder} (${enc.codec})`;
          aSel.appendChild(o);
        });
        if (S?.audio_encoder) aSel.value = S.audio_encoder;
        aSel.classList.remove("hidden");
      }
      refreshSelect(aSel);
    }
  }

  function applyBootstrap(payload) {
    boot = payload;
    S = payload.settings;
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

  function disconnectMirrorStream() {
    mirrorWsUrl = "";
    mirrorStreamActive = false;
    lastMirrorFrame = null;
    if (mirrorWs) {
      try {
        mirrorWs.onopen = mirrorWs.onmessage = mirrorWs.onerror = mirrorWs.onclose = null;
        mirrorWs.close();
      } catch (_) {}
      mirrorWs = null;
    }
    const rawCanvas = $("preview-live-raw-canvas");
    if (rawCanvas) {
      rawCanvas.classList.add("hidden");
      rawCanvas.width = 1;
      rawCanvas.height = 1;
    }
    renderPreviewDom();
    update3dStackVisuals();
  }

  function connectMirrorStream(wsUrl) {
    if (!wsUrl) {
      disconnectMirrorStream();
      return;
    }
    if (mirrorWs && mirrorWsUrl === wsUrl && mirrorWs.readyState <= WebSocket.OPEN) {
      return;
    }
    disconnectMirrorStream();
    mirrorWsUrl = wsUrl;
    const ws = new WebSocket(wsUrl);
    ws.binaryType = "arraybuffer";
    mirrorWs = ws;

    ws.onmessage = (ev) => {
      if (document.hidden || !(ev.data instanceof ArrayBuffer) || ev.data.byteLength <= 6) return;
      const bytes = new Uint8Array(ev.data);
      if (bytes[0] !== 0x52) return;
      const view = new DataView(ev.data);
      const w = view.getUint16(2, true);
      const h = view.getUint16(4, true);
      const expected = w * h * 4;
      if (w < 16 || h < 16 || bytes.byteLength < 6 + expected) return;
      const rgba = bytes.subarray(6, 6 + expected);
      lastMirrorFrame = { w, h, rgba };
      const firstFrame = !mirrorStreamActive;
      mirrorStreamActive = true;
      renderLiveTileWithCurrentGrade();
      if (firstFrame) {
        syncSettingsUi();
        update3dStackVisuals();
      }
    };

    ws.onclose = () => {
      if (mirrorWs === ws) {
        disconnectMirrorStream();
      }
    };
  }

  function disconnectPhotoStream() {
    photoWsUrl = "";
    photoStreamActive = false;
    liveTileHasVideoFrame = false;
    photoGotKeyFrame = false;
    photoUseSoftDecode = false;
    photoDecoderCodec = "";
    if (photoWs) {
      try {
        photoWs.onopen = photoWs.onmessage = photoWs.onerror = photoWs.onclose = null;
        photoWs.close();
      } catch (_) {}
      photoWs = null;
    }
    if (photoDecoder) {
      try {
        if (photoDecoder.state !== "closed") photoDecoder.close();
      } catch (_) {}
      photoDecoder = null;
    }
    if (photoGradeRenderer) {
      photoGradeRenderer.dispose();
      photoGradeRenderer = null;
    }
    gradeLastPhotoFrame = false;
    photoUse2dFallback = false;
    const canvas = $("photo-live-canvas");
    if (canvas) {
      canvas.width = 1;
      canvas.height = 1;
      canvas.classList.add("hidden");
    }
    const rawCanvas = $("preview-live-raw-canvas");
    if (rawCanvas && !mirrorStreamActive) {
      rawCanvas.classList.add("hidden");
      rawCanvas.width = 1;
      rawCanvas.height = 1;
    }
    $("photo-app-shell")?.classList.remove("stream-live");
    renderPreviewDom();
    syncSettingsUi();
    update3dStackVisuals();
  }

  function renderPhotoVideoFrame(frame) {
    try {
      if (document.hidden) {
        return;
      }
      const vw = frame.displayWidth || frame.codedWidth || 0;
      const vh = frame.displayHeight || frame.codedHeight || 0;
      const inPhotoView = S?.camera_mode === "photo";

      if (inPhotoView) {
        const canvas = $("photo-live-canvas");
        if (!canvas) return;
        if (vw > 0 && vh > 0 && (canvas.width !== vw || canvas.height !== vh)) {
          canvas.width = vw;
          canvas.height = vh;
        }
        if (photoGradeRenderer?.isDisposed?.()) {
          photoGradeRenderer = null;
        }
        if (!photoUse2dFallback && !photoGradeRenderer) {
          photoGradeRenderer = createWebGLGradeRenderer(canvas);
          if (photoGradeRenderer && gradeCustomLutRgb33) {
            photoGradeRenderer.setCustomLut(gradeCustomLutRgb33);
          }
          if (!photoGradeRenderer) {
            photoUse2dFallback = true;
          }
        }
        if (photoGradeRenderer) {
          photoGradeRenderer.uploadFrame(frame);
          photoGradeRenderer.render(ensureGradeObj(), {
            forceRaw: Boolean(gradeHoldRaw && proGradeFloating),
            zebras: Boolean(photoZebrasEnabled),
            splitEnabled: false,
            splitX: 0.5,
          });
          gradeLastPhotoFrame = true;
          if (proGradeOpen) {
            drawGradeHistogram(canvas);
          }
        } else {
          const ctx = canvas.getContext("2d", { alpha: false });
          if (ctx) {
            ctx.drawImage(frame, 0, 0, canvas.width, canvas.height);
          }
        }
        canvas.classList.remove("hidden");
      } else {
        // Videos Mode standalone camera: tile decoded WebCodecs frame directly inside #preview-tile with live WebGL2 grading!
        const glCanvas = $("preview-grade-canvas");
        const rawCanvas = $("preview-live-raw-canvas");
        if (!glCanvas || vw <= 0 || vh <= 0) return;
        const renderer = ensurePreviewGlReady(vw, vh);
        if (renderer) {
          renderer.uploadFrame(frame);
          liveTileHasVideoFrame = true;
        }
        if (rawCanvas && (is3dPhysicallyFanned() || rawCanvas.width <= 1)) {
          if (rawCanvas.width !== vw || rawCanvas.height !== vh) {
            rawCanvas.width = vw;
            rawCanvas.height = vh;
          }
          const rctx = rawCanvas.getContext("2d", { alpha: false });
          if (rctx) rctx.drawImage(frame, 0, 0, vw, vh);
        }
        const firstTileFrame = !photoStreamActive;
        photoStreamActive = true;
        renderLiveTileWithCurrentGrade();
        if (firstTileFrame) {
          syncSettingsUi();
          update3dStackVisuals();
        }
        return;
      }

      if (!photoStreamActive) {
        photoStreamActive = true;
        syncSettingsUi();
        update3dStackVisuals();
      }
    } finally {
      try {
        frame.close();
      } catch (_) {}
    }
  }

  function ensurePhotoDecoder(codecStr) {
    if (photoDecoder && photoDecoder.state === "configured" && photoDecoderCodec === codecStr) {
      return photoDecoder;
    }
    if (photoDecoder) {
      try {
        if (photoDecoder.state !== "closed") photoDecoder.close();
      } catch (_) {}
      photoDecoder = null;
    }
    photoDecoderCodec = codecStr;
    photoGotKeyFrame = false;
    photoDecoder = new VideoDecoder({
      output: renderPhotoVideoFrame,
      error: () => {
        photoGotKeyFrame = false;
        if (!photoUseSoftDecode) {
          photoUseSoftDecode = true;
          try {
            if (photoDecoder && photoDecoder.state !== "closed") photoDecoder.close();
          } catch (_) {}
          photoDecoder = null;
          photoDecoderCodec = "";
        } else {
          showCamToast("Video decoder error — try H.264 1080p");
        }
      },
    });
    photoDecoder.configure({
      codec: codecStr,
      optimizeForLatency: true,
      hardwareAcceleration: photoUseSoftDecode ? "no-preference" : "prefer-hardware",
    });
    return photoDecoder;
  }

  function connectPhotoStream(wsUrl) {
    if (!wsUrl) {
      disconnectPhotoStream();
      return;
    }
    if (photoWs && photoWsUrl === wsUrl && photoWs.readyState <= WebSocket.OPEN) {
      return;
    }
    disconnectPhotoStream();
    if (typeof VideoDecoder === "undefined" || typeof EncodedVideoChunk === "undefined") {
      showCamToast("WebCodecs VideoDecoder unavailable in this WebView");
      return;
    }
    photoWsUrl = wsUrl;
    const ws = new WebSocket(wsUrl);
    ws.binaryType = "arraybuffer";
    photoWs = ws;

    ws.onmessage = (ev) => {
      if (!(ev.data instanceof ArrayBuffer) || ev.data.byteLength <= 12) return;
      const bytes = new Uint8Array(ev.data);
      const isKey = (bytes[0] & 0x01) !== 0;
      const hex2 = (n) => n.toString(16).padStart(2, "0").toUpperCase();
      const codecStr = `avc1.${hex2(bytes[1])}${hex2(bytes[2])}${hex2(bytes[3])}`;
      const view = new DataView(ev.data);
      const tsLo = view.getUint32(4, true);
      const tsHi = view.getUint32(8, true);
      const timestamp = tsHi * 4294967296 + tsLo;
      const payload = bytes.subarray(12);

      try {
        const dec = ensurePhotoDecoder(codecStr);
        if (!photoGotKeyFrame) {
          if (!isKey) return;
          photoGotKeyFrame = true;
        }
        if (dec.decodeQueueSize > 3 && !isKey) {
          return;
        }
        dec.decode(
          new EncodedVideoChunk({
            type: isKey ? "key" : "delta",
            timestamp,
            data: payload,
          })
        );
      } catch (_) {
        photoGotKeyFrame = false;
      }
    };

    ws.onclose = () => {
      if (photoWs === ws) {
        disconnectPhotoStream();
      }
    };
  }

  function clearCountdown() {
    if (countdownInterval) {
      clearInterval(countdownInterval);
      countdownInterval = null;
    }
    $("shutter-countdown").classList.add("hidden");
    $("photo-shutter-countdown")?.classList.add("hidden");
  }

  function triggerShutterFlash() {
    [$("shutter-flash"), $("photo-shutter-flash")].forEach((el) => {
      if (!el) return;
      el.classList.remove("active");
      void el.offsetWidth;
      el.classList.add("active");
    });
  }

  function captureCanvasAsPngBytes(canvas, mirrored) {
    const toBytes = (targetCanvas) =>
      new Promise((resolve, reject) => {
        if (!targetCanvas.toBlob) {
          reject(new Error("Canvas toBlob unavailable"));
          return;
        }
        targetCanvas.toBlob(async (blob) => {
          if (!blob) {
            reject(new Error("Failed to encode canvas PNG"));
            return;
          }
          const buf = await blob.arrayBuffer();
          resolve(new Uint8Array(buf));
        }, "image/png");
      });
    if (!mirrored) {
      return toBytes(canvas);
    }
    const off = document.createElement("canvas");
    off.width = canvas.width;
    off.height = canvas.height;
    const ctx = off.getContext("2d");
    if (!ctx) return toBytes(canvas);
    ctx.translate(off.width, 0);
    ctx.scale(-1, 1);
    ctx.drawImage(canvas, 0, 0);
    return toBytes(off);
  }

  async function executeCapturePhoto() {
    if (!boot || !boot.is_running || !boot.launched_without_obs) return;
    const snapBtn = $("cam-shutter-btn");
    snapBtn.disabled = true;
    $("cam-shutter-hint").textContent = "Capturing...";
    triggerShutterFlash();
    try {
      const liveCanvas = $("photo-live-canvas");
      let res;
      if (photoStreamActive && liveCanvas && liveCanvas.width > 0 && liveCanvas.height > 0) {
        // Re-render a clean graded frame without preview zebras or raw hold before snapshotting
        const g = ensureGradeObj();
        if (photoGradeRenderer && gradeLastPhotoFrame) {
          photoGradeRenderer.render(g, {
            forceRaw: false,
            zebras: false,
            splitEnabled: false,
            splitX: 0.5,
          });
        }
        const isMirrored = (S?.capture_orientation || "").startsWith("flip");
        const pngBytes = await captureCanvasAsPngBytes(liveCanvas, isMirrored);
        const needsRustGrade =
          !photoGradeRenderer && Boolean(g?.pro_mode_enabled && !g?.bypass);
        if (photoGradeRenderer && gradeLastPhotoFrame && (photoZebrasEnabled || (gradeHoldRaw && proGradeFloating))) {
          photoGradeRenderer.render(g, {
            forceRaw: Boolean(gradeHoldRaw && proGradeFloating),
            zebras: Boolean(photoZebrasEnabled),
            splitEnabled: false,
            splitX: 0.5,
          });
        }
        res = await invoke("save_captured_photo_raw", pngBytes, {
          headers: { "x-apply-grade": needsRustGrade ? "1" : "0" },
        });
      } else {
        res = await invoke("capture_photo");
      }
      latestPhoto = res.photo;
      latestPhotoDataUrl = res.preview_data_url;
      renderPhotos(res.photos || []);
      showCamToast(`Saved ${latestPhoto.name} (${latestPhoto.width}×${latestPhoto.height})`);
      syncSettingsUi();
    } catch (_) {
      showCamToast("Capture failed — check CLI & Logs");
    } finally {
      syncSettingsUi();
    }
  }

  function snapPhotoWithTimer() {
    if (!boot || !boot.is_running || !boot.launched_without_obs || S.no_playback) return;
    if (countdownInterval) {
      clearCountdown();
      return;
    }
    if (photoTimerSec <= 0) {
      executeCapturePhoto();
      return;
    }
    let left = photoTimerSec;
    const cd = photoStreamActive ? $("photo-shutter-countdown") : $("shutter-countdown");
    const popTick = (n) => {
      cd.textContent = String(n);
      cd.classList.remove("hidden");
      animateReveal(cd, "scale(1.32)", 260);
    };
    popTick(left);
    countdownInterval = setInterval(() => {
      left -= 1;
      if (left <= 0) {
        clearCountdown();
        executeCapturePhoto();
      } else {
        popTick(left);
      }
    }, 1000);
  }

  let commitSettingsTimer = null;

  async function commitSettings(saveDisk) {
    clearTimeout(commitSettingsTimer);
    commitSettingsTimer = null;
    syncSettingsUi();
    const ack = await invoke("update_settings", { settings: S, saveDisk });
    animateHiddenToggle($("restart-banner"), Boolean(ack.has_pending_heavy_changes), "translate3d(0, -6px, 0) scale(0.985)", 260);
    renderCommandAndLogs(ack.command_preview, ack.output_preview);
  }

  function debounceCommitSettings(saveDisk = false, delayMs = 120) {
    clearTimeout(commitSettingsTimer);
    commitSettingsTimer = setTimeout(() => {
      commitSettingsTimer = null;
      invoke("update_settings", { settings: S, saveDisk })
        .then((ack) => {
          animateHiddenToggle($("restart-banner"), Boolean(ack.has_pending_heavy_changes), "translate3d(0, -6px, 0) scale(0.985)", 260);
          renderCommandAndLogs(ack.command_preview, ack.output_preview);
        })
        .catch(() => {});
    }, delayMs);
  }

  function debounceObsFraming() {
    clearTimeout(obsFramingTimer);
    obsFramingTimer = setTimeout(() => {
      invoke("obs_apply_framing", { settings: S }).catch(() => {});
    }, 35);
  }

  function debounceObsColor() {
    clearTimeout(obsColorTimer);
    obsColorTimer = setTimeout(() => {
      invoke("obs_apply_color", { settings: S }).catch(() => {});
    }, 35);
  }

  function switchTab(nextTab, opts = {}) {
    if (proGradeOpen) {
      setProGradeOpen(false);
    }
    if (previewEditorOpen) {
      setPreviewEditorOpen(false);
    }
    if (nextTab === activeTab) {
      if (!opts.fromGlide) snapLiquidTabTo(activeTab, false);
      return;
    }
    const dir = (TAB_ORDER[nextTab] || 0) - (TAB_ORDER[activeTab] || 0) >= 0 ? 1 : -1;
    activeTab = nextTab;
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
    if (!boot || boot.show_setup) return;
    clearTimeout(rectTimer);
    rectTimer = setTimeout(() => {
      const runningWithObs = Boolean(boot.is_running && !boot.launched_without_obs);
      const effectivePhoto = S && (S.camera_mode || "video") === "photo" && !runningWithObs;
      const stage = effectivePhoto ? $("photo-viewfinder-stage") : $("preview-stage");
      if (!stage) return;
      const r = stage.getBoundingClientRect();
      const dpr = window.devicePixelRatio || 1;
      invoke("sync_stage_rect", {
        x: Math.round(r.left * dpr),
        y: Math.round(r.top * dpr),
        w: Math.round(r.width * dpr),
        h: Math.round(r.height * dpr),
        visible: !document.hidden && !boot.show_setup,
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
      boot.is_running ? invoke("stop_session").catch(() => {}) : invoke("start_session", { skipObs: false }).catch(onStartSessionErr);
    $("btn-photo-top-action").onclick = () =>
      boot.is_running ? invoke("stop_session").catch(() => {}) : invoke("start_session", { skipObs: true }).catch(onStartSessionErr);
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
      if (S.camera_facing === "front") return;
      S.camera_torch_mode = S.camera_torch_mode === "always" ? "off" : "always";
      await commitSettings(true);
      if (boot.is_running && boot.launched_without_obs) {
        invoke("apply_live_changes").catch(() => {});
      }
    };
    $("cam-timer-btn").onclick = () => {
      const idx = PHOTO_TIMERS.indexOf(photoTimerSec);
      photoTimerSec = PHOTO_TIMERS[(idx + 1) % PHOTO_TIMERS.length];
      syncSettingsUi();
    };
    document.querySelectorAll("[data-cam-ar]").forEach((b) => {
      b.onclick = async () => {
        if (S.camera_sizing_mode === "ar" && S.camera_ar === b.dataset.camAr) return;
        S.camera_sizing_mode = "ar";
        S.camera_ar = b.dataset.camAr;
        await commitSettings(true);
        if (boot.is_running && boot.launched_without_obs) {
          invoke("apply_live_changes").catch(() => {});
        }
      };
    });
    $("cam-grid-btn").onclick = () => {
      showViewfinderGrid = !showViewfinderGrid;
      syncSettingsUi();
    };
    $("cam-mirror-btn").onclick = () => {
      const deg = parseOrientationDeg(S.capture_orientation);
      const flipped = (S.capture_orientation || "").startsWith("flip");
      S.capture_orientation = flipped ? String(deg) : `flip${deg}`;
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
        if (S.camera_facing === nextLens) return;
        S.camera_facing = nextLens;
        await commitSettings(true);
        if (boot.is_running && boot.launched_without_obs) {
          invoke("apply_live_changes").catch(() => {});
        }
      };
    });
    $("cam-flip-btn").onclick = async () => {
      S.camera_facing = S.camera_facing === "front" ? "back" : "front";
      await commitSettings(true);
      if (boot.is_running && boot.launched_without_obs) {
        invoke("apply_live_changes").catch(() => {});
      }
    };
    $("btn-cam-apply-now").onclick = () => invoke("apply_live_changes").catch(() => {});
    $("cam-gallery-btn").onclick = () => {
      if (proGradeFloating) setProGradeOpen(false);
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
        if (S && S.camera_mode === "photo" && boot?.is_running && boot?.launched_without_obs) {
          e.preventDefault();
          snapPhotoWithTimer();
        }
      }
    });

    document.querySelectorAll("[data-qframe]").forEach((b) => {
      b.onclick = () => {
        const t = b.dataset.qframe;
        if (t === "ar:16:10") {
          S.camera_sizing_mode = "ar";
          S.camera_ar = "16:10";
        } else if (t.startsWith("size:")) {
          S.camera_sizing_mode = "size";
          S.camera_size = t.slice(5);
        }
        commitSettings(true);
      };
    });
    document.querySelectorAll("[data-qfps]").forEach((b) => {
      b.onclick = () => {
        S.camera_fps = parseInt(b.dataset.qfps, 10);
        commitSettings(true);
      };
    });

    // Camera & Audio
    $("cam-facing").onchange = (e) => { S.camera_facing = e.target.value; commitSettings(true); };
    $("cam-sizing-mode").onchange = (e) => { S.camera_sizing_mode = e.target.value; commitSettings(true); };
    document.querySelectorAll("[data-ar]").forEach((b) => {
      b.onclick = () => { S.camera_sizing_mode = "ar"; S.camera_ar = b.dataset.ar; commitSettings(true); };
    });
    $("cam-ar-input").oninput = (e) => { S.camera_ar = e.target.value; commitSettings(false); };
    $("cam-ar-input").onchange = () => commitSettings(true);
    document.querySelectorAll("[data-res]").forEach((b) => {
      b.onclick = () => { S.camera_sizing_mode = "size"; S.camera_size = b.dataset.res; commitSettings(true); };
    });
    $("cam-size-input").oninput = (e) => { S.camera_size = e.target.value; commitSettings(false); };
    $("cam-size-input").onchange = () => commitSettings(true);
    document.querySelectorAll("[data-fps]").forEach((b) => {
      b.onclick = () => { S.camera_fps = parseInt(b.dataset.fps, 10); commitSettings(true); };
    });
    $("cam-fps-input").onchange = (e) => { S.camera_fps = parseInt(e.target.value || "0", 10) || 0; commitSettings(true); };

    const updateCaptureOrient = () => {
      const deg = $("cam-rotation").value;
      const flip = $("cam-mirror").checked;
      S.capture_orientation = flip ? `flip${deg}` : deg;
      commitSettings(true);
    };
    $("cam-rotation").onchange = updateCaptureOrient;
    $("cam-mirror").onchange = updateCaptureOrient;
    $("cam-lock-orient").onchange = (e) => { S.capture_orientation_lock = e.target.checked; commitSettings(true); };

    document.querySelectorAll(".torch-btn").forEach((b) => {
      b.onclick = () => { S.camera_torch_mode = b.dataset.torch; commitSettings(true); };
    });
    $("audio-enabled").onchange = (e) => { S.audio_enabled = e.target.checked; commitSettings(true); };
    $("audio-source").onchange = (e) => { S.audio_source = e.target.value; commitSettings(true); };
    $("audio-no-playback").onchange = (e) => { S.no_audio_playback = e.target.checked; commitSettings(true); };

    // Pro Camera Drawer
    document.querySelectorAll("[data-codec]").forEach((b) => {
      b.onclick = () => { S.video_codec = b.dataset.codec; commitSettings(true); };
    });
    $("slider-bitrate").oninput = (e) => {
      S.video_bitrate_mbps = parseInt(e.target.value, 10);
      $("input-bitrate").value = S.video_bitrate_mbps;
      $("lbl-bitrate").textContent = `${S.video_bitrate_mbps} Mbps`;
      updateRangeFill(e.target);
      debounceCommitSettings(false);
    };
    $("slider-bitrate").onchange = () => commitSettings(true);
    $("input-bitrate").onchange = (e) => { S.video_bitrate_mbps = Math.max(2, Math.min(120, parseInt(e.target.value || "16", 10) || 16)); commitSettings(true); };
    document.querySelectorAll("[data-gop]").forEach((b) => { b.onclick = () => { S.gop_seconds = parseInt(b.dataset.gop, 10); commitSettings(true); }; });
    $("input-max-fps").onchange = (e) => { S.max_fps = parseInt(e.target.value || "0", 10) || 0; commitSettings(true); };
    $("input-video-buf").onchange = (e) => { S.video_buffer_ms = parseInt(e.target.value || "0", 10) || 0; commitSettings(true); };
    $("chk-h264-high").onchange = (e) => { S.h264_high_profile = e.target.checked; commitSettings(true); };
    $("chk-high-speed").onchange = (e) => { S.camera_high_speed = e.target.checked; commitSettings(true); };
    $("chk-ignore-enc").onchange = (e) => { S.ignore_encoder_constraints = e.target.checked; commitSettings(true); };
    $("chk-print-fps").onchange = (e) => { S.print_fps = e.target.checked; commitSettings(true); };
    document.querySelectorAll("[data-camsel]").forEach((b) => { b.onclick = () => { S.camera_select_mode = b.dataset.camsel; populateProbedSizesForActiveCamera(lastProbedCameras); commitSettings(true); }; });
    $("input-camera-id").onchange = (e) => { S.camera_id = e.target.value.trim(); populateProbedSizesForActiveCamera(lastProbedCameras); commitSettings(true); };
    if ($("probed-camera-select")) {
      $("probed-camera-select").onchange = (e) => {
        const id = (e.target.value || "").trim();
        if (id) {
          S.camera_select_mode = "id";
          S.camera_id = id;
        } else {
          S.camera_select_mode = "facing";
        }
        populateProbedSizesForActiveCamera(lastProbedCameras);
        commitSettings(true);
      };
    }
    if ($("cam-probed-sizes")) {
      $("cam-probed-sizes").onchange = (e) => {
        const sz = (e.target.value || "").trim();
        if (!sz) return;
        S.camera_sizing_mode = "size";
        S.camera_size = sz;
        commitSettings(true);
      };
    }
    if ($("probed-video-encoder")) {
      $("probed-video-encoder").onchange = (e) => {
        S.video_encoder = (e.target.value || "").trim();
        commitSettings(true);
      };
    }
    if ($("probed-audio-encoder")) {
      $("probed-audio-encoder").onchange = (e) => {
        S.audio_encoder = (e.target.value || "").trim();
        commitSettings(true);
      };
    }
    $("slider-angle").oninput = (e) => {
      S.angle = parseFloat(e.target.value);
      $("input-angle").value = Number(S.angle || 0).toFixed(1);
      $("lbl-angle").textContent = `${Number(S.angle || 0).toFixed(1)}°`;
      updateRangeFill(e.target);
      setSpringTargets(S);
      debounceCommitSettings(false);
    };
    $("slider-angle").onchange = () => commitSettings(true);
    $("input-angle").onchange = (e) => { S.angle = Math.max(-15, Math.min(15, parseFloat(e.target.value || "0") || 0)); commitSettings(true); };
    $("btn-reset-angle").onclick = () => { S.angle = 0; commitSettings(true); };
    $("chk-crop-enabled").onchange = (e) => { S.crop_enabled = e.target.checked; commitSettings(true); };
    $("input-hw-crop").onchange = (e) => { S.crop = e.target.value; commitSettings(true); };
    $("audio-codec").onchange = (e) => { S.audio_codec = e.target.value; commitSettings(true); };
    document.querySelectorAll("[data-ab]").forEach((b) => { b.onclick = () => { S.audio_bitrate_kbps = parseInt(b.dataset.ab, 10); commitSettings(true); }; });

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
        S[key] = parseFloat(e.target.value);
        updateObsRangeReadout(id, S[key]);
        updateRangeFill(e.target);
        setSpringTargets(S);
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
      S.live_zoom = 1; S.live_pan_x = 0; S.live_pan_y = 0;
      S.live_crop_left = 0; S.live_crop_right = 0; S.live_crop_top = 0; S.live_crop_bottom = 0;
      commitSettings(true); debounceObsFraming();
    };
    $("btn-reset-color").onclick = () => {
      S.obs_color_brightness = 0; S.obs_color_contrast = 0; S.obs_color_saturation = 0;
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
            S.live_crop_left = updated.live_crop_left;
            S.live_crop_right = updated.live_crop_right;
            S.live_crop_top = updated.live_crop_top;
            S.live_crop_bottom = updated.live_crop_bottom;
            syncSettingsUi();
          }
        } catch (err) {
          showCamToast(String(err || "Could not apply aspect crop"));
        }
      };
    });
    const wireCropEdge = (id, key) => {
      $(id).onchange = (e) => { S[key] = Math.max(0, parseInt(e.target.value || "0", 10) || 0); commitSettings(true); debounceObsFraming(); };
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
    document.querySelectorAll("#framing-shots-row [data-shot]").forEach((b) => {
      b.onclick = () => {
        const shot = b.dataset.shot;
        if (shot === "wide") animateFramingTo(1.0, 0, 0);
        else if (shot === "medium") animateFramingTo(1.35, 0, 0);
        else if (shot === "tight") animateFramingTo(1.75, 0, -0.06);
        else if (shot === "custom") animateFramingTo(customFramingShot.zoom, customFramingShot.panX, customFramingShot.panY);
      };
    });
    $("btn-shot-save").onclick = () => {
      customFramingShot = {
        zoom: Number(S.live_zoom || 1),
        panX: Number(S.live_pan_x || 0),
        panY: Number(S.live_pan_y || 0),
      };
      $("btn-shot-custom").textContent = `Custom ${customFramingShot.zoom.toFixed(2)}x`;
      $("btn-shot-custom").classList.add("active");
      showCamToast("Saved custom framing shot");
    };
    $("obs-source-select").onchange = (e) => {
      S.obs_target_source = e.target.value;
      commitSettings(true);
      invoke("obs_select_source", { sourceName: e.target.value }).catch(() => {});
    };
    $("obs-source-input").onchange = (e) => {
      S.obs_target_source = e.target.value;
      commitSettings(true);
      invoke("obs_select_source", { sourceName: e.target.value }).catch(() => {});
    };
    if ($("chk-obs-remote")) {
      $("chk-obs-remote").onchange = (e) => { S.obs_use_remote = e.target.checked; commitSettings(true); };
    }
    if ($("input-obs-host")) {
      $("input-obs-host").onchange = (e) => { S.obs_host = e.target.value.trim() || "127.0.0.1"; commitSettings(true); };
    }
    if ($("input-obs-port")) {
      $("input-obs-port").onchange = (e) => {
        const p = parseInt(e.target.value || "4455", 10);
        S.obs_port = p >= 1 && p <= 65535 ? p : 4455;
        commitSettings(true);
      };
    }
    if ($("input-obs-password")) {
      $("input-obs-password").onchange = (e) => { S.obs_password = e.target.value; commitSettings(true); };
    }
    if ($("chk-obs-wss")) {
      $("chk-obs-wss").onchange = (e) => { S.obs_use_wss = e.target.checked; commitSettings(true); };
    }
    $("chk-auto-obs").onchange = (e) => { S.auto_open_obs = e.target.checked; commitSettings(true); };
    $("chk-hide-term").onchange = (e) => { S.hide_terminal_window = e.target.checked; commitSettings(true); };
    $("obs-window-mode").onchange = (e) => { S.camera_window_mode = e.target.value; commitSettings(true); scheduleStageRectSync(); };
    $("obs-win-title").onchange = (e) => { S.window_title = e.target.value; commitSettings(true); };
    $("btn-copy-title").onclick = () => navigator.clipboard?.writeText(S.window_title || "ScrcpyCam-OBS");

    $("obs-scene-name").onchange = (e) => { S.obs_scene_name = e.target.value; commitSettings(true); };
    $("chk-obs-vcam").onchange = (e) => { S.obs_start_virtual_cam = e.target.checked; commitSettings(true); };
    $("chk-obs-rec").onchange = (e) => { S.obs_start_recording = e.target.checked; commitSettings(true); };
    $("chk-keep-active").onchange = (e) => { S.keep_active = e.target.checked; commitSettings(true); };
    $("chk-borderless").onchange = (e) => { S.window_borderless = e.target.checked; commitSettings(true); };
    $("chk-aot").onchange = (e) => { S.always_on_top = e.target.checked; commitSettings(true); };
    $("chk-fullscreen").onchange = (e) => { S.fullscreen = e.target.checked; commitSettings(true); };
    $("win-w").onchange = (e) => { S.window_width = parseInt(e.target.value || "0", 10) || 0; commitSettings(true); };
    $("win-h").onchange = (e) => { S.window_height = parseInt(e.target.value || "0", 10) || 0; commitSettings(true); };
    $("render-driver").onchange = (e) => {
      const v = (e.target.value || "").trim().toLowerCase();
      S.render_driver = v === "auto" ? "" : v;
      commitSettings(true);
    };
    $("bg-color").onchange = (e) => { S.background_color = e.target.value; commitSettings(true); };

    // Recordings
    $("rec-enabled").onchange = (e) => { S.record_enabled = e.target.checked; commitSettings(true); };
    $("btn-browse-rec").onclick = async () => {
      const dir = await invoke("pick_record_dir");
      if (dir) { $("rec-dir").value = dir; boot.config.record_dir = dir; commitSettings(false); }
    };
    $("btn-open-rec-dir").onclick = () => invoke("open_record_dir").catch(() => {});
    $("rec-format").onchange = (e) => { S.record_format = e.target.value; commitSettings(true); };
    $("rec-orientation").onchange = (e) => { S.record_orientation = e.target.value; commitSettings(true); };
    $("rec-template").oninput = (e) => { S.record_filename_template = e.target.value; commitSettings(false); };
    $("rec-template").onchange = () => commitSettings(true);
    document.querySelectorAll("[data-token]").forEach((b) => {
      b.onclick = () => { S.record_filename_template = `${S.record_filename_template || "YT"}${b.dataset.token}`; commitSettings(true); };
    });
    $("rec-time-limit").onchange = (e) => { S.time_limit_sec = parseInt(e.target.value || "0", 10) || 0; commitSettings(true); };
    $("rec-no-playback").onchange = (e) => { S.no_playback = e.target.checked; commitSettings(true); };
    $("btn-refresh-recs").onclick = async () => renderRecordings(await invoke("list_recordings"));
    $("btn-remux-rec").onclick = async () => selectedRecPath && renderRecordings(await invoke("remux_recording", { path: selectedRecPath }));
    $("btn-grade-rec").onclick = async () => {
      if (!selectedRecPath) return;
      const btn = $("btn-grade-rec");
      btn.disabled = true;
      btn.textContent = "Exporting...";
      try {
        renderRecordings(await invoke("export_graded_recording", { path: selectedRecPath }));
      } catch (_) {
      } finally {
        btn.textContent = "Export Graded MP4";
        syncGradeUi();
      }
    };
    $("btn-open-rec-file").onclick = () => selectedRecPath && invoke("reveal_in_explorer", { path: selectedRecPath }).catch(() => {});
    $("btn-del-rec").onclick = async () => {
      if (!selectedRecPath) return;
      const name = selectedRecPath.split(/[/\\]/).pop() || selectedRecPath;
      if (!(await askConfirm("Move recording to Recycle Bin?", `Move "${name}" to the Recycle Bin? You can restore it later.`))) return;
      try {
        renderRecordings(await invoke("delete_recording", { path: selectedRecPath }));
      } catch (err) {
        showCamToast(String(err || "Could not delete recording"));
      }
    };

    // Settings
    $("btn-reopen-setup").onclick = async () => {
      await invoke("reopen_setup");
      boot.show_setup = true;
      const ov = $("setup-overlay");
      ov.classList.remove("hidden");
      $("app-shell").classList.add("hidden");
      animateReveal(ov, "translate3d(0, 10px, 0) scale(0.99)", 300);
    };
    $("conn-mode").onchange = (e) => { S.connection_mode = e.target.value; commitSettings(true); };
    $("target-device").onchange = (e) => { S.serial = e.target.value; commitSettings(true); };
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
      const next = await invoke("save_custom_preset", { name, settings: S });
      $("new-preset-name").value = "";
      applyBootstrap(next);
    };
    $("btn-del-preset").onclick = async () => {
      try {
        const next = await invoke("delete_custom_preset", { presetId: boot.active_preset_id });
        applyBootstrap(next);
      } catch (_) {}
    };
    $("chk-remember-per-device").onchange = (e) => {
      invoke("set_remember_per_device", { enabled: e.target.checked }).catch(() => {});
    };
    $("btn-wifi-usb-handoff").onclick = async () => {
      const st = $("wifi-adb-status");
      st.textContent = "Switching USB phone to wireless ADB...";
      try {
        st.textContent = await invoke("wireless_adb_enable_usb_wifi");
      } catch (err) {
        st.textContent = String(err || "Wireless handoff failed.");
      }
    };
    $("btn-wifi-pair").onclick = async () => {
      const st = $("wifi-adb-status");
      try {
        st.textContent = await invoke("wireless_adb_pair", {
          hostPort: $("input-wifi-addr").value || "",
          code: $("input-wifi-code").value || "",
        });
        $("input-wifi-code").value = "";
      } catch (err) {
        st.textContent = String(err || "Pairing failed.");
      }
    };
    $("btn-wifi-connect").onclick = async () => {
      const st = $("wifi-adb-status");
      try {
        st.textContent = await invoke("wireless_adb_connect", {
          hostPort: $("input-wifi-addr").value || "",
        });
      } catch (err) {
        st.textContent = String(err || "Wireless connect failed.");
      }
    };
    if ($("btn-wifi-disconnect")) {
      $("btn-wifi-disconnect").onclick = async () => {
        const st = $("wifi-adb-status");
        try {
          st.textContent = await invoke("wireless_adb_disconnect", {
            hostPort: $("input-wifi-addr").value || "",
          });
        } catch (err) {
          st.textContent = String(err || "Wireless disconnect failed.");
        }
      };
    }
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
      photoZebrasEnabled = !photoZebrasEnabled;
      $("cam-zebra-btn").classList.toggle("active", photoZebrasEnabled);
      syncGradeUi();
      renderPreviewDom();
    };
    $("btn-lightbox-close").onclick = closePhotoLightbox;
    $("btn-lightbox-open").onclick = () => lightboxPhotoItem && invoke("open_path", { path: lightboxPhotoItem.full_path }).catch(() => {});
    $("btn-lightbox-del").onclick = async () => {
      if (!lightboxPhotoItem) return;
      if (!(await askConfirm("Move photo to Recycle Bin?", `Move "${lightboxPhotoItem.name}" to the Recycle Bin? You can restore it later.`))) return;
      try {
        const list = await invoke("delete_photo", { path: lightboxPhotoItem.full_path });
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
        if (gradeHoldRaw === on) return;
        gradeHoldRaw = on;
        holdRawBtn.classList.toggle("is-raw", on);
        syncGradeUi();
        renderPreviewDom();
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
    $("input-extra-args").onchange = (e) => { S.extra_args = e.target.value; commitSettings(true); };

    $("btn-open-photos-dir").onclick = () => invoke("open_photos_dir").catch(() => {});
    $("btn-refresh-photos").onclick = async () => renderPhotos(await invoke("list_photos"));
    $("btn-open-photo").onclick = () => {
      if (selectedPhotoPath) invoke("open_path", { path: selectedPhotoPath }).catch(() => {});
    };
    $("btn-del-photo").onclick = async () => {
      if (!selectedPhotoPath) return;
      const name = selectedPhotoPath.split(/[/\\]/).pop() || selectedPhotoPath;
      if (!(await askConfirm("Move photo to Recycle Bin?", `Move "${name}" to the Recycle Bin? You can restore it later.`))) return;
      try {
        renderPhotos(await invoke("delete_photo", { path: selectedPhotoPath }));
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
      orbPrimaryLayer = "grade";
      setProGradeOpen(true, "video");
    };
    $("btn-grade-close").onclick = () => setProGradeOpen(false);
    $("cam-open-grade-btn").onclick = () => {
      if (proGradeOpen && proGradeFloating) {
        setProGradeOpen(false);
      } else {
        orbPrimaryLayer = "grade";
        setProGradeOpen(true, "photo");
      }
    };

    const pickBaseTabs = () => {
      layerPickerPinned = false;
      orbIgnoreHoverUntilLeave = true;
      if (proGradeOpen) setProGradeOpen(false);
      if (previewEditorOpen) setPreviewEditorOpen(false);
      update3dStackVisuals();
    };
    const pickColorGradeLayer = () => {
      orbPrimaryLayer = "grade";
      layerPickerPinned = false;
      orbIgnoreHoverUntilLeave = true;
      setProGradeOpen(true, "video");
    };
    const pickPreviewLayer = () => {
      layerPickerPinned = false;
      orbIgnoreHoverUntilLeave = true;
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
      const isCamActive = Boolean(boot?.is_running || stack?.dataset?.simCam === "1");
      if (isCamActive) return;
      e.stopPropagation();
      pickPreviewLayer();
    });
    $("grade-layer-backdrop")?.addEventListener("click", (e) => {
      if (!is3dLayerVisible()) return;
      const stack = $("grade-3d-stack");
      const isCamActive = Boolean(boot?.is_running || stack?.dataset?.simCam === "1");
      if (!isCamActive) return;
      e.stopPropagation();
      pickPreviewLayer();
    });

    // Smooth hover bridge strictly between orb/picker-tray and floating 3D tiles
    // (NEVER triggered when hovering Before/After, Split, or 3D Stack toolbar!)
    const scheduleHoverRelease = () => {
      clearTimeout(hoverGraceTimer);
      hoverGraceTimer = setTimeout(() => {
        if (!orbHovered && !stackHovered && !orbHolding) {
          orbIgnoreHoverUntilLeave = false;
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
        orbHovered = true;
        orbIgnoreHoverUntilLeave = false;
        update3dStackVisuals();
      });
      gradeOrb.addEventListener("pointerleave", () => {
        orbHovered = false;
        scheduleHoverRelease();
      });
    }

    if (layerTray) {
      layerTray.addEventListener("pointerenter", () => {
        if (!layerTray.classList.contains("open")) return;
        clearTimeout(hoverGraceTimer);
        orbHovered = true;
        update3dStackVisuals();
      });
      layerTray.addEventListener("pointerleave", () => {
        orbHovered = false;
        scheduleHoverRelease();
      });
    }

    if (gradeToolbar) {
      gradeToolbar.addEventListener("pointerenter", () => {
        clearTimeout(hoverGraceTimer);
        orbHovered = false;
        stackHovered = false;
        update3dStackVisuals();
      });
    }

    document.addEventListener("pointerdown", (e) => {
      if (!layerPickerPinned) return;
      if (e.target.closest("#grade-orb-dock, #grade-3d-stack")) return;
      layerPickerPinned = false;
      update3dStackVisuals();
    });

    const stack3d = $("grade-3d-stack");
    if (stack3d) {
      stack3d.addEventListener("pointerenter", () => {
        if (!is3dLayerVisible() && !previewEditorOpen) return;
        clearTimeout(hoverGraceTimer);
        stackHovered = true;
        orbIgnoreHoverUntilLeave = false;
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
        orbHolding = true;
        gradeOrb.classList.add("is-holding");
        try { gradeOrb.setPointerCapture(orbPress.pointerId); } catch (_) {}
        update3dStackVisuals();
        applyOrbHoldMotion(clientX, clientY);
      };

      const onWindowOrbMove = (e) => {
        if (!orbPress || e.pointerId !== orbPress.pointerId) return;
        orbPress.lastX = e.clientX;
        orbPress.lastY = e.clientY;
        if (orbHolding) {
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
          orbHolding = false;
          orbHoldTriggered = false;
          reset3dMouseTiltVars();
          update3dStackVisuals();
          return;
        }

        // Clean tap behavior
        if (proGradeOpen) {
          // Toggle [Base Tabs | Preview] switcher right beside the Color Wheel!
          layerPickerPinned = !layerPickerPinned;
          orbIgnoreHoverUntilLeave = false;
          update3dStackVisuals();
        } else if (previewEditorOpen) {
          orbIgnoreHoverUntilLeave = true;
          layerPickerPinned = false;
          setPreviewEditorOpen(false);
          update3dStackVisuals();
        } else {
          layerPickerPinned = !layerPickerPinned;
          orbIgnoreHoverUntilLeave = !layerPickerPinned;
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
        if (orbPress || orbHolding) return;
        if (is3dLayerVisible()) {
          apply3dMouseFromClient(e.clientX, e.clientY, false);
        }
      });

      gradeOrb.addEventListener("keydown", (e) => {
        if (e.key === "Enter" || e.key === " ") {
          e.preventDefault();
          if (proGradeOpen) {
            layerPickerPinned = !layerPickerPinned;
            update3dStackVisuals();
          } else if (previewEditorOpen) {
            layerPickerPinned = false;
            setPreviewEditorOpen(false);
            update3dStackVisuals();
          } else {
            layerPickerPinned = !layerPickerPinned;
            orbIgnoreHoverUntilLeave = !layerPickerPinned;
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
    $("input-preview-bg")?.addEventListener("input", (e) => applyPreviewBg(e.target.value));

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
      syncGradeUi();
      renderPreviewDom();
    };
    $("btn-grade-3d").onclick = () => {
      grade3dInspect = !grade3dInspect;
      grade3dIntroActive = false;
      clearTimeout(grade3dFanTimer);
      update3dStackVisuals();
      syncGradeUi();
    };
    const stageEl = $("preview-stage");
    stageEl?.addEventListener("pointermove", (e) => {
      if (orbHolding) return;
      if (!is3dLayerVisible()) return;
      apply3dMouseFromClient(e.clientX, e.clientY, false);
    });
    stageEl?.addEventListener("pointerleave", () => {
      if (orbHolding) return;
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
        syncGradeUi();
        renderPreviewDom();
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
        gradeCustomLutLoadedPath = picked.path;
        gradeCustomLutRgb33 = base64ToUint8(picked.rgb33_b64);
        previewGradeRenderer?.setCustomLut(gradeCustomLutRgb33);
        photoGradeRenderer?.setCustomLut(gradeCustomLutRgb33);
        commitSettings(true);
        debounceObsProGrade();
      } catch (_) {}
    };
    $("btn-clear-lut").onclick = () => {
      const g = ensureGradeObj();
      g.custom_lut_path = "";
      g.custom_lut_name = "";
      if (g.lut_preset === "custom") g.lut_preset = "none";
      gradeCustomLutRgb33 = null;
      gradeCustomLutLoadedPath = "";
      previewGradeRenderer?.setCustomLut(null);
      photoGradeRenderer?.setCustomLut(null);
      commitSettings(true);
      debounceObsProGrade();
    };
    $("btn-grade-export-cube").onclick = () => {
      invoke("export_cube_lut", { settings: S }).catch(() => {});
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
        syncGradeUi();
        renderPreviewDom();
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
        syncGradeUi();
        renderPreviewDom();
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
        commitSettings(true);
        debounceObsProGrade();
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
      S.color_grade = {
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
      if (e.key === "Escape" && proGradeOpen && proGradeFloating) {
        e.preventDefault();
        setProGradeOpen(false);
        return;
      }
      if ((e.key === "b" || e.key === "B") && !e.repeat && !e.ctrlKey && !e.altKey && !e.metaKey) {
        const tag = (document.activeElement?.tagName || "").toLowerCase();
        if (tag === "input" || tag === "textarea" || tag === "select") return;
        if (proGradeOpen && S?.color_grade) {
          e.preventDefault();
          S.color_grade.bypass = !S.color_grade.bypass;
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
      renderPreviewDom();
      renderSafeFrameGuide();
      scheduleStageRectSync();
      if (!tabSpring.gliding) snapLiquidTabTo(activeTab, true);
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
    await Promise.all([
      listen("studio://session", (e) => applySessionState(e.payload)),
      listen("studio://log", (e) => appendLog(e.payload)),
      listen("studio://obs", (e) => {
        if (boot) boot.obs_connected = Boolean(e.payload.connected);
        $("obs-dot").className = `dot ${e.payload.connected ? "mint" : ""}`;
        $("obs-status-text").textContent = e.payload.label;
        syncObsOutputButtons(Boolean(e.payload.connected));
        syncGradeUi();
      }),
      listen("studio://obs-sources", (e) => renderObsSources(e.payload || [])),
      listen("studio://phone-health", (e) => renderPhoneHealth(e.payload)),
      listen("studio://preview-customization", (e) => {
        if (e.payload) applyPreviewCustomization(e.payload, false);
      }),
      listen("studio://settings-sync", (e) => {
        if (e.payload) {
          S = e.payload;
          reloadCustomLutIfNeeded();
          syncSettingsUi();
          syncGradeUi();
          renderPreviewDom();
        }
      }),
      listen("studio://devices", (e) => renderDevices(e.payload.devices, e.payload.phone_status_label)),
      listen("studio://binaries", (e) => renderBinaries(e.payload.binaries, e.payload.tools_status_label)),
      listen("studio://cameras", (e) => {
        $("probe-summary").textContent = e.payload.summary;
        populateProbedControls(
          e.payload.cameras || [],
          e.payload.video_encoders,
          e.payload.audio_encoders
        );
      }),
      listen("studio://recordings", (e) => renderRecordings(e.payload)),
      listen("studio://photos", (e) => renderPhotos(e.payload)),
      listen("studio://download", (e) => {
        $("missing-scrcpy-banner").classList.remove("hidden");
        $("dl-progress-wrap").classList.remove("hidden");
        $("dl-stage-text").textContent = e.payload.stage;
        if (e.payload.total_bytes > 0) {
          const pct = Math.min(100, (e.payload.downloaded_bytes / e.payload.total_bytes) * 100);
          $("dl-progress-fill").style.width = `${pct.toFixed(1)}%`;
        }
      }),
      listen("studio://download-done", (e) => renderBinaries(e.payload.binaries, e.payload.tools_status_label)),
      listen("studio://window-state", (e) => {
        document.body.classList.toggle("win-maximized", Boolean(e.payload?.maximized));
        document.body.classList.toggle("win-fullscreen", Boolean(e.payload?.fullscreen));
        scheduleStageRectSync();
      }),
      listen("studio://photo-stream", (e) => {
        if (e.payload?.active && e.payload?.ws_url) {
          connectPhotoStream(e.payload.ws_url);
        } else {
          disconnectPhotoStream();
        }
      }),
      listen("studio://mirror-stream", (e) => {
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
    ]);
  }

  // Interactive self-driving visual tour (--verify-tour)
  async function runTour() {
    const tourErrors = [];
    const onErr = (ev) => {
      tourErrors.push(`error: ${ev?.message || ev?.error || String(ev)}`);
    };
    const onRej = (ev) => {
      tourErrors.push(`rejection: ${ev?.reason?.message || String(ev?.reason || ev)}`);
    };
    window.addEventListener("error", onErr);
    window.addEventListener("unhandledrejection", onRej);

    const wait = (ms) => new Promise((r) => setTimeout(r, ms));
    const snap = async (stageName, ms = 280) => {
      await wait(ms);
      await invoke("tour_signal", { stageName, done: false });
      await wait(140);
    };

    try {
      await new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r)));
      await invoke("tour_signal", { stageName: "00_boot_interactive", done: false });
      await snap("01_setup_defaults", 520);
    $("setup-dock").click();
    $("setup-auto-obs").click();
    await snap("02_setup_toggled", 260);

    $("setup-dock").click();
    $("setup-auto-obs").click();
    $("setup-shortcut").checked = false;
    $("setup-auto-scrcpy").checked = false;
    $("btn-setup-enter").click();
    await snap("03_camera_home", 320);

    const previewScene = $("preview-scene");
    if (!previewScene?.querySelector("#preview-live-raw-canvas") || !previewScene?.querySelector("#preview-grade-canvas")) {
      throw new Error("Tiled live/grade canvases missing inside #preview-scene");
    }

    const sizingEl = $("cam-sizing-mode");
    sizingEl.value = "size";
    sizingEl.dispatchEvent(new Event("change"));
    await wait(140);
    const probedWrap = document.querySelector('.cselect[data-for="cam-probed-sizes"]');
    if (!probedWrap || !probedWrap.classList.contains("hidden")) {
      throw new Error("Empty #cam-probed-sizes custom select wrapper should stay hidden when no sizes are probed");
    }
    await snap("03a_exact_size_no_blank_select", 160);
    sizingEl.value = "ar";
    sizingEl.dispatchEvent(new Event("change"));
    await wait(120);

    document.querySelector('[data-for="top-preset-select"] .cselect-trigger')?.click();
    await snap("03b_preset_dropdown", 320);
    closeAllSelects();

    // Verify midway tab pill icon color (OBS iris, NOT coral) & zero vertical text lift
    const camBtn = getTabButton("camera");
    const obsBtn = getTabButton("obs");
    if (camBtn && obsBtn) {
      if (tabSpring.rafId) {
        cancelAnimationFrame(tabSpring.rafId);
        tabSpring.rafId = 0;
      }
      tabSpring.gliding = true;
      tabSpring.initialized = true;
      const midW = (camBtn.offsetWidth + obsBtn.offsetWidth) * 0.5;
      tabSpring.x.cur = tabSpring.x.tgt = (camBtn.offsetLeft + obsBtn.offsetLeft) * 0.5;
      tabSpring.w.cur = tabSpring.w.tgt = midW;
      renderTabLensDom();
      await snap("03c_tab_mid_glide", 140);
      tabSpring.gliding = false;
      snapLiquidTabTo("camera", true);
    }

    // Verify Layer orb hover -> 2-layer 3D stack (Top translucent Effects + 2nd Preview) + Layer Picker chips
    orbHovered = true;
    orbIgnoreHoverUntilLeave = false;
    update3dStackVisuals();
    await snap("03d_orb_hover_layers", 440);
    orbHovered = false;
    update3dStackVisuals();
    await wait(240);

    document.querySelector('[data-ar="9:16"]').click();
    await snap("04_anim_916_mid", 75);
    await snap("05_camera_916", 320);

    document.querySelector('#mode-notch [data-cammode="photo"]').click();
    $("cam-grid-btn").click();
    await snap("05b_photo_camera_916", 980);

    document.querySelector('[data-cam-ar="16:10"]').click();
    await snap("05c_photo_camera_1610", 320);

    // Verify Photo Mode pill button stays immediately highlighted while hovered + hover tooltip bubble appears
    const zebraBtnTour = $("cam-zebra-btn");
    zebraBtnTour.click();
    zebraBtnTour.dispatchEvent(new PointerEvent("pointerover", { bubbles: true, cancelable: true, pointerId: 30 }));
    await wait(340);
    const zebraBg = getComputedStyle(zebraBtnTour).backgroundColor;
    const tipTour = $("studio-tooltip");
    if (
      !zebraBtnTour.classList.contains("active") ||
      zebraBg !== "rgb(255, 255, 255)" ||
      !tipTour.classList.contains("visible") ||
      !tipTour.textContent.toLowerCase().includes("zebra")
    ) {
      throw new Error(`Zebra/tooltip check failed: active=${zebraBtnTour.classList.contains("active")} bg=${zebraBg} tipVisible=${tipTour.classList.contains("visible")} tipText="${tipTour.textContent}"`);
    }
    await snap("05c2_photo_zebra_tooltip", 120);
    zebraBtnTour.dispatchEvent(new PointerEvent("pointerout", { bubbles: true, cancelable: true, pointerId: 30 }));
    zebraBtnTour.click();
    await wait(120);

    // Verify Photo Mode Safe-Frame Guide cycle (Off -> 9:16 -> Off) & Gallery Drawer open/close
    $("cam-guide-btn").click();
    await wait(140);
    if (
      $("photo-safe-guide").classList.contains("hidden") ||
      ($("safe-guide-tag")?.textContent || "").trim() !== "9:16"
    ) {
      throw new Error(`Safe-frame guide failed to activate 9:16: hidden=${$("photo-safe-guide").classList.contains("hidden")} tag=${$("safe-guide-tag")?.textContent}`);
    }
    for (let g = 0; g < 4; g += 1) $("cam-guide-btn").click();
    await wait(100);
    if (!$("photo-safe-guide").classList.contains("hidden")) {
      throw new Error("Safe-frame guide failed to cycle back to Off");
    }

    $("cam-gallery-btn").click();
    await wait(240);
    if ($("photo-gallery-drawer").classList.contains("hidden")) {
      throw new Error("Photo Gallery drawer failed to open");
    }
    $("btn-cam-drawer-close").click();
    await wait(320);
    if (!$("photo-gallery-drawer").classList.contains("hidden")) {
      throw new Error("Photo Gallery drawer failed to close after animation");
    }

    // Floating Pro Color Grade in Photos Mode + Save Look bar + Hold: Raw + solo-control scrub transparency assertions
    $("cam-open-grade-btn").click();
    await wait(440);
    const floatHostTour = $("photo-grade-floating-host");
    const proPanelTour = $("panel-pro-grade");
    if (!proGradeOpen || !proGradeFloating || proPanelTour?.parentElement !== floatHostTour) {
      throw new Error("Expected Photo Mode mini orb to open floating Pro Color Grade sheet");
    }
    $("btn-save-look").click();
    await wait(120);
    if ($("save-look-bar").classList.contains("hidden")) {
      throw new Error("Save Look bar failed to reveal");
    }
    $("btn-save-look-cancel").click();
    await wait(80);
    if (!$("save-look-bar").classList.contains("hidden")) {
      throw new Error("Save Look cancel failed to hide bar");
    }
    const holdRawTour = $("btn-grade-hold-raw");
    holdRawTour.dispatchEvent(new PointerEvent("pointerdown", { bubbles: true, cancelable: true, button: 0, pointerId: 28 }));
    await wait(90);
    if (!holdRawTour.classList.contains("is-raw")) {
      throw new Error("Hold: Raw pointerdown failed to engage .is-raw state");
    }
    holdRawTour.dispatchEvent(new PointerEvent("pointerup", { bubbles: true, cancelable: true, button: 0, pointerId: 28 }));
    await wait(90);
    if (holdRawTour.classList.contains("is-raw")) {
      throw new Error("Hold: Raw pointerup failed to release .is-raw state");
    }
    document.querySelector('#grade-lut-chips [data-lut="warm-film"]').click();
    const expTour = $("slider-grade-exp");
    expTour.value = "0.4";
    expTour.dispatchEvent(new Event("input"));
    expTour.dispatchEvent(new Event("change"));
    await snap("05d_photo_grade_floating", 320);

    // Drag Gamma Color Wheel -> panel/HUD/other wheels become fully transparent, only Gamma wheel stays colored
    const gammaPadTour = $("wheel-gamma");
    gammaPadTour.scrollIntoView({ block: "center" });
    await wait(120);
    const gammaRect = gammaPadTour.getBoundingClientRect();
    const gCx = gammaRect.left + gammaRect.width * 0.5;
    const gCy = gammaRect.top + gammaRect.height * 0.5;
    gammaPadTour.dispatchEvent(new PointerEvent("pointerdown", { bubbles: true, cancelable: true, button: 0, pointerId: 21, clientX: gCx, clientY: gCy }));
    gammaPadTour.dispatchEvent(new PointerEvent("pointermove", { bubbles: true, button: 0, pointerId: 21, clientX: gCx + 24, clientY: gCy - 14 }));
    await wait(360);
    const gammaItemStyle = getComputedStyle(gammaPadTour.closest(".color-wheel-item"));
    const hostBgWheel = getComputedStyle(floatHostTour).backgroundColor;
    const gammaOp = parseFloat(gammaItemStyle.opacity || "0");
    const liftOp = parseFloat(getComputedStyle($("wheel-lift").closest(".color-wheel-item")).opacity || "1");
    if (
      !floatHostTour.classList.contains("is-scrubbing") ||
      !$("photo-app-shell").classList.contains("grade-scrubbing") ||
      hostBgWheel !== "rgba(0, 0, 0, 0)" ||
      gammaItemStyle.backgroundColor === "rgba(0, 0, 0, 0)" ||
      gammaItemStyle.borderTopColor === "rgba(0, 0, 0, 0)" ||
      gammaOp < 0.99 ||
      liftOp > 0.01
    ) {
      throw new Error(`Wheel solo scrub failed: hostBg=${hostBgWheel} itemBg=${gammaItemStyle.backgroundColor} itemBorder=${gammaItemStyle.borderTopColor} gammaOp=${gammaOp} liftOp=${liftOp}`);
    }
    await snap("05e_photo_grade_wheel_solo", 160);
    gammaPadTour.dispatchEvent(new PointerEvent("pointerup", { bubbles: true, cancelable: true, button: 0, pointerId: 21, clientX: gCx + 24, clientY: gCy - 14 }));
    await wait(360);
    if (floatHostTour.classList.contains("is-scrubbing") || $("photo-app-shell").classList.contains("grade-scrubbing")) {
      throw new Error("Wheel release failed to restore floating Photo Color Grade UI");
    }

    // Drag Temperature Slider -> panel/HUD/other sliders become fully transparent, only Temperature slider stays colored
    const tempTour = $("slider-grade-temp");
    tempTour.scrollIntoView({ block: "center" });
    await wait(120);
    const tempRect = tempTour.getBoundingClientRect();
    const tCx = tempRect.left + tempRect.width * 0.72;
    const tCy = tempRect.top + tempRect.height * 0.5;
    tempTour.dispatchEvent(new PointerEvent("pointerdown", { bubbles: true, cancelable: true, button: 0, pointerId: 22, clientX: tCx, clientY: tCy }));
    tempTour.value = "0.65";
    tempTour.dispatchEvent(new Event("input"));
    await wait(360);
    const tempFieldStyle = getComputedStyle(tempTour.closest(".field"));
    const tempBadgeBg = getComputedStyle($("lbl-grade-temp")).backgroundColor;
    const tempFieldOp = parseFloat(tempFieldStyle.opacity || "0");
    const tintFieldOp = parseFloat(getComputedStyle($("slider-grade-tint").closest(".field")).opacity || "1");
    if (
      !floatHostTour.classList.contains("is-scrubbing") ||
      $("cam-grade-btn") !== null ||
      tempBadgeBg !== "rgba(0, 0, 0, 0)" ||
      tempFieldStyle.backgroundColor === "rgba(0, 0, 0, 0)" ||
      tempFieldStyle.borderTopColor === "rgba(0, 0, 0, 0)" ||
      tempFieldOp < 0.99 ||
      tintFieldOp > 0.01
    ) {
      throw new Error(`Slider solo scrub failed: camGradeBtn=${$("cam-grade-btn")} badgeBg=${tempBadgeBg} fieldBg=${tempFieldStyle.backgroundColor} fieldBorder=${tempFieldStyle.borderTopColor} tempOp=${tempFieldOp} tintOp=${tintFieldOp}`);
    }
    await snap("05f_photo_grade_slider_solo", 160);
    tempTour.dispatchEvent(new PointerEvent("pointerup", { bubbles: true, cancelable: true, button: 0, pointerId: 22, clientX: tCx, clientY: tCy }));
    await wait(360);
    if (floatHostTour.classList.contains("is-scrubbing")) {
      throw new Error("Slider release failed to restore floating Photo Color Grade UI");
    }

    $("btn-grade-reset-all").click();
    $("btn-grade-close").click();
    await wait(360);
    if (proGradeOpen || proGradeFloating || proPanelTour?.parentElement !== $("right-col")) {
      throw new Error("Closing floating Photo Color Grade failed to reparent panel back into right-col");
    }

    $("cam-grid-btn").click();
    document.querySelector('#mode-notch [data-cammode="video"]').click();
    await wait(700);

    document.querySelector('[data-ar="16:10"]').click();
    $("cam-mirror").click();
    document.querySelector('[data-torch="always"]').click();
    document.querySelector('#drawer-pro-camera .drawer-header').click();
    const ang = $("slider-angle");
    ang.value = "5.5";
    ang.dispatchEvent(new Event("input"));
    ang.dispatchEvent(new Event("change"));
    await snap("06_mirror_torch_tilt", 360);

    document.querySelector('[data-tab="obs"]').click();
    await snap("07_obs_tab", 300);

    // Verify OBS Quick Framing Shots smooth easing animation (Medium 1.35x -> Wide 1.0x)
    const medShot = document.querySelector('[data-shot="medium"]');
    const wideShot = document.querySelector('[data-shot="wide"]');
    medShot?.click();
    await wait(440);
    if (Math.abs((S.live_zoom || 1) - 1.35) > 0.02) {
      throw new Error(`Medium framing shot expected zoom ~1.35, got ${S.live_zoom}`);
    }
    wideShot?.click();
    await wait(440);
    if (Math.abs((S.live_zoom || 1) - 1.0) > 0.02) {
      throw new Error(`Wide framing shot expected zoom ~1.0, got ${S.live_zoom}`);
    }

    const setSlider = (id, val) => {
      const el = $(id);
      el.value = String(val);
      el.dispatchEvent(new Event("input"));
      el.dispatchEvent(new Event("change"));
    };
    setSlider("slider-zoom", 1.85);
    setSlider("slider-pan-x", 0.35);
    setSlider("slider-pan-y", -0.22);
    setSlider("slider-bri", 0.28);
    setSlider("slider-con", 0.45);
    setSlider("slider-sat", -0.75);
    await snap("08_obs_sliders_graded", 340);

    // Hybrid Pro Color Grade: real pointer Press & Hold (460ms + move), Split, real 220ms Tap Switcher, Teal 3D, Preview Editor
    $("btn-reset-framing").click();
    $("btn-reset-color").click();
    orbPrimaryLayer = "grade";
    setProGradeOpen(true, "video");
    document.querySelector('#grade-lut-chips [data-lut="warm-film"]').click();
    setSlider("slider-grade-exp", 0.35);
    setSlider("slider-grade-temp", 0.45);
    setSlider("slider-grade-con", 0.25);
    grade3dIntroActive = false;
    const stackElTour = $("grade-3d-stack");
    if (stackElTour) stackElTour.dataset.simCam = "1";
    const orbTour = $("btn-grade-orb");
    const orbRectHold = orbTour.getBoundingClientRect();
    const holdCx = orbRectHold.left + orbRectHold.width * 0.5;
    const holdCy = orbRectHold.top + orbRectHold.height * 0.5;
    orbTour.dispatchEvent(new PointerEvent("pointerdown", { bubbles: true, cancelable: true, button: 0, pointerId: 11, clientX: holdCx, clientY: holdCy }));
    await wait(460);
    window.dispatchEvent(new PointerEvent("pointermove", { bubbles: true, button: 0, pointerId: 11, clientX: holdCx + 36, clientY: holdCy - 24 }));
    if (!orbHolding || !orbTour.classList.contains("is-holding")) {
      throw new Error("Expected intentional 460ms hold to engage intense 3D mode");
    }
    await snap("08b_pro_grade_3d", 740);

    // Release hold -> stays in Pro Grade! Now enable Split Wipe in flat 2D
    window.dispatchEvent(new PointerEvent("pointerup", { bubbles: true, cancelable: true, button: 0, pointerId: 11, clientX: holdCx + 36, clientY: holdCy - 24 }));
    if (stackElTour) delete stackElTour.dataset.simCam;
    if (!proGradeOpen || orbHolding || layerPickerPinned) {
      throw new Error("Expected hold release to keep Pro Color Grade open without toggling switcher");
    }
    $("btn-grade-split").click();
    await snap("08c_pro_grade_split", 740);
    if ($("preview-grade-canvas").style.clipPath !== "") {
      throw new Error(`Expected flat 2D clipPath to clear after 3D collapse, got: ${$("preview-grade-canvas").style.clipPath}`);
    }

    // Real relaxed 220ms tap (+ 3.6px hand micro-jitter) on Color Wheel -> MUST open [Base Tabs | Preview] without twitching!
    $("btn-grade-split").click();
    await wait(80);
    const orbRectTap = orbTour.getBoundingClientRect();
    const tapCx = orbRectTap.left + orbRectTap.width * 0.5;
    const tapCy = orbRectTap.top + orbRectTap.height * 0.5;
    orbTour.dispatchEvent(new PointerEvent("pointerdown", { bubbles: true, cancelable: true, button: 0, pointerId: 12, clientX: tapCx, clientY: tapCy }));
    await wait(220);
    window.dispatchEvent(new PointerEvent("pointermove", { bubbles: true, button: 0, pointerId: 12, clientX: tapCx + 3, clientY: tapCy + 2 }));
    if (orbHolding || orbTour.classList.contains("is-holding")) {
      throw new Error("220ms relaxed click mistakenly triggered press-and-hold twitch!");
    }
    window.dispatchEvent(new PointerEvent("pointerup", { bubbles: true, cancelable: true, button: 0, pointerId: 12, clientX: tapCx + 3, clientY: tapCy + 2 }));
    if (
      !layerPickerPinned ||
      !$("layer-picker-tray").classList.contains("open") ||
      $("btn-pick-layer-base").classList.contains("hidden") ||
      !$("grade-preview-toolbar").classList.contains("hidden")
    ) {
      throw new Error("220ms tap on Color Wheel failed to reveal [Base Tabs | Preview] switcher!");
    }
    await wait(260);
    const trayEl = $("layer-picker-tray");
    const trayRect = trayEl.getBoundingClientRect();
    const trayOpacity = parseFloat(getComputedStyle(trayEl).opacity || "0");
    const baseRect = $("btn-pick-layer-base").getBoundingClientRect();
    const prevRect = $("btn-pick-layer-preview").getBoundingClientRect();
    if (
      trayRect.width < 120 ||
      trayRect.height < 28 ||
      trayOpacity < 0.95 ||
      baseRect.width < 50 ||
      prevRect.width < 50
    ) {
      throw new Error(
        `Switcher tray geometry/opacity invalid: w=${trayRect.width.toFixed(1)} h=${trayRect.height.toFixed(1)} op=${trayOpacity} baseW=${baseRect.width.toFixed(1)} prevW=${prevRect.width.toFixed(1)}`
      );
    }
    await snap("08d_pro_grade_tap_switcher", 260);

    // Second real 160ms tap -> cleanly closes switcher and restores [Before / After | Split | 3D Stack]
    const orbRectTap2 = orbTour.getBoundingClientRect();
    const tap2Cx = orbRectTap2.left + orbRectTap2.width * 0.5;
    const tap2Cy = orbRectTap2.top + orbRectTap2.height * 0.5;
    orbTour.dispatchEvent(new PointerEvent("pointerdown", { bubbles: true, cancelable: true, button: 0, pointerId: 13, clientX: tap2Cx, clientY: tap2Cy }));
    await wait(160);
    window.dispatchEvent(new PointerEvent("pointerup", { bubbles: true, cancelable: true, button: 0, pointerId: 13, clientX: tap2Cx, clientY: tap2Cy }));
    if (layerPickerPinned || $("grade-preview-toolbar").classList.contains("hidden")) {
      throw new Error("Second tap on Color Wheel failed to restore Pro Grade toolbar!");
    }

    // Switch to Teal & Orange and open 3D stack (idle 2-layer: Top matte frosted + 2nd Preview)
    document.querySelector('#grade-lut-chips [data-lut="teal-orange"]').click();
    setSlider("slider-grade-temp", -0.35);
    $("btn-grade-3d").click();
    await snap("08e_pro_grade_teal_3d", 740);
    if (
      $("grade-effects-layer-canvas") !== null ||
      $("preview-grade-canvas").classList.contains("hidden") ||
      !($("preview-grade-canvas").style.clipPath || "").startsWith("polygon(") ||
      $("preview-chicken-wrap").classList.contains("grade-hidden-vec") ||
      ($("grade-overhang-cutout")?.getAttribute("points") || "").length <= 10
    ) {
      throw new Error(
        `Optical 3D mask check failed: fxCanvas=${$("grade-effects-layer-canvas")} clip=${$("preview-grade-canvas").style.clipPath} vecHidden=${$("preview-chicken-wrap").classList.contains("grade-hidden-vec")} maskPtsLen=${($("grade-overhang-cutout")?.getAttribute("points") || "").length}`
      );
    }

    // Tap Color Wheel -> click real [Base Tabs] chip -> confirm return to Base Tabs + Layers icon!
    $("btn-grade-3d").click();
    const orbRectTap3 = orbTour.getBoundingClientRect();
    const tap3Cx = orbRectTap3.left + orbRectTap3.width * 0.5;
    const tap3Cy = orbRectTap3.top + orbRectTap3.height * 0.5;
    orbTour.dispatchEvent(new PointerEvent("pointerdown", { bubbles: true, cancelable: true, button: 0, pointerId: 14, clientX: tap3Cx, clientY: tap3Cy }));
    await wait(120);
    window.dispatchEvent(new PointerEvent("pointerup", { bubbles: true, cancelable: true, button: 0, pointerId: 14, clientX: tap3Cx, clientY: tap3Cy }));
    $("btn-pick-layer-base").click();
    if (proGradeOpen || orbTour.dataset.orbMode !== "layers") {
      throw new Error("Clicking Base Tabs chip failed to exit Pro Color Grade and restore Layers icon!");
    }

    // Open Preview Canvas Editor page, test custom vector SVG + App Icon sync toggle
    setPreviewEditorOpen(true);
    const demoSvg = '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 256 256"><defs><linearGradient id="g" x1="0" y1="0" x2="1" y2="1"><stop offset="0%" stop-color="#38d399"/><stop offset="100%" stop-color="#60a5fa"/></linearGradient></defs><circle cx="128" cy="128" r="96" fill="url(#g)"/><circle cx="128" cy="128" r="54" fill="#0b0d14"/><circle cx="128" cy="128" r="24" fill="#38d399"/><circle cx="144" cy="110" r="8" fill="#ffffff" opacity="0.85"/></svg>';
    try {
      const uploaded = await invoke("upload_preview_vector_content", {
        fileName: "studio_lens_badge.svg",
        svgContent: demoSvg,
      });
      uploaded.custom_preview_bg = "#151822";
      uploaded.use_preview_as_app_icon = true;
      applyPreviewCustomization(uploaded, false);
    } catch (_) {}
    await snap("08f_preview_editor", 420);

    // Restore clean built-in preview & close Preview Editor before continuing tour
    applyPreviewCustomization(
      {
        has_custom_preview: false,
        custom_preview_name: "",
        custom_preview_data_url: "",
        custom_preview_bg: "#4682b4",
        use_preview_as_app_icon: false,
      },
      false
    );
    setPreviewEditorOpen(false);
    await wait(160);
    await snap("09_obs_reset", 280);

    document.querySelector('[data-tab="recordings"]').click();
    $("rec-enabled").click();
    await snap("10_recordings", 320);

    document.querySelector('[data-tab="settings"]').click();
    document.querySelector('#drawer-pro-settings .drawer-header').click();
    if (!$("input-wifi-addr") || !$("input-wifi-code") || !$("btn-wifi-usb-handoff")) {
      throw new Error("Wireless ADB card controls missing in Settings tab");
    }
    await snap("11_settings", 320);

    renderUpdatePill({
      has_update: true,
      can_self_update: true,
      current_version: boot?.app_version || "1.2.0",
      latest_version: "9.9.9",
      release_url: "https://github.com/VoidDarcy/ScrcpyCamStudio/releases",
      install_mode: "setup",
      asset_name: "ScrcpyCamStudio-v9.9.9-Setup.exe",
      asset_size: 5000000,
    });
    await wait(300);
    const updPill = $("btn-update-pill");
    const updLbl = $("lbl-update-pill");
    const updSettingsBtn = $("btn-install-update");
    if (
      !updPill || updPill.classList.contains("hidden") ||
      updLbl?.textContent !== "Update to v9.9.9" ||
      !updSettingsBtn || updSettingsBtn.classList.contains("hidden") ||
      updSettingsBtn.textContent !== "Update to v9.9.9"
    ) {
      throw new Error(`1-click update UI mismatch: pillHidden=${updPill?.classList.contains("hidden")} pillText="${updLbl?.textContent}" btnHidden=${updSettingsBtn?.classList.contains("hidden")} btnText="${updSettingsBtn?.textContent}"`);
    }
    await snap("11b_update_ready", 180);
    renderUpdatePill({ has_update: false });
    await wait(80);
    if (!updPill.classList.contains("hidden") || !updSettingsBtn.classList.contains("hidden")) {
      throw new Error("1-click update controls failed to hide when has_update=false");
    }

    document.querySelector('[data-tab="camera"]').click();
    $("btn-toggle-cli").click();
    await snap("12_cli_logs", 320);

    if (tourErrors.length > 0) {
      throw new Error(`Uncaught JS errors during tour: ${tourErrors.join(" | ")}`);
    }
    await invoke("tour_signal", { stageName: "done", done: true });
    } finally {
      window.removeEventListener("error", onErr);
      window.removeEventListener("unhandledrejection", onRej);
    }
  }

  async function init() {
    const eventsPromise = wireBackendEvents();
    enhanceAllSelects();
    wireEvents();
    const payload = await earlyBootPromise;
    applyBootstrap(payload);
    await eventsPromise;
    if (payload.tour_dir) {
      runTour().catch((err) => {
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
  }

  window.addEventListener("DOMContentLoaded", init);
})();
