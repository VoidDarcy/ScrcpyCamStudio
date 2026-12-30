import { $, invoke } from "./ipc.js";
import { store } from "./state.js";
import { closeAllSelects } from "./cselect.js";

export async function runTour(deps) {
  const {
    applyPreviewCustomization,
    getTabButton,
    renderTabLensDom,
    renderUpdatePill,
    setPreviewEditorOpen,
    setProGradeOpen,
    snapLiquidTabTo,
    tabSpring,
    update3dStackVisuals,
  } = deps;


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
  store.orbHovered = true;
  store.orbIgnoreHoverUntilLeave = false;
  update3dStackVisuals();
  await snap("03d_orb_hover_layers", 440);
  store.orbHovered = false;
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
  if (!store.proGradeOpen || !store.proGradeFloating || proPanelTour?.parentElement !== floatHostTour) {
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
    $("cam-open-grade-btn") === null ||
    tempBadgeBg !== "rgba(0, 0, 0, 0)" ||
    tempFieldStyle.backgroundColor === "rgba(0, 0, 0, 0)" ||
    tempFieldStyle.borderTopColor === "rgba(0, 0, 0, 0)" ||
    tempFieldOp < 0.99 ||
    tintFieldOp > 0.01
  ) {
    throw new Error(`Slider solo scrub failed: camOpenGradeBtn=${Boolean($("cam-open-grade-btn"))} badgeBg=${tempBadgeBg} fieldBg=${tempFieldStyle.backgroundColor} fieldBorder=${tempFieldStyle.borderTopColor} tempOp=${tempFieldOp} tintOp=${tintFieldOp}`);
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
  if (store.proGradeOpen || store.proGradeFloating || proPanelTour?.parentElement !== $("right-col")) {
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
  if (Math.abs((store.S.live_zoom || 1) - 1.35) > 0.02) {
    throw new Error(`Medium framing shot expected zoom ~1.35, got ${store.S.live_zoom}`);
  }
  wideShot?.click();
  await wait(440);
  if (Math.abs((store.S.live_zoom || 1) - 1.0) > 0.02) {
    throw new Error(`Wide framing shot expected zoom ~1.0, got ${store.S.live_zoom}`);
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
  store.orbPrimaryLayer = "grade";
  setProGradeOpen(true, "video");
  document.querySelector('#grade-lut-chips [data-lut="warm-film"]').click();
  setSlider("slider-grade-exp", 0.35);
  setSlider("slider-grade-temp", 0.45);
  setSlider("slider-grade-con", 0.25);
  store.grade3dIntroActive = false;
  const stackElTour = $("grade-3d-stack");
  if (stackElTour) stackElTour.dataset.simCam = "1";
  const orbTour = $("btn-grade-orb");
  const orbRectHold = orbTour.getBoundingClientRect();
  const holdCx = orbRectHold.left + orbRectHold.width * 0.5;
  const holdCy = orbRectHold.top + orbRectHold.height * 0.5;
  orbTour.dispatchEvent(new PointerEvent("pointerdown", { bubbles: true, cancelable: true, button: 0, pointerId: 11, clientX: holdCx, clientY: holdCy }));
  await wait(460);
  window.dispatchEvent(new PointerEvent("pointermove", { bubbles: true, button: 0, pointerId: 11, clientX: holdCx + 36, clientY: holdCy - 24 }));
  if (!store.orbHolding || !orbTour.classList.contains("is-holding")) {
    throw new Error("Expected intentional 460ms hold to engage intense 3D mode");
  }
  await snap("08b_pro_grade_3d", 740);

  // Release hold -> stays in Pro Grade! Now enable Split Wipe in flat 2D
  window.dispatchEvent(new PointerEvent("pointerup", { bubbles: true, cancelable: true, button: 0, pointerId: 11, clientX: holdCx + 36, clientY: holdCy - 24 }));
  if (stackElTour) delete stackElTour.dataset.simCam;
  if (!store.proGradeOpen || store.orbHolding || store.layerPickerPinned) {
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
  if (store.orbHolding || orbTour.classList.contains("is-holding")) {
    throw new Error("220ms relaxed click mistakenly triggered press-and-hold twitch!");
  }
  window.dispatchEvent(new PointerEvent("pointerup", { bubbles: true, cancelable: true, button: 0, pointerId: 12, clientX: tapCx + 3, clientY: tapCy + 2 }));
  if (
    !store.layerPickerPinned ||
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
  if (store.layerPickerPinned || $("grade-preview-toolbar").classList.contains("hidden")) {
    throw new Error("Second tap on Color Wheel failed to restore Pro Grade toolbar!");
  }

  // Switch to Teal & Orange and open 3D stack (idle 2-layer: Top matte frosted + 2nd Preview)
  document.querySelector('#grade-lut-chips [data-lut="teal-orange"]').click();
  setSlider("slider-grade-temp", -0.35);
  $("btn-grade-3d").click();
  await snap("08e_pro_grade_teal_3d", 740);
  if (
    $("grade-layer-effects") === null ||
    $("preview-grade-canvas").classList.contains("hidden") ||
    !($("preview-grade-canvas").style.clipPath || "").startsWith("polygon(") ||
    $("preview-chicken-wrap").classList.contains("grade-hidden-vec") ||
    ($("grade-overhang-cutout")?.getAttribute("points") || "").length <= 10
  ) {
    throw new Error(
      `Optical 3D mask check failed: fxLayer=${Boolean($("grade-layer-effects"))} clip=${$("preview-grade-canvas").style.clipPath} vecHidden=${$("preview-chicken-wrap").classList.contains("grade-hidden-vec")} maskPtsLen=${($("grade-overhang-cutout")?.getAttribute("points") || "").length}`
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
  if (store.proGradeOpen || orbTour.dataset.orbMode !== "layers") {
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
    current_version: store.boot?.app_version || "1.2.0",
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
