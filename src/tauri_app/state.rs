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
    DeviceProfile, EncoderInfo, FramingShot, HotkeyConfig, PhoneHealth, PhotoFileItem, PresetItem,
    ProbeResult, RecordingFileItem, ResolvedBinaries, SavedColorLook, StudioSettings, WindowMode,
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

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LogEntry {
    pub timestamp: String,
    pub level: String,
    pub message: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BootstrapPayload {
    pub app_version: String,
    pub config: AppConfig,
    pub settings: StudioSettings,
    pub binaries: ResolvedBinaries,
    pub all_presets: Vec<PresetItem>,
    pub custom_preset_ids: Vec<String>,
    pub active_preset_id: String,
    pub devices: Vec<DeviceInfo>,
    pub phone_status_label: String,
    pub tools_status_label: String,
    pub probed_cameras: Vec<CameraInfo>,
    pub probed_video_encoders: Vec<EncoderInfo>,
    pub probed_audio_encoders: Vec<EncoderInfo>,
    pub probe_summary: String,
    pub raw_probe_output: String,
    pub is_running: bool,
    pub is_recording: bool,
    pub session_status_text: String,
    pub elapsed_seconds: u64,
    pub obs_connected: bool,
    pub obs_status_label: String,
    pub obs_sources: Vec<String>,
    pub recordings: Vec<RecordingFileItem>,
    pub photos: Vec<PhotoFileItem>,
    pub launched_without_obs: bool,
    pub photo_stream_ws_url: String,
    pub mirror_stream_ws_url: String,
    pub command_preview: BuiltCommand,
    pub has_pending_heavy_changes: bool,
    pub output_preview: String,
    pub show_setup: bool,
    pub custom_mascot_data_url: Option<String>,
    pub preview_customization: PreviewCustomizationPayload,
    pub saved_looks: Vec<SavedColorLook>,
    pub remember_per_device: bool,
    pub phone_health: Option<PhoneHealth>,
    pub tour_dir: Option<String>,
    pub logs: Vec<LogEntry>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ObsOutputStatusPayload {
    pub virtual_cam: bool,
    pub recording: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct PreviewCustomizationPayload {
    pub has_custom_preview: bool,
    pub custom_preview_name: String,
    pub custom_preview_data_url: String,
    pub custom_preview_bg: String,
    pub use_preview_as_app_icon: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SettingsUpdateAck {
    pub command_preview: BuiltCommand,
    pub has_pending_heavy_changes: bool,
    pub output_preview: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct SessionStatePayload {
    pub is_running: bool,
    pub is_recording: bool,
    pub launched_without_obs: bool,
    pub status_text: String,
    pub has_pending_heavy_changes: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct PhotoCapturePayload {
    pub photo: PhotoFileItem,
    pub preview_data_url: String,
    pub photos: Vec<PhotoFileItem>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ProGradeSyncPayload {
    pub active_lut_path: Option<String>,
    pub obs_synced: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct PickedLutPayload {
    pub path: String,
    pub name: String,
    pub size: usize,
    pub rgb33_b64: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct DevicesPayload {
    pub devices: Vec<DeviceInfo>,
    pub phone_status_label: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct BinariesPayload {
    pub binaries: ResolvedBinaries,
    pub tools_status_label: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct CamerasPayload {
    pub cameras: Vec<CameraInfo>,
    pub video_encoders: Vec<EncoderInfo>,
    pub audio_encoders: Vec<EncoderInfo>,
    pub summary: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct ObsStatePayload {
    pub connected: bool,
    pub label: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct WindowStatePayload {
    pub maximized: bool,
    pub fullscreen: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct PhotoStreamPayload {
    pub active: bool,
    pub ws_url: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct DownloadDonePayload {
    pub ok: bool,
    pub version_tag: String,
    pub binaries: ResolvedBinaries,
    pub tools_status_label: String,
    pub error: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct ReconnectStatePayload {
    pub active: bool,
    pub attempt: u32,
    pub max_attempts: u32,
    pub delay_ms: u64,
    pub reason: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct ExportProgressPayload {
    pub path: String,
    pub out_seconds: f64,
    pub encoder: String,
    pub done: bool,
    pub canceled: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct ObsScenesPayload {
    pub current_scene: String,
    pub scenes: Vec<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct PresetsAndLooksBundle {
    pub version: u32,
    pub custom_presets: Vec<PresetItem>,
    pub saved_looks: Vec<SavedColorLook>,
    pub named_framing_shots: Vec<FramingShot>,
}

#[derive(Debug, Clone)]
pub struct SessionIntent {
    pub skip_obs: bool,
    pub was_photo_stream: bool,
    pub window_title: String,
    pub wireless_target: Option<String>,
}

pub struct InnerState {
    pub config: AppConfig,
    pub settings: StudioSettings,
    pub binaries: ResolvedBinaries,
    pub all_presets: Vec<PresetItem>,
    pub custom_presets: Vec<PresetItem>,
    pub active_preset_id: String,
    pub devices: Vec<DeviceInfo>,
    pub detected_serial: String,
    pub probed_for_serial: String,
    pub is_quick_probing: bool,
    pub probed_cameras: Vec<CameraInfo>,
    pub probed_video_encoders: Vec<EncoderInfo>,
    pub probed_audio_encoders: Vec<EncoderInfo>,
    pub probe_summary: String,
    pub raw_probe_output: String,
    pub live_applied_settings: Option<StudioSettings>,
    pub has_pending_heavy_changes: bool,
    pub is_running: bool,
    pub is_recording: bool,
    pub launched_without_obs: bool,
    pub photo_stream_ws_url: String,
    pub mirror_stream_ws_url: String,
    pub session_status_text: String,
    pub session_started_at: Option<Instant>,
    pub obs_connected: bool,
    pub obs_status_label: String,
    pub obs_sources: Vec<String>,
    pub obs_source_w: i32,
    pub obs_source_h: i32,
    pub last_obs_autoconnect_at: Option<Instant>,
    pub stage_rect: Option<(i32, i32, i32, i32)>,
    pub stage_visible: bool,
    pub show_setup: bool,
    pub logs: VecDeque<LogEntry>,
    pub recordings: Vec<RecordingFileItem>,
    pub photos: Vec<PhotoFileItem>,
    pub custom_mascot_data_url: Option<String>,
    pub active_lut_slot_b: bool,
    pub cached_custom_lut: Option<(String, Arc<CubeLut3D>)>,
    pub phone_health: Option<PhoneHealth>,
    pub tour_dir: Option<PathBuf>,
    pub user_requested_stop: bool,
    pub last_session_intent: Option<SessionIntent>,
    pub mdns_handle: Option<wireless_adb::MdnsBrowserHandle>,
    pub active_qr: Option<wireless_adb::QrPairingSession>,
    pub qr_cancel: Option<Arc<std::sync::atomic::AtomicBool>>,
    pub reconnect_cancel: Option<Arc<std::sync::atomic::AtomicBool>>,
    pub export_cancel: Option<Arc<std::sync::atomic::AtomicBool>>,
    pub tray_force_quit: bool,
}

#[derive(Clone)]
pub struct BackendState {
    pub inner: Arc<Mutex<InnerState>>,
    pub scrcpy_mgr: ScrcpyManager,
    pub photo_stream_mgr: PhotoStreamManager,
    pub window_mirror_mgr: WindowMirrorManager,
    pub obs_ws: ObsWsClient,
    pub dl_tx: mpsc::UnboundedSender<DownloadProgress>,
    pub dock_notify: Arc<Notify>,
    pub minimize_to_tray_on_close: Arc<std::sync::atomic::AtomicBool>,
    pub tray_force_quit: Arc<std::sync::atomic::AtomicBool>,
    pub closing_in_progress: Arc<std::sync::atomic::AtomicBool>,
    pub global_shortcuts_ready: Arc<std::sync::atomic::AtomicBool>,
    pub is_tour_mode: bool,
    pub dock_sync_scheduled: Arc<std::sync::atomic::AtomicBool>,
    pub dock_sync_gen: Arc<std::sync::atomic::AtomicU64>,
}

impl InnerState {
    pub fn new(tour_dir: Option<PathBuf>) -> Self {
        let mut config = storage::load_config();
        let custom_presets = storage::load_custom_presets();
        let mut all_presets = builtin_presets();
        all_presets.extend(custom_presets.clone());

        let settings = config.last_settings.clone().unwrap_or_else(|| {
            all_presets
                .first()
                .map(|p| p.settings.clone())
                .unwrap_or_default()
        });
        let show_setup = if tour_dir.is_some() {
            true
        } else {
            !config.has_completed_setup
        };
        config.last_settings = Some(settings.clone());

        // Instant cached binary validation without spawning subprocesses on bootstrap
        let mut binaries = ResolvedBinaries {
            scrcpy_major: 3,
            ..ResolvedBinaries::default()
        };
        if !config.scrcpy_path.trim().is_empty()
            && std::path::Path::new(config.scrcpy_path.trim()).is_file()
        {
            binaries.scrcpy_path = config.scrcpy_path.trim().to_string();
            binaries.scrcpy_major = 4;
        }
        if !config.adb_path.trim().is_empty()
            && std::path::Path::new(config.adb_path.trim()).is_file()
        {
            binaries.adb_path = config.adb_path.trim().to_string();
        }
        if !config.ffmpeg_path.trim().is_empty()
            && std::path::Path::new(config.ffmpeg_path.trim()).is_file()
        {
            binaries.ffmpeg_path = config.ffmpeg_path.trim().to_string();
        }
        if !config.obs_path.trim().is_empty()
            && std::path::Path::new(config.obs_path.trim()).is_file()
        {
            binaries.obs_path = config.obs_path.trim().to_string();
        }

        Self {
            config,
            settings,
            binaries,
            all_presets,
            custom_presets,
            active_preset_id: "studio-default".to_string(),
            devices: Vec::new(),
            detected_serial: String::new(),
            probed_for_serial: String::new(),
            is_quick_probing: false,
            probed_cameras: Vec::new(),
            probed_video_encoders: Vec::new(),
            probed_audio_encoders: Vec::new(),
            probe_summary: "Probe loads exact camera lenses, resolutions, and hardware encoders from your phone.".to_string(),
            raw_probe_output: String::new(),
            live_applied_settings: None,
            has_pending_heavy_changes: false,
            is_running: false,
            is_recording: false,
            launched_without_obs: false,
            photo_stream_ws_url: String::new(),
            mirror_stream_ws_url: String::new(),
            session_status_text: "Ready".to_string(),
            session_started_at: None,
            obs_connected: false,
            obs_status_label: "OBS Offline".to_string(),
            obs_sources: vec![
                "Window Capture 2".to_string(),
                "Window Capture".to_string(),
                "ScrcpyCam-OBS".to_string(),
            ],
            obs_source_w: 1920,
            obs_source_h: 1200,
            last_obs_autoconnect_at: None,
            stage_rect: None,
            stage_visible: true,
            show_setup,
            logs: VecDeque::with_capacity(200),
            recordings: Vec::new(),
            photos: Vec::new(),
            custom_mascot_data_url: None,
            active_lut_slot_b: false,
            cached_custom_lut: None,
            phone_health: None,
            tour_dir,
            user_requested_stop: false,
            last_session_intent: None,
            mdns_handle: None,
            active_qr: None,
            qr_cancel: None,
            reconnect_cancel: None,
            export_cancel: None,
            tray_force_quit: false,
        }
    }

    pub fn effective_record_dir(&self) -> String {
        if self.config.record_dir.trim().is_empty() {
            storage::default_recordings_dir()
                .to_string_lossy()
                .into_owned()
        } else {
            self.config.record_dir.clone()
        }
    }

    pub fn push_log(&mut self, level: &str, message: impl Into<String>) -> LogEntry {
        let entry = LogEntry {
            timestamp: Local::now().format("%H:%M:%S").to_string(),
            level: level.to_string(),
            message: message.into(),
        };
        if self.logs.len() >= 180 {
            let _ = self.logs.pop_front();
        }
        self.logs.push_back(entry.clone());
        entry
    }

    pub fn build_command_preview(&self) -> BuiltCommand {
        let major = if self.binaries.scrcpy_major > 0 {
            self.binaries.scrcpy_major
        } else {
            4
        };
        let exe = if self.binaries.scrcpy_path.is_empty() {
            "scrcpy.exe"
        } else {
            &self.binaries.scrcpy_path
        };
        let cams = if self.probed_cameras.is_empty() {
            None
        } else {
            Some(self.probed_cameras.as_slice())
        };
        let eff_settings = effective_settings_for_device(&self.settings, &self.detected_serial);
        command_builder::build_scrcpy_command(
            &eff_settings,
            exe,
            &self.effective_record_dir(),
            major,
            None,
            cams,
        )
    }

    /// Snapshots `AppConfig` with the latest `settings` and assigns a monotonic generation
    /// while holding `state.inner.lock()`, so atomic disk writes (`fsync`) run outside the lock
    /// without out-of-order overwrites.
    pub fn take_config_snapshot(&mut self) -> Option<(AppConfig, u64)> {
        if self.tour_dir.is_some() {
            return None;
        }
        self.config.last_settings = Some(self.settings.clone());
        let gen = next_config_write_gen();
        Some((self.config.clone(), gen))
    }

    pub fn save_config_quiet(&mut self) {
        if let Some((cfg, gen)) = self.take_config_snapshot() {
            spawn_persist_config_snapshot(cfg, gen);
        }
    }

    pub fn tools_status_label(&self) -> String {
        let sc = if self.binaries.scrcpy_path.is_empty() {
            "scrcpy missing"
        } else {
            "scrcpy OK"
        };
        let ob = if self.obs_connected {
            "OBS Live"
        } else if !self.binaries.obs_path.is_empty() {
            "OBS OK"
        } else {
            "OBS ?"
        };
        format!("{sc} · {ob}")
    }

    pub fn phone_status_label(&self) -> String {
        if let Some(d) = self.devices.iter().find(|d| d.state == "device") {
            format!("{} · {}", d.model, d.connection_type.to_uppercase())
        } else if let Some(first) = self.devices.first() {
            format!("{} ({})", first.model, first.state)
        } else {
            "No phone plugged in".to_string()
        }
    }

    pub fn to_bootstrap_payload(&self) -> BootstrapPayload {
        let command_preview = self.build_command_preview();
        let has_pending_heavy_changes = evaluate_heavy_changes(
            &self.settings,
            self.live_applied_settings.as_ref(),
            self.is_running,
        );
        let output_preview = compute_output_preview(&self.effective_record_dir(), &self.settings);
        let elapsed_seconds = self.session_started_at.map_or(0, |t| t.elapsed().as_secs());
        let custom_preset_ids = self.custom_presets.iter().map(|p| p.id.clone()).collect();

        let preview_customization =
            build_preview_customization(&self.config, self.custom_mascot_data_url.as_deref());
        let effective_mascot = if preview_customization.has_custom_preview
            && !preview_customization.custom_preview_data_url.is_empty()
        {
            Some(preview_customization.custom_preview_data_url.clone())
        } else {
            self.custom_mascot_data_url.clone()
        };

        BootstrapPayload {
            app_version: env!("CARGO_PKG_VERSION").to_string(),
            config: self.config.clone(),
            settings: self.settings.clone(),
            binaries: self.binaries.clone(),
            all_presets: self.all_presets.clone(),
            custom_preset_ids,
            active_preset_id: self.active_preset_id.clone(),
            devices: self.devices.clone(),
            phone_status_label: self.phone_status_label(),
            tools_status_label: self.tools_status_label(),
            probed_cameras: self.probed_cameras.clone(),
            probed_video_encoders: self.probed_video_encoders.clone(),
            probed_audio_encoders: self.probed_audio_encoders.clone(),
            probe_summary: self.probe_summary.clone(),
            raw_probe_output: self.raw_probe_output.clone(),
            is_running: self.is_running,
            is_recording: self.is_recording,
            session_status_text: self.session_status_text.clone(),
            elapsed_seconds,
            obs_connected: self.obs_connected,
            obs_status_label: self.obs_status_label.clone(),
            obs_sources: self.obs_sources.clone(),
            recordings: self.recordings.clone(),
            photos: self.photos.clone(),
            launched_without_obs: self.launched_without_obs,
            photo_stream_ws_url: self.photo_stream_ws_url.clone(),
            mirror_stream_ws_url: self.mirror_stream_ws_url.clone(),
            command_preview,
            has_pending_heavy_changes,
            output_preview,
            show_setup: self.show_setup,
            custom_mascot_data_url: effective_mascot,
            preview_customization,
            saved_looks: self.config.saved_looks.clone(),
            remember_per_device: self.config.remember_per_device,
            phone_health: self.phone_health.clone(),
            tour_dir: self
                .tour_dir
                .as_ref()
                .map(|p| p.to_string_lossy().into_owned()),
            logs: self.logs.iter().cloned().collect(),
        }
    }
}

#[derive(Default)]
struct OrderedWriteGate {
    last_written_gen: u64,
}

static CONFIG_WRITE_GEN: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
static CONFIG_IO_LOCK: OnceLock<std::sync::Mutex<OrderedWriteGate>> = OnceLock::new();

static PRESETS_WRITE_GEN: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
static PRESETS_IO_LOCK: OnceLock<std::sync::Mutex<OrderedWriteGate>> = OnceLock::new();

pub(crate) fn next_config_write_gen() -> u64 {
    CONFIG_WRITE_GEN.fetch_add(1, std::sync::atomic::Ordering::AcqRel) + 1
}

pub(crate) fn persist_config_snapshot_blocking(config: AppConfig, gen: u64, force_sync: bool) {
    let lock = CONFIG_IO_LOCK.get_or_init(|| std::sync::Mutex::new(OrderedWriteGate::default()));
    let Ok(mut gate) = lock.lock() else {
        return;
    };
    if gen <= gate.last_written_gen {
        return;
    }
    if !force_sync && gen < CONFIG_WRITE_GEN.load(std::sync::atomic::Ordering::Acquire) {
        return;
    }
    let _ = storage::save_config(&config);
    gate.last_written_gen = gen;
}

pub(crate) fn spawn_persist_config_snapshot(config: AppConfig, gen: u64) {
    if let Ok(handle) = tokio::runtime::Handle::try_current() {
        handle.spawn_blocking(move || {
            persist_config_snapshot_blocking(config, gen, false);
        });
    } else {
        persist_config_snapshot_blocking(config, gen, true);
    }
}

pub(crate) fn next_presets_write_gen() -> u64 {
    PRESETS_WRITE_GEN.fetch_add(1, std::sync::atomic::Ordering::AcqRel) + 1
}

pub(crate) fn spawn_persist_custom_presets(presets: Vec<PresetItem>, gen: u64) {
    let write_fn = move || {
        let lock =
            PRESETS_IO_LOCK.get_or_init(|| std::sync::Mutex::new(OrderedWriteGate::default()));
        let Ok(mut gate) = lock.lock() else {
            return;
        };
        if gen <= gate.last_written_gen
            || gen < PRESETS_WRITE_GEN.load(std::sync::atomic::Ordering::Acquire)
        {
            return;
        }
        let _ = storage::save_custom_presets(&presets);
        gate.last_written_gen = gen;
    };
    if let Ok(handle) = tokio::runtime::Handle::try_current() {
        handle.spawn_blocking(write_fn);
    } else {
        write_fn();
    }
}

struct CachedPreviewSvg {
    path: PathBuf,
    modified_nanos: u128,
    byte_len: u64,
    data_url: String,
}

static PREVIEW_SVG_CACHE: OnceLock<std::sync::Mutex<Option<CachedPreviewSvg>>> = OnceLock::new();

pub(crate) fn invalidate_preview_svg_cache() {
    if let Some(lock) = PREVIEW_SVG_CACHE.get() {
        if let Ok(mut guard) = lock.lock() {
            *guard = None;
        }
    }
}

fn cached_preview_svg_data_url(path: &std::path::Path) -> Option<String> {
    let meta = std::fs::metadata(path).ok()?;
    let modified_nanos = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_nanos());
    let byte_len = meta.len();

    let lock = PREVIEW_SVG_CACHE.get_or_init(|| std::sync::Mutex::new(None));
    if let Ok(guard) = lock.lock() {
        if let Some(ref cached) = *guard {
            if cached.path == path
                && cached.modified_nanos == modified_nanos
                && cached.byte_len == byte_len
            {
                return Some(cached.data_url.clone());
            }
        }
    }

    let bytes = std::fs::read(path).ok()?;
    let sanitized = sanitize_svg_bytes(&bytes).ok()?;
    let encoded = base64::engine::general_purpose::STANDARD.encode(&sanitized);
    let data_url = format!("data:image/svg+xml;base64,{encoded}");

    if let Ok(mut guard) = lock.lock() {
        *guard = Some(CachedPreviewSvg {
            path: path.to_path_buf(),
            modified_nanos,
            byte_len,
            data_url: data_url.clone(),
        });
    }
    Some(data_url)
}

pub(crate) fn build_preview_customization(
    config: &AppConfig,
    fallback_mascot: Option<&str>,
) -> PreviewCustomizationPayload {
    let bg = sanitize_hex_bg(&config.custom_preview_bg);
    let path_str = config.custom_preview_svg_path.trim();
    if !path_str.is_empty() {
        let p = PathBuf::from(path_str);
        if let Some(data_url) = cached_preview_svg_data_url(&p) {
            let name = if config.custom_preview_name.trim().is_empty() {
                p.file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("Custom Vector.svg")
                    .to_string()
            } else {
                config.custom_preview_name.clone()
            };
            return PreviewCustomizationPayload {
                has_custom_preview: true,
                custom_preview_name: name,
                custom_preview_data_url: data_url,
                custom_preview_bg: bg,
                use_preview_as_app_icon: config.use_preview_as_app_icon,
            };
        }
    }

    if let Some(url) = fallback_mascot {
        return PreviewCustomizationPayload {
            has_custom_preview: true,
            custom_preview_name: "Custom Mascot".to_string(),
            custom_preview_data_url: url.to_string(),
            custom_preview_bg: bg,
            use_preview_as_app_icon: config.use_preview_as_app_icon,
        };
    }

    PreviewCustomizationPayload {
        has_custom_preview: false,
        custom_preview_name: String::new(),
        custom_preview_data_url: String::new(),
        custom_preview_bg: bg,
        use_preview_as_app_icon: config.use_preview_as_app_icon,
    }
}

pub(crate) fn apply_png_bytes_as_window_icon(
    window: &tauri::Window,
    png_bytes: &[u8],
) -> Result<(u32, u32), String> {
    let (rgba, w, h) = storage::decode_png_rgba(png_bytes)?;
    let icon = tauri::image::Image::new_owned(rgba, w, h);
    window
        .set_icon(icon)
        .map_err(|e| format!("Could not update live window icon: {e}"))?;
    Ok((w, h))
}

pub fn load_custom_mascot_data_url() -> Option<String> {
    let candidates = [
        storage::app_data_root().join("assets").join("mascot"),
        storage::app_root_dir().join("assets").join("mascot"),
    ];
    let mut custom_images = Vec::new();
    for dir in candidates {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let p = entry.path();
            if !p.is_file() {
                continue;
            }
            let name = p
                .file_name()
                .and_then(|n| n.to_str())
                .map(str::to_lowercase)
                .unwrap_or_default();
            if name == "default.svg" {
                continue;
            }
            let mime = if name.ends_with(".png") {
                Some("image/png")
            } else if name.ends_with(".jpg") || name.ends_with(".jpeg") {
                Some("image/jpeg")
            } else if name.ends_with(".webp") {
                Some("image/webp")
            } else if name.ends_with(".svg") {
                Some("image/svg+xml")
            } else {
                None
            };
            if let Some(m) = mime {
                custom_images.push((p, m));
            }
        }
        if !custom_images.is_empty() {
            break;
        }
    }
    custom_images.sort_by(|a, b| a.0.cmp(&b.0));
    let (path, mime) = custom_images.first()?;
    let bytes = std::fs::read(path).ok()?;
    let safe_bytes = if *mime == "image/svg+xml" {
        sanitize_svg_bytes(&bytes).ok()?
    } else {
        bytes
    };
    let b64 = base64::engine::general_purpose::STANDARD.encode(safe_bytes);
    Some(format!("data:{mime};base64,{b64}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inner_state_bootstrap_and_setup_toggle_behave_cleanly() {
        let mut st = InnerState::new(None);
        st.settings.record_format = "mp4".to_string();
        let entry = st.push_log("info", "Booted core");
        assert_eq!(entry.level, "info");
        let payload = st.to_bootstrap_payload();
        assert!(!payload.all_presets.is_empty());
        assert!(!payload.command_preview.args.is_empty());
        assert_eq!(payload.logs.len(), 1);
    }
}
