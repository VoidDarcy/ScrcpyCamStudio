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
pub async fn obs_connect(
    app: AppHandle,
    state: tauri::State<'_, BackendState>,
) -> Result<Vec<String>, String> {
    let (_ok, sources) = connect_and_sync_obs(&app, state.inner()).await;
    Ok(sources)
}

#[allow(clippy::unwrap_used, clippy::expect_used)]
#[tauri::command]
pub async fn obs_refresh_sources(
    state: tauri::State<'_, BackendState>,
) -> Result<Vec<String>, String> {
    if !state.obs_ws.is_connected() {
        let _ = connect_obs_client(state.inner()).await;
    }
    let list = state.obs_ws.get_video_input_names().await;
    let mut g = state.inner.lock().await;
    if !list.is_empty() {
        g.obs_sources = list;
    }
    Ok(g.obs_sources.clone())
}

#[allow(clippy::unwrap_used, clippy::expect_used)]
#[tauri::command]
pub async fn obs_select_source(
    state: tauri::State<'_, BackendState>,
    source_name: String,
) -> Result<(i32, i32), String> {
    {
        let mut g = state.inner.lock().await;
        g.settings.obs_target_source = source_name.clone();
        g.save_config_quiet();
    }
    let dims = if state.obs_ws.is_connected() && !source_name.trim().is_empty() {
        state.obs_ws.get_source_dimensions(&source_name).await
    } else {
        let g = state.inner.lock().await;
        (g.obs_source_w, g.obs_source_h)
    };
    let mut g = state.inner.lock().await;
    g.obs_source_w = dims.0;
    g.obs_source_h = dims.1;
    Ok(dims)
}

#[allow(clippy::unwrap_used, clippy::expect_used)]
#[tauri::command]
pub async fn obs_apply_aspect_crop(
    state: tauri::State<'_, BackendState>,
    aspect_ratio: f64,
) -> Result<StudioSettings, String> {
    let target = { state.inner.lock().await.settings.obs_target_source.clone() };
    let (sw, sh) = if state.obs_ws.is_connected() && !target.trim().is_empty() {
        state.obs_ws.get_source_dimensions(&target).await
    } else {
        let g = state.inner.lock().await;
        (g.obs_source_w, g.obs_source_h)
    };
    let extra = if aspect_ratio > 0.05 {
        ObsCropMath::compute_centered_aspect_extra_crop(sw, sh, aspect_ratio)
    } else {
        crate::obs_ws::CropResult::default()
    };
    let updated = {
        let mut g = state.inner.lock().await;
        g.obs_source_w = sw;
        g.obs_source_h = sh;
        g.settings.live_crop_left = extra.left;
        g.settings.live_crop_right = extra.right;
        g.settings.live_crop_top = extra.top;
        g.settings.live_crop_bottom = extra.bottom;
        g.save_config_quiet();
        g.settings.clone()
    };
    if state.obs_ws.is_connected() {
        let crop = ObsCropMath::compute_crop(
            sw,
            sh,
            updated.live_zoom,
            updated.live_pan_x,
            updated.live_pan_y,
            updated.live_crop_left,
            updated.live_crop_right,
            updated.live_crop_top,
            updated.live_crop_bottom,
        );
        let enabled = crop.left > 0 || crop.right > 0 || crop.top > 0 || crop.bottom > 0;
        let _ = state
            .obs_ws
            .ensure_and_set_filter(
                &updated.obs_target_source,
                "ScrcpyStudio Crop",
                "crop_filter",
                json!({
                    "left": crop.left,
                    "right": crop.right,
                    "top": crop.top,
                    "bottom": crop.bottom,
                }),
                enabled,
            )
            .await;
    }
    Ok(updated)
}

#[allow(clippy::unwrap_used, clippy::expect_used)]
#[tauri::command]
pub async fn obs_apply_framing(
    state: tauri::State<'_, BackendState>,
    settings: StudioSettings,
) -> Result<(), String> {
    let (sw, sh) = {
        let mut g = state.inner.lock().await;
        g.settings = settings.clone();
        (g.obs_source_w, g.obs_source_h)
    };
    if !state.obs_ws.is_connected() {
        return Ok(());
    }
    let crop = ObsCropMath::compute_crop(
        sw,
        sh,
        settings.live_zoom,
        settings.live_pan_x,
        settings.live_pan_y,
        settings.live_crop_left,
        settings.live_crop_right,
        settings.live_crop_top,
        settings.live_crop_bottom,
    );
    let enabled = crop.left > 0 || crop.right > 0 || crop.top > 0 || crop.bottom > 0;
    let _ = state
        .obs_ws
        .ensure_and_set_filter(
            &settings.obs_target_source,
            "ScrcpyStudio Crop",
            "crop_filter",
            json!({
                "left": crop.left,
                "right": crop.right,
                "top": crop.top,
                "bottom": crop.bottom,
            }),
            enabled,
        )
        .await;
    Ok(())
}

#[allow(clippy::unwrap_used, clippy::expect_used)]
#[tauri::command]
pub async fn obs_apply_color(
    state: tauri::State<'_, BackendState>,
    settings: StudioSettings,
) -> Result<(), String> {
    {
        let mut g = state.inner.lock().await;
        g.settings = settings.clone();
    }
    if !state.obs_ws.is_connected() {
        return Ok(());
    }
    let b = settings.obs_color_brightness;
    let c = settings.obs_color_contrast;
    let s = settings.obs_color_saturation;
    let enabled = b.abs() > 0.005 || c.abs() > 0.005 || s.abs() > 0.005;
    let _ = state
        .obs_ws
        .ensure_and_set_filter(
            &settings.obs_target_source,
            "ScrcpyStudio Color",
            "color_filter",
            json!({
                "brightness": b,
                "contrast": c,
                "saturation": s,
            }),
            enabled,
        )
        .await;
    Ok(())
}

#[allow(clippy::unwrap_used, clippy::expect_used)]
#[tauri::command]
pub async fn obs_get_output_status(
    state: tauri::State<'_, BackendState>,
) -> Result<ObsOutputStatusPayload, String> {
    if !state.obs_ws.is_connected() {
        return Ok(ObsOutputStatusPayload {
            virtual_cam: false,
            recording: false,
        });
    }
    let virtual_cam = state.obs_ws.get_virtual_cam_active().await.unwrap_or(false);
    let recording = state.obs_ws.get_record_active().await.unwrap_or(false);
    Ok(ObsOutputStatusPayload {
        virtual_cam,
        recording,
    })
}

#[allow(clippy::unwrap_used, clippy::expect_used)]
#[tauri::command]
pub async fn obs_toggle_virtual_cam(state: tauri::State<'_, BackendState>) -> Result<bool, String> {
    if !state.obs_ws.is_connected() {
        return Err("OBS WebSocket is not connected.".to_string());
    }
    state.obs_ws.toggle_virtual_cam().await
}

#[allow(clippy::unwrap_used, clippy::expect_used)]
#[tauri::command]
pub async fn obs_toggle_record(state: tauri::State<'_, BackendState>) -> Result<bool, String> {
    if !state.obs_ws.is_connected() {
        return Err("OBS WebSocket is not connected.".to_string());
    }
    state.obs_ws.toggle_record().await
}

#[allow(clippy::unwrap_used, clippy::expect_used)]
#[tauri::command]
pub async fn obs_get_scenes(
    state: tauri::State<'_, BackendState>,
) -> Result<ObsScenesPayload, String> {
    if !state.obs_ws.is_connected() {
        return Ok(ObsScenesPayload {
            current_scene: String::new(),
            scenes: Vec::new(),
        });
    }
    let (current_scene, scenes) = state.obs_ws.get_scene_list().await?;
    Ok(ObsScenesPayload {
        current_scene,
        scenes,
    })
}

#[allow(clippy::unwrap_used, clippy::expect_used)]
#[tauri::command]
pub async fn obs_set_current_scene(
    state: tauri::State<'_, BackendState>,
    scene_name: String,
) -> Result<(), String> {
    if !state.obs_ws.is_connected() {
        return Err("OBS WebSocket is not connected.".to_string());
    }
    state.obs_ws.set_current_program_scene(&scene_name).await
}

#[allow(clippy::unwrap_used, clippy::expect_used)]
#[tauri::command]
pub async fn obs_add_camera_source(
    app: AppHandle,
    state: tauri::State<'_, BackendState>,
    source_name: Option<String>,
    scene_name: Option<String>,
) -> Result<String, String> {
    if !state.obs_ws.is_connected() {
        return Err("OBS WebSocket is not connected.".to_string());
    }
    let (window_title, fallback_name) = {
        let g = state.inner.lock().await;
        let t = if g.settings.window_title.trim().is_empty() {
            "ScrcpyCam-OBS".to_string()
        } else {
            g.settings.window_title.clone()
        };
        let n = source_name
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "Scrcpy Cam".to_string());
        (t, n)
    };
    let created = state
        .obs_ws
        .create_camera_window_capture_source(&fallback_name, &window_title, scene_name.as_deref())
        .await?;
    let sources = state.obs_ws.get_video_input_names().await;
    let (sw, sh) = state.obs_ws.get_source_dimensions(&created).await;
    {
        let mut g = state.inner.lock().await;
        g.settings.obs_target_source = created.clone();
        if !sources.is_empty() {
            g.obs_sources = sources.clone();
        }
        g.obs_source_w = sw;
        g.obs_source_h = sh;
        g.save_config_quiet();
        let entry = g.push_log(
            "success",
            format!("Added OBS Window Capture source: {created} (WGC)"),
        );
        let _ = app.emit("studio://log", &entry);
        let _ = app.emit("studio://obs-sources", &g.obs_sources);
        let _ = app.emit("studio://settings-sync", &g.settings);
    }
    Ok(created)
}
