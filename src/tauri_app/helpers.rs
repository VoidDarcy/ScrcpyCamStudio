use super::state::*;
#[allow(unused_imports)]
use crate::app_updater::{self, AppUpdateInfo, AppUpdateProgress};
#[allow(unused_imports)]
use crate::binary_finder;
#[allow(unused_imports)]
use crate::color_grade::{self, CubeLut3D};
#[allow(unused_imports)]
use crate::command_builder::{self, BuiltCommand};
#[allow(unused_imports)]
use crate::models::{
    builtin_presets, AppConfig, CameraInfo, CameraMode, ColorGradeSettings, DeviceInfo,
    DeviceProfile, EncoderInfo, PhoneHealth, PhotoFileItem, PresetItem, ProbeResult,
    RecordingFileItem, ResolvedBinaries, SavedColorLook, StudioSettings, WindowMode,
};
#[allow(unused_imports)]
use crate::obs_ws::{ObsCropMath, ObsEvent, ObsWsClient};
#[allow(unused_imports)]
use crate::photo_stream::{PhotoStreamEvent, PhotoStreamManager};
#[allow(unused_imports)]
use crate::platform;
#[allow(unused_imports)]
use crate::process_controller::{self, ScrcpyManager, SessionEvent};
#[allow(unused_imports)]
use crate::scrcpy_downloader::{self, DownloadProgress};
#[allow(unused_imports)]
use crate::storage;
#[allow(unused_imports)]
use crate::studio_logic::*;
#[allow(unused_imports)]
use crate::svg_sanitize::*;
#[allow(unused_imports)]
use crate::window_mirror::{WindowMirrorEvent, WindowMirrorManager};
#[allow(unused_imports)]
use crate::wireless_adb;
#[allow(unused_imports)]
use base64::Engine as _;
#[allow(unused_imports)]
use chrono::Local;
#[allow(unused_imports)]
use serde::{Deserialize, Serialize};
#[allow(unused_imports)]
use serde_json::json;
#[allow(unused_imports)]
use std::collections::VecDeque;
#[allow(unused_imports)]
use std::path::PathBuf;
#[allow(unused_imports)]
use std::sync::{Arc, OnceLock};
#[allow(unused_imports)]
use std::time::{Duration, Instant};
#[allow(unused_imports)]
use tauri::{AppHandle, Emitter, Manager, WindowEvent};
#[allow(unused_imports)]
use tokio::sync::{mpsc, Mutex, Notify};

pub(crate) async fn ensure_scrcpy_downloaded(
    app: &AppHandle,
    state: &BackendState,
) -> Result<ResolvedBinaries, String> {
    let tx = state.dl_tx.clone();
    match scrcpy_downloader::download_latest_scrcpy(storage::default_tools_dir(), Some(tx)).await {
        Ok(dl) => {
            let cfg = {
                let mut g = state.inner.lock().await;
                g.config.scrcpy_path = dl.scrcpy_path.clone();
                if !dl.adb_path.trim().is_empty() {
                    g.config.adb_path = dl.adb_path.clone();
                }
                g.save_config_quiet();
                g.config.clone()
            };
            let bins = binary_finder::detect_all(&cfg).await;
            let (label, entry) = {
                let mut g = state.inner.lock().await;
                g.binaries = bins.clone();
                let entry = g.push_log(
                    "success",
                    format!("Installed scrcpy {} automatically!", dl.version_tag),
                );
                (g.tools_status_label(), entry)
            };
            let _ = app.emit("studio://log", &entry);
            let _ = app.emit(
                "studio://binaries",
                &BinariesPayload {
                    binaries: bins.clone(),
                    tools_status_label: label.clone(),
                },
            );
            let _ = app.emit(
                "studio://download-done",
                &DownloadDonePayload {
                    ok: true,
                    version_tag: dl.version_tag,
                    binaries: bins.clone(),
                    tools_status_label: label,
                    error: String::new(),
                },
            );
            Ok(bins)
        }
        Err(err) => {
            let msg = err.to_string();
            let (bins, label, entry) = {
                let mut g = state.inner.lock().await;
                let entry = g.push_log("error", format!("scrcpy download failed: {msg}"));
                (g.binaries.clone(), g.tools_status_label(), entry)
            };
            let _ = app.emit("studio://log", &entry);
            let _ = app.emit(
                "studio://download-done",
                &DownloadDonePayload {
                    ok: false,
                    version_tag: String::new(),
                    binaries: bins,
                    tools_status_label: label,
                    error: msg.clone(),
                },
            );
            Err(msg)
        }
    }
}

pub(crate) fn host_hwnd_from_app(app: &AppHandle) -> isize {
    #[cfg(windows)]
    {
        app.get_webview_window("main")
            .and_then(|win| win.hwnd().ok())
            .map_or(0, |h| h.0 as isize)
    }
    #[cfg(not(windows))]
    {
        let _ = app;
        0
    }
}

pub(crate) async fn sync_dock_now(app: &AppHandle, state: &BackendState) {
    let (is_running, mode, show_setup, stage_rect, stage_visible) = {
        let g = state.inner.lock().await;
        (
            g.is_running,
            g.settings.camera_window_mode,
            g.show_setup,
            g.stage_rect,
            g.stage_visible,
        )
    };
    if !is_running || mode != WindowMode::Embed {
        platform::clear_host_dock_lock();
        return;
    }
    let host_hwnd = host_hwnd_from_app(app);
    if host_hwnd == 0 {
        return;
    }
    let minimized = platform::is_host_minimized(host_hwnd);
    let (sx, sy, sw, sh) = match stage_rect {
        Some((rx, ry, rw, rh)) if rw > 80 && rh > 80 => {
            platform::client_rect_to_screen_rect(host_hwnd, rx, ry, rw, rh)
        }
        _ => platform::compute_stage_screen_rect(host_hwnd),
    };
    let show = !show_setup && stage_visible;
    if let Some((cam_hwnd, geom)) = state.scrcpy_mgr.docked_hwnd_and_geom().await {
        platform::update_host_dock_lock(cam_hwnd, geom, stage_rect, show);
        state
            .scrcpy_mgr
            .align_docked(host_hwnd, sx, sy, sw, sh, show, minimized)
            .await;
    } else if !minimized && show {
        let _ = state
            .scrcpy_mgr
            .embed_camera_window(host_hwnd, sx, sy, sw, sh)
            .await;
        if let Some((cam_hwnd, geom)) = state.scrcpy_mgr.docked_hwnd_and_geom().await {
            platform::update_host_dock_lock(cam_hwnd, geom, stage_rect, show);
        }
    } else {
        platform::clear_host_dock_lock();
    }
}

/// Coalesces rapid `WindowEvent::Moved` / `Resized` / `Focused` notifications into at most
/// one active sync worker so window dragging never floods the Tokio runtime with redundant tasks.
pub(crate) fn schedule_dock_sync(app: &AppHandle, state: &BackendState) {
    use std::sync::atomic::Ordering;
    state.dock_sync_gen.fetch_add(1, Ordering::AcqRel);
    if state
        .dock_sync_scheduled
        .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
        .is_err()
    {
        return;
    }
    let h = app.clone();
    let st = state.clone();
    tauri::async_runtime::spawn(async move {
        loop {
            let gen_before = st.dock_sync_gen.load(Ordering::Acquire);
            sync_dock_now(&h, &st).await;
            st.dock_notify.notify_one();
            if st.dock_sync_gen.load(Ordering::Acquire) == gen_before {
                st.dock_sync_scheduled.store(false, Ordering::Release);
                if st.dock_sync_gen.load(Ordering::Acquire) == gen_before {
                    break;
                }
                if st
                    .dock_sync_scheduled
                    .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
                    .is_err()
                {
                    break;
                }
            }
            tokio::time::sleep(Duration::from_millis(16)).await;
        }
    });
}

pub(crate) async fn connect_obs_client(state: &BackendState) -> bool {
    let (use_remote, host, port, password, use_wss, obs_path) = {
        let g = state.inner.lock().await;
        (
            g.settings.obs_use_remote,
            g.settings.obs_host.clone(),
            g.settings.obs_port,
            g.settings.obs_password.clone(),
            g.settings.obs_use_wss,
            g.binaries.obs_path.clone(),
        )
    };
    if use_remote {
        state
            .obs_ws
            .connect_with_tls(&host, port, &password, use_wss)
            .await
    } else {
        let exe_opt = (!obs_path.trim().is_empty()).then_some(obs_path.as_str());
        state.obs_ws.connect_auto_with_exe(exe_opt).await
    }
}

pub(crate) async fn connect_and_sync_obs(
    app: &AppHandle,
    state: &BackendState,
) -> (bool, Vec<String>) {
    let ok = connect_obs_client(state).await;
    let sources = if ok {
        state.obs_ws.get_video_input_names().await
    } else {
        Vec::new()
    };

    let (win_title, cur_target, has_match) = {
        let g = state.inner.lock().await;
        let target = g.settings.obs_target_source.clone();
        let matched = sources
            .iter()
            .any(|n| n.eq_ignore_ascii_case(target.trim()));
        (g.settings.window_title.clone(), target, matched)
    };

    let auto_matched = if ok && !has_match {
        state
            .obs_ws
            .find_scrcpy_window_capture_source(&win_title)
            .await
    } else {
        None
    };

    let target_for_dims = auto_matched.as_deref().unwrap_or(&cur_target).to_string();
    let (sw, sh) = if ok && !target_for_dims.trim().is_empty() {
        state.obs_ws.get_source_dimensions(&target_for_dims).await
    } else {
        (1920, 1200)
    };

    let (settings_for_sync, out_sources, matched_log) = {
        let mut g = state.inner.lock().await;
        g.obs_connected = ok;
        g.obs_status_label = if ok {
            "OBS Live".to_string()
        } else {
            "OBS Offline".to_string()
        };
        if !sources.is_empty() {
            g.obs_sources = sources.clone();
        }
        g.obs_source_w = sw;
        g.obs_source_h = sh;
        let mut mlog = None;
        if let Some(ref matched) = auto_matched {
            g.settings.obs_target_source = matched.clone();
            g.save_config_quiet();
            mlog = Some(g.push_log("info", format!("Auto-matched OBS camera source: {matched}")));
            let _ = app.emit("studio://settings-sync", &g.settings);
        }
        let _ = app.emit(
            "studio://obs",
            &ObsStatePayload {
                connected: g.obs_connected,
                label: g.obs_status_label.clone(),
            },
        );
        let _ = app.emit("studio://obs-sources", &g.obs_sources);
        let _ = app.emit(
            "studio://binaries",
            &BinariesPayload {
                binaries: g.binaries.clone(),
                tools_status_label: g.tools_status_label(),
            },
        );
        (g.settings.clone(), g.obs_sources.clone(), mlog)
    };
    if let Some(entry) = matched_log {
        let _ = app.emit("studio://log", &entry);
    }

    if ok {
        let _ = sync_obs_pro_grade_inner(Some(app), state, &settings_for_sync).await;
        let b = settings_for_sync.obs_color_brightness;
        let c = settings_for_sync.obs_color_contrast;
        let s_sat = settings_for_sync.obs_color_saturation;
        let color_en = b.abs() > 0.005 || c.abs() > 0.005 || s_sat.abs() > 0.005;
        if color_en {
            let _ = state
                .obs_ws
                .ensure_and_set_filter(
                    &settings_for_sync.obs_target_source,
                    "ScrcpyStudio Color",
                    "color_filter",
                    json!({ "brightness": b, "contrast": c, "saturation": s_sat }),
                    true,
                )
                .await;
        }
        let crop = ObsCropMath::compute_crop(
            sw,
            sh,
            settings_for_sync.live_zoom,
            settings_for_sync.live_pan_x,
            settings_for_sync.live_pan_y,
            settings_for_sync.live_crop_left,
            settings_for_sync.live_crop_right,
            settings_for_sync.live_crop_top,
            settings_for_sync.live_crop_bottom,
        );
        let crop_en = crop.left > 0 || crop.right > 0 || crop.top > 0 || crop.bottom > 0;
        if crop_en {
            let _ = state
                .obs_ws
                .ensure_and_set_filter(
                    &settings_for_sync.obs_target_source,
                    "ScrcpyStudio Crop",
                    "crop_filter",
                    json!({
                        "left": crop.left,
                        "right": crop.right,
                        "top": crop.top,
                        "bottom": crop.bottom,
                    }),
                    true,
                )
                .await;
        }
    }

    (ok, out_sources)
}

pub(crate) fn spawn_obs_autoconnect_retry(app: AppHandle, state: BackendState) {
    tauri::async_runtime::spawn(async move {
        for attempt in 0..8 {
            if state.obs_ws.is_connected() {
                let settings = { state.inner.lock().await.settings.clone() };
                let _ = sync_obs_pro_grade_inner(Some(&app), &state, &settings).await;
                return;
            }
            if attempt > 0 {
                tokio::time::sleep(Duration::from_millis(1500)).await;
            } else {
                tokio::time::sleep(Duration::from_millis(900)).await;
            }
            let (ok, _) = connect_and_sync_obs(&app, &state).await;
            if ok {
                return;
            }
        }
    });
}

pub(crate) async fn apply_devices_update(
    app: &AppHandle,
    state: &BackendState,
    devices: Vec<DeviceInfo>,
    silent: bool,
) {
    let (should_probe, target_serial, settings_clone, bins_clone, changed, query_health_adb) = {
        let mut g = state.inner.lock().await;
        let changed = g.devices != devices;
        g.devices = devices;
        let active = g.devices.iter().find(|d| d.state == "device").cloned();
        if let Some(dev) = active {
            let new_serial = dev.serial.clone();
            let serial_changed = g.detected_serial != new_serial;
            g.detected_serial = new_serial.clone();
            if serial_changed && g.config.remember_per_device {
                if let Some(profile) = g.config.device_profiles.get(&new_serial).cloned() {
                    apply_device_profile(&mut g.settings, &profile);
                    let _ = app.emit("studio://settings-sync", &g.settings);
                    let entry =
                        g.push_log("info", format!("Restored saved profile for {}", dev.model));
                    let _ = app.emit("studio://log", &entry);
                }
            }
            if serial_changed && !silent {
                let entry = g.push_log(
                    "success",
                    format!(
                        "Found phone: {} [{}]",
                        dev.model,
                        dev.connection_type.to_uppercase()
                    ),
                );
                let _ = app.emit("studio://log", &entry);
            }
            let do_probe = (g.probed_for_serial != new_serial || g.probed_cameras.is_empty())
                && !g.is_quick_probing
                && !g.binaries.scrcpy_path.is_empty();
            if do_probe {
                g.is_quick_probing = true;
            }
            let payload = DevicesPayload {
                devices: g.devices.clone(),
                phone_status_label: g.phone_status_label(),
            };
            if changed {
                let _ = app.emit("studio://devices", &payload);
            }
            let adb_for_health =
                if serial_changed && g.tour_dir.is_none() && !g.binaries.adb_path.trim().is_empty()
                {
                    Some(g.binaries.adb_path.clone())
                } else {
                    None
                };
            (
                do_probe,
                new_serial,
                effective_settings_for_device(&g.settings, &g.detected_serial),
                g.binaries.clone(),
                changed,
                adb_for_health,
            )
        } else {
            g.detected_serial.clear();
            g.probed_for_serial.clear();
            g.phone_health = None;
            let _ = app.emit("studio://phone-health", &Option::<PhoneHealth>::None);
            if !g.probed_cameras.is_empty() {
                g.probed_cameras.clear();
            }
            if !silent {
                let entry = g.push_log(
                    "warn",
                    "No ADB devices detected. Check USB cable & USB Debugging.",
                );
                let _ = app.emit("studio://log", &entry);
            }
            if changed {
                let payload = DevicesPayload {
                    devices: g.devices.clone(),
                    phone_status_label: g.phone_status_label(),
                };
                let _ = app.emit("studio://devices", &payload);
            }
            (
                false,
                String::new(),
                g.settings.clone(),
                g.binaries.clone(),
                changed,
                None,
            )
        }
    };

    if let Some(adb_path) = query_health_adb {
        let serial_for_health = target_serial.clone();
        let app_h = app.clone();
        let st_h = state.clone();
        tauri::async_runtime::spawn(async move {
            let health =
                process_controller::query_phone_health(&adb_path, &serial_for_health).await;
            if health.battery_pct.is_some() || health.temp_c.is_some() {
                let mut g = st_h.inner.lock().await;
                if g.detected_serial == serial_for_health {
                    g.phone_health = Some(health.clone());
                    let _ = app_h.emit("studio://phone-health", &Some(health));
                }
            }
        });
    }

    let _ = changed;
    if should_probe {
        let cams = process_controller::probe_cameras_quick(&settings_clone, &bins_clone).await;
        let mut g = state.inner.lock().await;
        g.is_quick_probing = false;
        if g.detected_serial == target_serial {
            g.probed_for_serial = target_serial;
            let count = cams.len();
            g.probed_cameras = cams.clone();
            let summary = if count > 0 {
                format!("Auto-detected {count} camera lens(es) & resolutions.")
            } else {
                g.probe_summary.clone()
            };
            g.probe_summary = summary.clone();
            if count > 0 {
                let entry = g.push_log(
                    "info",
                    format!("Auto-detected {count} camera lens(es) & supported resolutions."),
                );
                let _ = app.emit("studio://log", &entry);
            }
            let _ = app.emit(
                "studio://cameras",
                &CamerasPayload {
                    cameras: cams,
                    video_encoders: g.probed_video_encoders.clone(),
                    audio_encoders: g.probed_audio_encoders.clone(),
                    summary,
                },
            );
        }
    }
}

pub(crate) async fn load_or_cached_custom_lut(
    state: &BackendState,
    path: &str,
) -> Option<Arc<CubeLut3D>> {
    let trimmed = path.trim();
    if trimmed.is_empty() {
        return None;
    }
    {
        let g = state.inner.lock().await;
        if let Some((cached_path, lut)) = &g.cached_custom_lut {
            if cached_path == trimmed {
                return Some(Arc::clone(lut));
            }
        }
    }
    let owned = trimmed.to_string();
    let loaded = tokio::task::spawn_blocking(move || {
        color_grade::load_cube_file(std::path::Path::new(&owned))
    })
    .await
    .ok()
    .and_then(Result::ok)?;
    let arc = Arc::new(loaded);
    let mut g = state.inner.lock().await;
    g.cached_custom_lut = Some((trimmed.to_string(), Arc::clone(&arc)));
    Some(arc)
}

pub(crate) async fn sync_obs_pro_grade_inner(
    app: Option<&AppHandle>,
    state: &BackendState,
    settings: &StudioSettings,
) -> Result<(Option<String>, bool), String> {
    let mut effective_source = settings.obs_target_source.clone();
    if state.obs_ws.is_connected() {
        let known_match = {
            let g = state.inner.lock().await;
            g.obs_sources
                .iter()
                .any(|n| n.eq_ignore_ascii_case(effective_source.trim()))
        };
        if !known_match {
            if let Some(matched) = state
                .obs_ws
                .find_scrcpy_window_capture_source(&settings.window_title)
                .await
            {
                effective_source = matched.clone();
                let mut g = state.inner.lock().await;
                g.settings.obs_target_source = matched.clone();
                g.save_config_quiet();
                if let Some(h) = app {
                    let _ = h.emit("studio://settings-sync", &g.settings);
                }
            }
        }
    }

    if !settings.color_grade.is_active() {
        if state.obs_ws.is_connected() {
            let resp = state
                .obs_ws
                .ensure_and_set_filter(
                    &effective_source,
                    "ScrcpyStudio Pro LUT",
                    "clut_filter",
                    json!({ "clut_amount": 1.0 }),
                    false,
                )
                .await;
            return Ok((None, resp.ok));
        }
        return Ok((None, false));
    }

    let custom_lut = if settings
        .color_grade
        .lut_preset
        .eq_ignore_ascii_case("custom")
    {
        load_or_cached_custom_lut(state, &settings.color_grade.custom_lut_path).await
    } else {
        None
    };

    let slot_b = {
        let mut g = state.inner.lock().await;
        g.active_lut_slot_b = !g.active_lut_slot_b;
        g.active_lut_slot_b
    };
    let filename = if slot_b {
        "active_grade_b.cube"
    } else {
        "active_grade_a.cube"
    };
    let lut_path = storage::luts_dir().join(filename);
    let lut_path_clone = lut_path.clone();
    let grade_clone = settings.color_grade.clone();
    let custom_clone = custom_lut.clone();
    tokio::task::spawn_blocking(move || {
        color_grade::write_cube_file(&lut_path_clone, &grade_clone, custom_clone.as_deref(), 33)
    })
    .await
    .map_err(|e| format!("LUT worker failed: {e}"))?
    .map_err(|e| e.to_string())?;

    let lut_str = lut_path.to_string_lossy().into_owned();
    let obs_synced = if state.obs_ws.is_connected() {
        let resp = state
            .obs_ws
            .ensure_and_set_filter(
                &effective_source,
                "ScrcpyStudio Pro LUT",
                "clut_filter",
                json!({
                    "image_path": lut_str,
                    "clut_amount": 1.0,
                }),
                true,
            )
            .await;
        if !resp.ok {
            let msg = format!(
                "[obs] Pro LUT filter failed on '{effective_source}': {}",
                if resp.comment.is_empty() {
                    "target OBS source not found".to_string()
                } else {
                    resp.comment
                }
            );
            let entry = state.inner.lock().await.push_log("warn", msg);
            if let Some(h) = app {
                let _ = h.emit("studio://log", &entry);
            }
        }
        resp.ok
    } else {
        false
    };
    Ok((Some(lut_str), obs_synced))
}

pub(crate) async fn build_photo_capture_payload(
    app: &AppHandle,
    state: &BackendState,
    out_path: &std::path::Path,
    (width, height): (u32, u32),
    bytes: &[u8],
) -> PhotoCapturePayload {
    let ext = out_path
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase)
        .unwrap_or_else(|| "png".to_string());
    let mime = match ext.as_str() {
        "jpg" | "jpeg" => "image/jpeg",
        "webp" => "image/webp",
        _ => "image/png",
    };
    let preview_data_url = format!(
        "data:{mime};base64,{}",
        base64::engine::general_purpose::STANDARD.encode(bytes)
    );
    let filename = out_path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or_default()
        .to_string();
    let modified_at = std::fs::metadata(out_path)
        .ok()
        .and_then(|m| m.modified().ok())
        .map(chrono::DateTime::<Local>::from)
        .unwrap_or_else(Local::now);
    let photo = PhotoFileItem {
        name: filename,
        full_path: out_path.to_string_lossy().into_owned(),
        extension: ext,
        width,
        height,
        size_bytes: u64::try_from(bytes.len()).unwrap_or(0),
        modified_at,
    };

    let photos = {
        let mut g = state.inner.lock().await;
        g.photos
            .retain(|p| p.full_path != photo.full_path && p.name != photo.name);
        g.photos.insert(0, photo.clone());
        let entry = g.push_log(
            "success",
            format!("Captured photo: {} ({width}x{height})", photo.name),
        );
        let _ = app.emit("studio://log", &entry);
        g.photos.clone()
    };
    let _ = app.emit("studio://photos", &photos);

    PhotoCapturePayload {
        photo,
        preview_data_url,
        photos,
    }
}

pub(crate) fn allowed_open_dirs(state_rec_dir: &str) -> Vec<PathBuf> {
    vec![
        PathBuf::from(state_rec_dir),
        storage::default_photos_dir(),
        storage::app_data_root(),
    ]
}

pub(crate) async fn start_session_internal(
    app: &AppHandle,
    state: &BackendState,
    skip_obs: bool,
) -> Result<(), String> {
    start_session_inner(app, state, skip_obs, false).await
}

async fn start_session_inner(
    app: &AppHandle,
    state: &BackendState,
    skip_obs: bool,
    is_reconnect: bool,
) -> Result<(), String> {
    let (mut s, mut b, rec_dir, cams, v_encs, without_obs) = {
        let mut g = state.inner.lock().await;
        if !is_reconnect {
            if let Some(flag) = g.reconnect_cancel.take() {
                flag.store(true, std::sync::atomic::Ordering::SeqCst);
            }
        }
        g.user_requested_stop = false;
        g.save_config_quiet();
        let s = effective_settings_for_device(&g.settings, &g.detected_serial);
        if s.camera_mode == CameraMode::Photo && !skip_obs && s.auto_open_obs {
            let err = "Photo Mode only works when launching camera without OBS. Click Start Camera instead.".to_string();
            let entry = g.push_log("warn", err.clone());
            let _ = app.emit("studio://log", &entry);
            return Err(err);
        }
        let without_obs = skip_obs || !s.auto_open_obs;
        let missing_scrcpy = g.binaries.scrcpy_path.trim().is_empty()
            || !std::path::Path::new(&g.binaries.scrcpy_path).is_file();
        if missing_scrcpy {
            g.session_status_text = "Downloading scrcpy...".to_string();
            let entry = g.push_log(
                "info",
                "scrcpy not installed yet — downloading official release automatically...",
            );
            let _ = app.emit("studio://log", &entry);
            let _ = app.emit(
                "studio://session",
                &SessionStatePayload {
                    is_running: false,
                    is_recording: false,
                    launched_without_obs: false,
                    status_text: g.session_status_text.clone(),
                    has_pending_heavy_changes: false,
                },
            );
        } else {
            g.launched_without_obs = without_obs;
            g.live_applied_settings = Some(s.clone());
            g.has_pending_heavy_changes = false;
            g.session_status_text = if s.record_enabled {
                "Starting Rec...".to_string()
            } else if without_obs && s.camera_mode == CameraMode::Photo {
                "Starting Photo Cam...".to_string()
            } else {
                "Starting...".to_string()
            };
        }
        (
            s,
            g.binaries.clone(),
            g.effective_record_dir(),
            g.probed_cameras.clone(),
            g.probed_video_encoders.clone(),
            without_obs,
        )
    };

    if b.scrcpy_path.trim().is_empty() || !std::path::Path::new(&b.scrcpy_path).is_file() {
        match ensure_scrcpy_downloaded(app, state).await {
            Ok(new_bins) => {
                b = new_bins;
                let mut g = state.inner.lock().await;
                g.launched_without_obs = without_obs;
                g.live_applied_settings = Some(s.clone());
                g.has_pending_heavy_changes = false;
                g.session_status_text = if s.record_enabled {
                    "Starting Rec...".to_string()
                } else if without_obs && s.camera_mode == CameraMode::Photo {
                    "Starting Photo Cam...".to_string()
                } else {
                    "Starting...".to_string()
                };
            }
            Err(err) => {
                let mut g = state.inner.lock().await;
                g.launched_without_obs = false;
                g.session_status_text = "Ready".to_string();
                let _ = app.emit(
                    "studio://session",
                    &SessionStatePayload {
                        is_running: false,
                        is_recording: false,
                        launched_without_obs: false,
                        status_text: "Ready".to_string(),
                        has_pending_heavy_changes: false,
                    },
                );
                return Err(err);
            }
        }
    }

    if skip_obs {
        s.auto_open_obs = false;
    }
    let use_photo_stream = without_obs
        && (s.camera_mode == CameraMode::Photo
            || (!s.record_enabled && !s.audio_enabled && !s.no_playback));
    let wireless_target = if s.serial.contains(':') {
        Some(s.serial.clone())
    } else {
        None
    };
    {
        let mut g = state.inner.lock().await;
        g.last_session_intent = Some(SessionIntent {
            skip_obs: without_obs,
            was_photo_stream: use_photo_stream,
            window_title: s.window_title.clone(),
            wireless_target,
        });
    }

    let start_res = if use_photo_stream {
        platform::clear_host_dock_lock();
        state.window_mirror_mgr.stop().await;
        state.scrcpy_mgr.stop().await;
        match state
            .photo_stream_mgr
            .start_with_encoders(s.clone(), b.clone(), cams.clone(), v_encs.clone())
            .await
        {
            Ok(_) => Ok(()),
            Err(photo_err) if s.camera_mode != CameraMode::Photo => {
                let entry = state.inner.lock().await.push_log(
                    "warn",
                    format!(
                        "Direct WebCodecs stream failed ({photo_err}); falling back to native scrcpy tiled mirror..."
                    ),
                );
                let _ = app.emit("studio://log", &entry);
                let safe_s = command_builder::build_safe_fallback_settings(&s, Some(&cams));
                state
                    .scrcpy_mgr
                    .start_with_encoders(safe_s, b, rec_dir, cams, v_encs, true)
                    .await
            }
            Err(photo_err) => Err(photo_err),
        }
    } else {
        state.photo_stream_mgr.stop().await;
        state.window_mirror_mgr.stop().await;
        state
            .scrcpy_mgr
            .start_with_encoders(s, b, rec_dir, cams, v_encs, skip_obs)
            .await
    };
    if let Err(err) = start_res {
        let mut g = state.inner.lock().await;
        g.launched_without_obs = false;
        g.photo_stream_ws_url.clear();
        g.mirror_stream_ws_url.clear();
        g.session_status_text = "Ready".to_string();
        g.live_applied_settings = None;
        let entry = g.push_log("error", err.clone());
        let _ = app.emit("studio://log", &entry);
        return Err(err);
    }
    Ok(())
}

pub(crate) async fn stop_session_internal(app: &AppHandle, state: &BackendState) {
    {
        let mut g = state.inner.lock().await;
        g.user_requested_stop = true;
        g.last_session_intent = None;
        if let Some(flag) = g.reconnect_cancel.take() {
            flag.store(true, std::sync::atomic::Ordering::SeqCst);
        }
    }
    let _ = app.emit(
        "studio://reconnect-state",
        &ReconnectStatePayload {
            active: false,
            attempt: 0,
            max_attempts: 5,
            delay_ms: 0,
            reason: String::new(),
        },
    );
    platform::clear_host_dock_lock();
    state.window_mirror_mgr.stop().await;
    state.photo_stream_mgr.stop().await;
    state.scrcpy_mgr.stop().await;
}

/// Phase 4 Auto-Reconnect Supervisor: retries unexpected disconnects with
/// exponential backoff (`1s -> 2s -> 4s -> 8s -> 8s`, max 5 attempts).
pub(crate) fn spawn_reconnect_supervisor(app: AppHandle, state: BackendState, reason: String) {
    tauri::async_runtime::spawn(async move {
        let (intent, adb_path, cancel_flag) = {
            let mut g = state.inner.lock().await;
            if g.user_requested_stop || g.tour_dir.is_some() || g.reconnect_cancel.is_some() {
                return;
            }
            let Some(intent) = g.last_session_intent.clone() else {
                return;
            };
            let flag = Arc::new(std::sync::atomic::AtomicBool::new(false));
            g.reconnect_cancel = Some(Arc::clone(&flag));
            (intent, g.binaries.adb_path.clone(), flag)
        };

        let max_attempts: u32 = 5;
        let mut attempt: u32 = 0;
        while let Some(delay_ms) = wireless_adb::next_reconnect_delay_ms(attempt) {
            if cancel_flag.load(std::sync::atomic::Ordering::SeqCst) {
                break;
            }
            let display_attempt = attempt + 1;
            let _ = app.emit(
                "studio://reconnect-state",
                &ReconnectStatePayload {
                    active: true,
                    attempt: display_attempt,
                    max_attempts,
                    delay_ms,
                    reason: reason.clone(),
                },
            );
            let entry = state.inner.lock().await.push_log(
                "warn",
                format!(
                    "Stream dropped ({reason}). Reconnecting ({display_attempt}/{max_attempts}) in {}s...",
                    delay_ms / 1000
                ),
            );
            let _ = app.emit("studio://log", &entry);

            let mut waited_ms: u64 = 0;
            while waited_ms < delay_ms {
                if cancel_flag.load(std::sync::atomic::Ordering::SeqCst) {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(200)).await;
                waited_ms += 200;
            }
            if cancel_flag.load(std::sync::atomic::Ordering::SeqCst) {
                break;
            }

            {
                let g = state.inner.lock().await;
                if g.user_requested_stop || g.is_running {
                    break;
                }
            }

            if let Some(ref target) = intent.wireless_target {
                if !adb_path.trim().is_empty() {
                    let _ = wireless_adb::connect_device(&adb_path, target).await;
                }
            }
            {
                let mut g = state.inner.lock().await;
                if !intent.window_title.trim().is_empty() {
                    g.settings.window_title = intent.window_title.clone();
                }
            }
            let _ = intent.was_photo_stream;
            if start_session_inner(&app, &state, intent.skip_obs, true)
                .await
                .is_ok()
            {
                let entry = state.inner.lock().await.push_log(
                    "success",
                    format!("Reconnected stream on attempt {display_attempt}/{max_attempts}."),
                );
                let _ = app.emit("studio://log", &entry);
                let mut g = state.inner.lock().await;
                if g.reconnect_cancel
                    .as_ref()
                    .is_some_and(|cur| Arc::ptr_eq(cur, &cancel_flag))
                {
                    g.reconnect_cancel = None;
                }
                drop(g);
                let _ = app.emit(
                    "studio://reconnect-state",
                    &ReconnectStatePayload {
                        active: false,
                        attempt: 0,
                        max_attempts,
                        delay_ms: 0,
                        reason: String::new(),
                    },
                );
                return;
            }
            attempt += 1;
        }

        {
            let mut g = state.inner.lock().await;
            if g.reconnect_cancel
                .as_ref()
                .is_some_and(|cur| Arc::ptr_eq(cur, &cancel_flag))
            {
                g.reconnect_cancel = None;
            }
        }
        let _ = app.emit(
            "studio://reconnect-state",
            &ReconnectStatePayload {
                active: false,
                attempt: 0,
                max_attempts,
                delay_ms: 0,
                reason: String::new(),
            },
        );
    });
}
