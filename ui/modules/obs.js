import { $, invoke } from "./ipc.js";
import { store } from "./state.js";
import { prefersReducedMotion, updateRangeFill } from "./springs.js";
import { refreshSelect } from "./cselect.js";
import { isGradeActive } from "./grade-math.js";

export function createObsController(deps) {
  const { renderPreviewDom, commitSettings } = deps;

function debounceObsProGrade() {
  clearTimeout(store.obsProGradeTimer);
  store.obsProGradeTimer = setTimeout(() => {
    invoke("obs_apply_pro_grade", { settings: store.S }).then((res) => {
      const obsBadge = $("badge-route-obs");
      if (obsBadge) {
        obsBadge.classList.toggle("active", Boolean(isGradeActive(store.S?.color_grade) && res?.obs_synced));
      }
    }).catch(() => {});
  }, 65);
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
  if (store.S && sources.includes(store.S.obs_target_source)) sel.value = store.S.obs_target_source;
  refreshSelect(sel);
}

const MAX_MEDIA_ITEMS = 10;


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
  if (store.framingAnimRaf) cancelAnimationFrame(store.framingAnimRaf);
  const startZoom = Number(store.S.live_zoom || 1);
  const startX = Number(store.S.live_pan_x || 0);
  const startY = Number(store.S.live_pan_y || 0);
  const t0 = performance.now();
  const dur = prefersReducedMotion() ? 1 : 300;
  const tick = (now) => {
    const p = Math.min(1, (now - t0) / dur);
    const e = 1 - Math.pow(1 - p, 3);
    store.S.live_zoom = Number((startZoom + (targetZoom - startZoom) * e).toFixed(2));
    store.S.live_pan_x = Number((startX + (targetPanX - startX) * e).toFixed(2));
    store.S.live_pan_y = Number((startY + (targetPanY - startY) * e).toFixed(2));
    $("slider-zoom").value = String(store.S.live_zoom);
    $("slider-pan-x").value = String(store.S.live_pan_x);
    $("slider-pan-y").value = String(store.S.live_pan_y);
    $("lbl-zoom").textContent = `${store.S.live_zoom.toFixed(2)}x`;
    $("lbl-pan-x").textContent = `${Math.round(store.S.live_pan_x * 100)}%`;
    $("lbl-pan-y").textContent = `${Math.round(store.S.live_pan_y * 100)}%`;
    updateRangeFill($("slider-zoom"));
    updateRangeFill($("slider-pan-x"));
    updateRangeFill($("slider-pan-y"));
    renderPreviewDom();
    debounceObsFraming();
    if (p < 1) {
      store.framingAnimRaf = requestAnimationFrame(tick);
    } else {
      store.framingAnimRaf = 0;
      commitSettings(true);
    }
  };
  store.framingAnimRaf = requestAnimationFrame(tick);
}



function debounceObsFraming() {
  clearTimeout(store.obsFramingTimer);
  store.obsFramingTimer = setTimeout(() => {
    invoke("obs_apply_framing", { settings: store.S }).catch(() => {});
  }, 35);
}

function debounceObsColor() {
  clearTimeout(store.obsColorTimer);
  store.obsColorTimer = setTimeout(() => {
    invoke("obs_apply_color", { settings: store.S }).catch(() => {});
  }, 35);
}


  return {
    debounceObsProGrade,
    renderObsSources,
    syncObsOutputButtons,
    animateFramingTo,
    debounceObsFraming,
    debounceObsColor,
  };
}
