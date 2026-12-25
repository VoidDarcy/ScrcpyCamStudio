import { $, invoke, escapeHtml, askConfirm, showCamToast } from "./ipc.js";
import { store, ensureGradeObj } from "./state.js";
import { animateReveal, prefersReducedMotion } from "./springs.js";
import { ICON_FOLDER_OPEN_SVG } from "./cselect.js";
import { isGradeActive } from "./grade-math.js";

const GALLERY_PAGE_SIZE = 24;

export function createMediaController(deps) {
  const { syncSettingsUi, commitSettings } = deps;

  let photoSearch = "";
  let photoSort = "newest";
  let photoPage = 0;
  let burstCount = 0;
  let burstRunning = false;
  let intervalTimer = null;
  let vfZoom = 1.0;
  let vfPanX = 0;
  let vfPanY = 0;

  function makeOpenFolderRow(title, subtitle, onOpen) {
    const row = document.createElement("button");
    row.type = "button";
    row.className = "list-item list-item-open-folder";
    row.innerHTML = `${ICON_FOLDER_OPEN_SVG}<div class="folder-copy"><div class="top"><span>${escapeHtml(title)}</span></div><div class="sub">${escapeHtml(subtitle)}</div></div>`;
    row.onclick = onOpen;
    return row;
  }

  function renderRecordings(items) {
    const list = Array.isArray(items) ? items : [];
    store.allRecordingsCache = list;
    if (store.boot) store.boot.recordings = list;
    const well = $("recordings-list");
    if (!well) return;
    well.innerHTML = "";
    const visible = list.slice(0, 100);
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
        b.innerHTML = `<div class="top"><span>${escapeHtml(r.name)}</span><span class="pill-val">${escapeHtml((r.extension || "").toUpperCase())}</span></div><div class="sub">${mb} MB</div>`;
        b.onclick = () => {
          store.selectedRecPath = r.full_path;
          renderRecordings(list);
        };
        well.appendChild(b);
      });
    }
    const subText =
      list.length > 100
        ? `Showing 100 of ${list.length} clips · Open folder to view all`
        : "Open recordings folder in Explorer";
    well.appendChild(makeOpenFolderRow("Open File Location", subText, () => invoke("open_record_dir").catch(() => {})));

    const hasSel = Boolean(store.selectedRecPath);
    if ($("btn-remux-rec")) $("btn-remux-rec").disabled = !hasSel;
    if ($("btn-grade-rec")) $("btn-grade-rec").disabled = !(hasSel && isGradeActive(store.S?.color_grade));
    if ($("btn-open-rec-file")) $("btn-open-rec-file").disabled = !hasSel;
    if ($("btn-del-rec")) $("btn-del-rec").disabled = !hasSel;
  }

  function filteredSortedPhotos(items) {
    const q = photoSearch.trim().toLowerCase();
    const filtered = q
      ? items.filter((p) => (p.name || "").toLowerCase().includes(q) || (p.extension || "").toLowerCase().includes(q))
      : items.slice();
    if (photoSort === "name") {
      filtered.sort((a, b) => (a.name || "").localeCompare(b.name || ""));
    } else if (photoSort === "size") {
      filtered.sort((a, b) => (b.size_bytes || 0) - (a.size_bytes || 0));
    } else if (photoSort === "oldest") {
      filtered.sort((a, b) => new Date(a.modified_at || 0) - new Date(b.modified_at || 0));
    } else {
      filtered.sort((a, b) => new Date(b.modified_at || 0) - new Date(a.modified_at || 0));
    }
    return filtered;
  }

  function renderPhotos(items) {
    const all = Array.isArray(items) ? items : [];
    store.allPhotosCache = all;
    if (store.boot) store.boot.photos = all;

    const filtered = filteredSortedPhotos(all);
    const totalPages = Math.max(1, Math.ceil(filtered.length / GALLERY_PAGE_SIZE));
    photoPage = Math.max(0, Math.min(totalPages - 1, photoPage));
    const pageSlice = filtered.slice(photoPage * GALLERY_PAGE_SIZE, (photoPage + 1) * GALLERY_PAGE_SIZE);

    const well = $("photos-list");
    if (well) {
      well.innerHTML = "";
      if (!pageSlice.length) {
        const hint = document.createElement("div");
        hint.className = "hint";
        hint.style.padding = "8px";
        hint.textContent = photoSearch
          ? "No photos match your filter."
          : "No clicked pictures yet. Switch to Photo mode and launch Start Photo Camera.";
        well.appendChild(hint);
        if (!photoSearch) store.selectedPhotoPath = null;
      } else {
        if (store.selectedPhotoPath && !all.some((p) => p.full_path === store.selectedPhotoPath)) {
          store.selectedPhotoPath = null;
        }
        pageSlice.forEach((p) => {
          const b = document.createElement("button");
          b.type = "button";
          b.className = `list-item ${p.full_path === store.selectedPhotoPath ? "selected" : ""}`;
          const kb = Math.max(1, Math.round((p.size_bytes || 0) / 1024));
          const dim = p.width && p.height ? `${p.width}×${p.height} · ` : "";
          b.innerHTML = `<div class="top"><span>${escapeHtml(p.name)}</span><span class="pill-val">${escapeHtml((p.extension || "").toUpperCase())}</span></div><div class="sub">${dim}${kb} KB</div>`;
          b.onclick = () => {
            store.selectedPhotoPath = p.full_path;
            renderPhotos(all);
          };
          well.appendChild(b);
        });
      }
      const photoSubText =
        filtered.length > GALLERY_PAGE_SIZE
          ? `Page ${photoPage + 1}/${totalPages} · ${filtered.length} photo(s)`
          : "Open pictures folder in Explorer";
      well.appendChild(makeOpenFolderRow("Open File Location", photoSubText, () => invoke("open_photos_dir").catch(() => {})));
    }

    const pageLbl = $("photo-page-label");
    const prevBtn = $("btn-photo-prev");
    const nextBtn = $("btn-photo-next");
    if (pageLbl) pageLbl.textContent = `${photoPage + 1} / ${totalPages}`;
    if (prevBtn) prevBtn.disabled = photoPage <= 0;
    if (nextBtn) nextBtn.disabled = photoPage >= totalPages - 1;

    const hasSel = Boolean(store.selectedPhotoPath);
    if ($("btn-open-photo")) $("btn-open-photo").disabled = !hasSel;
    if ($("btn-del-photo")) $("btn-del-photo").disabled = !hasSel;

    const countEl = $("cam-gallery-count");
    if (countEl) {
      if (all.length > 0) {
        countEl.textContent = String(all.length);
        countEl.classList.remove("hidden");
      } else {
        countEl.classList.add("hidden");
      }
    }

    const drawerWell = $("cam-gallery-list");
    if (drawerWell) {
      drawerWell.innerHTML = "";
      if (!pageSlice.length) {
        const hint = document.createElement("div");
        hint.className = "hint";
        hint.style.padding = "10px";
        hint.textContent = photoSearch
          ? "No photos match your filter."
          : "No clicked pictures yet. Launch Start Photo Camera and press the shutter button.";
        drawerWell.appendChild(hint);
      } else {
        pageSlice.forEach((p) => {
          const row = document.createElement("button");
          row.type = "button";
          row.className = "list-item";
          const kb = Math.max(1, Math.round((p.size_bytes || 0) / 1024));
          const dim = p.width && p.height ? `${p.width}×${p.height} · ` : "";
          row.innerHTML = `<div class="top"><span>${escapeHtml(p.name)}</span><span class="pill-val">${escapeHtml((p.extension || "").toUpperCase())}</span></div><div class="sub">${dim}${kb} KB</div>`;
          row.onclick = () => openPhotoLightbox(p);
          drawerWell.appendChild(row);
        });
      }
      const photoSubText =
        filtered.length > GALLERY_PAGE_SIZE
          ? `Page ${photoPage + 1}/${totalPages} · ${filtered.length} photo(s)`
          : "Open pictures folder in Explorer";
      drawerWell.appendChild(makeOpenFolderRow("Open File Location", photoSubText, () => invoke("open_photos_dir").catch(() => {})));
    }
  }

  let lightboxPrevFocus = null;
  async function openPhotoLightbox(item) {
    const box = $("photo-lightbox");
    const card = box?.querySelector(".photo-lightbox-card");
    const img = $("lightbox-img");
    if (!box || !img || !item) return;
    if (store.lightboxCloseAnim) {
      store.lightboxCloseAnim.cancel();
      store.lightboxCloseAnim = null;
    }
    lightboxPrevFocus = document.activeElement;
    store.lightboxPhotoItem = item;
    $("lightbox-name").textContent = item.name || "Photo";
    const kb = Math.max(1, Math.round((item.size_bytes || 0) / 1024));
    const dim = item.width && item.height ? `${item.width}×${item.height} · ` : "";
    $("lightbox-sub").textContent = `${dim}${kb} KB`;
    try {
      const dataUrl = await invoke("read_photo_data_url", { path: item.full_path });
      img.src = dataUrl;
      box.classList.remove("hidden");
      $("btn-lightbox-close")?.focus();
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
      if (lightboxPrevFocus && typeof lightboxPrevFocus.focus === "function") {
        try { lightboxPrevFocus.focus(); } catch (_) {}
        lightboxPrevFocus = null;
      }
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
    $("shutter-countdown")?.classList.add("hidden");
    $("photo-shutter-countdown")?.classList.add("hidden");
  }

  function stopIntervalometer() {
    if (intervalTimer) {
      clearInterval(intervalTimer);
      intervalTimer = null;
    }
    const btn = $("btn-photo-interval");
    if (btn) {
      btn.classList.remove("active");
      btn.textContent = "Interval";
    }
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
    if (!mirrored) return toBytes(canvas);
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

  async function runBurstOrSingle() {
    if (burstCount > 1 && !burstRunning) {
      burstRunning = true;
      try {
        for (let i = 0; i < burstCount; i++) {
          if (!store.boot?.is_running || !store.boot?.launched_without_obs) break;
          await executeCapturePhoto();
          if (i < burstCount - 1) {
            await new Promise((r) => setTimeout(r, 240));
          }
        }
      } finally {
        burstRunning = false;
      }
      return;
    }
    await executeCapturePhoto();
  }

  function snapPhotoWithTimer() {
    if (!store.boot || !store.boot.is_running || !store.boot.launched_without_obs || store.S.no_playback) return;
    if (store.countdownInterval) {
      clearCountdown();
      return;
    }
    if (store.photoTimerSec <= 0) {
      runBurstOrSingle();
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
        runBurstOrSingle();
      } else {
        popTick(left);
      }
    }, 1000);
  }

  function applyViewfinderTransform() {
    const canvas = $("photo-live-canvas");
    if (!canvas) return;
    const isMirrored = (store.S?.capture_orientation || "").startsWith("flip");
    const sx = isMirrored ? -vfZoom : vfZoom;
    canvas.style.transformOrigin = "center center";
    canvas.style.transform = vfZoom > 1.001 || vfPanX || vfPanY
      ? `translate3d(${Math.round(vfPanX)}px, ${Math.round(vfPanY)}px, 0) scale(${sx.toFixed(3)}, ${vfZoom.toFixed(3)})`
      : "";
    const zLbl = $("cam-vf-zoom-label");
    if (zLbl) {
      zLbl.textContent = `${vfZoom.toFixed(1)}×`;
      zLbl.classList.toggle("hidden", vfZoom <= 1.02);
    }
  }

  function handleExportProgress(payload) {
    const wrap = $("export-progress-wrap");
    const bar = $("export-progress-bar");
    const lbl = $("export-progress-label");
    if (!wrap || !bar || !lbl) return;
    if (!payload || payload.done) {
      wrap.classList.add("hidden");
      bar.style.width = "0%";
      if (payload?.canceled) showCamToast("Graded export canceled");
      return;
    }
    wrap.classList.remove("hidden");
    const sec = Number(payload.out_seconds || 0);
    const enc = payload.encoder ? ` (${payload.encoder})` : "";
    lbl.textContent = `Exporting graded MP4${enc}: ${sec.toFixed(1)}s processed...`;
    const pct = Math.min(96, 8 + ((sec * 2) % 88));
    bar.style.width = `${pct.toFixed(1)}%`;
  }

  function wireMediaExtras() {
    const fmtSel = $("photo-format-select");
    const qualWrap = $("photo-quality-wrap");
    const qualSlider = $("photo-quality-slider");
    const qualLbl = $("lbl-photo-quality");
    const syncQualVis = () => {
      const fmt = (fmtSel?.value || store.S?.photo_format || "png").toLowerCase();
      qualWrap?.classList.toggle("hidden", fmt === "png");
    };
    if (fmtSel) {
      fmtSel.onchange = (e) => {
        if (!store.S) return;
        store.S.photo_format = e.target.value;
        syncQualVis();
        commitSettings?.(true);
      };
    }
    if (qualSlider) {
      qualSlider.oninput = (e) => {
        const q = Math.max(50, Math.min(100, parseInt(e.target.value || "92", 10)));
        if (qualLbl) qualLbl.textContent = `${q}%`;
        if (store.S) store.S.photo_quality = q;
      };
      qualSlider.onchange = () => commitSettings?.(true);
    }

    const burstBtn = $("cam-burst-btn");
    const burstSteps = [0, 3, 5, 10];
    if (burstBtn) {
      burstBtn.onclick = () => {
        const idx = burstSteps.indexOf(burstCount);
        burstCount = burstSteps[(idx + 1) % burstSteps.length];
        burstBtn.classList.toggle("active", burstCount > 0);
        burstBtn.textContent = burstCount > 0 ? `Burst ${burstCount}` : "Burst";
      };
    }

    const intervalBtn = $("btn-photo-interval");
    const intervalInp = $("input-photo-interval");
    if (intervalBtn) {
      intervalBtn.onclick = () => {
        if (intervalTimer) {
          stopIntervalometer();
          return;
        }
        const secs = Math.max(1, Math.min(60, parseInt(intervalInp?.value || "5", 10) || 5));
        if (intervalInp) intervalInp.value = String(secs);
        intervalBtn.classList.add("active");
        intervalBtn.textContent = `Stop (${secs}s)`;
        executeCapturePhoto();
        intervalTimer = setInterval(() => {
          if (!store.boot?.is_running || !store.boot?.launched_without_obs) {
            stopIntervalometer();
            return;
          }
          executeCapturePhoto();
        }, secs * 1000);
      };
    }

    const searchInp = $("photo-search-input");
    const sortSel = $("photo-sort-select");
    const prevBtn = $("btn-photo-prev");
    const nextBtn = $("btn-photo-next");
    if (searchInp) {
      searchInp.oninput = (e) => {
        photoSearch = e.target.value || "";
        photoPage = 0;
        renderPhotos(store.allPhotosCache || []);
      };
    }
    if (sortSel) {
      sortSel.onchange = (e) => {
        photoSort = e.target.value || "newest";
        photoPage = 0;
        renderPhotos(store.allPhotosCache || []);
      };
    }
    if (prevBtn) {
      prevBtn.onclick = () => {
        photoPage = Math.max(0, photoPage - 1);
        renderPhotos(store.allPhotosCache || []);
      };
    }
    if (nextBtn) {
      nextBtn.onclick = () => {
        photoPage += 1;
        renderPhotos(store.allPhotosCache || []);
      };
    }

    const cancelExportBtn = $("btn-cancel-export");
    if (cancelExportBtn) {
      cancelExportBtn.onclick = () => {
        invoke("cancel_graded_export").catch(() => {});
      };
    }

    // Viewfinder digital zoom & pan (1x-4x)
    const stage = $("photo-viewfinder-stage");
    if (stage) {
      let dragging = false;
      let startX = 0;
      let startY = 0;
      let originPanX = 0;
      let originPanY = 0;
      stage.addEventListener("wheel", (e) => {
        if (store.S?.camera_mode !== "photo") return;
        e.preventDefault();
        const next = Math.max(1, Math.min(4, vfZoom + (e.deltaY < 0 ? 0.2 : -0.2)));
        vfZoom = Number(next.toFixed(2));
        if (vfZoom <= 1.01) {
          vfZoom = 1;
          vfPanX = 0;
          vfPanY = 0;
        }
        applyViewfinderTransform();
      }, { passive: false });
      stage.addEventListener("pointerdown", (e) => {
        if (vfZoom <= 1.02 || e.button !== 0 || e.target.closest("button")) return;
        dragging = true;
        startX = e.clientX;
        startY = e.clientY;
        originPanX = vfPanX;
        originPanY = vfPanY;
      });
      window.addEventListener("pointermove", (e) => {
        if (!dragging) return;
        const limit = (vfZoom - 1) * 260;
        vfPanX = Math.max(-limit, Math.min(limit, originPanX + (e.clientX - startX)));
        vfPanY = Math.max(-limit, Math.min(limit, originPanY + (e.clientY - startY)));
        applyViewfinderTransform();
      });
      window.addEventListener("pointerup", () => { dragging = false; });
      stage.addEventListener("dblclick", (e) => {
        if (e.target.closest("button")) return;
        vfZoom = 1;
        vfPanX = 0;
        vfPanY = 0;
        applyViewfinderTransform();
      });
    }

    syncQualVis();
  }

  return {
    makeOpenFolderRow,
    renderRecordings,
    renderPhotos,
    openPhotoLightbox,
    closePhotoLightbox,
    clearCountdown,
    stopIntervalometer,
    triggerShutterFlash,
    captureCanvasAsPngBytes,
    executeCapturePhoto,
    snapPhotoWithTimer,
    handleExportProgress,
    wireMediaExtras,
  };
}
