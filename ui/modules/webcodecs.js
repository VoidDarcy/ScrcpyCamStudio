import { $, invoke, showCamToast } from "./ipc.js";
import { store, ensureGradeObj } from "./state.js";
import { createWebGLGradeRenderer, drawGradeHistogram } from "./webgl-grade.js";

export function createStreamController(deps) {
  const {
    ensurePreviewGlReady,
    renderLiveTileWithCurrentGrade,
    renderPreviewDom,
    syncSettingsUi,
    is3dPhysicallyFanned,
    update3dStackVisuals,
    onTelemetry,
  } = deps;

  let fpsCount = 0;
  let fpsDropped = 0;
  let fpsWindowStart = performance.now();
  let mirrorRafId = 0;

  function cancelMirrorRaf() {
    if (mirrorRafId) {
      cancelAnimationFrame(mirrorRafId);
      mirrorRafId = 0;
    }
  }

  function tickTelemetry() {
    if (!onTelemetry) return;
    fpsCount += 1;
    const now = performance.now();
    const dt = now - fpsWindowStart;
    if (dt >= 1000) {
      const fps = (fpsCount * 1000) / dt;
      onTelemetry({ fps, dropped: fpsDropped });
      fpsCount = 0;
      fpsDropped = 0;
      fpsWindowStart = now;
    }
  }

function disconnectMirrorStream() {
  if (
    !store.mirrorWsUrl &&
    !store.mirrorStreamActive &&
    !store.lastMirrorFrame &&
    !store.mirrorWs &&
    !mirrorRafId
  ) {
    return;
  }
  cancelMirrorRaf();
  store.mirrorWsUrl = "";
  store.mirrorStreamActive = false;
  store.lastMirrorFrame = null;
  if (store.mirrorWs) {
    try {
      store.mirrorWs.onopen = store.mirrorWs.onmessage = store.mirrorWs.onerror = store.mirrorWs.onclose = null;
      store.mirrorWs.close();
    } catch (_) {}
    store.mirrorWs = null;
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
  if (store.mirrorWs && store.mirrorWsUrl === wsUrl && store.mirrorWs.readyState <= WebSocket.OPEN) {
    return;
  }
  disconnectMirrorStream();
  store.mirrorWsUrl = wsUrl;
  const ws = new WebSocket(wsUrl);
  ws.binaryType = "arraybuffer";
  store.mirrorWs = ws;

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
    if (mirrorRafId) {
      fpsDropped += 1;
    }
    store.lastMirrorFrame = { w, h, rgba };
    if (!mirrorRafId) {
      mirrorRafId = requestAnimationFrame(() => {
        mirrorRafId = 0;
        if (document.hidden || !store.lastMirrorFrame) return;
        const firstFrame = !store.mirrorStreamActive;
        store.mirrorStreamActive = true;
        renderLiveTileWithCurrentGrade();
        if (firstFrame) {
          syncSettingsUi();
          update3dStackVisuals();
        }
        tickTelemetry();
      });
    }
  };

  ws.onclose = () => {
    if (store.mirrorWs === ws) {
      disconnectMirrorStream();
    }
  };
}

function disconnectPhotoStream() {
  if (
    !store.photoWsUrl &&
    !store.photoStreamActive &&
    !store.liveTileHasVideoFrame &&
    !store.photoGotKeyFrame &&
    !store.photoUseSoftDecode &&
    !store.photoDecoderCodec &&
    !store.photoWs &&
    !store.photoDecoder &&
    !store.photoGradeRenderer &&
    !store.gradeLastPhotoFrame &&
    !store.photoUse2dFallback
  ) {
    return;
  }
  store.photoWsUrl = "";
  store.photoStreamActive = false;
  store.liveTileHasVideoFrame = false;
  store.photoGotKeyFrame = false;
  store.photoUseSoftDecode = false;
  store.photoDecoderCodec = "";
  if (store.photoWs) {
    try {
      store.photoWs.onopen = store.photoWs.onmessage = store.photoWs.onerror = store.photoWs.onclose = null;
      store.photoWs.close();
    } catch (_) {}
    store.photoWs = null;
  }
  if (store.photoDecoder) {
    try {
      if (store.photoDecoder.state !== "closed") store.photoDecoder.close();
    } catch (_) {}
    store.photoDecoder = null;
  }
  if (store.photoGradeRenderer) {
    store.photoGradeRenderer.dispose();
    store.photoGradeRenderer = null;
  }
  store.gradeLastPhotoFrame = false;
  store.photoUse2dFallback = false;
  const canvas = $("photo-live-canvas");
  if (canvas) {
    if (canvas.dataset?.ctxMode) {
      const fresh = document.createElement("canvas");
      fresh.id = canvas.id;
      fresh.className = canvas.className;
      fresh.width = 1;
      fresh.height = 1;
      fresh.classList.add("hidden");
      if (canvas.parentNode) {
        canvas.parentNode.replaceChild(fresh, canvas);
      }
    } else {
      canvas.width = 1;
      canvas.height = 1;
      canvas.classList.add("hidden");
    }
  }
  const rawCanvas = $("preview-live-raw-canvas");
  if (rawCanvas && !store.mirrorStreamActive) {
    rawCanvas.classList.add("hidden");
    rawCanvas.width = 1;
    rawCanvas.height = 1;
  }
  $("photo-app-shell")?.classList.remove("stream-live");
  renderPreviewDom();
  syncSettingsUi();
  update3dStackVisuals();
}

function replacePhotoLiveCanvas(oldCanvas) {
  const fresh = document.createElement("canvas");
  fresh.id = oldCanvas.id;
  fresh.className = oldCanvas.className;
  fresh.width = oldCanvas.width;
  fresh.height = oldCanvas.height;
  if (oldCanvas.style?.cssText) {
    fresh.style.cssText = oldCanvas.style.cssText;
  }
  if (oldCanvas.parentNode) {
    oldCanvas.parentNode.replaceChild(fresh, oldCanvas);
    return fresh;
  }
  return oldCanvas;
}

function renderPhotoVideoFrame(frame) {
  try {
    if (document.hidden) {
      return;
    }
    const vw = frame.displayWidth || frame.codedWidth || 0;
    const vh = frame.displayHeight || frame.codedHeight || 0;
    const inPhotoView = store.S?.camera_mode === "photo";

    if (inPhotoView) {
      let canvas = $("photo-live-canvas");
      if (!canvas) return;
      if (vw > 0 && vh > 0 && (canvas.width !== vw || canvas.height !== vh)) {
        canvas.width = vw;
        canvas.height = vh;
      }
      if (store.photoGradeRenderer?.isDisposed?.()) {
        store.photoGradeRenderer = null;
        canvas = replacePhotoLiveCanvas(canvas);
      }
      if (!store.photoUse2dFallback && !store.photoGradeRenderer) {
        if (canvas.dataset?.ctxMode === "2d") {
          canvas = replacePhotoLiveCanvas(canvas);
        }
        store.photoGradeRenderer = createWebGLGradeRenderer(canvas);
        if (store.photoGradeRenderer) {
          canvas.dataset.ctxMode = "webgl2";
          if (store.gradeCustomLutRgb33) {
            store.photoGradeRenderer.setCustomLut(store.gradeCustomLutRgb33);
          }
        } else {
          store.photoUse2dFallback = true;
          // Per HTML Canvas spec, a canvas that already initialized a webgl2 context
          // returns null for getContext("2d"). Swap in a fresh canvas node for 2D fallback.
          canvas = replacePhotoLiveCanvas(canvas);
        }
      }
      if (store.photoGradeRenderer) {
        store.photoGradeRenderer.uploadFrame(frame);
        store.photoGradeRenderer.render(ensureGradeObj(), {
          forceRaw: Boolean(store.gradeHoldRaw && store.proGradeFloating),
          zebras: Boolean(store.photoZebrasEnabled),
          splitEnabled: false,
          splitX: 0.5,
        });
        store.gradeLastPhotoFrame = true;
        if (store.proGradeOpen) {
          drawGradeHistogram(canvas);
        }
      } else {
        if (canvas.dataset?.ctxMode === "webgl2") {
          canvas = replacePhotoLiveCanvas(canvas);
        }
        const ctx = canvas.getContext("2d", { alpha: false });
        if (ctx) {
          canvas.dataset.ctxMode = "2d";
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
        store.liveTileHasVideoFrame = true;
      }
      if (rawCanvas && (is3dPhysicallyFanned() || rawCanvas.width <= 1)) {
        if (rawCanvas.width !== vw || rawCanvas.height !== vh) {
          rawCanvas.width = vw;
          rawCanvas.height = vh;
        }
        const rctx = rawCanvas.getContext("2d", { alpha: false });
        if (rctx) rctx.drawImage(frame, 0, 0, vw, vh);
      }
      const firstTileFrame = !store.photoStreamActive;
      store.photoStreamActive = true;
      renderLiveTileWithCurrentGrade();
      if (firstTileFrame) {
        syncSettingsUi();
        update3dStackVisuals();
      }
      tickTelemetry();
      return;
    }

    if (!store.photoStreamActive) {
      store.photoStreamActive = true;
      syncSettingsUi();
      update3dStackVisuals();
    }
    tickTelemetry();
  } finally {
    try {
      frame.close();
    } catch (_) {}
  }
}

function ensurePhotoDecoder(codecStr) {
  if (store.photoDecoder && store.photoDecoder.state === "configured" && store.photoDecoderCodec === codecStr) {
    return store.photoDecoder;
  }
  if (store.photoDecoder) {
    try {
      if (store.photoDecoder.state !== "closed") store.photoDecoder.close();
    } catch (_) {}
    store.photoDecoder = null;
  }
  store.photoDecoderCodec = codecStr;
  store.photoGotKeyFrame = false;
  store.photoDecoder = new VideoDecoder({
    output: renderPhotoVideoFrame,
    error: () => {
      store.photoGotKeyFrame = false;
      if (!store.photoUseSoftDecode) {
        store.photoUseSoftDecode = true;
        try {
          if (store.photoDecoder && store.photoDecoder.state !== "closed") store.photoDecoder.close();
        } catch (_) {}
        store.photoDecoder = null;
        store.photoDecoderCodec = "";
      } else {
        showCamToast("Video decoder error — try H.264 1080p");
      }
    },
  });
  store.photoDecoder.configure({
    codec: codecStr,
    optimizeForLatency: true,
    hardwareAcceleration: store.photoUseSoftDecode ? "no-preference" : "prefer-hardware",
  });
  return store.photoDecoder;
}

function connectPhotoStream(wsUrl) {
  if (!wsUrl) {
    disconnectPhotoStream();
    return;
  }
  if (store.photoWs && store.photoWsUrl === wsUrl && store.photoWs.readyState <= WebSocket.OPEN) {
    return;
  }
  disconnectPhotoStream();
  if (typeof VideoDecoder === "undefined" || typeof EncodedVideoChunk === "undefined") {
    showCamToast("WebCodecs VideoDecoder unavailable in this WebView");
    return;
  }
  store.photoWsUrl = wsUrl;
  const ws = new WebSocket(wsUrl);
  ws.binaryType = "arraybuffer";
  store.photoWs = ws;

  ws.onmessage = (ev) => {
    if (document.hidden) {
      store.photoGotKeyFrame = false;
      return;
    }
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
      if (!store.photoGotKeyFrame) {
        if (!isKey) return;
        store.photoGotKeyFrame = true;
      }
      if (dec.decodeQueueSize > 3 && !isKey) {
        fpsDropped += 1;
        store.photoGotKeyFrame = false;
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
      store.photoGotKeyFrame = false;
    }
  };

  ws.onclose = () => {
    if (store.photoWs === ws) {
      disconnectPhotoStream();
    }
  };
}


  return {
    disconnectMirrorStream,
    connectMirrorStream,
    disconnectPhotoStream,
    renderPhotoVideoFrame,
    ensurePhotoDecoder,
    connectPhotoStream,
  };
}
