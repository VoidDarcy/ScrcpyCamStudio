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
pub fn win_start_drag(window: tauri::Window) -> Result<(), String> {
    window.start_dragging().map_err(|e| e.to_string())
}

#[allow(clippy::unwrap_used, clippy::expect_used)]
#[tauri::command]
pub fn win_minimize(window: tauri::Window) -> Result<(), String> {
    window.minimize().map_err(|e| e.to_string())
}

#[allow(clippy::unwrap_used, clippy::expect_used)]
#[tauri::command]
pub fn win_toggle_maximize(window: tauri::Window) -> Result<bool, String> {
    let maximized = window.is_maximized().unwrap_or(false);
    if maximized {
        window.unmaximize().map_err(|e| e.to_string())?;
    } else {
        window.maximize().map_err(|e| e.to_string())?;
    }
    let next = window.is_maximized().unwrap_or(!maximized);
    let fullscreen = window.is_fullscreen().unwrap_or(false);
    let _ = window.emit(
        "studio://window-state",
        WindowStatePayload {
            maximized: next,
            fullscreen,
        },
    );
    Ok(next)
}

#[allow(clippy::unwrap_used, clippy::expect_used)]
#[tauri::command]
pub fn win_toggle_fullscreen(window: tauri::Window) -> Result<bool, String> {
    let fullscreen = window.is_fullscreen().unwrap_or(false);
    let next = !fullscreen;
    window.set_fullscreen(next).map_err(|e| e.to_string())?;
    let maximized = window.is_maximized().unwrap_or(false);
    let actual = window.is_fullscreen().unwrap_or(next);
    let _ = window.emit(
        "studio://window-state",
        WindowStatePayload {
            maximized,
            fullscreen: actual,
        },
    );
    Ok(actual)
}

#[allow(clippy::unwrap_used, clippy::expect_used)]
#[tauri::command]
pub fn win_close(window: tauri::Window) -> Result<(), String> {
    window.close().map_err(|e| e.to_string())
}

#[allow(clippy::unwrap_used, clippy::expect_used)]
#[tauri::command]
pub async fn tour_signal(
    app: AppHandle,
    state: tauri::State<'_, BackendState>,
    stage_name: String,
    done: bool,
) -> Result<(), String> {
    let tour_dir = { state.inner.lock().await.tour_dir.clone() };
    if let Some(dir) = tour_dir {
        let _ = std::fs::create_dir_all(&dir);
        if done {
            let _ = std::fs::write(dir.join("tour_complete.txt"), "ok\n");
            let app_exit = app.clone();
            tauri::async_runtime::spawn(async move {
                tokio::time::sleep(Duration::from_millis(80)).await;
                app_exit.exit(0);
            });
        } else {
            let _ = std::fs::write(dir.join(format!("{stage_name}.ready")), "ready\n");
        }
    }
    Ok(())
}
