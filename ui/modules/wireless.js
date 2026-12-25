import { $, invoke, showCamToast } from "./ipc.js";
import { store } from "./state.js";

const mdnsCandidates = new Map();
let mdnsActive = false;
let qrCountdownTimer = null;
let qrRemaining = 0;
let qrPrevFocus = null;
let lastAutoAdaptMs = 0;

function mountSafeSvg(container, svgMarkup) {
  if (!container) return;
  container.innerHTML = "";
  if (!svgMarkup || typeof DOMParser === "undefined") return;
  try {
    const parser = new DOMParser();
    const doc = parser.parseFromString(svgMarkup, "image/svg+xml");
    const svgEl = doc.documentElement;
    if (svgEl && svgEl.nodeName.toLowerCase() === "svg") {
      svgEl.setAttribute("role", "img");
      svgEl.setAttribute("aria-label", "ADB Wireless Pairing QR Code");
      container.appendChild(document.importNode(svgEl, true));
    }
  } catch (_) {}
}

function renderMdnsCandidates() {
  const wrap = $("wifi-mdns-list");
  if (!wrap) return;
  wrap.innerHTML = "";
  if (!mdnsCandidates.size) {
    wrap.classList.add("hidden");
    return;
  }
  wrap.classList.remove("hidden");
  mdnsCandidates.forEach((cand) => {
    const btn = document.createElement("button");
    btn.type = "button";
    btn.className = "chip mdns-chip";
    btn.title = `${cand.instance_name} (${cand.kind})`;
    const tag = cand.kind === "pairing" ? "PAIR" : "CONNECT";
    btn.textContent = `${tag} · ${cand.host_port}`;
    btn.onclick = () => {
      const addrEl = $("input-wifi-addr");
      if (addrEl) addrEl.value = cand.host_port;
      const st = $("wifi-adb-status");
      if (st) st.textContent = `Selected ${cand.host_port} (${cand.kind}).`;
      if (cand.kind === "connect") {
        invoke("wireless_adb_connect", { hostPort: cand.host_port })
          .then((msg) => { if (st) st.textContent = msg; })
          .catch((err) => { if (st) st.textContent = String(err || "Connect failed."); });
      }
    };
    wrap.appendChild(btn);
  });
}

function stopQrCountdown() {
  if (qrCountdownTimer) {
    clearInterval(qrCountdownTimer);
    qrCountdownTimer = null;
  }
}

function closeQrModal(cancelBackend = true) {
  stopQrCountdown();
  const modal = $("wifi-qr-modal");
  if (modal) modal.classList.add("hidden");
  const svgWrap = $("wifi-qr-svg-wrap");
  if (svgWrap) svgWrap.innerHTML = "";
  if (cancelBackend) {
    invoke("wireless_qr_cancel").catch(() => {});
  }
  if (qrPrevFocus && typeof qrPrevFocus.focus === "function") {
    try { qrPrevFocus.focus(); } catch (_) {}
    qrPrevFocus = null;
  }
}

function stepDownBitrateAction(commitSettings) {
  if (!store.S) return;
  const cur = Number(store.S.video_bitrate_mbps || 16);
  const next = cur > 24 ? 24 : cur > 16 ? 16 : cur > 12 ? 12 : cur > 8 ? 8 : null;
  if (!next) {
    showCamToast("Already at minimum Wi-Fi bitrate (8 Mbps)");
    return;
  }
  store.S.video_bitrate_mbps = next;
  const slider = $("slider-bitrate");
  const inp = $("input-bitrate");
  const lbl = $("lbl-bitrate");
  if (slider) slider.value = String(next);
  if (inp) inp.value = String(next);
  if (lbl) lbl.textContent = `${next} Mbps`;
  commitSettings?.(true);
  showCamToast(`Stepped down bitrate to ${next} Mbps for smoother Wi-Fi`);
}

export function setMdnsDiscoveryActive(active) {
  if (active === mdnsActive) return;
  mdnsActive = active;
  if (active) {
    invoke("wireless_mdns_start").catch(() => {});
  } else {
    invoke("wireless_mdns_stop").catch(() => {});
  }
}

export function handleMdnsCandidate(cand) {
  if (!cand || !cand.host_port) return;
  const key = `${cand.kind}:${cand.host_port}`;
  mdnsCandidates.set(key, cand);
  if (mdnsCandidates.size > 16) {
    const first = mdnsCandidates.keys().next().value;
    if (first) mdnsCandidates.delete(first);
  }
  renderMdnsCandidates();
}

export function handleQrStatus(payload) {
  if (!payload) return;
  const st = $("wifi-qr-status");
  if (st) st.textContent = payload.message || payload.state || "";
  if (payload.state === "connected") {
    showCamToast(payload.message || "Connected phone over Wi-Fi!");
    setTimeout(() => closeQrModal(false), 900);
  } else if (payload.state === "expired" || payload.state === "canceled") {
    stopQrCountdown();
  }
}

export function handleReconnectState(payload) {
  const pill = $("reconnect-pill");
  const txt = $("reconnect-pill-text");
  if (!pill || !txt) return;
  if (payload && payload.active) {
    const sec = Math.max(1, Math.round((payload.delay_ms || 1000) / 1000));
    txt.textContent = `Reconnecting ${payload.attempt}/${payload.max_attempts} (${sec}s)`;
    pill.title = payload.reason || "Auto-reconnecting dropped camera stream";
    pill.classList.remove("hidden");
  } else {
    pill.classList.add("hidden");
  }
}

export function updateTelemetryPill({ fps, dropped }, commitSettings) {
  const pill = $("telemetry-pill");
  const txt = $("telemetry-pill-text");
  const jitterPill = $("wifi-jitter-pill");
  if (!pill || !txt) return;
  const isRunning = Boolean(store.boot?.is_running);
  if (!isRunning) {
    pill.classList.add("hidden");
    jitterPill?.classList.add("hidden");
    return;
  }
  const mbps = Number(store.S?.video_bitrate_mbps || 16);
  const link = (store.S?.serial || "").includes(":") ? "Wi-Fi" : "USB";
  txt.textContent = `${Math.round(fps || 0)} fps · ${mbps}M · ${link}`;
  pill.classList.remove("hidden");

  const targetFps = Number(store.S?.camera_fps || 30);
  const isWifi = link === "Wi-Fi" || store.boot?.devices?.some((d) => d.state === "device" && d.connection_type === "tcpip");
  const jittery = isWifi && ((fps > 0 && fps < Math.max(12, targetFps * 0.65)) || (dropped || 0) >= 3);
  if (jitterPill) {
    jitterPill.classList.toggle("hidden", !jittery);
  }
  if (jittery && store.S?.auto_adapt_wifi_bitrate && Date.now() - lastAutoAdaptMs > 12_000) {
    lastAutoAdaptMs = Date.now();
    stepDownBitrateAction(commitSettings);
  }
}

export function wireWirelessEvents(deps = {}) {
  const { commitSettings } = deps;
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
  const qrBtn = $("btn-wifi-qr");
  if (qrBtn) {
    qrBtn.onclick = async () => {
      qrPrevFocus = document.activeElement;
      const modal = $("wifi-qr-modal");
      const status = $("wifi-qr-status");
      const timerEl = $("wifi-qr-timer");
      const svgWrap = $("wifi-qr-svg-wrap");
      if (!modal) return;
      modal.classList.remove("hidden");
      if (status) status.textContent = "Generating secure pairing QR code...";
      if (timerEl) timerEl.textContent = "120s";
      if (svgWrap) svgWrap.innerHTML = "";
      try {
        const res = await invoke("wireless_qr_start");
        mountSafeSvg(svgWrap, res.svg);
        qrRemaining = Number(res.expires_in_sec || 120);
        if (timerEl) timerEl.textContent = `${qrRemaining}s`;
        if (status) status.textContent = `Scan in Android → Developer Options → Wireless Debugging → Pair with QR code (${res.service_name})`;
        stopQrCountdown();
        qrCountdownTimer = setInterval(() => {
          qrRemaining = Math.max(0, qrRemaining - 1);
          if (timerEl) timerEl.textContent = `${qrRemaining}s`;
          if (qrRemaining <= 0) {
            stopQrCountdown();
            if (status) status.textContent = "QR code expired. Close and regenerate.";
          }
        }, 1000);
        $("btn-wifi-qr-close")?.focus();
      } catch (err) {
        if (status) status.textContent = String(err || "Could not start QR pairing.");
      }
    };
  }
  const qrClose = $("btn-wifi-qr-close");
  if (qrClose) qrClose.onclick = () => closeQrModal(true);
  const qrModal = $("wifi-qr-modal");
  if (qrModal) {
    qrModal.onclick = (e) => { if (e.target === qrModal) closeQrModal(true); };
    qrModal.addEventListener("keydown", (e) => {
      if (e.key === "Escape") {
        e.preventDefault();
        closeQrModal(true);
      }
    });
  }
  const cancelReconnectBtn = $("btn-cancel-reconnect");
  if (cancelReconnectBtn) {
    cancelReconnectBtn.onclick = () => {
      invoke("cancel_reconnect").catch(() => {});
      $("reconnect-pill")?.classList.add("hidden");
      showCamToast("Auto-reconnect canceled");
    };
  }
  const stepDownBtn = $("btn-wifi-step-down");
  if (stepDownBtn) {
    stepDownBtn.onclick = () => stepDownBitrateAction(commitSettings);
  }
  const autoAdaptChk = $("wifi-auto-adapt");
  if (autoAdaptChk) {
    autoAdaptChk.onchange = (e) => {
      if (!store.S) return;
      store.S.auto_adapt_wifi_bitrate = e.target.checked;
      commitSettings?.(true);
    };
  }
}
