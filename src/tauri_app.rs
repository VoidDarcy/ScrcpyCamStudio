use crate::app_updater::{self, AppUpdateInfo, AppUpdateProgress};
use crate::binary_finder;
use crate::color_grade::{self, CubeLut3D};
use crate::command_builder::{self, BuiltCommand};
use crate::models::{
    builtin_presets, AppConfig, CameraInfo, CameraMode, ColorGradeSettings, DeviceInfo,
    DeviceProfile, EncoderInfo, PhoneHealth, PhotoFileItem, PresetItem, ProbeResult,
    RecordingFileItem, ResolvedBinaries, SavedColorLook, StudioSettings, WindowMode,
};
use crate::obs_ws::{ObsCropMath, ObsEvent, ObsWsClient};
use crate::photo_stream::{PhotoStreamEvent, PhotoStreamManager};
use crate::platform;
use crate::process_controller::{self, ScrcpyManager, SessionEvent};
use crate::scrcpy_downloader::{self, DownloadProgress};
use crate::storage;
use crate::window_mirror::{WindowMirrorEvent, WindowMirrorManager};
use crate::wireless_adb;
use base64::Engine as _;
use chrono::Local;
use regex::{Regex, RegexBuilder};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter, Manager, WindowEvent};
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
struct SessionStatePayload {
    is_running: bool,
    is_recording: bool,
    launched_without_obs: bool,
    status_text: String,
    has_pending_heavy_changes: bool,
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
struct DevicesPayload {
    devices: Vec<DeviceInfo>,
    phone_status_label: String,
}

#[derive(Debug, Clone, Serialize)]
struct BinariesPayload {
    binaries: ResolvedBinaries,
    tools_status_label: String,
}

#[derive(Debug, Clone, Serialize)]
struct CamerasPayload {
    cameras: Vec<CameraInfo>,
    video_encoders: Vec<EncoderInfo>,
    audio_encoders: Vec<EncoderInfo>,
    summary: String,
}

#[derive(Debug, Clone, Serialize)]
struct ObsStatePayload {
    connected: bool,
    label: String,
}

#[derive(Debug, Clone, Serialize)]
struct WindowStatePayload {
    maximized: bool,
    fullscreen: bool,
}

#[derive(Debug, Clone, Serialize)]
struct PhotoStreamPayload {
    active: bool,
    ws_url: String,
}

#[derive(Debug, Clone, Serialize)]
struct DownloadDonePayload {
    ok: bool,
    version_tag: String,
    binaries: ResolvedBinaries,
    tools_status_label: String,
    error: String,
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
}

impl InnerState {
    pub fn new(tour_dir: Option<PathBuf>) -> Self {
        let mut config = storage::load_config();
        let custom_presets = storage::load_custom_presets();
        let mut all_presets = builtin_presets();
        all_presets.extend(custom_presets.clone());

        let settings = config
            .last_settings
            .clone()
            .unwrap_or_else(|| all_presets[0].settings.clone());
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

    pub fn save_config_quiet(&mut self) {
        if self.tour_dir.is_some() {
            return;
        }
        self.config.last_settings = Some(self.settings.clone());
        let _ = storage::save_config(&self.config);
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

fn normalized_capture_orientation_for_photo(val: &str) -> &str {
    let t = val.trim();
    t.strip_prefix("flip").unwrap_or(t)
}

pub fn evaluate_heavy_changes(
    s: &StudioSettings,
    applied: Option<&StudioSettings>,
    is_running: bool,
) -> bool {
    let Some(applied) = applied else {
        return false;
    };
    if !is_running {
        return false;
    }
    let ori_changed = if s.camera_mode == CameraMode::Photo {
        normalized_capture_orientation_for_photo(&s.capture_orientation)
            != normalized_capture_orientation_for_photo(&applied.capture_orientation)
    } else {
        s.capture_orientation != applied.capture_orientation
    };
    s.camera_facing != applied.camera_facing
        || s.camera_select_mode != applied.camera_select_mode
        || s.camera_id != applied.camera_id
        || s.camera_sizing_mode != applied.camera_sizing_mode
        || s.camera_size != applied.camera_size
        || s.camera_ar != applied.camera_ar
        || s.camera_fps != applied.camera_fps
        || s.camera_high_speed != applied.camera_high_speed
        || s.camera_torch_mode != applied.camera_torch_mode
        || ori_changed
        || s.capture_orientation_lock != applied.capture_orientation_lock
        || s.display_orientation != applied.display_orientation
        || (s.angle - applied.angle).abs() > 0.01
        || s.crop_enabled != applied.crop_enabled
        || s.crop != applied.crop
        || s.video_codec != applied.video_codec
        || s.video_bitrate_mbps != applied.video_bitrate_mbps
        || s.audio_enabled != applied.audio_enabled
        || s.audio_source != applied.audio_source
        || s.record_enabled != applied.record_enabled
        || s.record_format != applied.record_format
        || s.extra_args != applied.extra_args
}

pub fn compute_output_preview(record_dir: &str, settings: &StudioSettings) -> String {
    let mut dummy = settings.clone();
    dummy.record_enabled = true;
    command_builder::resolve_record_path(&dummy, record_dir, Local::now())
}

fn sanitize_hex_bg(raw: &str) -> String {
    let t = raw.trim();
    if t.len() == 7 && t.starts_with('#') && t[1..].chars().all(|c| c.is_ascii_hexdigit()) {
        t.to_lowercase()
    } else {
        "#4682b4".to_string()
    }
}

fn capture_device_profile(s: &StudioSettings) -> DeviceProfile {
    DeviceProfile {
        camera_facing: s.camera_facing.clone(),
        camera_id: s.camera_id.clone(),
        camera_ar: s.camera_ar.clone(),
        camera_size: s.camera_size.clone(),
        camera_sizing_mode: s.camera_sizing_mode,
        camera_fps: s.camera_fps,
        capture_orientation: s.capture_orientation.clone(),
        color_grade: s.color_grade.clone(),
    }
}

fn apply_device_profile(s: &mut StudioSettings, p: &DeviceProfile) {
    s.camera_facing = p.camera_facing.clone();
    s.camera_id = p.camera_id.clone();
    s.camera_ar = p.camera_ar.clone();
    s.camera_size = p.camera_size.clone();
    s.camera_sizing_mode = p.camera_sizing_mode;
    s.camera_fps = p.camera_fps;
    s.capture_orientation = p.capture_orientation.clone();
    s.color_grade = p.color_grade.clone();
}

fn sanitize_look_id(name: &str) -> String {
    let slug: String = name
        .to_ascii_lowercase()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect();
    let trimmed = slug.trim_matches('-').to_string();
    let base = if trimmed.is_empty() {
        "look".to_string()
    } else {
        trimmed.chars().take(28).collect()
    };
    format!("{base}-{}", Local::now().timestamp_millis() % 1_000_000)
}

pub fn effective_settings_for_device(
    settings: &StudioSettings,
    detected_serial: &str,
) -> StudioSettings {
    let mut s = settings.clone();
    if s.serial.trim().is_empty() && !detected_serial.trim().is_empty() {
        s.serial = detected_serial.trim().to_string();
    }
    s
}

fn is_safe_svg_ref(val: &str) -> bool {
    let t = val.trim();
    if t.is_empty() || t.starts_with('#') {
        return true;
    }
    let lower = t.to_ascii_lowercase();
    lower.starts_with("data:image/png;")
        || lower.starts_with("data:image/jpeg;")
        || lower.starts_with("data:image/webp;")
}

fn sanitize_svg_bytes(bytes: &[u8]) -> Result<Vec<u8>, String> {
    if bytes.is_empty() {
        return Err("Selected SVG file is empty.".to_string());
    }
    if bytes.len() > 5 * 1024 * 1024 {
        return Err("SVG file must be smaller than 5 MB.".to_string());
    }
    let text =
        std::str::from_utf8(bytes).map_err(|_| "SVG file must be valid UTF-8 text.".to_string())?;
    let lower = text.to_ascii_lowercase();
    if !lower.contains("<svg") {
        return Err("File does not appear to be a valid SVG vector image.".to_string());
    }
    if lower.contains("<!doctype") || lower.contains("<!entity") {
        return Err("SVG files with DOCTYPE or ENTITY declarations are not allowed.".to_string());
    }

    static RX_DANGEROUS_PAIRED: OnceLock<Vec<Option<Regex>>> = OnceLock::new();
    static RX_DANGEROUS_SELF: OnceLock<Vec<Option<Regex>>> = OnceLock::new();
    static RX_ANIMATE_HREF: OnceLock<Option<Regex>> = OnceLock::new();
    static RX_IMAGE_TAG: OnceLock<Option<Regex>> = OnceLock::new();
    static RX_USE_TAG: OnceLock<Option<Regex>> = OnceLock::new();
    static RX_HREF_ATTR: OnceLock<Option<Regex>> = OnceLock::new();
    static RX_EVENT_ATTR: OnceLock<Option<Regex>> = OnceLock::new();
    static RX_CSS_URL: OnceLock<Option<Regex>> = OnceLock::new();

    const BLOCKED_TAGS: [&str; 9] = [
        "script",
        "foreignobject",
        "iframe",
        "object",
        "embed",
        "applet",
        "meta",
        "link",
        "base",
    ];

    let mut clean = text.to_string();

    let paired = RX_DANGEROUS_PAIRED.get_or_init(|| {
        BLOCKED_TAGS
            .iter()
            .map(|t| {
                RegexBuilder::new(&format!(
                    r"<(?:[a-z0-9_-]+:)?{t}\b[^>]*>[\s\S]*?</(?:[a-z0-9_-]+:)?{t}\s*>"
                ))
                .case_insensitive(true)
                .build()
                .ok()
            })
            .collect()
    });
    for rx in paired.iter().flatten() {
        clean = rx.replace_all(&clean, "").into_owned();
    }

    let self_closing = RX_DANGEROUS_SELF.get_or_init(|| {
        BLOCKED_TAGS
            .iter()
            .map(|t| {
                RegexBuilder::new(&format!(r"<(?:[a-z0-9_-]+:)?{t}\b[^>]*/?>"))
                    .case_insensitive(true)
                    .build()
                    .ok()
            })
            .collect()
    });
    for rx in self_closing.iter().flatten() {
        clean = rx.replace_all(&clean, "").into_owned();
    }

    if let Some(rx) = RX_ANIMATE_HREF
        .get_or_init(|| {
            RegexBuilder::new(
                r#"<(?:[a-z0-9_-]+:)?(?:animate|animatetransform|set)\b[^>]*\battributename\s*=\s*(?:"(?:xlink:)?href"|'(?:xlink:)?href'|(?:xlink:)?href)[^>]*?(?:/>|>[\s\S]*?</(?:[a-z0-9_-]+:)?(?:animate|animatetransform|set)\s*>)"#,
            )
            .case_insensitive(true)
            .build()
            .ok()
        })
        .as_ref()
    {
        clean = rx.replace_all(&clean, "").into_owned();
    }

    let rx_href = RX_HREF_ATTR
        .get_or_init(|| {
            RegexBuilder::new(
                r#"(?P<prefix>\s+(?:xlink:href|href|src|formaction|action)\s*=\s*)(?:"(?P<dq>[^"]*)"|'(?P<sq>[^']*)'|(?P<uq>[^\s>]+))"#,
            )
            .case_insensitive(true)
            .build()
            .ok()
        })
        .as_ref();

    if let Some(rx_img) = RX_IMAGE_TAG
        .get_or_init(|| {
            RegexBuilder::new(
                r"<(?:[a-z0-9_-]+:)?image\b[^>]*(?:/>|>[\s\S]*?</(?:[a-z0-9_-]+:)?image\s*>)",
            )
            .case_insensitive(true)
            .build()
            .ok()
        })
        .as_ref()
    {
        clean = rx_img
            .replace_all(&clean, |caps: &regex::Captures<'_>| {
                let tag = caps.get(0).map_or("", |m| m.as_str());
                let Some(hrx) = rx_href else {
                    return String::new();
                };
                for hcap in hrx.captures_iter(tag) {
                    let val = hcap
                        .name("dq")
                        .or_else(|| hcap.name("sq"))
                        .or_else(|| hcap.name("uq"))
                        .map_or("", |m| m.as_str());
                    if !is_safe_svg_ref(val) {
                        return String::new();
                    }
                }
                tag.to_string()
            })
            .into_owned();
    }

    if let Some(rx_use) = RX_USE_TAG
        .get_or_init(|| {
            RegexBuilder::new(
                r"<(?:[a-z0-9_-]+:)?use\b[^>]*(?:/>|>[\s\S]*?</(?:[a-z0-9_-]+:)?use\s*>)",
            )
            .case_insensitive(true)
            .build()
            .ok()
        })
        .as_ref()
    {
        clean = rx_use
            .replace_all(&clean, |caps: &regex::Captures<'_>| {
                let tag = caps.get(0).map_or("", |m| m.as_str());
                let Some(hrx) = rx_href else {
                    return String::new();
                };
                for hcap in hrx.captures_iter(tag) {
                    let val = hcap
                        .name("dq")
                        .or_else(|| hcap.name("sq"))
                        .or_else(|| hcap.name("uq"))
                        .map_or("", |m| m.as_str())
                        .trim();
                    if !val.is_empty() && !val.starts_with('#') {
                        return String::new();
                    }
                }
                tag.to_string()
            })
            .into_owned();
    }

    if let Some(rx_ev) = RX_EVENT_ATTR
        .get_or_init(|| {
            RegexBuilder::new(r#"\s+on[a-z0-9_-]*\s*=\s*(?:"[^"]*"|'[^']*'|[^\s>]+)"#)
                .case_insensitive(true)
                .build()
                .ok()
        })
        .as_ref()
    {
        clean = rx_ev.replace_all(&clean, "").into_owned();
    }

    if let Some(hrx) = rx_href {
        clean = hrx
            .replace_all(&clean, |caps: &regex::Captures<'_>| {
                let val = caps
                    .name("dq")
                    .or_else(|| caps.name("sq"))
                    .or_else(|| caps.name("uq"))
                    .map_or("", |m| m.as_str());
                if is_safe_svg_ref(val) {
                    caps.get(0).map_or("", |m| m.as_str()).to_string()
                } else {
                    String::new()
                }
            })
            .into_owned();
    }

    if let Some(rx_url) = RX_CSS_URL
        .get_or_init(|| {
            RegexBuilder::new(r#"url\(\s*(?:"([^"]*)"|'([^']*)'|([^)]*))\s*\)"#)
                .case_insensitive(true)
                .build()
                .ok()
        })
        .as_ref()
    {
        clean = rx_url
            .replace_all(&clean, |caps: &regex::Captures<'_>| {
                let target = caps
                    .get(1)
                    .or_else(|| caps.get(2))
                    .or_else(|| caps.get(3))
                    .map_or("", |m| m.as_str())
                    .trim();
                if is_safe_svg_ref(target) {
                    caps.get(0).map_or("", |m| m.as_str()).to_string()
                } else {
                    "none".to_string()
                }
            })
            .into_owned();
    }

    if !clean.to_ascii_lowercase().contains("<svg") {
        return Err("SVG content was invalid after security sanitization.".to_string());
    }
    Ok(clean.into_bytes())
}

fn build_preview_customization(
    config: &AppConfig,
    fallback_mascot: Option<&str>,
) -> PreviewCustomizationPayload {
    let bg = sanitize_hex_bg(&config.custom_preview_bg);
    let path_str = config.custom_preview_svg_path.trim();
    if !path_str.is_empty() {
        let p = PathBuf::from(path_str);
        if let Ok(bytes) = std::fs::read(&p) {
            if let Ok(sanitized) = sanitize_svg_bytes(&bytes) {
                let encoded = base64::engine::general_purpose::STANDARD.encode(&sanitized);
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
                    custom_preview_data_url: format!("data:image/svg+xml;base64,{encoded}"),
                    custom_preview_bg: bg,
                    use_preview_as_app_icon: config.use_preview_as_app_icon,
                };
            }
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

fn apply_png_bytes_as_window_icon(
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

async fn ensure_scrcpy_downloaded(
    app: &AppHandle,
    state: &BackendState,
) -> Result<ResolvedBinaries, String> {
    let tx = state.dl_tx.clone();
    match scrcpy_downloader::download_latest_scrcpy(storage::default_tools_dir(), Some(tx)).await {
        Ok(dl) => {
            let cfg = {
                let mut g = state.inner.lock().await;
                g.config.scrcpy_path = dl.scrcpy_path.clone();
                if !dl.adb_path.trim().is_empty() {
                    g.config.adb_path = dl.adb_path.clone();
                }
                g.save_config_quiet();
                g.config.clone()
            };
            let bins = binary_finder::detect_all(&cfg).await;
            let (label, entry) = {
                let mut g = state.inner.lock().await;
                g.binaries = bins.clone();
                let entry = g.push_log(
                    "success",
                    format!("Installed scrcpy {} automatically!", dl.version_tag),
                );
                (g.tools_status_label(), entry)
            };
            let _ = app.emit("studio://log", &entry);
            let _ = app.emit(
                "studio://binaries",
                &BinariesPayload {
                    binaries: bins.clone(),
                    tools_status_label: label.clone(),
                },
            );
            let _ = app.emit(
                "studio://download-done",
                &DownloadDonePayload {
                    ok: true,
                    version_tag: dl.version_tag,
                    binaries: bins.clone(),
                    tools_status_label: label,
                    error: String::new(),
                },
            );
            Ok(bins)
        }
        Err(err) => {
            let msg = err.to_string();
            let (bins, label, entry) = {
                let mut g = state.inner.lock().await;
                let entry = g.push_log("error", format!("scrcpy download failed: {msg}"));
                (g.binaries.clone(), g.tools_status_label(), entry)
            };
            let _ = app.emit("studio://log", &entry);
            let _ = app.emit(
                "studio://download-done",
                &DownloadDonePayload {
                    ok: false,
                    version_tag: String::new(),
                    binaries: bins,
                    tools_status_label: label,
                    error: msg.clone(),
                },
            );
            Err(msg)
        }
    }
}

fn host_hwnd_from_app(app: &AppHandle) -> isize {
    #[cfg(windows)]
    {
        app.get_webview_window("main")
            .and_then(|win| win.hwnd().ok())
            .map_or(0, |h| h.0 as isize)
    }
    #[cfg(not(windows))]
    {
        let _ = app;
        0
    }
}

async fn sync_dock_now(app: &AppHandle, state: &BackendState) {
    let (is_running, mode, show_setup, stage_rect, stage_visible) = {
        let g = state.inner.lock().await;
        (
            g.is_running,
            g.settings.camera_window_mode,
            g.show_setup,
            g.stage_rect,
            g.stage_visible,
        )
    };
    if !is_running || mode != WindowMode::Embed {
        platform::clear_host_dock_lock();
        return;
    }
    let host_hwnd = host_hwnd_from_app(app);
    if host_hwnd == 0 {
        return;
    }
    let minimized = platform::is_host_minimized(host_hwnd);
    let (sx, sy, sw, sh) = match stage_rect {
        Some((rx, ry, rw, rh)) if rw > 80 && rh > 80 => {
            platform::client_rect_to_screen_rect(host_hwnd, rx, ry, rw, rh)
        }
        _ => platform::compute_stage_screen_rect(host_hwnd),
    };
    let show = !show_setup && stage_visible;
    if let Some((cam_hwnd, geom)) = state.scrcpy_mgr.docked_hwnd_and_geom().await {
        platform::update_host_dock_lock(cam_hwnd, geom, stage_rect, show);
        state
            .scrcpy_mgr
            .align_docked(host_hwnd, sx, sy, sw, sh, show, minimized)
            .await;
    } else if !minimized && show {
        let _ = state
            .scrcpy_mgr
            .embed_camera_window(host_hwnd, sx, sy, sw, sh)
            .await;
        if let Some((cam_hwnd, geom)) = state.scrcpy_mgr.docked_hwnd_and_geom().await {
            platform::update_host_dock_lock(cam_hwnd, geom, stage_rect, show);
        }
    } else {
        platform::clear_host_dock_lock();
    }
}

async fn connect_obs_client(state: &BackendState) -> bool {
    let (use_remote, host, port, password, use_wss, obs_path) = {
        let g = state.inner.lock().await;
        (
            g.settings.obs_use_remote,
            g.settings.obs_host.clone(),
            g.settings.obs_port,
            g.settings.obs_password.clone(),
            g.settings.obs_use_wss,
            g.binaries.obs_path.clone(),
        )
    };
    if use_remote {
        state
            .obs_ws
            .connect_with_tls(&host, port, &password, use_wss)
            .await
    } else {
        let exe_opt = (!obs_path.trim().is_empty()).then_some(obs_path.as_str());
        state.obs_ws.connect_auto_with_exe(exe_opt).await
    }
}

async fn connect_and_sync_obs(app: &AppHandle, state: &BackendState) -> (bool, Vec<String>) {
    let ok = connect_obs_client(state).await;
    let sources = if ok {
        state.obs_ws.get_video_input_names().await
    } else {
        Vec::new()
    };

    let (win_title, cur_target, has_match) = {
        let g = state.inner.lock().await;
        let target = g.settings.obs_target_source.clone();
        let matched = sources
            .iter()
            .any(|n| n.eq_ignore_ascii_case(target.trim()));
        (g.settings.window_title.clone(), target, matched)
    };

    let auto_matched = if ok && !has_match {
        state
            .obs_ws
            .find_scrcpy_window_capture_source(&win_title)
            .await
    } else {
        None
    };

    let target_for_dims = auto_matched.as_deref().unwrap_or(&cur_target).to_string();
    let (sw, sh) = if ok && !target_for_dims.trim().is_empty() {
        state.obs_ws.get_source_dimensions(&target_for_dims).await
    } else {
        (1920, 1200)
    };

    let (settings_for_sync, out_sources, matched_log) = {
        let mut g = state.inner.lock().await;
        g.obs_connected = ok;
        g.obs_status_label = if ok {
            "OBS Live".to_string()
        } else {
            "OBS Offline".to_string()
        };
        if !sources.is_empty() {
            g.obs_sources = sources.clone();
        }
        g.obs_source_w = sw;
        g.obs_source_h = sh;
        let mut mlog = None;
        if let Some(ref matched) = auto_matched {
            g.settings.obs_target_source = matched.clone();
            g.save_config_quiet();
            mlog = Some(g.push_log("info", format!("Auto-matched OBS camera source: {matched}")));
            let _ = app.emit("studio://settings-sync", &g.settings);
        }
        let _ = app.emit(
            "studio://obs",
            &ObsStatePayload {
                connected: g.obs_connected,
                label: g.obs_status_label.clone(),
            },
        );
        let _ = app.emit("studio://obs-sources", &g.obs_sources);
        let _ = app.emit(
            "studio://binaries",
            &BinariesPayload {
                binaries: g.binaries.clone(),
                tools_status_label: g.tools_status_label(),
            },
        );
        (g.settings.clone(), g.obs_sources.clone(), mlog)
    };
    if let Some(entry) = matched_log {
        let _ = app.emit("studio://log", &entry);
    }

    if ok {
        let _ = commands::sync_obs_pro_grade_inner(Some(app), state, &settings_for_sync).await;
        let b = settings_for_sync.obs_color_brightness;
        let c = settings_for_sync.obs_color_contrast;
        let s_sat = settings_for_sync.obs_color_saturation;
        let color_en = b.abs() > 0.005 || c.abs() > 0.005 || s_sat.abs() > 0.005;
        if color_en {
            let _ = state
                .obs_ws
                .ensure_and_set_filter(
                    &settings_for_sync.obs_target_source,
                    "ScrcpyStudio Color",
                    "color_filter",
                    json!({ "brightness": b, "contrast": c, "saturation": s_sat }),
                    true,
                )
                .await;
        }
        let crop = ObsCropMath::compute_crop(
            sw,
            sh,
            settings_for_sync.live_zoom,
            settings_for_sync.live_pan_x,
            settings_for_sync.live_pan_y,
            settings_for_sync.live_crop_left,
            settings_for_sync.live_crop_right,
            settings_for_sync.live_crop_top,
            settings_for_sync.live_crop_bottom,
        );
        let crop_en = crop.left > 0 || crop.right > 0 || crop.top > 0 || crop.bottom > 0;
        if crop_en {
            let _ = state
                .obs_ws
                .ensure_and_set_filter(
                    &settings_for_sync.obs_target_source,
                    "ScrcpyStudio Crop",
                    "crop_filter",
                    json!({
                        "left": crop.left,
                        "right": crop.right,
                        "top": crop.top,
                        "bottom": crop.bottom,
                    }),
                    true,
                )
                .await;
        }
    }

    (ok, out_sources)
}

fn spawn_obs_autoconnect_retry(app: AppHandle, state: BackendState) {
    tauri::async_runtime::spawn(async move {
        for attempt in 0..8 {
            if state.obs_ws.is_connected() {
                let settings = { state.inner.lock().await.settings.clone() };
                let _ = commands::sync_obs_pro_grade_inner(Some(&app), &state, &settings).await;
                return;
            }
            if attempt > 0 {
                tokio::time::sleep(Duration::from_millis(1500)).await;
            } else {
                tokio::time::sleep(Duration::from_millis(900)).await;
            }
            let (ok, _) = connect_and_sync_obs(&app, &state).await;
            if ok {
                return;
            }
        }
    });
}

async fn apply_devices_update(
    app: &AppHandle,
    state: &BackendState,
    devices: Vec<DeviceInfo>,
    silent: bool,
) {
    let (should_probe, target_serial, settings_clone, bins_clone, changed, query_health_adb) = {
        let mut g = state.inner.lock().await;
        let changed = g.devices != devices;
        g.devices = devices;
        let active = g.devices.iter().find(|d| d.state == "device").cloned();
        if let Some(dev) = active {
            let new_serial = dev.serial.clone();
            let serial_changed = g.detected_serial != new_serial;
            g.detected_serial = new_serial.clone();
            if serial_changed && g.config.remember_per_device {
                if let Some(profile) = g.config.device_profiles.get(&new_serial).cloned() {
                    apply_device_profile(&mut g.settings, &profile);
                    let _ = app.emit("studio://settings-sync", &g.settings);
                    let entry =
                        g.push_log("info", format!("Restored saved profile for {}", dev.model));
                    let _ = app.emit("studio://log", &entry);
                }
            }
            if serial_changed && !silent {
                let entry = g.push_log(
                    "success",
                    format!(
                        "Found phone: {} [{}]",
                        dev.model,
                        dev.connection_type.to_uppercase()
                    ),
                );
                let _ = app.emit("studio://log", &entry);
            }
            let do_probe = (g.probed_for_serial != new_serial || g.probed_cameras.is_empty())
                && !g.is_quick_probing
                && !g.binaries.scrcpy_path.is_empty();
            if do_probe {
                g.is_quick_probing = true;
            }
            let payload = DevicesPayload {
                devices: g.devices.clone(),
                phone_status_label: g.phone_status_label(),
            };
            if changed {
                let _ = app.emit("studio://devices", &payload);
            }
            let adb_for_health =
                if serial_changed && g.tour_dir.is_none() && !g.binaries.adb_path.trim().is_empty()
                {
                    Some(g.binaries.adb_path.clone())
                } else {
                    None
                };
            (
                do_probe,
                new_serial,
                effective_settings_for_device(&g.settings, &g.detected_serial),
                g.binaries.clone(),
                changed,
                adb_for_health,
            )
        } else {
            g.detected_serial.clear();
            g.probed_for_serial.clear();
            g.phone_health = None;
            let _ = app.emit("studio://phone-health", &Option::<PhoneHealth>::None);
            if !g.probed_cameras.is_empty() {
                g.probed_cameras.clear();
            }
            if !silent {
                let entry = g.push_log(
                    "warn",
                    "No ADB devices detected. Check USB cable & USB Debugging.",
                );
                let _ = app.emit("studio://log", &entry);
            }
            if changed {
                let payload = DevicesPayload {
                    devices: g.devices.clone(),
                    phone_status_label: g.phone_status_label(),
                };
                let _ = app.emit("studio://devices", &payload);
            }
            (
                false,
                String::new(),
                g.settings.clone(),
                g.binaries.clone(),
                changed,
                None,
            )
        }
    };

    if let Some(adb_path) = query_health_adb {
        let serial_for_health = target_serial.clone();
        let app_h = app.clone();
        let st_h = state.clone();
        tauri::async_runtime::spawn(async move {
            let health =
                process_controller::query_phone_health(&adb_path, &serial_for_health).await;
            if health.battery_pct.is_some() || health.temp_c.is_some() {
                let mut g = st_h.inner.lock().await;
                if g.detected_serial == serial_for_health {
                    g.phone_health = Some(health.clone());
                    let _ = app_h.emit("studio://phone-health", &Some(health));
                }
            }
        });
    }

    let _ = changed;
    if should_probe {
        let cams = process_controller::probe_cameras_quick(&settings_clone, &bins_clone).await;
        let mut g = state.inner.lock().await;
        g.is_quick_probing = false;
        if g.detected_serial == target_serial {
            g.probed_for_serial = target_serial;
            let count = cams.len();
            g.probed_cameras = cams.clone();
            let summary = if count > 0 {
                format!("Auto-detected {count} camera lens(es) & resolutions.")
            } else {
                g.probe_summary.clone()
            };
            g.probe_summary = summary.clone();
            if count > 0 {
                let entry = g.push_log(
                    "info",
                    format!("Auto-detected {count} camera lens(es) & supported resolutions."),
                );
                let _ = app.emit("studio://log", &entry);
            }
            let _ = app.emit(
                "studio://cameras",
                &CamerasPayload {
                    cameras: cams,
                    video_encoders: g.probed_video_encoders.clone(),
                    audio_encoders: g.probed_audio_encoders.clone(),
                    summary,
                },
            );
        }
    }
}

#[allow(clippy::too_many_lines)]
mod commands {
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
    pub async fn skip_setup(
        state: tauri::State<'_, BackendState>,
    ) -> Result<BootstrapPayload, String> {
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
        let _ = storage::save_custom_presets(&g.custom_presets);
        let mut all = builtin_presets();
        all.extend(g.custom_presets.clone());
        g.all_presets = all;
        g.active_preset_id = id;
        g.settings = settings;
        g.save_config_quiet();
        let entry = g.push_log("success", format!("Saved custom preset: {trimmed}"));
        let _ = app.emit("studio://log", &entry);
        Ok(g.to_bootstrap_payload())
    }

    #[allow(clippy::unwrap_used, clippy::expect_used)]
    #[tauri::command]
    pub async fn delete_custom_preset(
        app: AppHandle,
        state: tauri::State<'_, BackendState>,
        preset_id: String,
    ) -> Result<BootstrapPayload, String> {
        let mut g = state.inner.lock().await;
        let before = g.custom_presets.len();
        g.custom_presets.retain(|p| p.id != preset_id);
        if g.custom_presets.len() == before {
            return Err("Built-in presets cannot be deleted.".to_string());
        }
        let _ = storage::save_custom_presets(&g.custom_presets);
        let mut all = builtin_presets();
        all.extend(g.custom_presets.clone());
        g.all_presets = all;
        g.active_preset_id = "studio-default".to_string();
        let entry = g.push_log("info", "Deleted custom preset.");
        let _ = app.emit("studio://log", &entry);
        Ok(g.to_bootstrap_payload())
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

    async fn load_or_cached_custom_lut(state: &BackendState, path: &str) -> Option<Arc<CubeLut3D>> {
        let trimmed = path.trim();
        if trimmed.is_empty() {
            return None;
        }
        {
            let g = state.inner.lock().await;
            if let Some((cached_path, lut)) = &g.cached_custom_lut {
                if cached_path == trimmed {
                    return Some(Arc::clone(lut));
                }
            }
        }
        let owned = trimmed.to_string();
        let loaded = tokio::task::spawn_blocking(move || {
            color_grade::load_cube_file(std::path::Path::new(&owned))
        })
        .await
        .ok()
        .and_then(Result::ok)?;
        let arc = Arc::new(loaded);
        let mut g = state.inner.lock().await;
        g.cached_custom_lut = Some((trimmed.to_string(), Arc::clone(&arc)));
        Some(arc)
    }

    pub(super) async fn sync_obs_pro_grade_inner(
        app: Option<&AppHandle>,
        state: &BackendState,
        settings: &StudioSettings,
    ) -> Result<(Option<String>, bool), String> {
        let mut effective_source = settings.obs_target_source.clone();
        if state.obs_ws.is_connected() {
            let known_match = {
                let g = state.inner.lock().await;
                g.obs_sources
                    .iter()
                    .any(|n| n.eq_ignore_ascii_case(effective_source.trim()))
            };
            if !known_match {
                if let Some(matched) = state
                    .obs_ws
                    .find_scrcpy_window_capture_source(&settings.window_title)
                    .await
                {
                    effective_source = matched.clone();
                    let mut g = state.inner.lock().await;
                    g.settings.obs_target_source = matched.clone();
                    g.save_config_quiet();
                    if let Some(h) = app {
                        let _ = h.emit("studio://settings-sync", &g.settings);
                    }
                }
            }
        }

        if !settings.color_grade.is_active() {
            if state.obs_ws.is_connected() {
                let resp = state
                    .obs_ws
                    .ensure_and_set_filter(
                        &effective_source,
                        "ScrcpyStudio Pro LUT",
                        "clut_filter",
                        json!({ "clut_amount": 1.0 }),
                        false,
                    )
                    .await;
                return Ok((None, resp.ok));
            }
            return Ok((None, false));
        }

        let custom_lut = if settings
            .color_grade
            .lut_preset
            .eq_ignore_ascii_case("custom")
        {
            load_or_cached_custom_lut(state, &settings.color_grade.custom_lut_path).await
        } else {
            None
        };

        let slot_b = {
            let mut g = state.inner.lock().await;
            g.active_lut_slot_b = !g.active_lut_slot_b;
            g.active_lut_slot_b
        };
        let filename = if slot_b {
            "active_grade_b.cube"
        } else {
            "active_grade_a.cube"
        };
        let lut_path = storage::luts_dir().join(filename);
        let lut_path_clone = lut_path.clone();
        let grade_clone = settings.color_grade.clone();
        let custom_clone = custom_lut.clone();
        tokio::task::spawn_blocking(move || {
            color_grade::write_cube_file(&lut_path_clone, &grade_clone, custom_clone.as_deref(), 33)
        })
        .await
        .map_err(|e| format!("LUT worker failed: {e}"))?
        .map_err(|e| e.to_string())?;

        let lut_str = lut_path.to_string_lossy().into_owned();
        let obs_synced = if state.obs_ws.is_connected() {
            let resp = state
                .obs_ws
                .ensure_and_set_filter(
                    &effective_source,
                    "ScrcpyStudio Pro LUT",
                    "clut_filter",
                    json!({
                        "image_path": lut_str,
                        "clut_amount": 1.0,
                    }),
                    true,
                )
                .await;
            if !resp.ok {
                let msg = format!(
                    "[obs] Pro LUT filter failed on '{effective_source}': {}",
                    if resp.comment.is_empty() {
                        "target OBS source not found".to_string()
                    } else {
                        resp.comment
                    }
                );
                let entry = state.inner.lock().await.push_log("warn", msg);
                if let Some(h) = app {
                    let _ = h.emit("studio://log", &entry);
                }
            }
            resp.ok
        } else {
            false
        };
        Ok((Some(lut_str), obs_synced))
    }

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

        match process_controller::export_graded_recording(&ffmpeg, &path, &lut_path).await {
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
                let entry = g.push_log("error", msg.clone());
                let _ = app.emit("studio://log", &entry);
                Err(msg)
            }
        }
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
        let bytes = std::fs::read(&src_path)
            .map_err(|e| format!("Could not read selected SVG file: {e}"))?;
        let sanitized = sanitize_svg_bytes(&bytes)?;

        let dest = storage::custom_preview_svg_file();
        std::fs::write(&dest, &sanitized)
            .map_err(|e| format!("Could not save custom preview SVG: {e}"))?;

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
            g.config.custom_preview_svg_path = dest.to_string_lossy().into_owned();
            g.config.custom_preview_name = clean_name.clone();
            g.save_config_quiet();
            let payload =
                build_preview_customization(&g.config, g.custom_mascot_data_url.as_deref());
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

    fn allowed_open_dirs(state_rec_dir: &str) -> Vec<PathBuf> {
        vec![
            PathBuf::from(state_rec_dir),
            storage::default_photos_dir(),
            storage::app_data_root(),
        ]
    }

    #[allow(clippy::unwrap_used, clippy::expect_used)]
    #[tauri::command]
    pub async fn open_path(
        state: tauri::State<'_, BackendState>,
        path: String,
    ) -> Result<(), String> {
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
            storage::OpenTarget::Url(_) => {
                Err("Cannot reveal a URL in the file manager.".to_string())
            }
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
        let canon_file = std::fs::canonicalize(&path)
            .map_err(|_| "Recording file does not exist.".to_string())?;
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

    async fn build_photo_capture_payload(
        app: &AppHandle,
        state: &BackendState,
        out_path: &std::path::Path,
        (width, height): (u32, u32),
        bytes: &[u8],
    ) -> PhotoCapturePayload {
        let preview_data_url = format!(
            "data:image/png;base64,{}",
            base64::engine::general_purpose::STANDARD.encode(bytes)
        );
        let photos_dir = out_path
            .parent()
            .map(std::path::Path::to_path_buf)
            .unwrap_or_else(storage::default_photos_dir);
        let filename = out_path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or_default()
            .to_string();
        let photos = storage::list_photos(&photos_dir);
        let photo = photos
            .iter()
            .find(|p| p.name == filename)
            .cloned()
            .unwrap_or_else(|| PhotoFileItem {
                name: filename,
                full_path: out_path.to_string_lossy().into_owned(),
                extension: "png".to_string(),
                width,
                height,
                size_bytes: u64::try_from(bytes.len()).unwrap_or(0),
                modified_at: Local::now(),
            });

        {
            let mut g = state.inner.lock().await;
            g.photos = photos.clone();
            let entry = g.push_log(
                "success",
                format!("Captured photo: {} ({width}x{height})", photo.name),
            );
            let _ = app.emit("studio://log", &entry);
        }
        let _ = app.emit("studio://photos", &photos);

        PhotoCapturePayload {
            photo,
            preview_data_url,
            photos,
        }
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
        let decoder = png::Decoder::new(std::io::Cursor::new(&bytes));
        let reader = decoder
            .read_info()
            .map_err(|e| format!("Corrupt PNG image header: {e}"))?;
        let info = reader.info();
        let (width, height) = (info.width, info.height);

        let photos_dir = storage::default_photos_dir();
        let _ = std::fs::create_dir_all(&photos_dir);
        let filename = format!("Photo_{}.png", Local::now().format("%Y%m%d_%H%M%S_%3f"));
        let out_path = photos_dir.join(&filename);
        std::fs::write(&out_path, &bytes)
            .map_err(|e| format!("Could not save captured photo: {e}"))?;

        Ok(
            build_photo_capture_payload(&app, state.inner(), &out_path, (width, height), &bytes)
                .await,
        )
    }

    #[allow(clippy::unwrap_used, clippy::expect_used)]
    #[tauri::command]
    pub async fn save_captured_photo_raw(
        app: AppHandle,
        state: tauri::State<'_, BackendState>,
        request: tauri::ipc::Request<'_>,
    ) -> Result<PhotoCapturePayload, String> {
        let (grade_cfg, custom_lut_path) = {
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

        let final_bytes = if apply_grade && grade_cfg.is_active() {
            let custom_lut = load_or_cached_custom_lut(state.inner(), &custom_lut_path).await;
            tokio::task::spawn_blocking(move || {
                color_grade::apply_grade_to_png_bytes(&raw_bytes, &grade_cfg, custom_lut.as_deref())
            })
            .await
            .map_err(|e| format!("Photo grading worker failed: {e}"))?
            .map_err(|e| e.to_string())?
        } else {
            raw_bytes
        };

        let decoder = png::Decoder::new(std::io::Cursor::new(&final_bytes));
        let reader = decoder
            .read_info()
            .map_err(|e| format!("Corrupt PNG image header: {e}"))?;
        let info = reader.info();
        let (width, height) = (info.width, info.height);

        let photos_dir = storage::default_photos_dir();
        let _ = std::fs::create_dir_all(&photos_dir);
        let filename = format!("Photo_{}.png", Local::now().format("%Y%m%d_%H%M%S_%3f"));
        let out_path = photos_dir.join(&filename);
        std::fs::write(&out_path, &final_bytes)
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
        let (no_playback, grade_settings) = {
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
            (g.settings.no_playback, g.settings.color_grade.clone())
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
        let filename = format!("Photo_{}.png", Local::now().format("%Y%m%d_%H%M%S_%3f"));
        let out_path = photos_dir.join(&filename);
        let out_clone = out_path.clone();

        let (width, height) =
            tokio::task::spawn_blocking(move || platform::capture_window_png(cam_hwnd, &out_clone))
                .await
                .map_err(|e| format!("Capture worker failed: {e}"))??;

        let mut bytes = std::fs::read(&out_path)
            .map_err(|e| format!("Could not read saved photo for preview: {e}"))?;

        if grade_settings.is_active() {
            let custom_lut = if grade_settings.lut_preset.eq_ignore_ascii_case("custom") {
                load_or_cached_custom_lut(state.inner(), &grade_settings.custom_lut_path).await
            } else {
                None
            };
            let graded = tokio::task::spawn_blocking(move || {
                color_grade::apply_grade_to_png_bytes(
                    &bytes,
                    &grade_settings,
                    custom_lut.as_deref(),
                )
            })
            .await
            .map_err(|e| format!("Photo grading worker failed: {e}"))?
            .map_err(|e| e.to_string())?;
            let _ = std::fs::write(&out_path, &graded);
            bytes = graded;
        }

        Ok(
            build_photo_capture_payload(&app, state.inner(), &out_path, (width, height), &bytes)
                .await,
        )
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
            _ => return Err("Unsupported photo format.".to_string()),
        };
        let bytes =
            std::fs::read(&canon_file).map_err(|e| format!("Could not read photo file: {e}"))?;
        let b64 = base64::engine::general_purpose::STANDARD.encode(bytes);
        Ok(format!("data:{mime};base64,{b64}"))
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
    pub async fn obs_toggle_virtual_cam(
        state: tauri::State<'_, BackendState>,
    ) -> Result<bool, String> {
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
        state.inner.lock().await.save_config_quiet();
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
}

#[allow(clippy::expect_used)]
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
    let inner = Arc::new(Mutex::new(initial_state));
    let backend = BackendState {
        inner,
        scrcpy_mgr,
        photo_stream_mgr,
        window_mirror_mgr,
        obs_ws,
        dl_tx,
        dock_notify,
    };

    let backend_setup = backend.clone();
    tauri::Builder::default()
        .manage(backend.clone())
        .setup(move |app| {
            let handle = app.handle().clone();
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
                            let payload = {
                                let mut g = st_sess.inner.lock().await;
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
                                SessionStatePayload {
                                    is_running: g.is_running,
                                    is_recording: g.is_recording,
                                    launched_without_obs: g.launched_without_obs,
                                    status_text: g.session_status_text.clone(),
                                    has_pending_heavy_changes: g.has_pending_heavy_changes,
                                }
                            };
                            if !running {
                                st_sess.window_mirror_mgr.stop().await;
                            }
                            let _ = h_sess.emit("studio://session", &payload);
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
                            let sess_payload = {
                                let mut g = st_photo.inner.lock().await;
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
                                SessionStatePayload {
                                    is_running: g.is_running,
                                    is_recording: false,
                                    launched_without_obs: g.launched_without_obs,
                                    status_text: g.session_status_text.clone(),
                                    has_pending_heavy_changes: g.has_pending_heavy_changes,
                                }
                            };
                            let _ = h_photo.emit(
                                "studio://photo-stream",
                                &PhotoStreamPayload {
                                    active: running,
                                    ws_url,
                                },
                            );
                            let _ = h_photo.emit("studio://session", &sess_payload);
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
        .on_window_event(move |window, event| {
            let h = window.app_handle().clone();
            let st = window.state::<BackendState>().inner().clone();
            match event {
                WindowEvent::Resized(_) => {
                    let maximized = window.is_maximized().unwrap_or(false);
                    let fullscreen = window.is_fullscreen().unwrap_or(false);
                    let _ = h.emit(
                        "studio://window-state",
                        WindowStatePayload {
                            maximized,
                            fullscreen,
                        },
                    );
                    tauri::async_runtime::spawn(async move {
                        sync_dock_now(&h, &st).await;
                        st.dock_notify.notify_one();
                    });
                }
                WindowEvent::Moved(_) | WindowEvent::Focused(true) => {
                    tauri::async_runtime::spawn(async move {
                        sync_dock_now(&h, &st).await;
                        st.dock_notify.notify_one();
                    });
                }
                WindowEvent::CloseRequested { .. } => {
                    platform::clear_host_dock_lock();
                    tauri::async_runtime::block_on(async {
                        st.inner.lock().await.save_config_quiet();
                        st.window_mirror_mgr.stop().await;
                        st.photo_stream_mgr.stop().await;
                        st.scrcpy_mgr.stop().await;
                        st.obs_ws.disconnect().await;
                    });
                }
                _ => {}
            }
        })
        .invoke_handler(tauri::generate_handler![
            commands::bootstrap_state,
            commands::update_settings,
            commands::complete_setup,
            commands::skip_setup,
            commands::reopen_setup,
            commands::apply_preset,
            commands::save_custom_preset,
            commands::delete_custom_preset,
            commands::scan_devices,
            commands::probe_phone_full,
            commands::start_session,
            commands::stop_session,
            commands::apply_live_changes,
            commands::revert_live_changes,
            commands::open_obs_now,
            commands::sync_stage_rect,
            commands::dock_camera_now,
            commands::undock_camera_now,
            commands::focus_camera_window,
            commands::obs_connect,
            commands::obs_refresh_sources,
            commands::obs_select_source,
            commands::obs_apply_aspect_crop,
            commands::obs_apply_framing,
            commands::obs_apply_color,
            commands::obs_apply_pro_grade,
            commands::pick_lut_file,
            commands::get_custom_lut_texture,
            commands::export_cube_lut,
            commands::export_graded_recording,
            commands::pick_preview_vector,
            commands::upload_preview_vector_content,
            commands::save_preview_customization,
            commands::reset_preview_vector,
            commands::apply_custom_app_icon,
            commands::list_recordings,
            commands::remux_recording,
            commands::open_path,
            commands::reveal_in_explorer,
            commands::open_record_dir,
            commands::delete_recording,
            commands::save_captured_photo_png,
            commands::save_captured_photo_raw,
            commands::capture_photo,
            commands::list_photos,
            commands::open_photos_dir,
            commands::delete_photo,
            commands::save_color_look,
            commands::delete_color_look,
            commands::set_remember_per_device,
            commands::read_photo_data_url,
            commands::get_phone_health,
            commands::obs_get_output_status,
            commands::obs_toggle_virtual_cam,
            commands::obs_toggle_record,
            commands::check_app_update,
            commands::install_app_update,
            commands::wireless_adb_pair,
            commands::wireless_adb_connect,
            commands::wireless_adb_disconnect,
            commands::wireless_adb_enable_usb_wifi,
            commands::pick_tool_path,
            commands::pick_record_dir,
            commands::auto_detect_tools,
            commands::save_tool_paths,
            commands::download_latest_scrcpy,
            commands::install_shortcuts,
            commands::export_bat_script,
            commands::clear_logs,
            commands::win_start_drag,
            commands::win_minimize,
            commands::win_toggle_maximize,
            commands::win_toggle_fullscreen,
            commands::win_close,
            commands::tour_signal,
        ])
        .run(tauri::generate_context!())
        .map_err(|e| format!("Tauri application error: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::{SizingMode, TorchMode};

    #[test]
    fn evaluate_heavy_changes_tracks_restart_fields_and_ignores_obs_color() {
        let base = StudioSettings::default();
        let mut modified = base.clone();

        // Pure OBS framing/color/pro color grade should NOT require scrcpy restart
        modified.live_zoom = 2.0;
        modified.live_pan_x = 0.4;
        modified.obs_color_brightness = 0.25;
        modified.color_grade.pro_mode_enabled = true;
        modified.color_grade.lut_preset = "warm-film".to_string();
        modified.color_grade.exposure = 0.35;
        assert!(!evaluate_heavy_changes(&modified, Some(&base), true));

        // Heavy fields (AR / torch / mirror / bitrate) SHOULD require restart while running
        modified.camera_ar = "9:16".to_string();
        assert!(evaluate_heavy_changes(&modified, Some(&base), true));
        assert!(!evaluate_heavy_changes(&modified, Some(&base), false));

        let mut torch_chg = base.clone();
        torch_chg.camera_torch_mode = TorchMode::Always;
        assert!(evaluate_heavy_changes(&torch_chg, Some(&base), true));

        let mut sizing_chg = base.clone();
        sizing_chg.camera_sizing_mode = SizingMode::Size;
        assert!(evaluate_heavy_changes(&sizing_chg, Some(&base), true));
    }

    #[test]
    fn compute_output_preview_resolves_extension_and_tokens() {
        let s = StudioSettings {
            record_format: "mkv".to_string(),
            ..StudioSettings::default()
        };
        let out = compute_output_preview("C:\\Videos", &s);
        assert!(out.ends_with(".mkv"));
        assert!(out.contains("YT_"));
    }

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

    #[test]
    fn photo_mode_does_not_force_restart_and_blocks_obs_sessions() {
        let mut a = StudioSettings::default();
        let mut b = a.clone();
        b.camera_mode = CameraMode::Photo;
        // Switching to/from Photo mode mid-stream (without OBS) must NOT trigger scrcpy restart
        assert!(!evaluate_heavy_changes(&b, Some(&a), true));
        a.camera_mode = CameraMode::Photo;
        assert_eq!(a.camera_mode.as_str(), "photo");
    }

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

    #[test]
    fn sanitize_svg_strips_dangerous_tags_handlers_and_external_refs() {
        let dirty = br#"<svg xmlns="http://www.w3.org/2000/svg" onload="alert(1)"><script>evil()</script><foreignObject><div onclick="x()">hi</div></foreignObject><image href="https://evil.example/a.png"/><image xlink:href="data:image/png;base64,AA=="/><use href="https://evil.example/s.svg#x"/><a href="javascript:alert(2)"><rect fill="url(https://evil.example/p)" width="10" height="10"/></a><animate attributeName="href" to="javascript:alert(3)"/></svg>"#;
        let out = String::from_utf8(sanitize_svg_bytes(dirty).unwrap()).unwrap();
        let lower = out.to_ascii_lowercase();
        assert!(lower.contains("<svg"));
        assert!(!lower.contains("<script"));
        assert!(!lower.contains("<foreignobject"));
        assert!(!lower.contains("onload="));
        assert!(!lower.contains("onclick="));
        assert!(!lower.contains("javascript:"));
        assert!(!lower.contains("https://evil.example"));
        assert!(!lower.contains("<animate"));
        assert!(lower.contains("data:image/png;base64,aa=="));

        assert!(sanitize_svg_bytes(
            b"<!DOCTYPE svg [<!ENTITY xxe SYSTEM 'file:///etc/passwd'>]><svg>&xxe;</svg>"
        )
        .is_err());
    }

    #[test]
    fn effective_settings_for_device_prefers_explicit_then_detected_serial() {
        let base = StudioSettings::default();
        let auto = effective_settings_for_device(&base, "SER-123");
        assert_eq!(auto.serial, "SER-123");

        let explicit = StudioSettings {
            serial: "PINNED-999".to_string(),
            ..StudioSettings::default()
        };
        let kept = effective_settings_for_device(&explicit, "SER-123");
        assert_eq!(kept.serial, "PINNED-999");
    }

    #[test]
    fn is_newer_semver_compares_tags_accurately() {
        assert!(app_updater::is_newer_semver("1.0.1", "v1.0.2"));
        assert!(app_updater::is_newer_semver("1.0.1", "v1.1.0"));
        assert!(app_updater::is_newer_semver("1.0.1", "2.0.0"));
        assert!(!app_updater::is_newer_semver("1.0.1", "v1.0.1"));
        assert!(!app_updater::is_newer_semver("1.0.1", "v1.0.0"));
    }
}
