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
pub async fn list_recordings(
    state: tauri::State<'_, BackendState>,
) -> Result<Vec<RecordingFileItem>, String> {
    let dir = { state.inner.lock().await.effective_record_dir() };
    let list = tokio::task::spawn_blocking(move || storage::list_recordings(&dir))
        .await
        .unwrap_or_default();
    state.inner.lock().await.recordings = list.clone();
    Ok(list)
}

#[allow(clippy::unwrap_used, clippy::expect_used)]
#[tauri::command]
pub async fn remux_recording(
    app: AppHandle,
    state: tauri::State<'_, BackendState>,
    path: String,
) -> Result<Vec<RecordingFileItem>, String> {
    let ffmpeg = { state.inner.lock().await.binaries.ffmpeg_path.clone() };
    match process_controller::remux_recording_faststart(&ffmpeg, &path).await {
        Ok(out_path) => {
            let dir = {
                let mut g = state.inner.lock().await;
                let entry = g.push_log("success", format!("Optimized for YouTube: {out_path}"));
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
            let entry = g.push_log("error", msg.clone());
            let _ = app.emit("studio://log", &entry);
            Err(msg)
        }
    }
}

#[allow(clippy::unwrap_used, clippy::expect_used)]
#[tauri::command]
pub async fn open_path(state: tauri::State<'_, BackendState>, path: String) -> Result<(), String> {
    let rec_dir = { state.inner.lock().await.effective_record_dir() };
    match storage::validate_open_path(&path, &allowed_open_dirs(&rec_dir))? {
        storage::OpenTarget::Path(p) => open::that(p).map_err(|e| e.to_string()),
        storage::OpenTarget::Url(u) => open::that(u).map_err(|e| e.to_string()),
    }
}

#[allow(clippy::unwrap_used, clippy::expect_used)]
#[tauri::command]
pub async fn reveal_in_explorer(
    state: tauri::State<'_, BackendState>,
    path: String,
) -> Result<(), String> {
    let rec_dir = { state.inner.lock().await.effective_record_dir() };
    match storage::validate_open_path(&path, &allowed_open_dirs(&rec_dir))? {
        storage::OpenTarget::Path(p) => platform::reveal_in_explorer(&p),
        storage::OpenTarget::Url(_) => Err("Cannot reveal a URL in the file manager.".to_string()),
    }
}

#[allow(clippy::unwrap_used, clippy::expect_used)]
#[tauri::command]
pub async fn open_record_dir(state: tauri::State<'_, BackendState>) -> Result<(), String> {
    let dir = { state.inner.lock().await.effective_record_dir() };
    open::that(dir).map_err(|e| e.to_string())
}

#[allow(clippy::unwrap_used, clippy::expect_used)]
#[tauri::command]
pub async fn delete_recording(
    state: tauri::State<'_, BackendState>,
    path: String,
) -> Result<Vec<RecordingFileItem>, String> {
    let dir = { state.inner.lock().await.effective_record_dir() };
    let canon_dir = std::fs::canonicalize(&dir)
        .map_err(|e| format!("Could not resolve recordings folder: {e}"))?;
    let canon_file =
        std::fs::canonicalize(&path).map_err(|_| "Recording file does not exist.".to_string())?;
    if !canon_file.starts_with(&canon_dir) || !canon_file.is_file() {
        return Err("Refused to delete file outside the recordings folder.".to_string());
    }
    let target = canon_file.clone();
    tokio::task::spawn_blocking(move || trash::delete(&target))
        .await
        .map_err(|e| format!("Delete task failed: {e}"))?
        .map_err(|e| format!("Could not move recording to Recycle Bin: {e}"))?;
    let list = tokio::task::spawn_blocking(move || storage::list_recordings(&dir))
        .await
        .unwrap_or_default();
    state.inner.lock().await.recordings = list.clone();
    Ok(list)
}

#[allow(clippy::unwrap_used, clippy::expect_used)]
#[tauri::command]
pub async fn save_captured_photo_png(
    app: AppHandle,
    state: tauri::State<'_, BackendState>,
    png_base64: String,
) -> Result<PhotoCapturePayload, String> {
    {
        let g = state.inner.lock().await;
        if !g.is_running {
            return Err("Start Camera (without OBS) before clicking a picture.".to_string());
        }
        if !g.launched_without_obs {
            return Err(
                "Photo capture only works when launched without OBS. Stop this session and click Start Camera."
                    .to_string(),
            );
        }
    }

    let clean_b64 = png_base64
        .trim()
        .strip_prefix("data:image/png;base64,")
        .unwrap_or(png_base64.trim());
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(clean_b64)
        .map_err(|e| format!("Invalid captured PNG payload: {e}"))?;
    if bytes.len() < 24 || &bytes[..8] != b"\x89PNG\r\n\x1a\n" {
        return Err("Captured image payload is not a valid PNG.".to_string());
    }
    let decoder = png::Decoder::new_with_limits(
        std::io::Cursor::new(&bytes),
        png::Limits {
            bytes: storage::MAX_PHOTO_PNG_BYTES,
        },
    );
    let reader = decoder
        .read_info()
        .map_err(|e| format!("Corrupt PNG image header: {e}"))?;
    let info = reader.info();
    let out_size = reader.output_buffer_size();
    storage::validate_png_bounds(
        info.width,
        info.height,
        out_size,
        storage::MAX_PHOTO_PNG_DIM,
        storage::MAX_PHOTO_PNG_BYTES,
        "photo",
    )?;
    let (width, height) = (info.width, info.height);

    let photos_dir = storage::default_photos_dir();
    let _ = std::fs::create_dir_all(&photos_dir);
    let filename = format!("Photo_{}.png", Local::now().format("%Y%m%d_%H%M%S_%3f"));
    let out_path = photos_dir.join(&filename);
    std::fs::write(&out_path, &bytes).map_err(|e| format!("Could not save captured photo: {e}"))?;

    Ok(build_photo_capture_payload(&app, state.inner(), &out_path, (width, height), &bytes).await)
}

fn normalize_photo_format(fmt: &str) -> (&'static str, &'static str) {
    match fmt.trim().to_ascii_lowercase().as_str() {
        "jpg" | "jpeg" => ("jpeg", "jpg"),
        "webp" => ("webp", "webp"),
        _ => ("png", "png"),
    }
}

fn encode_photo_output(
    png_bytes: &[u8],
    format: &str,
    quality: u8,
    preset_note: &str,
) -> Result<(Vec<u8>, u32, u32, &'static str), String> {
    let (fmt_key, ext) = normalize_photo_format(format);
    let decoder = png::Decoder::new_with_limits(
        std::io::Cursor::new(png_bytes),
        png::Limits {
            bytes: storage::MAX_PHOTO_PNG_BYTES,
        },
    );
    let mut reader = decoder
        .read_info()
        .map_err(|e| format!("Corrupt PNG image header: {e}"))?;
    let hdr = reader.info();
    let out_size = reader.output_buffer_size();
    storage::validate_png_bounds(
        hdr.width,
        hdr.height,
        out_size,
        storage::MAX_PHOTO_PNG_DIM,
        storage::MAX_PHOTO_PNG_BYTES,
        "photo",
    )?;
    let rgba_len = (hdr.width as usize)
        .checked_mul(hdr.height as usize)
        .and_then(|px| px.checked_mul(4))
        .ok_or_else(|| "Photo PNG dimensions overflow RGBA buffer size.".to_string())?;
    if rgba_len > storage::MAX_PHOTO_PNG_BYTES {
        return Err(format!(
            "photo PNG RGBA size ({rgba_len} bytes) exceeds maximum allowed ({} bytes).",
            storage::MAX_PHOTO_PNG_BYTES
        ));
    }
    let mut raw = vec![0u8; out_size];
    let info = reader
        .next_frame(&mut raw)
        .map_err(|e| format!("Failed decoding PNG frame: {e}"))?;
    let (width, height) = (info.width, info.height);

    if fmt_key == "png" {
        let encoded =
            color_grade::encode_png_with_metadata(png_bytes, "Scrcpy Cam Studio 1.2", preset_note)
                .map_err(|e| e.to_string())?;
        return Ok((encoded, width, height, ext));
    }

    let slice = &raw[..info.buffer_size()];
    let rgba: Vec<u8> = match info.color_type {
        png::ColorType::Rgba => slice.to_vec(),
        png::ColorType::Rgb => {
            let mut out = Vec::with_capacity(rgba_len);
            for px in slice.as_chunks::<3>().0 {
                out.extend_from_slice(&[px[0], px[1], px[2], 255]);
            }
            out
        }
        png::ColorType::GrayscaleAlpha => {
            let mut out = Vec::with_capacity(rgba_len);
            for px in slice.as_chunks::<2>().0 {
                out.extend_from_slice(&[px[0], px[0], px[0], px[1]]);
            }
            out
        }
        png::ColorType::Grayscale => {
            let mut out = Vec::with_capacity(rgba_len);
            for &g in slice {
                out.extend_from_slice(&[g, g, g, 255]);
            }
            out
        }
        png::ColorType::Indexed => {
            return Err("Indexed PNG input is not supported for conversion.".to_string());
        }
    };

    let q = quality.clamp(50, 100);
    let encoded = color_grade::encode_image_with_format(&rgba, width, height, fmt_key, q)
        .map_err(|e| e.to_string())?;
    Ok((encoded, width, height, ext))
}

#[allow(clippy::unwrap_used, clippy::expect_used)]
#[tauri::command]
pub async fn save_captured_photo_raw(
    app: AppHandle,
    state: tauri::State<'_, BackendState>,
    request: tauri::ipc::Request<'_>,
) -> Result<PhotoCapturePayload, String> {
    let (grade_cfg, custom_lut_path, photo_format, photo_quality) = {
        let g = state.inner.lock().await;
        if !g.is_running {
            return Err("Start Camera (without OBS) before clicking a picture.".to_string());
        }
        if !g.launched_without_obs {
            return Err(
                "Photo capture only works when launched without OBS. Stop this session and click Start Camera."
                    .to_string(),
            );
        }
        (
            g.settings.color_grade.clone(),
            g.settings.color_grade.custom_lut_path.clone(),
            g.settings.photo_format.clone(),
            g.settings.photo_quality,
        )
    };

    let apply_grade = request
        .headers()
        .get("x-apply-grade")
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| v.trim() == "1");
    let raw_bytes = match request.body() {
        tauri::ipc::InvokeBody::Raw(b) => b.clone(),
        tauri::ipc::InvokeBody::Json(_) => {
            return Err("Expected raw binary PNG body.".to_string());
        }
    };
    if raw_bytes.len() < 24 || &raw_bytes[..8] != b"\x89PNG\r\n\x1a\n" {
        return Err("Captured image payload is not a valid PNG.".to_string());
    }

    let graded_bytes = if apply_grade && grade_cfg.is_active() {
        let custom_lut = load_or_cached_custom_lut(state.inner(), &custom_lut_path).await;
        let grade_clone = grade_cfg.clone();
        tokio::task::spawn_blocking(move || {
            color_grade::apply_grade_to_png_bytes(&raw_bytes, &grade_clone, custom_lut.as_deref())
        })
        .await
        .map_err(|e| format!("Photo grading worker failed: {e}"))?
        .map_err(|e| e.to_string())?
    } else {
        raw_bytes
    };

    let preset_note = if grade_cfg.is_active() {
        format!("LUT: {}", grade_cfg.lut_preset)
    } else {
        String::new()
    };
    let (final_bytes, width, height, ext) = tokio::task::spawn_blocking(move || {
        encode_photo_output(&graded_bytes, &photo_format, photo_quality, &preset_note)
    })
    .await
    .map_err(|e| format!("Photo encode worker failed: {e}"))??;

    let photos_dir = storage::default_photos_dir();
    let _ = std::fs::create_dir_all(&photos_dir);
    let filename = format!("Photo_{}.{ext}", Local::now().format("%Y%m%d_%H%M%S_%3f"));
    let out_path = photos_dir.join(&filename);
    storage::write_file_atomic(&out_path, &final_bytes)
        .map_err(|e| format!("Could not save captured photo: {e}"))?;

    Ok(build_photo_capture_payload(
        &app,
        state.inner(),
        &out_path,
        (width, height),
        &final_bytes,
    )
    .await)
}

#[allow(clippy::unwrap_used, clippy::expect_used)]
#[tauri::command]
pub async fn capture_photo(
    app: AppHandle,
    state: tauri::State<'_, BackendState>,
) -> Result<PhotoCapturePayload, String> {
    let (no_playback, grade_settings, photo_format, photo_quality) = {
        let g = state.inner.lock().await;
        if !g.is_running {
            return Err("Start Camera (without OBS) before clicking a picture.".to_string());
        }
        if !g.launched_without_obs {
            return Err(
                "Photo capture only works when launched without OBS. Stop this session and click Start Camera."
                    .to_string(),
            );
        }
        (
            g.settings.no_playback,
            g.settings.color_grade.clone(),
            g.settings.photo_format.clone(),
            g.settings.photo_quality,
        )
    };

    if no_playback {
        return Err(
            "Disable 'Headless (no preview)' in Recordings so the camera frame can be captured."
                .to_string(),
        );
    }

    let cam_hwnd = state.scrcpy_mgr.camera_hwnd().await.ok_or_else(|| {
        "Camera preview window is not ready yet. Wait a second and try again.".to_string()
    })?;

    let photos_dir = storage::default_photos_dir();
    let stamp = Local::now().format("%Y%m%d_%H%M%S_%3f").to_string();
    let tmp_png_path = photos_dir.join(format!("Photo_{stamp}.png"));
    let tmp_clone = tmp_png_path.clone();

    let (cap_w, cap_h) =
        tokio::task::spawn_blocking(move || platform::capture_window_png(cam_hwnd, &tmp_clone))
            .await
            .map_err(|e| format!("Capture worker failed: {e}"))??;

    let mut bytes = std::fs::read(&tmp_png_path)
        .map_err(|e| format!("Could not read saved photo for preview: {e}"))?;

    let grade_active = grade_settings.is_active();
    let preset_note = if grade_active {
        format!("LUT: {}", grade_settings.lut_preset)
    } else {
        String::new()
    };
    if grade_active {
        let custom_lut = if grade_settings.lut_preset.eq_ignore_ascii_case("custom") {
            load_or_cached_custom_lut(state.inner(), &grade_settings.custom_lut_path).await
        } else {
            None
        };
        bytes = tokio::task::spawn_blocking(move || {
            color_grade::apply_grade_to_png_bytes(&bytes, &grade_settings, custom_lut.as_deref())
        })
        .await
        .map_err(|e| format!("Photo grading worker failed: {e}"))?
        .map_err(|e| e.to_string())?;
    }

    let (final_bytes, width, height, ext) = tokio::task::spawn_blocking(move || {
        encode_photo_output(&bytes, &photo_format, photo_quality, &preset_note)
    })
    .await
    .map_err(|e| format!("Photo encode worker failed: {e}"))??;

    let out_path = photos_dir.join(format!("Photo_{stamp}.{ext}"));
    storage::write_file_atomic(&out_path, &final_bytes)
        .map_err(|e| format!("Could not save captured photo: {e}"))?;
    if out_path != tmp_png_path {
        let _ = std::fs::remove_file(&tmp_png_path);
    }
    let _ = (cap_w, cap_h);

    Ok(build_photo_capture_payload(
        &app,
        state.inner(),
        &out_path,
        (width, height),
        &final_bytes,
    )
    .await)
}

#[allow(clippy::unwrap_used, clippy::expect_used)]
#[tauri::command]
pub async fn list_photos(
    state: tauri::State<'_, BackendState>,
) -> Result<Vec<PhotoFileItem>, String> {
    let photos =
        tokio::task::spawn_blocking(|| storage::list_photos(&storage::default_photos_dir()))
            .await
            .unwrap_or_default();
    state.inner.lock().await.photos = photos.clone();
    Ok(photos)
}

#[allow(clippy::unwrap_used, clippy::expect_used)]
#[tauri::command]
pub async fn open_photos_dir() -> Result<(), String> {
    let dir = storage::default_photos_dir();
    open::that(dir).map_err(|e| e.to_string())
}

#[allow(clippy::unwrap_used, clippy::expect_used)]
#[tauri::command]
pub async fn delete_photo(
    app: AppHandle,
    state: tauri::State<'_, BackendState>,
    path: String,
) -> Result<Vec<PhotoFileItem>, String> {
    let photos_dir = storage::default_photos_dir();
    let target = std::path::PathBuf::from(&path);
    let canon_dir = photos_dir
        .canonicalize()
        .map_err(|e| format!("Could not resolve photos folder: {e}"))?;
    let canon_target = target
        .canonicalize()
        .map_err(|_| "Photo file does not exist.".to_string())?;
    if !canon_target.starts_with(&canon_dir) || !canon_target.is_file() {
        return Err("Refused to delete file outside the photos folder.".to_string());
    }
    tokio::task::spawn_blocking(move || trash::delete(&canon_target))
        .await
        .map_err(|e| format!("Delete task failed: {e}"))?
        .map_err(|e| format!("Could not move photo to Recycle Bin: {e}"))?;
    let photos = tokio::task::spawn_blocking(move || storage::list_photos(&photos_dir))
        .await
        .unwrap_or_default();
    state.inner.lock().await.photos = photos.clone();
    let _ = app.emit("studio://photos", &photos);
    Ok(photos)
}

#[allow(clippy::unwrap_used, clippy::expect_used)]
#[tauri::command]
pub async fn read_photo_data_url(path: String) -> Result<String, String> {
    let photos_dir = storage::default_photos_dir();
    let canon_dir = std::fs::canonicalize(&photos_dir)
        .map_err(|e| format!("Could not resolve photos folder: {e}"))?;
    let canon_file =
        std::fs::canonicalize(&path).map_err(|_| "Photo file does not exist.".to_string())?;
    if !canon_file.starts_with(&canon_dir) || !canon_file.is_file() {
        return Err("Refused to read file outside the photos folder.".to_string());
    }
    let meta = std::fs::metadata(&canon_file)
        .map_err(|e| format!("Could not read photo metadata: {e}"))?;
    if meta.len() > 25 * 1024 * 1024 {
        return Err("Photo file is too large to preview inline.".to_string());
    }
    let ext = canon_file
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase)
        .unwrap_or_default();
    let mime = match ext.as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "webp" => "image/webp",
        _ => return Err("Unsupported photo format.".to_string()),
    };
    let bytes =
        std::fs::read(&canon_file).map_err(|e| format!("Could not read photo file: {e}"))?;
    let b64 = base64::engine::general_purpose::STANDARD.encode(bytes);
    Ok(format!("data:{mime};base64,{b64}"))
}
