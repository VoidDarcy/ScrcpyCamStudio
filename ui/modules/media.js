import { $, invoke, escapeHtml, askConfirm, showCamToast } from "./ipc.js";
import { store, ensureGradeObj, MAX_MEDIA_ITEMS } from "./state.js";
import { animateReveal, prefersReducedMotion } from "./springs.js";
import { ICON_FOLDER_OPEN_SVG } from "./cselect.js";
import { isGradeActive } from "./grade-math.js";

export function createMediaController(deps) {
  const { syncSettingsUi } = deps;

function makeOpenFolderRow(title, subtitle, onOpen) {
  const row = document.createElement("button");
  row.type = "button";
  row.className = "list-item list-item-open-folder";
  row.innerHTML = `${ICON_FOLDER_OPEN_SVG}<div class="folder-copy"><div class="top"><span>${escapeHtml(title)}</span></div><div class="sub">${escapeHtml(subtitle)}</div></div>`;
  row.onclick = onOpen;
  return row;
}

function renderRecordings(items) {
  if (store.boot) store.boot.recordings = items;
  const well = $("recordings-list");
  well.innerHTML = "";
  const visible = items.slice(0, MAX_MEDIA_ITEMS);
  if (!visible.length) {
    const hint = document.createElement("div");
    hint.className = "hint";
    hint.style.padding = "8px";
    hint.textContent = "No recordings saved yet.";
    well.appendChild(hint);
    store.selectedRecPath = null;
  } else {
    if (store.selectedRecPath && !visible.some((r) => r.full_path === store.selectedRecPath)) {
      store.selectedRecPath = null;
    }
    visible.forEach((r) => {
      const b = document.createElement("button");
      b.type = "button";
      b.className = `list-item ${r.full_path === store.selectedRecPath ? "selected" : ""}`;
      const mb = (r.size_bytes / (1024 * 1024)).toFixed(1);
      b.innerHTML = `<div class="top"><span>${escapeHtml(r.name)}</span><span class="pill-val">${escapeHtml(r.extension.toUpperCase())}</span></div><div class="sub">${mb} MB</div>`;
      b.onclick = () => {
        store.selectedRecPath = r.full_path;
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

  const hasSel = Boolean(store.selectedRecPath);
  $("btn-remux-rec").disabled = !hasSel;
  $("btn-grade-rec").disabled = !(hasSel && isGradeActive(store.S?.color_grade));
  $("btn-open-rec-file").disabled = !hasSel;
  $("btn-del-rec").disabled = !hasSel;
}

function renderPhotos(items) {
  if (store.boot) store.boot.photos = items;
  const well = $("photos-list");
  well.innerHTML = "";
  const visible = items.slice(0, MAX_MEDIA_ITEMS);
  if (!visible.length) {
    const hint = document.createElement("div");
    hint.className = "hint";
    hint.style.padding = "8px";
    hint.textContent = "No clicked pictures yet. Switch to Photo mode and launch Start Photo Camera.";
    well.appendChild(hint);
    store.selectedPhotoPath = null;
  } else {
    if (store.selectedPhotoPath && !visible.some((p) => p.full_path === store.selectedPhotoPath)) {
      store.selectedPhotoPath = null;
    }
    visible.forEach((p) => {
      const b = document.createElement("button");
      b.type = "button";
      b.className = `list-item ${p.full_path === store.selectedPhotoPath ? "selected" : ""}`;
      const kb = Math.max(1, Math.round(p.size_bytes / 1024));
      const dim = p.width && p.height ? `${p.width}×${p.height} · ` : "";
      b.innerHTML = `<div class="top"><span>${escapeHtml(p.name)}</span><span class="pill-val">${escapeHtml(p.extension.toUpperCase())}</span></div><div class="sub">${dim}${kb} KB</div>`;
      b.onclick = () => {
        store.selectedPhotoPath = p.full_path;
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

  const hasSel = Boolean(store.selectedPhotoPath);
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


async function openPhotoLightbox(item) {
  const box = $("photo-lightbox");
  const card = box?.querySelector(".photo-lightbox-card");
  const img = $("lightbox-img");
  if (!box || !img || !item) return;
  if (store.lightboxCloseAnim) {
    store.lightboxCloseAnim.cancel();
    store.lightboxCloseAnim = null;
  }
  store.lightboxPhotoItem = item;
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
  if (store.lightboxCloseAnim) {
    store.lightboxCloseAnim.cancel();
    store.lightboxCloseAnim = null;
  }
  const finalize = () => {
    store.lightboxCloseAnim = null;
    if (box) box.classList.add("hidden");
    if (img) img.removeAttribute("src");
    store.lightboxPhotoItem = null;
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
    store.lightboxCloseAnim = anim;
    anim.onfinish = () => {
      if (store.lightboxCloseAnim === anim) finalize();
    };
    anim.oncancel = () => {
      if (store.lightboxCloseAnim === anim) store.lightboxCloseAnim = null;
    };
  } else {
    finalize();
  }
}


function clearCountdown() {
  if (store.countdownInterval) {
    clearInterval(store.countdownInterval);
    store.countdownInterval = null;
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
  if (!store.boot || !store.boot.is_running || !store.boot.launched_without_obs) return;
  const snapBtn = $("cam-shutter-btn");
  snapBtn.disabled = true;
  $("cam-shutter-hint").textContent = "Capturing...";
  triggerShutterFlash();
  try {
    const liveCanvas = $("photo-live-canvas");
    let res;
    if (store.photoStreamActive && liveCanvas && liveCanvas.width > 0 && liveCanvas.height > 0) {
      // Re-render a clean graded frame without preview zebras or raw hold before snapshotting
      const g = ensureGradeObj();
      if (store.photoGradeRenderer && store.gradeLastPhotoFrame) {
        store.photoGradeRenderer.render(g, {
          forceRaw: false,
          zebras: false,
          splitEnabled: false,
          splitX: 0.5,
        });
      }
      const isMirrored = (store.S?.capture_orientation || "").startsWith("flip");
      const pngBytes = await captureCanvasAsPngBytes(liveCanvas, isMirrored);
      const needsRustGrade =
        !store.photoGradeRenderer && Boolean(g?.pro_mode_enabled && !g?.bypass);
      if (store.photoGradeRenderer && store.gradeLastPhotoFrame && (store.photoZebrasEnabled || (store.gradeHoldRaw && store.proGradeFloating))) {
        store.photoGradeRenderer.render(g, {
          forceRaw: Boolean(store.gradeHoldRaw && store.proGradeFloating),
          zebras: Boolean(store.photoZebrasEnabled),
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
    store.latestPhoto = res.photo;
    store.latestPhotoDataUrl = res.preview_data_url;
    renderPhotos(res.photos || []);
    showCamToast(`Saved ${store.latestPhoto.name} (${store.latestPhoto.width}×${store.latestPhoto.height})`);
    syncSettingsUi();
  } catch (_) {
    showCamToast("Capture failed — check CLI & Logs");
  } finally {
    syncSettingsUi();
  }
}

function snapPhotoWithTimer() {
  if (!store.boot || !store.boot.is_running || !store.boot.launched_without_obs || store.S.no_playback) return;
  if (store.countdownInterval) {
    clearCountdown();
    return;
  }
  if (store.photoTimerSec <= 0) {
    executeCapturePhoto();
    return;
  }
  let left = store.photoTimerSec;
  const cd = store.photoStreamActive ? $("photo-shutter-countdown") : $("shutter-countdown");
  const popTick = (n) => {
    cd.textContent = String(n);
    cd.classList.remove("hidden");
    animateReveal(cd, "scale(1.32)", 260);
  };
  popTick(left);
  store.countdownInterval = setInterval(() => {
    left -= 1;
    if (left <= 0) {
      clearCountdown();
      executeCapturePhoto();
    } else {
      popTick(left);
    }
  }, 1000);
}



  return {
    makeOpenFolderRow,
    renderRecordings,
    renderPhotos,
    openPhotoLightbox,
    closePhotoLightbox,
    clearCountdown,
    triggerShutterFlash,
    captureCanvasAsPngBytes,
    executeCapturePhoto,
    snapPhotoWithTimer,
  };
}
