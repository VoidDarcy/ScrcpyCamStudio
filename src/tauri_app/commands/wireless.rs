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
