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
pub async fn obs_apply_pro_grade(
    app: AppHandle,
    state: tauri::State<'_, BackendState>,
    settings: StudioSettings,
) -> Result<ProGradeSyncPayload, String> {
    let try_autoconnect = {
        let mut g = state.inner.lock().await;
        g.settings = settings.clone();
        if !state.obs_ws.is_connected() && g.tour_dir.is_none() {
            let due = g
                .last_obs_autoconnect_at
                .is_none_or(|t| t.elapsed() >= Duration::from_secs(4));
            if due {
                g.last_obs_autoconnect_at = Some(Instant::now());
                true
            } else {
                false
            }
        } else {
            false
        }
    };
    if try_autoconnect {
        let _ = connect_and_sync_obs(&app, state.inner()).await;
    }
    let latest_settings = { state.inner.lock().await.settings.clone() };
    let (active_lut_path, obs_synced) =
        sync_obs_pro_grade_inner(Some(&app), state.inner(), &latest_settings).await?;
    Ok(ProGradeSyncPayload {
        active_lut_path,
        obs_synced,
    })
}

#[allow(clippy::unwrap_used, clippy::expect_used)]
#[tauri::command]
pub async fn pick_lut_file(
    state: tauri::State<'_, BackendState>,
) -> Result<Option<PickedLutPayload>, String> {
    let picked = tokio::task::spawn_blocking(|| {
        rfd::FileDialog::new()
            .add_filter("3D LUT (.cube)", &["cube"])
            .pick_file()
    })
    .await
    .map_err(|e| format!("File dialog failed: {e}"))?;
    let Some(path) = picked else {
        return Ok(None);
    };
    let path_clone = path.clone();
    let lut = tokio::task::spawn_blocking(move || {
        let parsed = color_grade::load_cube_file(&path_clone)?;
        let b64 = color_grade::resample_lut_rgb33_base64(&parsed);
        Ok::<(CubeLut3D, String), crate::error::AppError>((parsed, b64))
    })
    .await
    .map_err(|e| format!("LUT parse worker failed: {e}"))?
    .map_err(|e| e.to_string())?;

    let path_str = path.to_string_lossy().into_owned();
    let name = if lut.0.title.trim().is_empty() {
        path.file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("Custom LUT")
            .to_string()
    } else {
        lut.0.title.clone()
    };
    let size = lut.0.size;
    let arc = Arc::new(lut.0);
    {
        let mut g = state.inner.lock().await;
        g.cached_custom_lut = Some((path_str.clone(), arc));
    }
    Ok(Some(PickedLutPayload {
        path: path_str,
        name,
        size,
        rgb33_b64: lut.1,
    }))
}

#[allow(clippy::unwrap_used, clippy::expect_used)]
#[tauri::command]
pub async fn get_custom_lut_texture(
    state: tauri::State<'_, BackendState>,
    path: String,
) -> Result<Option<String>, String> {
    let Some(lut) = load_or_cached_custom_lut(state.inner(), &path).await else {
        return Ok(None);
    };
    let b64 = tokio::task::spawn_blocking(move || color_grade::resample_lut_rgb33_base64(&lut))
        .await
        .map_err(|e| format!("LUT resample worker failed: {e}"))?;
    Ok(Some(b64))
}

#[allow(clippy::unwrap_used, clippy::expect_used)]
#[tauri::command]
pub async fn export_cube_lut(
    app: AppHandle,
    state: tauri::State<'_, BackendState>,
    settings: StudioSettings,
) -> Result<Option<String>, String> {
    let default_name = format!(
        "ScrcpyStudio_{}.cube",
        settings.color_grade.lut_preset.replace(' ', "_")
    );
    let save_path = tokio::task::spawn_blocking(move || {
        rfd::FileDialog::new()
            .set_file_name(&default_name)
            .add_filter("3D LUT (.cube)", &["cube"])
            .save_file()
    })
    .await
    .map_err(|e| format!("Save dialog failed: {e}"))?;
    let Some(out_path) = save_path else {
        return Ok(None);
    };

    let custom_lut = if settings
        .color_grade
        .lut_preset
        .eq_ignore_ascii_case("custom")
    {
        load_or_cached_custom_lut(state.inner(), &settings.color_grade.custom_lut_path).await
    } else {
        None
    };
    let out_clone = out_path.clone();
    let grade = settings.color_grade.clone();
    tokio::task::spawn_blocking(move || {
        color_grade::write_cube_file(&out_clone, &grade, custom_lut.as_deref(), 33)
    })
    .await
    .map_err(|e| format!("LUT export worker failed: {e}"))?
    .map_err(|e| e.to_string())?;

    let out_str = out_path.to_string_lossy().into_owned();
    let entry = state
        .inner
        .lock()
        .await
        .push_log("success", format!("Exported 3D LUT: {out_str}"));
    let _ = app.emit("studio://log", &entry);
    Ok(Some(out_str))
}

#[allow(clippy::unwrap_used, clippy::expect_used)]
#[tauri::command]
pub async fn export_graded_recording(
    app: AppHandle,
    state: tauri::State<'_, BackendState>,
    path: String,
) -> Result<Vec<RecordingFileItem>, String> {
    let (ffmpeg, settings) = {
        let g = state.inner.lock().await;
        (g.binaries.ffmpeg_path.clone(), g.settings.clone())
    };
    if !settings.color_grade.is_active() {
        return Err(
            "Enable Pro Output and pick a look or adjustment before exporting a graded clip."
                .to_string(),
        );
    }

    let (lut_opt, _) = sync_obs_pro_grade_inner(Some(&app), state.inner(), &settings).await?;
    let lut_path =
        lut_opt.ok_or_else(|| "Could not generate active color grade LUT.".to_string())?;

    let cancel_flag = Arc::new(std::sync::atomic::AtomicBool::new(false));
    {
        let mut g = state.inner.lock().await;
        if let Some(prev) = g.export_cancel.replace(Arc::clone(&cancel_flag)) {
            prev.store(true, std::sync::atomic::Ordering::SeqCst);
        }
    }

    let app_prog = app.clone();
    let path_prog = path.clone();
    let export_res = process_controller::export_graded_recording_with_progress(
        &ffmpeg,
        &path,
        &lut_path,
        Arc::clone(&cancel_flag),
        move |out_seconds, encoder| {
            let _ = app_prog.emit(
                "studio://export-progress",
                &ExportProgressPayload {
                    path: path_prog.clone(),
                    out_seconds,
                    encoder: encoder.to_string(),
                    done: false,
                    canceled: false,
                },
            );
        },
    )
    .await;

    let was_canceled = cancel_flag.load(std::sync::atomic::Ordering::SeqCst);
    {
        let mut g = state.inner.lock().await;
        if g.export_cancel
            .as_ref()
            .is_some_and(|cur| Arc::ptr_eq(cur, &cancel_flag))
        {
            g.export_cancel = None;
        }
    }
    let _ = app.emit(
        "studio://export-progress",
        &ExportProgressPayload {
            path,
            out_seconds: 0.0,
            encoder: String::new(),
            done: true,
            canceled: was_canceled,
        },
    );

    match export_res {
        Ok(out_path) => {
            let dir = {
                let mut g = state.inner.lock().await;
                let entry = g.push_log("success", format!("Exported graded clip: {out_path}"));
                let _ = app.emit("studio://log", &entry);
                g.effective_record_dir()
            };
            let list = tokio::task::spawn_blocking(move || storage::list_recordings(&dir))
                .await
                .unwrap_or_default();
            state.inner.lock().await.recordings = list.clone();
            let _ = app.emit("studio://recordings", &list);
            Ok(list)
        }
        Err(e) => {
            let mut g = state.inner.lock().await;
            let msg = e.to_string();
            let entry = g.push_log(if was_canceled { "info" } else { "error" }, msg.clone());
            let _ = app.emit("studio://log", &entry);
            Err(msg)
        }
    }
}

#[allow(clippy::unwrap_used, clippy::expect_used)]
#[tauri::command]
pub async fn cancel_graded_export(state: tauri::State<'_, BackendState>) -> Result<(), String> {
    let g = state.inner.lock().await;
    if let Some(ref flag) = g.export_cancel {
        flag.store(true, std::sync::atomic::Ordering::SeqCst);
    }
    Ok(())
}

#[allow(clippy::unwrap_used, clippy::expect_used)]
#[tauri::command]
pub async fn save_color_look(
    app: AppHandle,
    state: tauri::State<'_, BackendState>,
    name: String,
    grade: ColorGradeSettings,
) -> Result<Vec<SavedColorLook>, String> {
    let clean_name = name.trim();
    if clean_name.is_empty() {
        return Err("Enter a name for your color look.".to_string());
    }
    let look = SavedColorLook {
        id: sanitize_look_id(clean_name),
        name: clean_name.chars().take(48).collect(),
        grade: ColorGradeSettings {
            pro_mode_enabled: true,
            bypass: false,
            ..grade
        },
    };
    let mut g = state.inner.lock().await;
    if let Some(existing) = g
        .config
        .saved_looks
        .iter_mut()
        .find(|l| l.name.eq_ignore_ascii_case(&look.name))
    {
        existing.grade = look.grade;
    } else {
        g.config.saved_looks.push(look.clone());
    }
    if g.config.saved_looks.len() > 24 {
        let extra = g.config.saved_looks.len() - 24;
        g.config.saved_looks.drain(0..extra);
    }
    g.save_config_quiet();
    let entry = g.push_log("success", format!("Saved color look: {}", look.name));
    let _ = app.emit("studio://log", &entry);
    Ok(g.config.saved_looks.clone())
}

#[allow(clippy::unwrap_used, clippy::expect_used)]
#[tauri::command]
pub async fn delete_color_look(
    state: tauri::State<'_, BackendState>,
    id: String,
) -> Result<Vec<SavedColorLook>, String> {
    let mut g = state.inner.lock().await;
    g.config.saved_looks.retain(|l| l.id != id);
    g.save_config_quiet();
    Ok(g.config.saved_looks.clone())
}
