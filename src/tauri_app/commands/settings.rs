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
pub async fn apply_preset(
    app: AppHandle,
    state: tauri::State<'_, BackendState>,
    preset_id: String,
) -> Result<BootstrapPayload, String> {
    let mut g = state.inner.lock().await;
    if let Some(p) = g.all_presets.iter().find(|p| p.id == preset_id).cloned() {
        g.active_preset_id = p.id.clone();
        g.settings = p.settings;
        g.save_config_quiet();
        let entry = g.push_log("info", format!("Loaded preset: {}", p.name));
        let _ = app.emit("studio://log", &entry);
    }
    Ok(g.to_bootstrap_payload())
}

#[allow(clippy::unwrap_used, clippy::expect_used)]
#[tauri::command]
pub async fn save_custom_preset(
    app: AppHandle,
    state: tauri::State<'_, BackendState>,
    name: String,
    settings: StudioSettings,
) -> Result<BootstrapPayload, String> {
    let trimmed = name.trim();
    if trimmed.is_empty() {
        return Err("Preset name cannot be empty.".to_string());
    }
    let (payload, presets_snap, config_snap) = {
        let mut g = state.inner.lock().await;
        let slug: String = trimmed
            .to_lowercase()
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
            .collect();
        let id = format!("custom-{slug}-{}", Local::now().timestamp());
        let item = PresetItem {
            id: id.clone(),
            name: trimmed.to_string(),
            category: "Custom".to_string(),
            badge: if settings.camera_ar.trim().is_empty() {
                "Custom".to_string()
            } else {
                settings.camera_ar.clone()
            },
            description: format!(
                "{} {} @ {} fps · {} Mbps",
                settings.camera_facing,
                settings.camera_ar,
                settings.camera_fps,
                settings.video_bitrate_mbps
            ),
            is_builtin: false,
            settings: settings.clone(),
        };
        g.custom_presets.push(item);
        let presets_snap = (g.custom_presets.clone(), next_presets_write_gen());
        let mut all = builtin_presets();
        all.extend(g.custom_presets.clone());
        g.all_presets = all;
        g.active_preset_id = id;
        g.settings = settings;
        let config_snap = g.take_config_snapshot();
        let entry = g.push_log("success", format!("Saved custom preset: {trimmed}"));
        let _ = app.emit("studio://log", &entry);
        (g.to_bootstrap_payload(), presets_snap, config_snap)
    };
    spawn_persist_custom_presets(presets_snap.0, presets_snap.1);
    if let Some((cfg, gen)) = config_snap {
        spawn_persist_config_snapshot(cfg, gen);
    }
    Ok(payload)
}

#[allow(clippy::unwrap_used, clippy::expect_used)]
#[tauri::command]
pub async fn delete_custom_preset(
    app: AppHandle,
    state: tauri::State<'_, BackendState>,
    preset_id: String,
) -> Result<BootstrapPayload, String> {
    let (payload, presets_snap) = {
        let mut g = state.inner.lock().await;
        let before = g.custom_presets.len();
        g.custom_presets.retain(|p| p.id != preset_id);
        if g.custom_presets.len() == before {
            return Err("Built-in presets cannot be deleted.".to_string());
        }
        let presets_snap = (g.custom_presets.clone(), next_presets_write_gen());
        let mut all = builtin_presets();
        all.extend(g.custom_presets.clone());
        g.all_presets = all;
        g.active_preset_id = "studio-default".to_string();
        let entry = g.push_log("info", "Deleted custom preset.");
        let _ = app.emit("studio://log", &entry);
        (g.to_bootstrap_payload(), presets_snap)
    };
    spawn_persist_custom_presets(presets_snap.0, presets_snap.1);
    Ok(payload)
}

#[allow(clippy::unwrap_used, clippy::expect_used)]
#[tauri::command]
pub async fn pick_preview_vector(
    app: AppHandle,
    state: tauri::State<'_, BackendState>,
) -> Result<Option<PreviewCustomizationPayload>, String> {
    let picked = tokio::task::spawn_blocking(move || {
        rfd::FileDialog::new()
            .set_title("Upload Custom Preview Vector (.svg)")
            .add_filter("SVG Vector Image", &["svg"])
            .pick_file()
    })
    .await
    .map_err(|e| format!("File dialog failed: {e}"))?;

    let Some(src_path) = picked else {
        return Ok(None);
    };
    let file_name = src_path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("custom_preview.svg")
        .to_string();
    let bytes =
        std::fs::read(&src_path).map_err(|e| format!("Could not read selected SVG file: {e}"))?;
    let sanitized = sanitize_svg_bytes(&bytes)?;

    let dest = storage::custom_preview_svg_file();
    std::fs::write(&dest, &sanitized)
        .map_err(|e| format!("Could not save custom preview SVG: {e}"))?;
    invalidate_preview_svg_cache();

    let mut g = state.inner.lock().await;
    g.config.custom_preview_svg_path = dest.to_string_lossy().into_owned();
    g.config.custom_preview_name = file_name.clone();
    g.save_config_quiet();
    let payload = build_preview_customization(&g.config, g.custom_mascot_data_url.as_deref());
    let entry = g.push_log(
        "success",
        format!("Loaded custom preview vector: {file_name}"),
    );
    let _ = app.emit("studio://log", &entry);
    Ok(Some(payload))
}

#[allow(clippy::unwrap_used, clippy::expect_used)]
#[tauri::command]
pub async fn upload_preview_vector_content(
    app: AppHandle,
    state: tauri::State<'_, BackendState>,
    file_name: String,
    svg_content: String,
) -> Result<PreviewCustomizationPayload, String> {
    let sanitized = sanitize_svg_bytes(svg_content.as_bytes())?;
    let clean_name = if file_name.trim().is_empty() {
        "custom_preview.svg".to_string()
    } else {
        file_name.trim().to_string()
    };

    let mut g = state.inner.lock().await;
    if g.tour_dir.is_none() {
        let dest = storage::custom_preview_svg_file();
        std::fs::write(&dest, &sanitized)
            .map_err(|e| format!("Could not save custom preview SVG: {e}"))?;
        invalidate_preview_svg_cache();
        g.config.custom_preview_svg_path = dest.to_string_lossy().into_owned();
        g.config.custom_preview_name = clean_name.clone();
        g.save_config_quiet();
        let payload = build_preview_customization(&g.config, g.custom_mascot_data_url.as_deref());
        let entry = g.push_log(
            "success",
            format!("Loaded custom preview vector: {clean_name}"),
        );
        let _ = app.emit("studio://log", &entry);
        Ok(payload)
    } else {
        let encoded = base64::engine::general_purpose::STANDARD.encode(&sanitized);
        Ok(PreviewCustomizationPayload {
            has_custom_preview: true,
            custom_preview_name: clean_name,
            custom_preview_data_url: format!("data:image/svg+xml;base64,{encoded}"),
            custom_preview_bg: sanitize_hex_bg(&g.config.custom_preview_bg),
            use_preview_as_app_icon: g.config.use_preview_as_app_icon,
        })
    }
}

#[allow(clippy::unwrap_used, clippy::expect_used)]
#[tauri::command]
pub async fn save_preview_customization(
    state: tauri::State<'_, BackendState>,
    custom_preview_bg: String,
    use_preview_as_app_icon: bool,
) -> Result<PreviewCustomizationPayload, String> {
    let mut g = state.inner.lock().await;
    g.config.custom_preview_bg = sanitize_hex_bg(&custom_preview_bg);
    g.config.use_preview_as_app_icon = use_preview_as_app_icon;
    g.save_config_quiet();
    Ok(build_preview_customization(
        &g.config,
        g.custom_mascot_data_url.as_deref(),
    ))
}

#[allow(clippy::unwrap_used, clippy::expect_used)]
#[tauri::command]
pub async fn reset_preview_vector(
    app: AppHandle,
    state: tauri::State<'_, BackendState>,
    window: tauri::Window,
) -> Result<PreviewCustomizationPayload, String> {
    let mut g = state.inner.lock().await;
    let is_tour = g.tour_dir.is_some();
    g.config.custom_preview_svg_path.clear();
    g.config.custom_preview_name.clear();
    g.config.custom_preview_bg = "#4682b4".to_string();
    let was_icon = g.config.use_preview_as_app_icon;
    g.config.use_preview_as_app_icon = false;
    invalidate_preview_svg_cache();
    if !is_tour {
        let _ = std::fs::remove_file(storage::custom_preview_svg_file());
        if was_icon {
            let _ = std::fs::remove_file(storage::custom_app_icon_png_file());
            let _ = std::fs::remove_file(storage::custom_app_icon_ico_file());
            if let Some(def_icon) = app.default_window_icon().cloned() {
                let _ = window.set_icon(def_icon);
            }
            tauri::async_runtime::spawn_blocking(|| {
                let _ = platform::update_existing_shortcuts_icon(None);
            });
        }
        g.save_config_quiet();
    }
    let entry = g.push_log("info", "Restored built-in Studio preview.");
    let _ = app.emit("studio://log", &entry);
    Ok(build_preview_customization(&g.config, None))
}

#[allow(clippy::unwrap_used, clippy::expect_used)]
#[tauri::command]
pub async fn apply_custom_app_icon(
    app: AppHandle,
    state: tauri::State<'_, BackendState>,
    window: tauri::Window,
    png_base64: Option<String>,
    use_as_icon: bool,
) -> Result<PreviewCustomizationPayload, String> {
    let is_tour = { state.inner.lock().await.tour_dir.is_some() };
    if use_as_icon {
        let Some(raw_b64) = png_base64.filter(|s| !s.trim().is_empty()) else {
            return Err("Missing rendered icon PNG payload.".to_string());
        };
        let clean_b64 = raw_b64
            .split_once(',')
            .map_or(raw_b64.as_str(), |(_, rhs)| rhs)
            .trim();
        let png_bytes = base64::engine::general_purpose::STANDARD
            .decode(clean_b64)
            .map_err(|e| format!("Invalid icon PNG data: {e}"))?;
        if !is_tour {
            let (w, h) = apply_png_bytes_as_window_icon(&window, &png_bytes)?;
            let png_path = storage::custom_app_icon_png_file();
            let ico_path = storage::custom_app_icon_ico_file();
            std::fs::write(&png_path, &png_bytes)
                .map_err(|e| format!("Could not save custom app icon PNG: {e}"))?;
            storage::write_single_png_ico(&png_bytes, w, h, &ico_path)?;
            let ico_for_task = ico_path.clone();
            tauri::async_runtime::spawn_blocking(move || {
                let _ = platform::update_existing_shortcuts_icon(Some(&ico_for_task));
            });
        }
    } else if !is_tour {
        let _ = std::fs::remove_file(storage::custom_app_icon_png_file());
        let _ = std::fs::remove_file(storage::custom_app_icon_ico_file());
        if let Some(def_icon) = app.default_window_icon().cloned() {
            let _ = window.set_icon(def_icon);
        }
        tauri::async_runtime::spawn_blocking(|| {
            let _ = platform::update_existing_shortcuts_icon(None);
        });
    }

    let mut g = state.inner.lock().await;
    g.config.use_preview_as_app_icon = use_as_icon;
    g.save_config_quiet();
    let msg = if use_as_icon {
        "Synced app icon & taskbar icon to your custom preview."
    } else {
        "Restored default Scrcpy Studio app icon."
    };
    let entry = g.push_log("success", msg);
    let _ = app.emit("studio://log", &entry);
    Ok(build_preview_customization(
        &g.config,
        g.custom_mascot_data_url.as_deref(),
    ))
}

#[allow(clippy::unwrap_used, clippy::expect_used)]
#[tauri::command]
pub async fn set_remember_per_device(
    state: tauri::State<'_, BackendState>,
    enabled: bool,
) -> Result<bool, String> {
    let mut g = state.inner.lock().await;
    g.config.remember_per_device = enabled;
    g.save_config_quiet();
    Ok(enabled)
}

#[allow(clippy::unwrap_used, clippy::expect_used)]
#[tauri::command]
pub async fn check_app_update() -> Result<AppUpdateInfo, String> {
    Ok(app_updater::check_latest_update().await)
}

#[allow(clippy::unwrap_used, clippy::expect_used)]
#[tauri::command]
pub async fn install_app_update(
    app: AppHandle,
    state: tauri::State<'_, BackendState>,
) -> Result<(), String> {
    let app_prog = app.clone();
    let (staged_path, is_setup_asset) = app_updater::download_and_stage_update(move |prog| {
        let _ = app_prog.emit("studio://app-update-progress", &prog);
    })
    .await?;

    let _ = app.emit(
        "studio://app-update-progress",
        &AppUpdateProgress {
            stage: "Installing update & restarting...".to_string(),
            downloaded_bytes: 0,
            total_bytes: None,
            percent: 100,
        },
    );

    platform::clear_host_dock_lock();
    let config_snap = state.inner.lock().await.take_config_snapshot();
    if let Some((cfg, gen)) = config_snap {
        let _ = tokio::task::spawn_blocking(move || {
            persist_config_snapshot_blocking(cfg, gen, true);
        })
        .await;
    }
    state.window_mirror_mgr.stop().await;
    state.photo_stream_mgr.stop().await;
    state.scrcpy_mgr.stop().await;
    state.obs_ws.disconnect().await;

    app_updater::spawn_self_update_helper(&staged_path, is_setup_asset)?;

    let app_exit = app.clone();
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(Duration::from_millis(150)).await;
        app_exit.exit(0);
    });
    Ok(())
}

#[allow(clippy::unwrap_used, clippy::expect_used)]
#[tauri::command]
pub async fn pick_tool_path(kind: String) -> Result<Option<String>, String> {
    let filter_name = match kind.as_str() {
        "obs" => "OBS Studio Executable (obs64.exe)",
        "adb" => "ADB Executable (adb.exe)",
        "ffmpeg" => "FFmpeg Executable (ffmpeg.exe)",
        _ => "scrcpy Executable (scrcpy.exe)",
    };
    let picked = tokio::task::spawn_blocking(move || {
        rfd::FileDialog::new()
            .add_filter(filter_name, &["exe"])
            .pick_file()
            .map(|p| p.to_string_lossy().into_owned())
    })
    .await
    .map_err(|e| e.to_string())?;
    Ok(picked)
}

#[allow(clippy::unwrap_used, clippy::expect_used)]
#[tauri::command]
pub async fn pick_record_dir(
    state: tauri::State<'_, BackendState>,
) -> Result<Option<String>, String> {
    let picked = tokio::task::spawn_blocking(move || {
        rfd::FileDialog::new()
            .pick_folder()
            .map(|p| p.to_string_lossy().into_owned())
    })
    .await
    .map_err(|e| e.to_string())?;
    if let Some(ref dir) = picked {
        let mut g = state.inner.lock().await;
        g.config.record_dir = dir.clone();
        g.save_config_quiet();
    }
    Ok(picked)
}

#[allow(clippy::unwrap_used, clippy::expect_used)]
#[tauri::command]
pub async fn auto_detect_tools(
    app: AppHandle,
    state: tauri::State<'_, BackendState>,
) -> Result<BinariesPayload, String> {
    binary_finder::clear_tool_cache();
    let cfg = { state.inner.lock().await.config.clone() };
    let bins = binary_finder::detect_all(&cfg).await;
    let payload = {
        let mut g = state.inner.lock().await;
        g.binaries = bins.clone();
        BinariesPayload {
            binaries: bins,
            tools_status_label: g.tools_status_label(),
        }
    };
    let _ = app.emit("studio://binaries", &payload);
    Ok(payload)
}

#[allow(clippy::unwrap_used, clippy::expect_used)]
#[tauri::command]
pub async fn save_tool_paths(
    app: AppHandle,
    state: tauri::State<'_, BackendState>,
    scrcpy: String,
    obs: String,
    adb: String,
    ffmpeg: String,
) -> Result<BinariesPayload, String> {
    binary_finder::clear_tool_cache();
    let cfg = {
        let mut g = state.inner.lock().await;
        g.config.scrcpy_path = scrcpy.trim().to_string();
        g.config.obs_path = obs.trim().to_string();
        g.config.adb_path = adb.trim().to_string();
        g.config.ffmpeg_path = ffmpeg.trim().to_string();
        g.save_config_quiet();
        g.config.clone()
    };
    let bins = binary_finder::detect_all(&cfg).await;
    let payload = {
        let mut g = state.inner.lock().await;
        g.binaries = bins.clone();
        let entry = g.push_log("success", "Saved tool paths and refreshed binaries.");
        let _ = app.emit("studio://log", &entry);
        BinariesPayload {
            binaries: bins,
            tools_status_label: g.tools_status_label(),
        }
    };
    let _ = app.emit("studio://binaries", &payload);
    Ok(payload)
}

#[allow(clippy::unwrap_used, clippy::expect_used)]
#[tauri::command]
pub async fn download_latest_scrcpy(
    app: AppHandle,
    state: tauri::State<'_, BackendState>,
) -> Result<(), String> {
    let app_c = app.clone();
    let st = state.inner().clone();
    tauri::async_runtime::spawn(async move {
        let _ = ensure_scrcpy_downloaded(&app_c, &st).await;
    });
    Ok(())
}

#[allow(clippy::unwrap_used, clippy::expect_used)]
#[tauri::command]
pub async fn install_shortcuts(
    app: AppHandle,
    state: tauri::State<'_, BackendState>,
) -> Result<String, String> {
    let msg = platform::create_desktop_and_start_menu_shortcuts()?;
    let mut g = state.inner.lock().await;
    let entry = g.push_log("success", msg.clone());
    let _ = app.emit("studio://log", &entry);
    Ok(msg)
}

#[allow(clippy::unwrap_used, clippy::expect_used)]
#[tauri::command]
pub async fn export_bat_script(
    app: AppHandle,
    state: tauri::State<'_, BackendState>,
) -> Result<String, String> {
    let cmd = { state.inner.lock().await.build_command_preview() };
    let path = storage::data_dir().join("Launch_Scrcpy_Camera.bat");
    let safe_line = cmd
        .full_command_line
        .replace(['\r', '\n'], " ")
        .replace('%', "%%");
    let body = format!("@echo off\r\n{safe_line}\r\n");
    std::fs::write(&path, body).map_err(|e| e.to_string())?;
    let out = path.to_string_lossy().into_owned();
    let mut g = state.inner.lock().await;
    let entry = g.push_log("success", format!("Exported batch script: {out}"));
    let _ = app.emit("studio://log", &entry);
    Ok(out)
}

#[allow(clippy::unwrap_used, clippy::expect_used)]
#[tauri::command]
pub async fn clear_logs(state: tauri::State<'_, BackendState>) -> Result<(), String> {
    state.inner.lock().await.logs.clear();
    Ok(())
}

#[allow(clippy::unwrap_used, clippy::expect_used)]
#[tauri::command]
pub async fn save_hotkeys(
    app: AppHandle,
    state: tauri::State<'_, BackendState>,
    hotkeys: crate::models::HotkeyConfig,
) -> Result<Vec<String>, String> {
    let warnings = super::super::hotkeys::register_all_hotkeys(&app, &hotkeys);
    let mut g = state.inner.lock().await;
    g.config.hotkeys = hotkeys;
    g.save_config_quiet();
    if warnings.is_empty() {
        let entry = g.push_log("success", "Updated global hotkeys.");
        let _ = app.emit("studio://log", &entry);
    } else {
        let entry = g.push_log(
            "warn",
            format!("Some hotkeys could not register: {}", warnings.join("; ")),
        );
        let _ = app.emit("studio://log", &entry);
    }
    Ok(warnings)
}

#[allow(clippy::unwrap_used, clippy::expect_used)]
#[tauri::command]
pub async fn save_framing_shot(
    app: AppHandle,
    state: tauri::State<'_, BackendState>,
    shot: crate::models::FramingShot,
) -> Result<Vec<crate::models::FramingShot>, String> {
    let name = shot.name.trim();
    if name.is_empty() {
        return Err("Enter a name for the framing shot.".to_string());
    }
    let clean = crate::models::FramingShot {
        id: if shot.id.trim().is_empty() {
            sanitize_look_id(name)
        } else {
            sanitize_look_id(&shot.id)
        },
        name: name.chars().take(32).collect(),
        zoom: shot.zoom.clamp(1.0, 4.0),
        pan_x: shot.pan_x.clamp(-1.0, 1.0),
        pan_y: shot.pan_y.clamp(-1.0, 1.0),
    };
    let mut g = state.inner.lock().await;
    if let Some(existing) = g
        .config
        .named_framing_shots
        .iter_mut()
        .find(|s| s.id == clean.id || s.name.eq_ignore_ascii_case(&clean.name))
    {
        *existing = clean.clone();
    } else {
        if g.config.named_framing_shots.len() >= 16 {
            return Err("Maximum of 16 saved framing shots reached.".to_string());
        }
        g.config.named_framing_shots.push(clean.clone());
    }
    g.save_config_quiet();
    let entry = g.push_log("success", format!("Saved framing shot: {}", clean.name));
    let _ = app.emit("studio://log", &entry);
    Ok(g.config.named_framing_shots.clone())
}

#[allow(clippy::unwrap_used, clippy::expect_used)]
#[tauri::command]
pub async fn delete_framing_shot(
    state: tauri::State<'_, BackendState>,
    id: String,
) -> Result<Vec<crate::models::FramingShot>, String> {
    let mut g = state.inner.lock().await;
    g.config.named_framing_shots.retain(|s| s.id != id);
    g.save_config_quiet();
    Ok(g.config.named_framing_shots.clone())
}

#[allow(clippy::unwrap_used, clippy::expect_used)]
#[tauri::command]
pub async fn get_windows_autostart() -> Result<bool, String> {
    Ok(platform::is_windows_autostart_enabled())
}

#[allow(clippy::unwrap_used, clippy::expect_used)]
#[tauri::command]
pub async fn set_windows_autostart(
    app: AppHandle,
    state: tauri::State<'_, BackendState>,
    enabled: bool,
) -> Result<bool, String> {
    platform::set_windows_autostart_enabled(enabled)?;
    let mut g = state.inner.lock().await;
    g.config.launch_at_startup = enabled;
    g.save_config_quiet();
    let entry = g.push_log(
        "info",
        if enabled {
            "Enabled Launch at Windows Startup."
        } else {
            "Disabled Launch at Windows Startup."
        },
    );
    let _ = app.emit("studio://log", &entry);
    Ok(enabled)
}

#[allow(clippy::unwrap_used, clippy::expect_used)]
#[tauri::command]
pub async fn set_minimize_to_tray(
    state: tauri::State<'_, BackendState>,
    enabled: bool,
) -> Result<bool, String> {
    state
        .minimize_to_tray_on_close
        .store(enabled, std::sync::atomic::Ordering::Release);
    let mut g = state.inner.lock().await;
    g.config.minimize_to_tray_on_close = enabled;
    g.save_config_quiet();
    Ok(enabled)
}

#[allow(clippy::unwrap_used, clippy::expect_used)]
#[tauri::command]
pub async fn export_presets_and_looks(
    app: AppHandle,
    state: tauri::State<'_, BackendState>,
) -> Result<Option<String>, String> {
    let save_path = tokio::task::spawn_blocking(|| {
        rfd::FileDialog::new()
            .set_file_name("ScrcpyCamStudio_Backup.json")
            .add_filter("JSON Backup", &["json"])
            .save_file()
    })
    .await
    .map_err(|e| format!("Save dialog failed: {e}"))?;
    let Some(out_path) = save_path else {
        return Ok(None);
    };
    let bundle = {
        let g = state.inner.lock().await;
        PresetsAndLooksBundle {
            version: 1,
            custom_presets: g.custom_presets.clone(),
            saved_looks: g.config.saved_looks.clone(),
            named_framing_shots: g.config.named_framing_shots.clone(),
        }
    };
    let json_bytes = serde_json::to_vec_pretty(&bundle)
        .map_err(|e| format!("Failed serializing backup bundle: {e}"))?;
    storage::write_file_atomic(&out_path, &json_bytes)
        .map_err(|e| format!("Failed writing backup file: {e}"))?;
    let out_str = out_path.to_string_lossy().into_owned();
    let entry = state
        .inner
        .lock()
        .await
        .push_log("success", format!("Exported presets & looks to {out_str}"));
    let _ = app.emit("studio://log", &entry);
    Ok(Some(out_str))
}

#[allow(clippy::unwrap_used, clippy::expect_used)]
#[tauri::command]
pub async fn import_presets_and_looks(
    app: AppHandle,
    state: tauri::State<'_, BackendState>,
) -> Result<Option<BootstrapPayload>, String> {
    let picked = tokio::task::spawn_blocking(|| {
        rfd::FileDialog::new()
            .add_filter("JSON Backup", &["json"])
            .pick_file()
    })
    .await
    .map_err(|e| format!("Open dialog failed: {e}"))?;
    let Some(path) = picked else {
        return Ok(None);
    };
    let meta =
        std::fs::metadata(&path).map_err(|e| format!("Could not read backup metadata: {e}"))?;
    if meta.len() > 2 * 1024 * 1024 {
        return Err("Backup JSON exceeds 2 MB safety limit.".to_string());
    }
    let bytes = std::fs::read(&path).map_err(|e| format!("Could not read backup file: {e}"))?;
    let bundle: PresetsAndLooksBundle =
        serde_json::from_slice(&bytes).map_err(|e| format!("Invalid backup JSON format: {e}"))?;

    if bundle.custom_presets.len() > 64
        || bundle.saved_looks.len() > 64
        || bundle.named_framing_shots.len() > 64
    {
        return Err("Backup exceeds allowed item count limit (max 64 per section).".to_string());
    }

    let (payload, presets_snap, config_snap) = {
        let mut g = state.inner.lock().await;
        for mut p in bundle.custom_presets {
            p.is_builtin = false;
            if let Some(ex) = g.custom_presets.iter_mut().find(|x| x.id == p.id) {
                *ex = p;
            } else if g.custom_presets.len() < 64 {
                g.custom_presets.push(p);
            }
        }
        let presets_snap = (g.custom_presets.clone(), next_presets_write_gen());
        let mut all = builtin_presets();
        all.extend(g.custom_presets.clone());
        g.all_presets = all;

        for look in bundle.saved_looks {
            if let Some(ex) = g
                .config
                .saved_looks
                .iter_mut()
                .find(|x| x.name.eq_ignore_ascii_case(&look.name))
            {
                *ex = look;
            } else if g.config.saved_looks.len() < 64 {
                g.config.saved_looks.push(look);
            }
        }
        for shot in bundle.named_framing_shots {
            if let Some(ex) = g
                .config
                .named_framing_shots
                .iter_mut()
                .find(|x| x.id == shot.id || x.name.eq_ignore_ascii_case(&shot.name))
            {
                *ex = shot;
            } else if g.config.named_framing_shots.len() < 64 {
                g.config.named_framing_shots.push(shot);
            }
        }
        let config_snap = g.take_config_snapshot();
        let entry = g.push_log(
            "success",
            "Imported presets, color looks, and framing shots.",
        );
        let _ = app.emit("studio://log", &entry);
        (g.to_bootstrap_payload(), presets_snap, config_snap)
    };
    spawn_persist_custom_presets(presets_snap.0, presets_snap.1);
    if let Some((cfg, gen)) = config_snap {
        spawn_persist_config_snapshot(cfg, gen);
    }
    Ok(Some(payload))
}
