import { $, invoke, showCamToast } from "./ipc.js";
import { store } from "./state.js";

const DEFAULT_SHOTS = [
  { id: "wide", name: "Wide", zoom: 1.0, pan_x: 0.0, pan_y: 0.0 },
  { id: "tight", name: "Close-Up", zoom: 1.65, pan_x: 0.0, pan_y: -0.1 },
  { id: "left-desk", name: "Desk Left", zoom: 1.35, pan_x: -0.25, pan_y: 0.0 },
  { id: "right-desk", name: "Desk Right", zoom: 1.35, pan_x: 0.25, pan_y: 0.0 },
];

const HOTKEY_FIELDS = [
  ["hk-start-stop", "start_stop"],
  ["hk-snap-photo", "snap_photo"],
  ["hk-obs-vcam", "toggle_obs_vcam"],
  ["hk-obs-rec", "toggle_obs_record"],
  ["hk-shot-1", "shot_1"],
  ["hk-shot-2", "shot_2"],
  ["hk-shot-3", "shot_3"],
  ["hk-shot-4", "shot_4"],
];

export function createHotkeysShotsController(deps) {
  const { animateFramingTo, snapPhotoWithTimer, syncObsOutputButtons } = deps;

  function getShots() {
    const list = store.boot?.config?.named_framing_shots;
    return Array.isArray(list) && list.length ? list : DEFAULT_SHOTS;
  }

  function renderFramingShots(shots) {
    const row = $("framing-shots-row");
    if (!row) return;
    if (store.boot?.config && Array.isArray(shots)) {
      store.boot.config.named_framing_shots = shots;
    }
    const list = getShots();
    row.innerHTML = "";
    list.forEach((shot) => {
      const chip = document.createElement("span");
      chip.className = "chip shot-chip";
      const btn = document.createElement("button");
      btn.type = "button";
      btn.className = "shot-chip-apply";
      btn.title = `Zoom ${Number(shot.zoom || 1).toFixed(2)}×`;
      btn.textContent = shot.name || "Shot";
      btn.onclick = () => {
        animateFramingTo(
          Number(shot.zoom || 1),
          Number(shot.pan_x || 0),
          Number(shot.pan_y || 0)
        );
      };
      chip.appendChild(btn);

      if (list.length > 1) {
        const del = document.createElement("button");
        del.type = "button";
        del.className = "saved-look-del";
        del.title = `Delete ${shot.name}`;
        del.setAttribute("aria-label", `Delete framing shot ${shot.name}`);
        del.textContent = "×";
        del.onclick = async (e) => {
          e.stopPropagation();
          try {
            const next = await invoke("delete_framing_shot", { id: shot.id });
            renderFramingShots(next);
          } catch (_) {}
        };
        chip.appendChild(del);
      }
      row.appendChild(chip);
    });
  }

  function syncHotkeyInputs(cfg) {
    const hk = cfg || store.boot?.config?.hotkeys || {};
    const en = $("hotkey-enabled");
    if (en) en.checked = hk.enabled !== false;
    HOTKEY_FIELDS.forEach(([id, key]) => {
      const el = $(id);
      if (el) el.value = hk[key] || "";
    });
  }

  function wireHotkeysAndShotsEvents() {
    const saveShotBtn = $("btn-shot-save");
    const nameInput = $("input-shot-name");
    if (saveShotBtn) {
      saveShotBtn.onclick = async () => {
        if (!store.S) return;
        const rawName = (nameInput?.value || "").trim() || `Shot ${(getShots().length % 16) + 1}`;
        try {
          const next = await invoke("save_framing_shot", {
            shot: {
              id: "",
              name: rawName,
              zoom: Number(store.S.live_zoom || 1),
              pan_x: Number(store.S.live_pan_x || 0),
              pan_y: Number(store.S.live_pan_y || 0),
            },
          });
          if (nameInput) nameInput.value = "";
          renderFramingShots(next);
          showCamToast(`Saved framing shot "${rawName}"`);
        } catch (err) {
          showCamToast(String(err || "Could not save framing shot"));
        }
      };
    }

    const saveHkBtn = $("btn-save-hotkeys");
    if (saveHkBtn) {
      saveHkBtn.onclick = async () => {
        const status = $("hotkey-status");
        const payload = {
          enabled: Boolean($("hotkey-enabled")?.checked),
          start_stop: "",
          snap_photo: "",
          toggle_obs_vcam: "",
          toggle_obs_record: "",
          shot_1: "",
          shot_2: "",
          shot_3: "",
          shot_4: "",
        };
        HOTKEY_FIELDS.forEach(([id, key]) => {
          payload[key] = ($(id)?.value || "").trim();
        });
        try {
          const warnings = await invoke("save_hotkeys", { hotkeys: payload });
          if (store.boot?.config) store.boot.config.hotkeys = payload;
          if (warnings && warnings.length) {
            if (status) status.textContent = `Saved with collision warning: ${warnings.join(" · ")}`;
            showCamToast("Some global hotkeys collided with another app");
          } else {
            if (status) status.textContent = payload.enabled ? "Global hotkeys active." : "Global hotkeys disabled.";
            showCamToast("Global hotkeys updated");
          }
        } catch (err) {
          if (status) status.textContent = String(err || "Could not save hotkeys.");
        }
      };
    }
  }

  function handleHotkeyAction(payload) {
    if (!payload) return;
    if (payload.action === "snap_photo") {
      snapPhotoWithTimer?.();
    } else if (payload.action === "toggle_obs_vcam" || payload.action === "toggle_obs_record") {
      syncObsOutputButtons?.(Boolean(store.boot?.obs_connected));
    } else if (payload.action === "apply_shot") {
      const idx = Number(payload.index || 0);
      const list = getShots();
      const shot = list[idx];
      if (shot) {
        animateFramingTo(
          Number(shot.zoom || 1),
          Number(shot.pan_x || 0),
          Number(shot.pan_y || 0)
        );
        showCamToast(`Shot: ${shot.name}`);
      }
    }
  }

  return {
    renderFramingShots,
    syncHotkeyInputs,
    wireHotkeysAndShotsEvents,
    handleHotkeyAction,
  };
}
