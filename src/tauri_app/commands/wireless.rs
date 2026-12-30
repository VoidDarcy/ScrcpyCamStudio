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

#[allow(clippy::unwrap_used, clippy::expect_used)]
#[tauri::command]
pub async fn wireless_adb_pair(
    app: AppHandle,
    state: tauri::State<'_, BackendState>,
    host_port: String,
    code: String,
) -> Result<String, String> {
    let adb = { state.inner.lock().await.binaries.adb_path.clone() };
    let msg = wireless_adb::pair_device(&adb, &host_port, &code).await?;
    let mut g = state.inner.lock().await;
    let entry = g.push_log("success", msg.clone());
    let _ = app.emit("studio://log", &entry);
    Ok(msg)
}

#[allow(clippy::unwrap_used, clippy::expect_used)]
#[tauri::command]
pub async fn wireless_adb_connect(
    app: AppHandle,
    state: tauri::State<'_, BackendState>,
    host_port: String,
) -> Result<String, String> {
    let adb = { state.inner.lock().await.binaries.adb_path.clone() };
    let msg = wireless_adb::connect_device(&adb, &host_port).await?;
    let entry = {
        let mut g = state.inner.lock().await;
        g.push_log("success", msg.clone())
    };
    let _ = app.emit("studio://log", &entry);
    if let Ok(devs) = process_controller::scan_adb_devices(&adb).await {
        apply_devices_update(&app, state.inner(), devs, false).await;
    }
    Ok(msg)
}

#[allow(clippy::unwrap_used, clippy::expect_used)]
#[tauri::command]
pub async fn wireless_adb_disconnect(
    app: AppHandle,
    state: tauri::State<'_, BackendState>,
    host_port: String,
) -> Result<String, String> {
    let adb = { state.inner.lock().await.binaries.adb_path.clone() };
    let msg = wireless_adb::disconnect_device(&adb, &host_port).await?;
    let entry = {
        let mut g = state.inner.lock().await;
        g.push_log("info", msg.clone())
    };
    let _ = app.emit("studio://log", &entry);
    if let Ok(devs) = process_controller::scan_adb_devices(&adb).await {
        apply_devices_update(&app, state.inner(), devs, true).await;
    }
    Ok(msg)
}

#[allow(clippy::unwrap_used, clippy::expect_used)]
#[tauri::command]
pub async fn wireless_adb_enable_usb_wifi(
    app: AppHandle,
    state: tauri::State<'_, BackendState>,
) -> Result<String, String> {
    let (adb, serial) = {
        let g = state.inner.lock().await;
        (
            g.binaries.adb_path.clone(),
            effective_settings_for_device(&g.settings, &g.detected_serial).serial,
        )
    };
    let msg = wireless_adb::enable_usb_to_wifi(&adb, &serial).await?;
    let entry = {
        let mut g = state.inner.lock().await;
        g.push_log("success", msg.clone())
    };
    let _ = app.emit("studio://log", &entry);
    if let Ok(devs) = process_controller::scan_adb_devices(&adb).await {
        apply_devices_update(&app, state.inner(), devs, false).await;
    }
    Ok(msg)
}

#[derive(Debug, Clone, Serialize)]
pub struct QrPairingPublicPayload {
    pub service_name: String,
    pub svg: String,
    pub expires_in_sec: u64,
}

#[allow(clippy::unwrap_used, clippy::expect_used)]
#[tauri::command]
pub async fn wireless_mdns_start(
    app: AppHandle,
    state: tauri::State<'_, BackendState>,
) -> Result<(), String> {
    let mut g = state.inner.lock().await;
    if g.mdns_handle.is_some() {
        return Ok(());
    }
    let h = app.clone();
    let handle = wireless_adb::start_mdns_browser(move |cand| {
        let _ = h.emit("studio://wifi-mdns-candidate", &cand);
    })?;
    g.mdns_handle = Some(handle);
    Ok(())
}

#[allow(clippy::unwrap_used, clippy::expect_used)]
#[tauri::command]
pub async fn wireless_mdns_stop(state: tauri::State<'_, BackendState>) -> Result<(), String> {
    let mut g = state.inner.lock().await;
    if let Some(mut handle) = g.mdns_handle.take() {
        handle.stop();
    }
    Ok(())
}

#[allow(clippy::unwrap_used, clippy::expect_used)]
#[tauri::command]
pub async fn wireless_qr_start(
    app: AppHandle,
    state: tauri::State<'_, BackendState>,
) -> Result<QrPairingPublicPayload, String> {
    let (adb_path, session, cancel_flag) = {
        let mut g = state.inner.lock().await;
        if let Some(old_cancel) = g.qr_cancel.take() {
            old_cancel.store(true, std::sync::atomic::Ordering::SeqCst);
        }
        if let Some(mut old_qr) = g.active_qr.take() {
            old_qr.zeroize();
        }
        let qr = wireless_adb::QrPairingSession::generate()?;
        let cancel = Arc::new(std::sync::atomic::AtomicBool::new(false));
        g.active_qr = Some(qr.clone());
        g.qr_cancel = Some(Arc::clone(&cancel));
        (g.binaries.adb_path.clone(), qr, cancel)
    };

    let public_payload = QrPairingPublicPayload {
        service_name: session.service_name.clone(),
        svg: session.svg.clone(),
        expires_in_sec: session.expires_in_sec,
    };

    let (tx, mut rx) = mpsc::unbounded_channel::<wireless_adb::WifiCandidate>();
    let svc_match = session.service_name.clone();
    let password = session.password.clone();
    let expires_in = Duration::from_secs(session.expires_in_sec);
    let mut browser = wireless_adb::start_mdns_browser(move |cand| {
        let _ = tx.send(cand);
    })?;

    let app_w = app.clone();
    let st_w = state.inner().clone();
    tauri::async_runtime::spawn(async move {
        let _ = app_w.emit(
            "studio://wifi-qr-status",
            json!({ "state": "waiting", "message": "Scan QR code in Android Wireless Debugging..." }),
        );
        let deadline = Instant::now() + expires_in;
        let mut paired_ip: Option<String> = None;
        let mut pair_attempted = false;

        loop {
            if cancel_flag.load(std::sync::atomic::Ordering::SeqCst) {
                let _ = app_w.emit(
                    "studio://wifi-qr-status",
                    json!({ "state": "canceled", "message": "QR pairing canceled." }),
                );
                break;
            }
            if Instant::now() >= deadline {
                let _ = app_w.emit(
                    "studio://wifi-qr-status",
                    json!({ "state": "expired", "message": "QR code expired. Generate a new code to try again." }),
                );
                break;
            }

            match tokio::time::timeout(Duration::from_millis(300), rx.recv()).await {
                Ok(Some(cand)) => {
                    if !pair_attempted
                        && cand.kind == "pairing"
                        && cand.instance_name.contains(&svc_match)
                    {
                        pair_attempted = true;
                        let _ = app_w.emit(
                            "studio://wifi-qr-status",
                            json!({ "state": "pairing", "message": format!("Pairing with {}...", cand.host_port) }),
                        );
                        match wireless_adb::pair_device_qr(&adb_path, &cand.host_port, &password)
                            .await
                        {
                            Ok(_) => {
                                paired_ip =
                                    wireless_adb::extract_host_from_host_port(&cand.host_port)
                                        .map(str::to_string);
                                let entry = st_w.inner.lock().await.push_log(
                                    "success",
                                    format!("QR paired with {}", cand.host_port),
                                );
                                let _ = app_w.emit("studio://log", &entry);
                                let _ = app_w.emit(
                                    "studio://wifi-qr-status",
                                    json!({ "state": "paired", "message": "Paired! Waiting for wireless connect service..." }),
                                );
                            }
                            Err(err) => {
                                pair_attempted = false;
                                let _ = app_w.emit(
                                    "studio://wifi-qr-status",
                                    json!({ "state": "error", "message": err }),
                                );
                            }
                        }
                    } else if let Some(ref ip) = paired_ip {
                        if cand.kind == "connect"
                            && wireless_adb::host_port_matches_host(&cand.host_port, ip)
                        {
                            match wireless_adb::connect_device(&adb_path, &cand.host_port).await {
                                Ok(msg) => {
                                    let entry = st_w.inner.lock().await.push_log("success", msg);
                                    let _ = app_w.emit("studio://log", &entry);
                                    if let Ok(devs) =
                                        process_controller::scan_adb_devices(&adb_path).await
                                    {
                                        apply_devices_update(&app_w, &st_w, devs, false).await;
                                    }
                                    let _ = app_w.emit(
                                        "studio://wifi-qr-status",
                                        json!({
                                            "state": "connected",
                                            "host_port": cand.host_port,
                                            "message": format!("Connected wirelessly to {}", cand.host_port),
                                        }),
                                    );
                                    break;
                                }
                                Err(err) => {
                                    let _ = app_w.emit(
                                        "studio://wifi-qr-status",
                                        json!({ "state": "error", "message": err }),
                                    );
                                }
                            }
                        }
                    }
                }
                Ok(None) => break,
                Err(_) => continue,
            }
        }

        browser.stop();
        let mut g = st_w.inner.lock().await;
        if g.qr_cancel
            .as_ref()
            .is_some_and(|cur| Arc::ptr_eq(cur, &cancel_flag))
        {
            if let Some(mut qr) = g.active_qr.take() {
                qr.zeroize();
            }
            g.qr_cancel = None;
        }
    });

    Ok(public_payload)
}

#[allow(clippy::unwrap_used, clippy::expect_used)]
#[tauri::command]
pub async fn wireless_qr_cancel(state: tauri::State<'_, BackendState>) -> Result<(), String> {
    let mut g = state.inner.lock().await;
    if let Some(flag) = g.qr_cancel.take() {
        flag.store(true, std::sync::atomic::Ordering::SeqCst);
    }
    if let Some(mut qr) = g.active_qr.take() {
        qr.zeroize();
    }
    Ok(())
}

#[allow(clippy::unwrap_used, clippy::expect_used)]
#[tauri::command]
pub async fn cancel_reconnect(
    app: AppHandle,
    state: tauri::State<'_, BackendState>,
) -> Result<(), String> {
    let mut g = state.inner.lock().await;
    g.user_requested_stop = true;
    g.last_session_intent = None;
    if let Some(flag) = g.reconnect_cancel.take() {
        flag.store(true, std::sync::atomic::Ordering::SeqCst);
    }
    drop(g);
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
    Ok(())
}
