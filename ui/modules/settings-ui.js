import { $, invoke, escapeHtml, showCamToast } from "./ipc.js";
import { store, ensureGradeObj, DEFAULT_COLOR_GRADE } from "./state.js";
import { animateHiddenToggle, animateReveal } from "./springs.js";
import { refreshSelect } from "./cselect.js";
import { base64ToUint8 } from "./grade-math.js";

export function createSettingsController(deps) {
  const {
    applyBootstrap,
    debounceObsProGrade,
    renderPreviewDom,
    syncGradeUi,
    syncSettingsUi,
  } = deps;

function renderDevices(devices, label) {
  if (store.boot) {
    store.boot.devices = devices;
    store.boot.phone_status_label = label;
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
  if (store.S) sel.value = store.S.serial || "";
  refreshSelect(sel);
}

function renderBinaries(bins, label) {
  if (store.boot) {
    store.boot.binaries = bins;
    store.boot.tools_status_label = label;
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
  store.latestUpdateInfo = info || null;
  if (store.isInstallingUpdate) return;
  if (info && info.has_update && info.release_url) {
    store.latestUpdateUrl = info.release_url;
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
    store.latestUpdateUrl = "";
    pill.classList.add("hidden");
    installBtn?.classList.add("hidden");
  }
}

async function triggerOneClickUpdate() {
  if (store.isInstallingUpdate || !store.latestUpdateInfo?.has_update) return;
  if (!store.latestUpdateInfo.can_self_update) {
    if (store.latestUpdateUrl) invoke("open_path", { path: store.latestUpdateUrl }).catch(() => {});
    return;
  }
  const pill = $("btn-update-pill");
  const lbl = $("lbl-update-pill");
  const installBtn = $("btn-install-update");
  const status = $("shortcut-status");
  store.isInstallingUpdate = true;
  if (pill) pill.disabled = true;
  if (installBtn) {
    installBtn.disabled = true;
    installBtn.textContent = "Starting update...";
  }
  if (lbl) lbl.textContent = "Starting update...";
  if (status) status.textContent = `Downloading v${store.latestUpdateInfo.latest_version}...`;
  try {
    await invoke("install_app_update");
  } catch (err) {
    store.isInstallingUpdate = false;
    const msg = String(err || "Update failed.");
    showCamToast(msg);
    if (status) status.textContent = `Update failed: ${msg}`;
    if (store.latestUpdateInfo) renderUpdatePill(store.latestUpdateInfo);
  }
}

function renderSavedLooks(list) {
  store.savedLooks = Array.isArray(list) ? list : [];
  const wrap = $("grade-saved-looks");
  if (!wrap) return;
  wrap.innerHTML = "";
  if (!store.savedLooks.length) {
    wrap.classList.add("hidden");
    return;
  }
  wrap.classList.remove("hidden");
  store.savedLooks.forEach((look) => {
    const chip = document.createElement("span");
    chip.className = "chip saved-look-chip";
    const label = document.createElement("span");
    label.textContent = look.name;
    label.style.cursor = "pointer";
    label.onclick = () => {
      store.S.color_grade = { ...DEFAULT_COLOR_GRADE, ...look.grade, pro_mode_enabled: true, bypass: false };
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


function reloadCustomLutIfNeeded() {
  ensureGradeObj();
  const p = (store.S.color_grade?.custom_lut_path || "").trim();
  if (!p || p === store.gradeCustomLutLoadedPath) return;
  store.gradeCustomLutLoadedPath = p;
  invoke("get_custom_lut_texture", { path: p }).then((b64) => {
    if (b64) {
      store.gradeCustomLutRgb33 = base64ToUint8(b64);
      store.previewGradeRenderer?.setCustomLut(store.gradeCustomLutRgb33);
      store.photoGradeRenderer?.setCustomLut(store.gradeCustomLutRgb33);
      renderPreviewDom();
    }
  }).catch(() => {});
}

function populateProbedSizesForActiveCamera(cams) {
  const sel = $("cam-probed-sizes");
  if (!sel) return;
  const list = Array.isArray(cams) ? cams : [];
  let cam = null;
  if (store.S?.camera_select_mode === "id" && store.S.camera_id) {
    cam = list.find((c) => c.id === store.S.camera_id) || null;
  }
  if (!cam && store.S?.camera_facing) {
    cam = list.find((c) => (c.facing || "").toLowerCase() === store.S.camera_facing.toLowerCase()) || null;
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
  if (store.S?.camera_size && seen.has(store.S.camera_size)) sel.value = store.S.camera_size;
  sel.classList.remove("hidden");
  refreshSelect(sel);
}

function populateProbedControls(cams, vEncs, aEncs) {
  if (Array.isArray(cams)) store.lastProbedCameras = cams;
  const camSel = $("probed-camera-select");
  if (camSel) {
    camSel.innerHTML = "";
    if (!store.lastProbedCameras.length) {
      camSel.classList.add("hidden");
    } else {
      const autoOpt = document.createElement("option");
      autoOpt.value = "";
      autoOpt.textContent = "Auto by facing";
      camSel.appendChild(autoOpt);
      store.lastProbedCameras.forEach((c) => {
        const o = document.createElement("option");
        o.value = c.id;
        const sz = c.sensor_size ? ` · ${c.sensor_size}` : "";
        o.textContent = `ID ${c.id} (${c.facing || "cam"}${sz})`;
        camSel.appendChild(o);
      });
      if (store.S?.camera_id) camSel.value = store.S.camera_id;
      camSel.classList.remove("hidden");
    }
    refreshSelect(camSel);
  }
  populateProbedSizesForActiveCamera(store.lastProbedCameras);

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
      if (store.S?.video_encoder) vSel.value = store.S.video_encoder;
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
      if (store.S?.audio_encoder) aSel.value = store.S.audio_encoder;
      aSel.classList.remove("hidden");
    }
    refreshSelect(aSel);
  }
}


async function commitSettings(saveDisk) {
  clearTimeout(store.commitSettingsTimer);
  store.commitSettingsTimer = null;
  syncSettingsUi();
  const ack = await invoke("update_settings", { settings: store.S, saveDisk });
  animateHiddenToggle($("restart-banner"), Boolean(ack.has_pending_heavy_changes), "translate3d(0, -6px, 0) scale(0.985)", 260);
  renderCommandAndLogs(ack.command_preview, ack.output_preview);
}

function debounceCommitSettings(saveDisk = false, delayMs = 120) {
  clearTimeout(store.commitSettingsTimer);
  store.commitSettingsTimer = setTimeout(() => {
    store.commitSettingsTimer = null;
    invoke("update_settings", { settings: store.S, saveDisk })
      .then((ack) => {
        animateHiddenToggle($("restart-banner"), Boolean(ack.has_pending_heavy_changes), "translate3d(0, -6px, 0) scale(0.985)", 260);
        renderCommandAndLogs(ack.command_preview, ack.output_preview);
      })
      .catch(() => {});
  }, delayMs);
}


function syncV12SettingsControls() {
  const zoomSlider = $("cam-zoom-slider");
  const zoomLbl = $("lbl-cam-zoom");
  if (zoomSlider && store.S) {
    const z = Math.max(1, Math.min(10, Number(store.S.camera_zoom || 1)));
    zoomSlider.value = String(z);
    if (zoomLbl) zoomLbl.textContent = `${z.toFixed(1)}×`;
  }
  const hwdecSel = $("cam-hwdec-select");
  if (hwdecSel && store.S) {
    hwdecSel.value = store.S.hwdec || "";
    refreshSelect(hwdecSel);
  }
  const fmtSel = $("photo-format-select");
  if (fmtSel && store.S) {
    fmtSel.value = store.S.photo_format || "png";
    refreshSelect(fmtSel);
    $("photo-quality-wrap")?.classList.toggle("hidden", fmtSel.value === "png");
  }
  const qualSlider = $("photo-quality-slider");
  const qualLbl = $("lbl-photo-quality");
  if (qualSlider && store.S) {
    const q = Math.max(50, Math.min(100, Number(store.S.photo_quality || 92)));
    qualSlider.value = String(q);
    if (qualLbl) qualLbl.textContent = `${q}%`;
  }
  const autoAdapt = $("wifi-auto-adapt");
  if (autoAdapt && store.S) {
    autoAdapt.checked = Boolean(store.S.auto_adapt_wifi_bitrate);
  }
  const trayChk = $("chk-minimize-to-tray");
  if (trayChk && store.boot?.config) {
    trayChk.checked = Boolean(store.boot.config.minimize_to_tray_on_close);
  }
  const startChk = $("chk-launch-at-startup");
  if (startChk) {
    invoke("get_windows_autostart")
      .then((enabled) => { startChk.checked = Boolean(enabled); })
      .catch(() => {
        if (store.boot?.config) startChk.checked = Boolean(store.boot.config.launch_at_startup);
      });
  }
}

function wireV12SettingsControls() {
  const zoomSlider = $("cam-zoom-slider");
  const zoomLbl = $("lbl-cam-zoom");
  if (zoomSlider) {
    zoomSlider.oninput = (e) => {
      const z = Math.max(1, Math.min(10, parseFloat(e.target.value || "1") || 1));
      if (zoomLbl) zoomLbl.textContent = `${z.toFixed(1)}×`;
      if (store.S) store.S.camera_zoom = Number(z.toFixed(2));
      debounceCommitSettings(false);
    };
    zoomSlider.onchange = () => commitSettings(true);
  }
  const hwdecSel = $("cam-hwdec-select");
  if (hwdecSel) {
    hwdecSel.onchange = (e) => {
      if (!store.S) return;
      store.S.hwdec = e.target.value || "";
      commitSettings(true);
    };
  }
  const trayChk = $("chk-minimize-to-tray");
  if (trayChk) {
    trayChk.onchange = (e) => {
      invoke("set_minimize_to_tray", { enabled: e.target.checked })
        .then((val) => {
          if (store.boot?.config) store.boot.config.minimize_to_tray_on_close = Boolean(val);
        })
        .catch(() => {});
    };
  }
  const startChk = $("chk-launch-at-startup");
  if (startChk) {
    startChk.onchange = async (e) => {
      try {
        const val = await invoke("set_windows_autostart", { enabled: e.target.checked });
        if (store.boot?.config) store.boot.config.launch_at_startup = Boolean(val);
      } catch (err) {
        startChk.checked = !e.target.checked;
        showCamToast(String(err || "Startup toggle unavailable on this platform"));
      }
    };
  }
  const expBtn = $("btn-export-bundle");
  if (expBtn) {
    expBtn.onclick = async () => {
      try {
        const out = await invoke("export_presets_and_looks");
        if (out) showCamToast("Exported presets, looks & framing shots");
      } catch (err) {
        showCamToast(String(err || "Export failed"));
      }
    };
  }
  const impBtn = $("btn-import-bundle");
  if (impBtn) {
    impBtn.onclick = async () => {
      try {
        const next = await invoke("import_presets_and_looks");
        if (next) {
          applyBootstrap(next);
          showCamToast("Imported backup successfully");
        }
      } catch (err) {
        showCamToast(String(err || "Import failed"));
      }
    };
  }
}

  return {
    renderDevices,
    renderBinaries,
    renderPresets,
    renderCommandAndLogs,
    appendLog,
    renderPhoneHealth,
    renderUpdatePill,
    triggerOneClickUpdate,
    renderSavedLooks,
    reloadCustomLutIfNeeded,
    populateProbedSizesForActiveCamera,
    populateProbedControls,
    commitSettings,
    debounceCommitSettings,
    syncV12SettingsControls,
    wireV12SettingsControls,
  };
}
