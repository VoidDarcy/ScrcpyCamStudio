import { $, invoke, showCamToast } from "./ipc.js";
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
    if (!sel) return;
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

  async function refreshObsScenes(connected) {
    const sel = $("obs-scene-switcher");
    const addBtn = $("btn-obs-add-camera");
    if (addBtn) addBtn.disabled = !connected;
    if (!sel) return;
    sel.disabled = !connected;
    if (!connected) {
      sel.innerHTML = "";
      const opt = document.createElement("option");
      opt.value = "";
      opt.textContent = "Connect OBS to switch scenes";
      sel.appendChild(opt);
      refreshSelect(sel);
      return;
    }
    try {
      const res = await invoke("obs_get_scenes");
      const scenes = Array.isArray(res?.scenes) ? res.scenes : [];
      sel.innerHTML = "";
      scenes.forEach((name) => {
        const o = document.createElement("option");
        o.value = name;
        o.textContent = name;
        sel.appendChild(o);
      });
      if (res?.current_scene && scenes.includes(res.current_scene)) {
        sel.value = res.current_scene;
      }
      refreshSelect(sel);
    } catch (_) {}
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
      refreshObsScenes(false);
      return;
    }
    refreshObsScenes(true);
    try {
      const st = await invoke("obs_get_output_status");
      vBtn.classList.toggle("vcam-on", Boolean(st?.virtual_cam));
      vBtn.textContent = st?.virtual_cam ? "VCam On" : "Virtual Cam";
      rBtn.classList.toggle("active", Boolean(st?.recording));
      rBtn.textContent = st?.recording ? "OBS Rec ●" : "OBS Rec";
    } catch (_) {}
  }

  function handleObsEvent(payload) {
    if (!payload || !payload.event_type) return;
    const type = payload.event_type;
    const data = payload.data || {};
    if (type === "CurrentProgramSceneChanged") {
      const sel = $("obs-scene-switcher");
      const name = data.sceneName || "";
      if (sel && name) {
        const exists = Array.from(sel.options).some((o) => o.value === name);
        if (exists) {
          sel.value = name;
          refreshSelect(sel);
        } else {
          refreshObsScenes(true);
        }
      }
    } else if (type === "VirtualcamStateChanged") {
      const vBtn = $("btn-obs-vcam-toggle");
      const active = Boolean(data.outputActive);
      if (vBtn) {
        vBtn.classList.toggle("vcam-on", active);
        vBtn.textContent = active ? "VCam On" : "Virtual Cam";
      }
    } else if (type === "RecordStateChanged") {
      const rBtn = $("btn-obs-rec-toggle");
      const active = Boolean(data.outputActive);
      if (rBtn) {
        rBtn.classList.toggle("active", active);
        rBtn.textContent = active ? "OBS Rec ●" : "OBS Rec";
      }
    } else if (type === "SceneListChanged") {
      refreshObsScenes(true);
    }
  }

  function wireObsExtraControls() {
    const sel = $("obs-scene-switcher");
    if (sel) {
      sel.onchange = async (e) => {
        const sceneName = e.target.value;
        if (!sceneName) return;
        try {
          await invoke("obs_set_current_scene", { sceneName });
        } catch (err) {
          showCamToast(String(err || "Could not switch OBS scene"));
        }
      };
    }
    const addBtn = $("btn-obs-add-camera");
    if (addBtn) {
      addBtn.onclick = async () => {
        addBtn.disabled = true;
        try {
          const sceneName = $("obs-scene-switcher")?.value || null;
          const created = await invoke("obs_add_camera_source", {
            sourceName: null,
            sceneName: sceneName || null,
          });
          showCamToast(`Added "${created}" (WGC) to OBS scene`);
        } catch (err) {
          showCamToast(String(err || "Could not add camera source to OBS"));
        } finally {
          addBtn.disabled = !store.boot?.obs_connected;
        }
      };
    }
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
    refreshObsScenes,
    syncObsOutputButtons,
    handleObsEvent,
    wireObsExtraControls,
    animateFramingTo,
    debounceObsFraming,
    debounceObsColor,
  };
}
