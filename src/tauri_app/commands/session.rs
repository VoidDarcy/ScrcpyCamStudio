use super::super::helpers::*;
use super::super::state::*;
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

use super::*;

#[allow(clippy::unwrap_used, clippy::expect_used)]
#[tauri::command]
pub async fn bootstrap_state(
    state: tauri::State<'_, BackendState>,
) -> Result<BootstrapPayload, String> {
    let g = state.inner.lock().await;
    Ok(g.to_bootstrap_payload())
}

#[allow(clippy::unwrap_used, clippy::expect_used)]
#[tauri::command]
pub async fn update_settings(
    state: tauri::State<'_, BackendState>,
    mut settings: StudioSettings,
    save_disk: bool,
) -> Result<SettingsUpdateAck, String> {
    let mut g = state.inner.lock().await;
    if g.is_running && !g.launched_without_obs && settings.camera_mode == CameraMode::Photo {
        settings.camera_mode = CameraMode::Video;
    }
    g.settings = settings;
    g.has_pending_heavy_changes =
        evaluate_heavy_changes(&g.settings, g.live_applied_settings.as_ref(), g.is_running);
    if save_disk {
        if g.config.remember_per_device {
            let active_serial = if !g.settings.serial.trim().is_empty() {
                g.settings.serial.trim().to_string()
            } else {
                g.detected_serial.trim().to_string()
            };
            if !active_serial.is_empty() {
                let profile = capture_device_profile(&g.settings);
                g.config.device_profiles.insert(active_serial, profile);
            }
        }
        g.save_config_quiet();
    }
    Ok(SettingsUpdateAck {
        command_preview: g.build_command_preview(),
        has_pending_heavy_changes: g.has_pending_heavy_changes,
        output_preview: compute_output_preview(&g.effective_record_dir(), &g.settings),
    })
}

#[allow(clippy::unwrap_used, clippy::expect_used)]
#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub async fn complete_setup(
    app: AppHandle,
    state: tauri::State<'_, BackendState>,
    preset_id: String,
    dock: bool,
    auto_obs: bool,
    mute_mic: bool,
    hide_term: bool,
    create_shortcut: bool,
    auto_download_scrcpy: bool,
) -> Result<BootstrapPayload, String> {
    let should_download_scrcpy = {
        let mut g = state.inner.lock().await;
        if let Some(p) = g.all_presets.iter().find(|p| p.id == preset_id).cloned() {
            g.active_preset_id = p.id;
            g.settings = p.settings;
        }
        g.settings.camera_window_mode = if dock {
            WindowMode::Embed
        } else {
            WindowMode::Normal
        };
        g.settings.auto_open_obs = auto_obs;
        g.settings.audio_enabled = !mute_mic;
        g.settings.hide_terminal_window = hide_term;
        g.config.has_completed_setup = true;
        g.show_setup = false;
        g.save_config_quiet();
        auto_download_scrcpy
            && (g.binaries.scrcpy_path.trim().is_empty()
                || !std::path::Path::new(&g.binaries.scrcpy_path).is_file())
    };

    if create_shortcut {
        match platform::create_desktop_and_start_menu_shortcuts() {
            Ok(msg) => {
                let mut g = state.inner.lock().await;
                let entry = g.push_log("success", msg);
                let _ = app.emit("studio://log", &entry);
            }
            Err(err) => {
                let mut g = state.inner.lock().await;
                let entry = g.push_log("warn", format!("Shortcut creation skipped: {err}"));
                let _ = app.emit("studio://log", &entry);
            }
        }
    }

    if should_download_scrcpy {
        let app_c = app.clone();
        let st = state.inner().clone();
        tauri::async_runtime::spawn(async move {
            let _ = ensure_scrcpy_downloaded(&app_c, &st).await;
        });
    }

    let g = state.inner.lock().await;
    Ok(g.to_bootstrap_payload())
}

#[allow(clippy::unwrap_used, clippy::expect_used)]
#[tauri::command]
pub async fn skip_setup(state: tauri::State<'_, BackendState>) -> Result<BootstrapPayload, String> {
    let mut g = state.inner.lock().await;
    g.config.has_completed_setup = true;
    g.show_setup = false;
    g.save_config_quiet();
    Ok(g.to_bootstrap_payload())
}

#[allow(clippy::unwrap_used, clippy::expect_used)]
#[tauri::command]
pub async fn reopen_setup(state: tauri::State<'_, BackendState>) -> Result<bool, String> {
    let mut g = state.inner.lock().await;
    g.show_setup = true;
    Ok(true)
}

#[allow(clippy::unwrap_used, clippy::expect_used)]
#[tauri::command]
pub async fn scan_devices(
    app: AppHandle,
    state: tauri::State<'_, BackendState>,
) -> Result<DevicesPayload, String> {
    let adb = { state.inner.lock().await.binaries.adb_path.clone() };
    match process_controller::scan_adb_devices(&adb).await {
        Ok(devs) => {
            apply_devices_update(&app, &state, devs, false).await;
            let g = state.inner.lock().await;
            Ok(DevicesPayload {
                devices: g.devices.clone(),
                phone_status_label: g.phone_status_label(),
            })
        }
        Err(e) => {
            let mut g = state.inner.lock().await;
            let entry = g.push_log("warn", e.clone());
            let _ = app.emit("studio://log", &entry);
            Err(e)
        }
    }
}

#[allow(clippy::unwrap_used, clippy::expect_used)]
#[tauri::command]
pub async fn probe_phone_full(
    app: AppHandle,
    state: tauri::State<'_, BackendState>,
) -> Result<ProbeResult, String> {
    let (s, b) = {
        let g = state.inner.lock().await;
        (
            effective_settings_for_device(&g.settings, &g.detected_serial),
            g.binaries.clone(),
        )
    };
    process_controller::clear_probe_cache().await;
    let res = process_controller::probe_device_full(&s, &b).await;
    let mut g = state.inner.lock().await;
    g.raw_probe_output = res.raw_output.clone();
    if res.ok {
        g.probed_cameras = res.cameras.clone();
        g.probed_video_encoders = res.video_encoders.clone();
        g.probed_audio_encoders = res.audio_encoders.clone();
        let summary = format!(
            "Loaded {} lens(es), {} video encoder(s), {} audio encoder(s).",
            res.cameras.len(),
            res.video_encoders.len(),
            res.audio_encoders.len()
        );
        g.probe_summary = summary.clone();
        let entry = g.push_log("success", summary.clone());
        let _ = app.emit("studio://log", &entry);
        let _ = app.emit(
            "studio://cameras",
            &CamerasPayload {
                cameras: res.cameras.clone(),
                video_encoders: res.video_encoders.clone(),
                audio_encoders: res.audio_encoders.clone(),
                summary,
            },
        );
    } else {
        let summary = if res.error_message.is_empty() {
            "Probe failed.".to_string()
        } else {
            res.error_message.clone()
        };
        g.probe_summary = summary.clone();
        let entry = g.push_log("error", summary);
        let _ = app.emit("studio://log", &entry);
    }
    Ok(res)
}

#[allow(clippy::unwrap_used, clippy::expect_used)]
#[tauri::command]
pub async fn start_session(
    app: AppHandle,
    state: tauri::State<'_, BackendState>,
    skip_obs: bool,
) -> Result<(), String> {
    let (mut s, mut b, rec_dir, cams, v_encs, without_obs) = {
        let mut g = state.inner.lock().await;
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
        match ensure_scrcpy_downloaded(&app, state.inner()).await {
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

#[allow(clippy::unwrap_used, clippy::expect_used)]
#[tauri::command]
pub async fn stop_session(state: tauri::State<'_, BackendState>) -> Result<(), String> {
    platform::clear_host_dock_lock();
    state.window_mirror_mgr.stop().await;
    state.photo_stream_mgr.stop().await;
    state.scrcpy_mgr.stop().await;
    Ok(())
}

#[allow(clippy::unwrap_used, clippy::expect_used)]
#[tauri::command]
pub async fn apply_live_changes(
    app: AppHandle,
    state: tauri::State<'_, BackendState>,
) -> Result<(), String> {
    let was_without_obs = {
        let g = state.inner.lock().await;
        g.launched_without_obs || g.settings.camera_mode == CameraMode::Photo
    };
    platform::clear_host_dock_lock();
    state.window_mirror_mgr.stop().await;
    state.photo_stream_mgr.stop().await;
    state.scrcpy_mgr.stop().await;
    start_session(app, state, was_without_obs).await
}

#[allow(clippy::unwrap_used, clippy::expect_used)]
#[tauri::command]
pub async fn revert_live_changes(
    state: tauri::State<'_, BackendState>,
) -> Result<BootstrapPayload, String> {
    let mut g = state.inner.lock().await;
    if let Some(prev) = g.live_applied_settings.clone() {
        g.settings = prev;
        g.has_pending_heavy_changes = false;
        g.save_config_quiet();
    }
    Ok(g.to_bootstrap_payload())
}

#[allow(clippy::unwrap_used, clippy::expect_used)]
#[tauri::command]
pub async fn open_obs_now(
    app: AppHandle,
    state: tauri::State<'_, BackendState>,
) -> Result<String, String> {
    let (obs_path, obs_args) = {
        let g = state.inner.lock().await;
        (
            g.binaries.obs_path.clone(),
            command_builder::build_obs_arguments(&g.settings),
        )
    };
    let args = command_builder::tokenize_args(&obs_args);
    let res = platform::launch_or_focus_obs(&obs_path, &args);
    let mut g = state.inner.lock().await;
    match res {
        Ok(msg) => {
            let was_running_photo_eligible = g.is_running && g.launched_without_obs;
            if was_running_photo_eligible {
                g.launched_without_obs = false;
                if g.settings.camera_mode == CameraMode::Photo {
                    g.settings.camera_mode = CameraMode::Video;
                    g.save_config_quiet();
                }
                let sess_p = SessionStatePayload {
                    is_running: g.is_running,
                    is_recording: g.is_recording,
                    launched_without_obs: false,
                    status_text: g.session_status_text.clone(),
                    has_pending_heavy_changes: g.has_pending_heavy_changes,
                };
                let _ = app.emit("studio://session", &sess_p);
            }
            let entry = g.push_log("success", msg.clone());
            let _ = app.emit("studio://log", &entry);
            let switch_photo_to_scrcpy = g.is_running && !g.photo_stream_ws_url.is_empty();
            drop(g);
            if switch_photo_to_scrcpy {
                let _ = apply_live_changes(app.clone(), state.clone()).await;
            }
            spawn_obs_autoconnect_retry(app.clone(), state.inner().clone());
            Ok(msg)
        }
        Err(err) => {
            let entry = g.push_log("error", err.clone());
            let _ = app.emit("studio://log", &entry);
            Err(err)
        }
    }
}

#[allow(clippy::unwrap_used, clippy::expect_used)]
#[tauri::command]
pub async fn sync_stage_rect(
    app: AppHandle,
    state: tauri::State<'_, BackendState>,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    visible: bool,
) -> Result<(), String> {
    {
        let mut g = state.inner.lock().await;
        g.stage_rect = if w > 40 && h > 40 {
            Some((x, y, w, h))
        } else {
            None
        };
        g.stage_visible = visible;
    }
    sync_dock_now(&app, &state).await;
    state.dock_notify.notify_one();
    Ok(())
}

#[allow(clippy::unwrap_used, clippy::expect_used)]
#[tauri::command]
pub async fn dock_camera_now(
    app: AppHandle,
    state: tauri::State<'_, BackendState>,
) -> Result<(), String> {
    {
        let mut g = state.inner.lock().await;
        g.settings.camera_window_mode = WindowMode::Embed;
        g.save_config_quiet();
    }
    sync_dock_now(&app, &state).await;
    state.dock_notify.notify_one();
    Ok(())
}

#[allow(clippy::unwrap_used, clippy::expect_used)]
#[tauri::command]
pub async fn undock_camera_now(state: tauri::State<'_, BackendState>) -> Result<(), String> {
    platform::clear_host_dock_lock();
    {
        let mut g = state.inner.lock().await;
        g.settings.camera_window_mode = WindowMode::Normal;
        g.save_config_quiet();
    }
    state.scrcpy_mgr.undock().await;
    Ok(())
}

#[allow(clippy::unwrap_used, clippy::expect_used)]
#[tauri::command]
pub async fn focus_camera_window(state: tauri::State<'_, BackendState>) -> Result<(), String> {
    state.scrcpy_mgr.focus_camera().await;
    Ok(())
}

#[allow(clippy::unwrap_used, clippy::expect_used)]
#[tauri::command]
pub async fn get_phone_health(
    app: AppHandle,
    state: tauri::State<'_, BackendState>,
) -> Result<Option<PhoneHealth>, String> {
    let (adb, serial) = {
        let g = state.inner.lock().await;
        (g.binaries.adb_path.clone(), g.detected_serial.clone())
    };
    if adb.trim().is_empty() || serial.trim().is_empty() {
        return Ok(None);
    }
    let health = process_controller::query_phone_health(&adb, &serial).await;
    if health.battery_pct.is_some() || health.temp_c.is_some() {
        let mut g = state.inner.lock().await;
        g.phone_health = Some(health.clone());
        let _ = app.emit("studio://phone-health", &Some(health.clone()));
        Ok(Some(health))
    } else {
        Ok(None)
    }
}
