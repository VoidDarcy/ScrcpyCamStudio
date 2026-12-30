pub mod commands;
pub mod helpers;
pub mod hotkeys;
pub mod state;
pub mod tray;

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
use helpers::*;
#[allow(unused_imports)]
use serde::{Deserialize, Serialize};
#[allow(unused_imports)]
use serde_json::json;
pub use state::*;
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

pub fn run(tour_dir: Option<PathBuf>) -> Result<(), String> {
    if let Some(ref dir) = tour_dir {
        let _ = std::fs::create_dir_all(dir);
    }
    let is_tour_mode = tour_dir.is_some();
    let (sess_tx, mut sess_rx) = mpsc::unbounded_channel::<SessionEvent>();
    let (photo_tx, mut photo_rx) = mpsc::unbounded_channel::<PhotoStreamEvent>();
    let (mirror_tx, mut mirror_rx) = mpsc::unbounded_channel::<WindowMirrorEvent>();
    let (obs_tx, mut obs_rx) = mpsc::unbounded_channel::<ObsEvent>();
    let (dl_tx, mut dl_rx) = mpsc::unbounded_channel::<DownloadProgress>();

    let scrcpy_mgr = ScrcpyManager::new(sess_tx);
    let photo_stream_mgr = PhotoStreamManager::new(photo_tx);
    let window_mirror_mgr = WindowMirrorManager::new(mirror_tx);
    let obs_ws = ObsWsClient::new(obs_tx);
    let dock_notify = Arc::new(Notify::new());
    let initial_state = InnerState::new(tour_dir);
    let use_custom_icon = initial_state.config.use_preview_as_app_icon;
    let initial_hotkeys = initial_state.config.hotkeys.clone();
    let initial_minimize_to_tray = initial_state.config.minimize_to_tray_on_close;
    let inner = Arc::new(Mutex::new(initial_state));
    let backend = BackendState {
        inner,
        scrcpy_mgr,
        photo_stream_mgr,
        window_mirror_mgr,
        obs_ws,
        dl_tx,
        dock_notify,
        minimize_to_tray_on_close: Arc::new(std::sync::atomic::AtomicBool::new(
            initial_minimize_to_tray,
        )),
        tray_force_quit: Arc::new(std::sync::atomic::AtomicBool::new(false)),
        closing_in_progress: Arc::new(std::sync::atomic::AtomicBool::new(false)),
        global_shortcuts_ready: Arc::new(std::sync::atomic::AtomicBool::new(false)),
        is_tour_mode,
        dock_sync_scheduled: Arc::new(std::sync::atomic::AtomicBool::new(false)),
        dock_sync_gen: Arc::new(std::sync::atomic::AtomicU64::new(0)),
    };

    let backend_setup = backend.clone();
    tauri::Builder::default()
        .manage(backend.clone())
        .setup(move |app| {
            let handle = app.handle().clone();
            if !is_tour_mode {
                if let Err(err) = tray::init_tray(app) {
                    let st_tray = backend_setup.clone();
                    let h_tray = handle.clone();
                    tauri::async_runtime::spawn(async move {
                        let entry = st_tray
                            .inner
                            .lock()
                            .await
                            .push_log("warn", format!("System tray disabled: {err}"));
                        let _ = h_tray.emit("studio://log", &entry);
                    });
                }
                match app
                    .handle()
                    .plugin(tauri_plugin_global_shortcut::Builder::new().build())
                {
                    Ok(()) => {
                        backend_setup
                            .global_shortcuts_ready
                            .store(true, std::sync::atomic::Ordering::Release);
                        let hk_warnings = hotkeys::register_all_hotkeys(&handle, &initial_hotkeys);
                        if !hk_warnings.is_empty() {
                            let st_hk = backend_setup.clone();
                            let h_hk = handle.clone();
                            tauri::async_runtime::spawn(async move {
                                let entry = st_hk.inner.lock().await.push_log(
                                    "warn",
                                    format!("Global hotkey collision: {}", hk_warnings.join("; ")),
                                );
                                let _ = h_hk.emit("studio://log", &entry);
                            });
                        }
                    }
                    Err(err) => {
                        let st_hk = backend_setup.clone();
                        let h_hk = handle.clone();
                        tauri::async_runtime::spawn(async move {
                            let entry = st_hk.inner.lock().await.push_log(
                                "warn",
                                format!("Global shortcuts plugin unavailable: {err}"),
                            );
                            let _ = h_hk.emit("studio://log", &entry);
                        });
                    }
                }
            }
            let host_hwnd = host_hwnd_from_app(&handle);
            if host_hwnd != 0 {
                platform::apply_oled_black_titlebar(host_hwnd);
                platform::install_host_dock_hook(host_hwnd);
                if is_tour_mode {
                    platform::send_window_to_background_no_activate(host_hwnd);
                }
            }
            if !is_tour_mode && use_custom_icon {
                let h_icon = handle.clone();
                tauri::async_runtime::spawn(async move {
                    let decoded = tokio::task::spawn_blocking(move || {
                        let icon_png = storage::custom_app_icon_png_file();
                        if !icon_png.exists() {
                            return None;
                        }
                        let bytes = std::fs::read(&icon_png).ok()?;
                        storage::decode_png_rgba(&bytes).ok()
                    })
                    .await
                    .ok()
                    .flatten();
                    if let Some((rgba, w, h)) = decoded {
                        if let Some(win) = h_icon.get_webview_window("main") {
                            let _ = win.set_icon(tauri::image::Image::new_owned(rgba, w, h));
                        }
                    }
                });
            }
            let st_sess = backend_setup.clone();
            let h_sess = handle.clone();
            tauri::async_runtime::spawn(async move {
                while let Some(ev) = sess_rx.recv().await {
                    match ev {
                        SessionEvent::Log { level, message } => {
                            let entry = st_sess.inner.lock().await.push_log(&level, message);
                            let _ = h_sess.emit("studio://log", &entry);
                        }
                        SessionEvent::StateChanged {
                            running,
                            recording,
                            launched_without_obs,
                            status_text: _,
                        } => {
                            let (payload, should_reconnect) = {
                                let mut g = st_sess.inner.lock().await;
                                let was_running = g.is_running;
                                g.is_running = running;
                                g.is_recording = recording;
                                g.launched_without_obs =
                                    if running { launched_without_obs } else { false };
                                if running && g.session_started_at.is_none() {
                                    g.session_started_at = Some(Instant::now());
                                } else if !running {
                                    g.session_started_at = None;
                                    g.live_applied_settings = None;
                                    g.has_pending_heavy_changes = false;
                                }
                                g.session_status_text = if running {
                                    if recording {
                                        "Recording".to_string()
                                    } else if g.launched_without_obs
                                        && g.settings.camera_mode == CameraMode::Photo
                                    {
                                        "Photo Ready".to_string()
                                    } else {
                                        "Live".to_string()
                                    }
                                } else {
                                    "Ready".to_string()
                                };
                                let reconnect = was_running
                                    && !running
                                    && !g.user_requested_stop
                                    && g.last_session_intent.is_some();
                                (
                                    SessionStatePayload {
                                        is_running: g.is_running,
                                        is_recording: g.is_recording,
                                        launched_without_obs: g.launched_without_obs,
                                        status_text: g.session_status_text.clone(),
                                        has_pending_heavy_changes: g.has_pending_heavy_changes,
                                    },
                                    reconnect,
                                )
                            };
                            if !running {
                                st_sess.window_mirror_mgr.stop().await;
                            }
                            let _ = h_sess.emit("studio://session", &payload);
                            if should_reconnect {
                                spawn_reconnect_supervisor(
                                    h_sess.clone(),
                                    st_sess.clone(),
                                    "Camera session ended unexpectedly".to_string(),
                                );
                            }
                        }
                        SessionEvent::CameraWindowDetected(Some(info)) => {
                            sync_dock_now(&h_sess, &st_sess).await;
                            st_sess.dock_notify.notify_one();
                            let h_hwnd = host_hwnd_from_app(&h_sess);
                            let _ = st_sess.window_mirror_mgr.start(info.handle, h_hwnd).await;
                            let want_obs_sync = {
                                let g = st_sess.inner.lock().await;
                                !g.launched_without_obs || g.obs_connected
                            };
                            if want_obs_sync {
                                spawn_obs_autoconnect_retry(h_sess.clone(), st_sess.clone());
                            }
                        }
                        SessionEvent::CameraWindowDetected(None) => {
                            platform::clear_host_dock_lock();
                            st_sess.window_mirror_mgr.stop().await;
                        }
                        SessionEvent::RecordingFinished(_) => {
                            let dir = st_sess.inner.lock().await.effective_record_dir();
                            let list =
                                tokio::task::spawn_blocking(move || storage::list_recordings(&dir))
                                    .await
                                    .unwrap_or_default();
                            st_sess.inner.lock().await.recordings = list.clone();
                            let _ = h_sess.emit("studio://recordings", &list);
                        }
                    }
                }
            });

            let st_photo = backend_setup.clone();
            let h_photo = handle.clone();
            tauri::async_runtime::spawn(async move {
                while let Some(ev) = photo_rx.recv().await {
                    match ev {
                        PhotoStreamEvent::Log { level, message } => {
                            let entry = st_photo.inner.lock().await.push_log(&level, message);
                            let _ = h_photo.emit("studio://log", &entry);
                        }
                        PhotoStreamEvent::StateChanged { running, ws_url } => {
                            let (sess_payload, should_reconnect) = {
                                let mut g = st_photo.inner.lock().await;
                                let was_running = g.is_running;
                                g.is_running = running;
                                g.is_recording = false;
                                g.launched_without_obs = running;
                                g.photo_stream_ws_url = if running {
                                    ws_url.clone()
                                } else {
                                    String::new()
                                };
                                if running && g.session_started_at.is_none() {
                                    g.session_started_at = Some(Instant::now());
                                } else if !running {
                                    g.session_started_at = None;
                                    g.live_applied_settings = None;
                                    g.has_pending_heavy_changes = false;
                                }
                                g.session_status_text = if running {
                                    if g.settings.camera_mode == CameraMode::Photo {
                                        "Photo Live".to_string()
                                    } else {
                                        "Live".to_string()
                                    }
                                } else {
                                    "Ready".to_string()
                                };
                                let reconnect = was_running
                                    && !running
                                    && !g.user_requested_stop
                                    && g.last_session_intent.is_some();
                                (
                                    SessionStatePayload {
                                        is_running: g.is_running,
                                        is_recording: false,
                                        launched_without_obs: g.launched_without_obs,
                                        status_text: g.session_status_text.clone(),
                                        has_pending_heavy_changes: g.has_pending_heavy_changes,
                                    },
                                    reconnect,
                                )
                            };
                            let _ = h_photo.emit(
                                "studio://photo-stream",
                                &PhotoStreamPayload {
                                    active: running,
                                    ws_url,
                                },
                            );
                            let _ = h_photo.emit("studio://session", &sess_payload);
                            if should_reconnect {
                                spawn_reconnect_supervisor(
                                    h_photo.clone(),
                                    st_photo.clone(),
                                    "Direct camera stream dropped".to_string(),
                                );
                            }
                        }
                    }
                }
            });

            let st_mirror = backend_setup.clone();
            let h_mirror = handle.clone();
            tauri::async_runtime::spawn(async move {
                while let Some(ev) = mirror_rx.recv().await {
                    match ev {
                        WindowMirrorEvent::StateChanged { active, ws_url } => {
                            {
                                let mut g = st_mirror.inner.lock().await;
                                g.mirror_stream_ws_url = if active {
                                    ws_url.clone()
                                } else {
                                    String::new()
                                };
                            }
                            let _ = h_mirror.emit(
                                "studio://mirror-stream",
                                &PhotoStreamPayload { active, ws_url },
                            );
                        }
                    }
                }
            });

            let st_obs = backend_setup.clone();
            let h_obs = handle.clone();
            tauri::async_runtime::spawn(async move {
                while let Some(ev) = obs_rx.recv().await {
                    match ev {
                        ObsEvent::Log(line) => {
                            let entry = st_obs.inner.lock().await.push_log("info", line);
                            let _ = h_obs.emit("studio://log", &entry);
                        }
                        ObsEvent::ConnectionChanged { connected, label } => {
                            let (bin_p, obs_p) = {
                                let mut g = st_obs.inner.lock().await;
                                g.obs_connected = connected;
                                g.obs_status_label = label.clone();
                                (
                                    BinariesPayload {
                                        binaries: g.binaries.clone(),
                                        tools_status_label: g.tools_status_label(),
                                    },
                                    ObsStatePayload { connected, label },
                                )
                            };
                            let _ = h_obs.emit("studio://obs", &obs_p);
                            let _ = h_obs.emit("studio://binaries", &bin_p);
                        }
                        ObsEvent::RawEvent { event_type, data } => {
                            let _ = h_obs.emit(
                                "studio://obs-event",
                                json!({ "event_type": event_type, "data": data }),
                            );
                        }
                    }
                }
            });

            let h_dl = handle.clone();
            tauri::async_runtime::spawn(async move {
                while let Some(prog) = dl_rx.recv().await {
                    let _ = h_dl.emit("studio://download", &prog);
                }
            });

            // Notification-gated dock drift guard (0 idle wakeups when undocked)
            let st_dock = backend_setup.clone();
            let h_dock = handle.clone();
            tauri::async_runtime::spawn(async move {
                loop {
                    st_dock.dock_notify.notified().await;
                    loop {
                        if st_dock.scrcpy_mgr.docked_hwnd_and_geom().await.is_none() {
                            break;
                        }
                        sync_dock_now(&h_dock, &st_dock).await;
                        tokio::time::sleep(Duration::from_millis(200)).await;
                    }
                }
            });

            let st_boot = backend_setup.clone();
            let h_boot = handle.clone();
            tauri::async_runtime::spawn(async move {
                // Sweep any leftover update installers/helpers/temp fragments so old files never pile up
                if !is_tour_mode {
                    tauri::async_runtime::spawn(async move {
                        tokio::time::sleep(Duration::from_millis(650)).await;
                        let _ = tokio::task::spawn_blocking(
                            app_updater::cleanup_stale_updates_with_retries,
                        )
                        .await;
                    });
                }

                // Load recordings & photos off-thread immediately after first paint
                let st_media = st_boot.clone();
                let h_media = h_boot.clone();
                tauri::async_runtime::spawn(async move {
                    let rec_dir = { st_media.inner.lock().await.effective_record_dir() };
                    let (recs, phs) = tokio::task::spawn_blocking(move || {
                        (
                            storage::list_recordings(&rec_dir),
                            storage::list_photos(&storage::default_photos_dir()),
                        )
                    })
                    .await
                    .unwrap_or_default();
                    {
                        let mut g = st_media.inner.lock().await;
                        g.recordings = recs.clone();
                        g.photos = phs.clone();
                    }
                    let _ = h_media.emit("studio://recordings", &recs);
                    let _ = h_media.emit("studio://photos", &phs);
                });

                // Silently connect to OBS WebSocket on startup if OBS Studio is already running
                if !is_tour_mode {
                    let st_obs_boot = st_boot.clone();
                    let h_obs_boot = h_boot.clone();
                    tauri::async_runtime::spawn(async move {
                        let _ = connect_and_sync_obs(&h_obs_boot, &st_obs_boot).await;
                    });
                }

                // Load optional legacy mascot off-thread after first paint
                let st_mascot = st_boot.clone();
                let h_mascot = h_boot.clone();
                tauri::async_runtime::spawn(async move {
                    let legacy_url = tokio::task::spawn_blocking(load_custom_mascot_data_url)
                        .await
                        .ok()
                        .flatten();
                    if let Some(url) = legacy_url {
                        let preview_payload = {
                            let mut g = st_mascot.inner.lock().await;
                            g.custom_mascot_data_url = Some(url);
                            if g.config.custom_preview_svg_path.trim().is_empty() {
                                Some(build_preview_customization(
                                    &g.config,
                                    g.custom_mascot_data_url.as_deref(),
                                ))
                            } else {
                                None
                            }
                        };
                        if let Some(payload) = preview_payload {
                            let _ = h_mascot.emit("studio://preview-customization", &payload);
                        }
                    }
                });

                let cfg = { st_boot.inner.lock().await.config.clone() };
                let bins = binary_finder::detect_all(&cfg).await;
                let bin_payload = {
                    let mut g = st_boot.inner.lock().await;
                    g.binaries = bins.clone();
                    let mut dirty = false;
                    if g.config.scrcpy_path.trim().is_empty() && !bins.scrcpy_path.is_empty() {
                        g.config.scrcpy_path = bins.scrcpy_path.clone();
                        dirty = true;
                    }
                    if g.config.adb_path.trim().is_empty() && !bins.adb_path.is_empty() {
                        g.config.adb_path = bins.adb_path.clone();
                        dirty = true;
                    }
                    if g.config.obs_path.trim().is_empty() && !bins.obs_path.is_empty() {
                        g.config.obs_path = bins.obs_path.clone();
                        dirty = true;
                    }
                    if g.config.ffmpeg_path.trim().is_empty() && !bins.ffmpeg_path.is_empty() {
                        g.config.ffmpeg_path = bins.ffmpeg_path.clone();
                        dirty = true;
                    }
                    if dirty {
                        g.save_config_quiet();
                    }
                    BinariesPayload {
                        binaries: bins.clone(),
                        tools_status_label: g.tools_status_label(),
                    }
                };
                let _ = h_boot.emit("studio://binaries", &bin_payload);

                if !bins.adb_path.trim().is_empty() {
                    let devs = process_controller::scan_adb_devices(&bins.adb_path)
                        .await
                        .unwrap_or_default();
                    apply_devices_update(&h_boot, &st_boot, devs, true).await;
                }

                if !is_tour_mode {
                    let st_health = st_boot.clone();
                    let h_health = h_boot.clone();
                    tauri::async_runtime::spawn(async move {
                        loop {
                            tokio::time::sleep(Duration::from_secs(15)).await;
                            let (adb, serial) = {
                                let g = st_health.inner.lock().await;
                                (g.binaries.adb_path.clone(), g.detected_serial.clone())
                            };
                            if adb.trim().is_empty() || serial.trim().is_empty() {
                                continue;
                            }
                            let health =
                                process_controller::query_phone_health(&adb, &serial).await;
                            if health.battery_pct.is_some() || health.temp_c.is_some() {
                                let mut g = st_health.inner.lock().await;
                                if g.detected_serial == serial {
                                    g.phone_health = Some(health.clone());
                                    let _ = h_health.emit("studio://phone-health", &Some(health));
                                }
                            }
                        }
                    });
                }

                let mut backoff_secs: u64 = 2;
                loop {
                    let adb = { st_boot.inner.lock().await.binaries.adb_path.clone() };
                    if adb.trim().is_empty() {
                        tokio::time::sleep(Duration::from_secs(5)).await;
                        continue;
                    }
                    let h_ev = h_boot.clone();
                    let st_ev = st_boot.clone();
                    let res = process_controller::track_adb_devices_once(&adb, |devs| {
                        backoff_secs = 2;
                        let h_inner = h_ev.clone();
                        let st_inner = st_ev.clone();
                        async move {
                            let running = st_inner.inner.lock().await.is_running;
                            if !running {
                                apply_devices_update(&h_inner, &st_inner, devs, true).await;
                            }
                        }
                    })
                    .await;
                    let _ = res;
                    tokio::time::sleep(Duration::from_secs(backoff_secs)).await;
                    backoff_secs = match backoff_secs {
                        0..=2 => 4,
                        3..=4 => 8,
                        5..=8 => 15,
                        _ => 30,
                    };
                }
            });

            Ok(())
        })
        .on_window_event(move |window, event| match event {
            WindowEvent::Resized(_) => {
                let h = window.app_handle();
                let st = window.state::<BackendState>();
                let maximized = window.is_maximized().unwrap_or(false);
                let fullscreen = window.is_fullscreen().unwrap_or(false);
                let _ = h.emit(
                    "studio://window-state",
                    WindowStatePayload {
                        maximized,
                        fullscreen,
                    },
                );
                schedule_dock_sync(h, st.inner());
            }
            WindowEvent::Moved(_) | WindowEvent::Focused(true) => {
                let h = window.app_handle();
                let st = window.state::<BackendState>();
                schedule_dock_sync(h, st.inner());
            }
            WindowEvent::CloseRequested { api, .. } => {
                let h = window.app_handle().clone();
                let st = window.state::<BackendState>().inner().clone();
                let hide_to_tray = st
                    .minimize_to_tray_on_close
                    .load(std::sync::atomic::Ordering::Acquire)
                    && !st
                        .tray_force_quit
                        .load(std::sync::atomic::Ordering::Acquire)
                    && !st.is_tour_mode;
                if hide_to_tray {
                    api.prevent_close();
                    let _ = window.hide();
                    return;
                }
                api.prevent_close();
                if st
                    .closing_in_progress
                    .swap(true, std::sync::atomic::Ordering::AcqRel)
                {
                    return;
                }
                platform::clear_host_dock_lock();
                tauri::async_runtime::spawn(async move {
                    let config_snap = {
                        let mut g = st.inner.lock().await;
                        g.user_requested_stop = true;
                        if let Some(flag) = g.reconnect_cancel.take() {
                            flag.store(true, std::sync::atomic::Ordering::SeqCst);
                        }
                        if let Some(flag) = g.export_cancel.take() {
                            flag.store(true, std::sync::atomic::Ordering::SeqCst);
                        }
                        if let Some(flag) = g.qr_cancel.take() {
                            flag.store(true, std::sync::atomic::Ordering::SeqCst);
                        }
                        if let Some(mut handle) = g.mdns_handle.take() {
                            handle.stop();
                        }
                        if let Some(mut qr) = g.active_qr.take() {
                            qr.zeroize();
                        }
                        g.take_config_snapshot()
                    };
                    if let Some((cfg, gen)) = config_snap {
                        let _ = tokio::task::spawn_blocking(move || {
                            persist_config_snapshot_blocking(cfg, gen, true);
                        })
                        .await;
                    }
                    st.window_mirror_mgr.stop().await;
                    st.photo_stream_mgr.stop().await;
                    st.scrcpy_mgr.stop().await;
                    st.obs_ws.disconnect().await;
                    h.exit(0);
                });
            }
            _ => {}
        })
        .invoke_handler(tauri::generate_handler![
            commands::session::bootstrap_state,
            commands::session::update_settings,
            commands::session::complete_setup,
            commands::session::skip_setup,
            commands::session::reopen_setup,
            commands::settings::apply_preset,
            commands::settings::save_custom_preset,
            commands::settings::delete_custom_preset,
            commands::settings::save_hotkeys,
            commands::settings::save_framing_shot,
            commands::settings::delete_framing_shot,
            commands::settings::get_windows_autostart,
            commands::settings::set_windows_autostart,
            commands::settings::set_minimize_to_tray,
            commands::settings::export_presets_and_looks,
            commands::settings::import_presets_and_looks,
            commands::session::scan_devices,
            commands::session::probe_phone_full,
            commands::session::start_session,
            commands::session::stop_session,
            commands::session::apply_live_changes,
            commands::session::revert_live_changes,
            commands::session::open_obs_now,
            commands::session::sync_stage_rect,
            commands::session::dock_camera_now,
            commands::session::undock_camera_now,
            commands::session::focus_camera_window,
            commands::obs::obs_connect,
            commands::obs::obs_refresh_sources,
            commands::obs::obs_select_source,
            commands::obs::obs_apply_aspect_crop,
            commands::obs::obs_apply_framing,
            commands::obs::obs_apply_color,
            commands::obs::obs_get_scenes,
            commands::obs::obs_set_current_scene,
            commands::obs::obs_add_camera_source,
            commands::color::obs_apply_pro_grade,
            commands::color::pick_lut_file,
            commands::color::get_custom_lut_texture,
            commands::color::export_cube_lut,
            commands::color::export_graded_recording,
            commands::color::cancel_graded_export,
            commands::settings::pick_preview_vector,
            commands::settings::upload_preview_vector_content,
            commands::settings::save_preview_customization,
            commands::settings::reset_preview_vector,
            commands::settings::apply_custom_app_icon,
            commands::media::list_recordings,
            commands::media::remux_recording,
            commands::media::open_path,
            commands::media::reveal_in_explorer,
            commands::media::open_record_dir,
            commands::media::delete_recording,
            commands::media::save_captured_photo_png,
            commands::media::save_captured_photo_raw,
            commands::media::capture_photo,
            commands::media::list_photos,
            commands::media::open_photos_dir,
            commands::media::delete_photo,
            commands::color::save_color_look,
            commands::color::delete_color_look,
            commands::settings::set_remember_per_device,
            commands::media::read_photo_data_url,
            commands::session::get_phone_health,
            commands::obs::obs_get_output_status,
            commands::obs::obs_toggle_virtual_cam,
            commands::obs::obs_toggle_record,
            commands::settings::check_app_update,
            commands::settings::install_app_update,
            commands::wireless::wireless_adb_pair,
            commands::wireless::wireless_adb_connect,
            commands::wireless::wireless_adb_disconnect,
            commands::wireless::wireless_adb_enable_usb_wifi,
            commands::wireless::wireless_mdns_start,
            commands::wireless::wireless_mdns_stop,
            commands::wireless::wireless_qr_start,
            commands::wireless::wireless_qr_cancel,
            commands::wireless::cancel_reconnect,
            commands::settings::pick_tool_path,
            commands::settings::pick_record_dir,
            commands::settings::auto_detect_tools,
            commands::settings::save_tool_paths,
            commands::settings::download_latest_scrcpy,
            commands::settings::install_shortcuts,
            commands::settings::export_bat_script,
            commands::settings::clear_logs,
            commands::window::win_start_drag,
            commands::window::win_minimize,
            commands::window::win_toggle_maximize,
            commands::window::win_toggle_fullscreen,
            commands::window::win_close,
            commands::window::tour_signal,
        ])
        .run(tauri::generate_context!())
        .map_err(|e| format!("Tauri application error: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn host_dock_lock_updates_and_clears_without_panics() {
        let geom = platform::DockedGeometry {
            native_client_aspect: 16.0 / 10.0,
            frame_overhead_w: 0,
            frame_overhead_h: 0,
        };
        platform::update_host_dock_lock(0, geom, Some((10, 20, 400, 250)), true);
        platform::clear_host_dock_lock();
    }
}
