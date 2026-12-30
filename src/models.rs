use chrono::{DateTime, Local};
use serde::{Deserialize, Serialize};
use std::fmt;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum CameraMode {
    #[default]
    Video,
    Photo,
}

impl CameraMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Video => "video",
            Self::Photo => "photo",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum SizingMode {
    #[default]
    Ar,
    Size,
    Auto,
}

impl SizingMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Ar => "ar",
            Self::Size => "size",
            Self::Auto => "auto",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Ar => "Match Aspect Ratio (Recommended)",
            Self::Size => "Exact Pixel Resolution",
            Self::Auto => "Phone Default",
        }
    }

    pub const ALL: [Self; 3] = [Self::Ar, Self::Size, Self::Auto];
}

impl fmt::Display for SizingMode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.label())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum TorchMode {
    #[default]
    Off,
    Recording,
    Always,
}

impl TorchMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Recording => "recording",
            Self::Always => "always",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Off => "Off",
            Self::Recording => "When Recording",
            Self::Always => "Always On",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum WindowMode {
    #[default]
    Embed,
    Tuck,
    Minimize,
    Normal,
}

impl WindowMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Embed => "embed",
            Self::Tuck => "tuck",
            Self::Minimize => "minimize",
            Self::Normal => "normal",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Embed => "Dock neatly inside Studio (Recommended)",
            Self::Tuck => "Tuck behind Studio (keeps OBS active)",
            Self::Minimize => "Minimize camera window",
            Self::Normal => "Float as normal window",
        }
    }

    pub const UI_OPTIONS: [Self; 3] = [Self::Embed, Self::Tuck, Self::Normal];
}

impl fmt::Display for WindowMode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.label())
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ColorGradeSettings {
    pub pro_mode_enabled: bool,
    pub bypass: bool,
    pub lut_preset: String,
    pub custom_lut_path: String,
    pub custom_lut_name: String,
    pub lut_intensity: f64,

    // Primary Tone
    pub exposure: f64,
    pub contrast: f64,
    pub highlights: f64,
    pub shadows: f64,

    // White Balance & Color
    pub temperature: f64,
    pub tint: f64,
    pub saturation: f64,
    pub vibrance: f64,

    // 3-Way Color Balance (Lift / Gamma / Gain)
    pub lift_r: f64,
    pub lift_g: f64,
    pub lift_b: f64,
    pub gamma_r: f64,
    pub gamma_g: f64,
    pub gamma_b: f64,
    pub gain_r: f64,
    pub gain_g: f64,
    pub gain_b: f64,
}

impl Default for ColorGradeSettings {
    fn default() -> Self {
        Self {
            pro_mode_enabled: false,
            bypass: false,
            lut_preset: "none".to_string(),
            custom_lut_path: String::new(),
            custom_lut_name: String::new(),
            lut_intensity: 1.0,
            exposure: 0.0,
            contrast: 0.0,
            highlights: 0.0,
            shadows: 0.0,
            temperature: 0.0,
            tint: 0.0,
            saturation: 0.0,
            vibrance: 0.0,
            lift_r: 0.0,
            lift_g: 0.0,
            lift_b: 0.0,
            gamma_r: 0.0,
            gamma_g: 0.0,
            gamma_b: 0.0,
            gain_r: 0.0,
            gain_g: 0.0,
            gain_b: 0.0,
        }
    }
}

impl ColorGradeSettings {
    pub fn is_neutral(&self) -> bool {
        let eps = 0.001;
        let has_preset = !self.lut_preset.trim().is_empty()
            && !self.lut_preset.eq_ignore_ascii_case("none")
            && self.lut_intensity.abs() > eps;
        let has_custom = self.lut_preset.eq_ignore_ascii_case("custom")
            && !self.custom_lut_path.trim().is_empty()
            && self.lut_intensity.abs() > eps;
        if has_preset || has_custom {
            return false;
        }
        self.exposure.abs() <= eps
            && self.contrast.abs() <= eps
            && self.highlights.abs() <= eps
            && self.shadows.abs() <= eps
            && self.temperature.abs() <= eps
            && self.tint.abs() <= eps
            && self.saturation.abs() <= eps
            && self.vibrance.abs() <= eps
            && self.lift_r.abs() <= eps
            && self.lift_g.abs() <= eps
            && self.lift_b.abs() <= eps
            && self.gamma_r.abs() <= eps
            && self.gamma_g.abs() <= eps
            && self.gamma_b.abs() <= eps
            && self.gain_r.abs() <= eps
            && self.gain_g.abs() <= eps
            && self.gain_b.abs() <= eps
    }

    pub fn is_active(&self) -> bool {
        self.pro_mode_enabled && !self.bypass && !self.is_neutral()
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct StudioSettings {
    pub preset_slug: String,

    // Connection
    pub connection_mode: String, // usb, auto, tcpip
    pub serial: String,

    // Camera
    pub camera_mode: CameraMode, // video (studio/OBS), photo (no OBS only)
    pub camera_select_mode: String, // facing, id
    pub camera_facing: String,   // back, front, external
    pub camera_id: String,
    pub camera_sizing_mode: SizingMode,
    pub camera_size: String,
    pub camera_ar: String,
    pub camera_fps: i32,
    pub camera_high_speed: bool,
    pub camera_torch_mode: TorchMode,

    // Orientation & Crop
    pub capture_orientation: String,
    pub capture_orientation_lock: bool,
    pub display_orientation: String,
    pub angle: f64,
    pub crop_enabled: bool,
    pub crop: String,

    // Video Encoding
    pub video_codec: String, // h264, h265, av1, vp9, vp8
    pub video_encoder: String,
    pub video_bitrate_mbps: i32,
    pub max_fps: i32,
    pub video_buffer_ms: i32,
    pub gop_seconds: i32,
    pub h264_high_profile: bool,
    pub ignore_encoder_constraints: bool,
    pub print_fps: bool,
    pub video_codec_options: String,

    // Audio
    pub audio_enabled: bool,
    pub audio_source: String,
    pub audio_codec: String,
    pub audio_encoder: String,
    pub audio_bitrate_kbps: i32,
    pub audio_buffer_ms: i32,
    pub audio_output_buffer_ms: i32,
    pub no_audio_playback: bool,

    // OBS & Window
    pub window_title: String,
    pub window_borderless: bool,
    pub always_on_top: bool,
    pub fullscreen: bool,
    pub window_width: i32,
    pub window_height: i32,
    pub window_x: String,
    pub window_y: String,
    pub render_driver: String,
    pub background_color: String,
    pub disable_screensaver: bool,
    pub keep_active: bool,
    pub no_playback: bool,

    // OBS Auto-Launch & Window Behavior
    pub auto_open_obs: bool,
    pub hide_terminal_window: bool,
    pub camera_window_mode: WindowMode,
    pub obs_scene_name: String,
    pub obs_start_virtual_cam: bool,
    pub obs_start_recording: bool,
    #[serde(default)]
    pub obs_use_remote: bool,
    #[serde(default)]
    pub obs_host: String,
    #[serde(default = "default_obs_port")]
    pub obs_port: u16,
    #[serde(default)]
    pub obs_password: String,
    #[serde(default)]
    pub obs_use_wss: bool,

    // Recording
    pub record_enabled: bool,
    pub record_format: String, // mp4, mkv
    pub record_filename_template: String,
    pub record_orientation: String,
    pub time_limit_sec: i32,

    // OBS Live Framing & Color
    pub obs_target_source: String,
    pub live_zoom: f64,
    pub live_pan_x: f64,
    pub live_pan_y: f64,
    pub live_crop_left: i32,
    pub live_crop_right: i32,
    pub live_crop_top: i32,
    pub live_crop_bottom: i32,
    pub obs_color_brightness: f64,
    pub obs_color_contrast: f64,
    pub obs_color_saturation: f64,

    // Pro Color Grading
    pub color_grade: ColorGradeSettings,

    // Extra
    pub extra_args: String,

    // v1.2.0 Studio Controls
    #[serde(default = "default_camera_zoom")]
    pub camera_zoom: f32,
    #[serde(default)]
    pub hwdec: String,
    #[serde(default = "default_photo_format")]
    pub photo_format: String,
    #[serde(default = "default_photo_quality")]
    pub photo_quality: u8,
    #[serde(default)]
    pub auto_adapt_wifi_bitrate: bool,
}

fn default_camera_zoom() -> f32 {
    1.0
}

fn default_photo_format() -> String {
    "png".to_string()
}

fn default_photo_quality() -> u8 {
    92
}

impl Default for StudioSettings {
    fn default() -> Self {
        Self {
            preset_slug: "obs-webcam-1080p60".to_string(),
            connection_mode: "usb".to_string(),
            serial: String::new(),
            camera_mode: CameraMode::Video,
            camera_select_mode: "facing".to_string(),
            camera_facing: "back".to_string(),
            camera_id: String::new(),
            camera_sizing_mode: SizingMode::Ar,
            camera_size: "1920x1200".to_string(),
            camera_ar: "16:10".to_string(),
            camera_fps: 60,
            camera_high_speed: false,
            camera_torch_mode: TorchMode::Off,
            capture_orientation: "0".to_string(),
            capture_orientation_lock: false,
            display_orientation: "0".to_string(),
            angle: 0.0,
            crop_enabled: false,
            crop: String::new(),
            video_codec: "h264".to_string(),
            video_encoder: String::new(),
            video_bitrate_mbps: 16,
            max_fps: 0,
            video_buffer_ms: 0,
            gop_seconds: 2,
            h264_high_profile: true,
            ignore_encoder_constraints: false,
            print_fps: false,
            video_codec_options: String::new(),
            audio_enabled: false,
            audio_source: "mic-unprocessed".to_string(),
            audio_codec: "aac".to_string(),
            audio_encoder: String::new(),
            audio_bitrate_kbps: 192,
            audio_buffer_ms: 50,
            audio_output_buffer_ms: 5,
            no_audio_playback: true,
            window_title: "ScrcpyCam-OBS".to_string(),
            window_borderless: false,
            always_on_top: false,
            fullscreen: false,
            window_width: 0,
            window_height: 0,
            window_x: String::new(),
            window_y: String::new(),
            render_driver: String::new(),
            background_color: String::new(),
            disable_screensaver: true,
            keep_active: true,
            no_playback: false,
            auto_open_obs: true,
            hide_terminal_window: true,
            camera_window_mode: WindowMode::Embed,
            obs_scene_name: String::new(),
            obs_start_virtual_cam: false,
            obs_start_recording: false,
            obs_use_remote: false,
            obs_host: "127.0.0.1".to_string(),
            obs_port: 4455,
            obs_password: String::new(),
            obs_use_wss: false,
            record_enabled: false,
            record_format: "mp4".to_string(),
            record_filename_template: "YT_{date}_{time}_{preset}".to_string(),
            record_orientation: "0".to_string(),
            time_limit_sec: 0,
            obs_target_source: "Window Capture 2".to_string(),
            live_zoom: 1.0,
            live_pan_x: 0.0,
            live_pan_y: 0.0,
            live_crop_left: 0,
            live_crop_right: 0,
            live_crop_top: 0,
            live_crop_bottom: 0,
            obs_color_brightness: 0.0,
            obs_color_contrast: 0.0,
            obs_color_saturation: 0.0,
            color_grade: ColorGradeSettings::default(),
            extra_args: String::new(),
            camera_zoom: 1.0,
            hwdec: String::new(),
            photo_format: "png".to_string(),
            photo_quality: 92,
            auto_adapt_wifi_bitrate: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PresetItem {
    pub id: String,
    pub name: String,
    pub category: String,
    pub badge: String,
    pub description: String,
    pub is_builtin: bool,
    pub settings: StudioSettings,
}

impl Default for PresetItem {
    fn default() -> Self {
        Self {
            id: String::new(),
            name: String::new(),
            category: "Custom".to_string(),
            badge: "Custom".to_string(),
            description: String::new(),
            is_builtin: false,
            settings: StudioSettings::default(),
        }
    }
}

impl fmt::Display for PresetItem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}  [{}]", self.name, self.badge)
    }
}

fn default_obs_port() -> u16 {
    4455
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct SavedColorLook {
    pub id: String,
    pub name: String,
    pub grade: ColorGradeSettings,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct FramingShot {
    pub id: String,
    pub name: String,
    pub zoom: f64,
    pub pan_x: f64,
    pub pan_y: f64,
}

impl Default for FramingShot {
    fn default() -> Self {
        Self {
            id: String::new(),
            name: "Shot".to_string(),
            zoom: 1.0,
            pan_x: 0.0,
            pan_y: 0.0,
        }
    }
}

pub fn default_framing_shots() -> Vec<FramingShot> {
    vec![
        FramingShot {
            id: "wide".to_string(),
            name: "Wide".to_string(),
            zoom: 1.0,
            pan_x: 0.0,
            pan_y: 0.0,
        },
        FramingShot {
            id: "tight".to_string(),
            name: "Close-Up".to_string(),
            zoom: 1.65,
            pan_x: 0.0,
            pan_y: -0.1,
        },
        FramingShot {
            id: "left-desk".to_string(),
            name: "Desk Left".to_string(),
            zoom: 1.35,
            pan_x: -0.25,
            pan_y: 0.0,
        },
        FramingShot {
            id: "right-desk".to_string(),
            name: "Desk Right".to_string(),
            zoom: 1.35,
            pan_x: 0.25,
            pan_y: 0.0,
        },
    ]
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct HotkeyConfig {
    pub enabled: bool,
    pub start_stop: String,
    pub snap_photo: String,
    pub toggle_obs_vcam: String,
    pub toggle_obs_record: String,
    pub shot_1: String,
    pub shot_2: String,
    pub shot_3: String,
    pub shot_4: String,
}

impl Default for HotkeyConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            start_stop: "Ctrl+Alt+S".to_string(),
            snap_photo: "Ctrl+Alt+P".to_string(),
            toggle_obs_vcam: "Ctrl+Alt+V".to_string(),
            toggle_obs_record: "Ctrl+Alt+R".to_string(),
            shot_1: "Ctrl+Alt+1".to_string(),
            shot_2: "Ctrl+Alt+2".to_string(),
            shot_3: "Ctrl+Alt+3".to_string(),
            shot_4: "Ctrl+Alt+4".to_string(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct DeviceProfile {
    pub camera_facing: String,
    pub camera_id: String,
    pub camera_ar: String,
    pub camera_size: String,
    pub camera_sizing_mode: SizingMode,
    pub camera_fps: i32,
    pub capture_orientation: String,
    pub color_grade: ColorGradeSettings,
}

impl Default for DeviceProfile {
    fn default() -> Self {
        Self {
            camera_facing: "back".to_string(),
            camera_id: String::new(),
            camera_ar: "16:10".to_string(),
            camera_size: "1920x1200".to_string(),
            camera_sizing_mode: SizingMode::Ar,
            camera_fps: 60,
            capture_orientation: "0".to_string(),
            color_grade: ColorGradeSettings::default(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct PhoneHealth {
    pub battery_pct: Option<i32>,
    pub temp_c: Option<f32>,
    pub plugged: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AppConfig {
    pub scrcpy_path: String,
    pub adb_path: String,
    pub ffmpeg_path: String,
    pub obs_path: String,
    pub record_dir: String,
    pub theme_name: String,
    pub has_completed_setup: bool,
    pub last_settings: Option<StudioSettings>,
    pub custom_preview_svg_path: String,
    pub custom_preview_name: String,
    pub custom_preview_bg: String,
    pub use_preview_as_app_icon: bool,
    pub saved_looks: Vec<SavedColorLook>,
    #[serde(default = "default_true")]
    pub remember_per_device: bool,
    pub device_profiles: std::collections::HashMap<String, DeviceProfile>,
    #[serde(default)]
    pub minimize_to_tray_on_close: bool,
    #[serde(default)]
    pub launch_at_startup: bool,
    #[serde(default = "default_framing_shots")]
    pub named_framing_shots: Vec<FramingShot>,
    #[serde(default)]
    pub hotkeys: HotkeyConfig,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            scrcpy_path: String::new(),
            adb_path: String::new(),
            ffmpeg_path: String::new(),
            obs_path: String::new(),
            record_dir: String::new(),
            theme_name: String::new(),
            has_completed_setup: false,
            last_settings: None,
            custom_preview_svg_path: String::new(),
            custom_preview_name: String::new(),
            custom_preview_bg: String::new(),
            use_preview_as_app_icon: false,
            saved_looks: Vec::new(),
            remember_per_device: true,
            device_profiles: std::collections::HashMap::new(),
            minimize_to_tray_on_close: false,
            launch_at_startup: false,
            named_framing_shots: default_framing_shots(),
            hotkeys: HotkeyConfig::default(),
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ResolvedBinaries {
    pub scrcpy_path: String,
    pub adb_path: String,
    pub ffmpeg_path: String,
    pub obs_path: String,
    pub scrcpy_version: String,
    pub scrcpy_major: i32,
    #[serde(default)]
    pub scrcpy_minor: i32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeviceInfo {
    pub serial: String,
    pub state: String,
    pub model: String,
    pub connection_type: String,
}

impl DeviceInfo {
    pub fn display_label(&self) -> String {
        format!(
            "{} [{} - {}] ({})",
            self.model,
            self.connection_type.to_uppercase(),
            self.state,
            self.serial
        )
    }
}

impl fmt::Display for DeviceInfo {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.display_label())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CameraSizeEntry {
    pub size: String,
    pub width: i32,
    pub height: i32,
    pub fps: Vec<i32>,
    pub is_high_speed: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CameraInfo {
    pub id: String,
    pub facing: String,
    pub sensor_size: String,
    pub fps: Vec<i32>,
    pub standard_sizes: Vec<CameraSizeEntry>,
    pub high_speed_sizes: Vec<CameraSizeEntry>,
}

impl CameraInfo {
    pub fn display_label(&self) -> String {
        let fps_str = if self.fps.is_empty() {
            String::new()
        } else {
            let parts: Vec<String> = self.fps.iter().map(ToString::to_string).collect();
            format!(" fps=[{}]", parts.join(","))
        };
        format!(
            "ID {} ({}, {}{})",
            self.id,
            self.facing.to_uppercase(),
            self.sensor_size,
            fps_str
        )
    }
}

impl fmt::Display for CameraInfo {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.display_label())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EncoderInfo {
    pub codec: String,
    pub encoder: String,
    pub is_video: bool,
}

impl EncoderInfo {
    pub fn display_label(&self) -> String {
        format!("[{}] {}", self.codec.to_uppercase(), self.encoder)
    }
}

impl fmt::Display for EncoderInfo {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.display_label())
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ProbeResult {
    pub ok: bool,
    pub cameras: Vec<CameraInfo>,
    pub video_encoders: Vec<EncoderInfo>,
    pub audio_encoders: Vec<EncoderInfo>,
    pub raw_output: String,
    pub error_message: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RecordingFileItem {
    pub name: String,
    pub full_path: String,
    pub extension: String,
    pub size_bytes: u64,
    pub modified_at: DateTime<Local>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PhotoFileItem {
    pub name: String,
    pub full_path: String,
    pub extension: String,
    pub width: u32,
    pub height: u32,
    pub size_bytes: u64,
    pub modified_at: DateTime<Local>,
}

impl RecordingFileItem {
    pub fn meta_summary(&self) -> String {
        format!(
            "{}  |  {}  |  {}",
            self.extension.to_uppercase(),
            format_bytes(self.size_bytes),
            self.modified_at.format("%Y-%m-%d %H:%M")
        )
    }

    pub fn action_label(&self) -> &'static str {
        if self.extension.eq_ignore_ascii_case("mkv") {
            "Remux MP4"
        } else {
            "YT FastStart"
        }
    }
}

pub fn format_bytes(bytes: u64) -> String {
    const UNITS: [&str; 4] = ["B", "KB", "MB", "GB"];
    let mut val = bytes as f64;
    let mut idx = 0usize;
    while val >= 1024.0 && idx < UNITS.len() - 1 {
        val /= 1024.0;
        idx += 1;
    }
    if idx > 1 {
        format!("{val:.2} {}", UNITS[idx])
    } else {
        format!("{val:.0} {}", UNITS[idx])
    }
}

pub fn builtin_presets() -> Vec<PresetItem> {
    let p0 = StudioSettings {
        preset_slug: "studio-default-16x10".to_string(),
        camera_facing: "back".to_string(),
        camera_sizing_mode: SizingMode::Ar,
        camera_ar: "16:10".to_string(),
        camera_size: "1920x1200".to_string(),
        camera_fps: 0,
        video_codec: "h264".to_string(),
        video_bitrate_mbps: 16,
        gop_seconds: 2,
        h264_high_profile: true,
        audio_enabled: false,
        window_title: "ScrcpyCam-OBS".to_string(),
        window_borderless: false,
        keep_active: true,
        auto_open_obs: true,
        camera_window_mode: WindowMode::Embed,
        record_enabled: false,
        ..StudioSettings::default()
    };

    let p1 = StudioSettings {
        preset_slug: "obs-webcam-16x10-60".to_string(),
        camera_fps: 60,
        ..p0.clone()
    };

    let p2 = StudioSettings {
        preset_slug: "youtube-1600p60".to_string(),
        camera_sizing_mode: SizingMode::Size,
        camera_ar: "16:10".to_string(),
        camera_size: "2560x1600".to_string(),
        camera_fps: 60,
        video_bitrate_mbps: 24,
        audio_enabled: true,
        audio_source: "mic-camcorder".to_string(),
        audio_bitrate_kbps: 256,
        record_enabled: true,
        record_format: "mkv".to_string(),
        record_filename_template: "YT_16x10_{date}_{time}".to_string(),
        ..p1.clone()
    };

    let p3 = StudioSettings {
        preset_slug: "youtube-4k-uhd".to_string(),
        camera_sizing_mode: SizingMode::Size,
        camera_size: "3840x2160".to_string(),
        camera_fps: 30,
        video_codec: "h265".to_string(),
        video_bitrate_mbps: 45,
        video_buffer_ms: 30,
        h264_high_profile: false,
        audio_enabled: true,
        audio_source: "mic-camcorder".to_string(),
        audio_bitrate_kbps: 320,
        record_enabled: true,
        record_format: "mkv".to_string(),
        record_filename_template: "YT_4K_{date}_{time}".to_string(),
        ..p1.clone()
    };

    let p4 = StudioSettings {
        preset_slug: "youtube-shorts".to_string(),
        camera_facing: "front".to_string(),
        camera_size: "1920x1080".to_string(),
        camera_ar: "9:16".to_string(),
        camera_fps: 30,
        capture_orientation: "90".to_string(),
        capture_orientation_lock: true,
        window_title: "ScrcpyCam-OBS".to_string(),
        window_width: 0,
        window_height: 0,
        audio_enabled: true,
        audio_source: "mic-unprocessed".to_string(),
        time_limit_sec: 60,
        record_filename_template: "YT_Shorts_{date}_{time}".to_string(),
        ..p1.clone()
    };

    let p5 = StudioSettings {
        preset_slug: "obs-iso-backup".to_string(),
        video_bitrate_mbps: 20,
        record_enabled: true,
        record_format: "mkv".to_string(),
        record_filename_template: "ISO_Cam_{date}_{time}".to_string(),
        ..p1.clone()
    };

    let p6 = StudioSettings {
        preset_slug: "broll-120fps".to_string(),
        camera_fps: 120,
        camera_high_speed: true,
        video_bitrate_mbps: 35,
        gop_seconds: 1,
        auto_open_obs: false,
        record_enabled: true,
        record_format: "mp4".to_string(),
        record_filename_template: "BRoll_120fps_{date}_{time}".to_string(),
        ..p1.clone()
    };

    vec![
        PresetItem {
            id: "studio-default".to_string(),
            name: "Studio Default (16:10 + Auto-OBS)".to_string(),
            category: "Recommended".to_string(),
            badge: "16:10".to_string(),
            description: "16:10 camera docked on Studio, --no-audio, locked title ScrcpyCam-OBS matching an OBS canvas.".to_string(),
            is_builtin: true,
            settings: p0,
        },
        PresetItem {
            id: "obs-webcam-1080p60".to_string(),
            name: "OBS Facecam (16:10 60fps Clean)".to_string(),
            category: "OBS Studio".to_string(),
            badge: "16:10".to_string(),
            description: "Low-latency 16:10 @ 60fps docked in Studio + auto-opens OBS Studio. Phone mic muted for desktop mic.".to_string(),
            is_builtin: true,
            settings: p1,
        },
        PresetItem {
            id: "youtube-1440p60".to_string(),
            name: "YouTube 16:10 High-Res (24 Mbps)".to_string(),
            category: "YouTube".to_string(),
            badge: "Best 16:10".to_string(),
            description: "16:10 @ 60fps at 24 Mbps for wide OLED/QHD+ canvases. Feeds OBS + records crash-safe MKV.".to_string(),
            is_builtin: true,
            settings: p2,
        },
        PresetItem {
            id: "youtube-4k-uhd".to_string(),
            name: "YouTube 4K UHD Studio (H.265)".to_string(),
            category: "YouTube".to_string(),
            badge: "4K UHD".to_string(),
            description: "3840x2160 @ 30fps HEVC at 45 Mbps with clean camcorder audio and MKV recording.".to_string(),
            is_builtin: true,
            settings: p3,
        },
        PresetItem {
            id: "youtube-shorts".to_string(),
            name: "YouTube Shorts (Vertical 9:16)".to_string(),
            category: "Shorts".to_string(),
            badge: "9:16".to_string(),
            description: "Portrait 9:16 orientation-locked framing ready for OBS Vertical Canvas or 60s Shorts clips.".to_string(),
            is_builtin: true,
            settings: p4,
        },
        PresetItem {
            id: "obs-iso-backup".to_string(),
            name: "OBS Live + Clean ISO Backup".to_string(),
            category: "OBS Studio".to_string(),
            badge: "Dual Rec".to_string(),
            description: "Opens OBS for your main composite while saving a clean camera-only MKV backup to disk.".to_string(),
            is_builtin: true,
            settings: p5,
        },
        PresetItem {
            id: "broll-120fps".to_string(),
            name: "Smooth B-Roll / Slow-Mo (120fps)".to_string(),
            category: "B-Roll".to_string(),
            badge: "120 FPS".to_string(),
            description: "Uses --camera-high-speed at 120fps (auto-adapted cleanly if unsupported) for smooth slow-mo B-roll.".to_string(),
            is_builtin: true,
            settings: p6,
        },
    ]
}
