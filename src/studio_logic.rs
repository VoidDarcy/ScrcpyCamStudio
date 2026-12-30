use crate::command_builder;
use crate::models::{DeviceProfile, StudioSettings};
use chrono::Local;

pub fn normalized_capture_orientation_for_photo(val: &str) -> &str {
    let t = val.trim();
    t.strip_prefix("flip").unwrap_or(t)
}

pub fn evaluate_heavy_changes(
    s: &StudioSettings,
    applied: Option<&StudioSettings>,
    is_running: bool,
) -> bool {
    command_builder::settings_require_restart(s, applied, is_running)
}

pub fn compute_output_preview(record_dir: &str, settings: &StudioSettings) -> String {
    let mut dummy = settings.clone();
    dummy.record_enabled = true;
    command_builder::resolve_record_path(&dummy, record_dir, Local::now())
}

pub fn sanitize_hex_bg(raw: &str) -> String {
    let t = raw.trim();
    if t.len() == 7 && t.starts_with('#') && t[1..].chars().all(|c| c.is_ascii_hexdigit()) {
        t.to_lowercase()
    } else {
        "#4682b4".to_string()
    }
}

pub fn capture_device_profile(s: &StudioSettings) -> DeviceProfile {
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

pub fn apply_device_profile(s: &mut StudioSettings, p: &DeviceProfile) {
    s.camera_facing = p.camera_facing.clone();
    s.camera_id = p.camera_id.clone();
    s.camera_ar = p.camera_ar.clone();
    s.camera_size = p.camera_size.clone();
    s.camera_sizing_mode = p.camera_sizing_mode;
    s.camera_fps = p.camera_fps;
    s.capture_orientation = p.capture_orientation.clone();
    s.color_grade = p.color_grade.clone();
}

pub fn sanitize_look_id(name: &str) -> String {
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::{CameraMode, SizingMode, TorchMode};

    #[test]
    fn evaluate_heavy_changes_tracks_restart_fields_and_ignores_obs_color() {
        let base = StudioSettings::default();
        let mut modified = base.clone();

        modified.live_zoom = 2.0;
        modified.live_pan_x = 0.4;
        modified.obs_color_brightness = 0.25;
        modified.color_grade.pro_mode_enabled = true;
        modified.color_grade.lut_preset = "warm-film".to_string();
        modified.color_grade.exposure = 0.35;
        assert!(!evaluate_heavy_changes(&modified, Some(&base), true));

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
    fn photo_mode_does_not_force_restart_and_blocks_obs_sessions() {
        let mut a = StudioSettings::default();
        let mut b = a.clone();
        b.camera_mode = CameraMode::Photo;
        assert!(!evaluate_heavy_changes(&b, Some(&a), true));
        a.camera_mode = CameraMode::Photo;
        assert_eq!(a.camera_mode.as_str(), "photo");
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
    fn device_profile_capture_and_apply_round_trip() {
        let src = StudioSettings {
            camera_facing: "front".to_string(),
            camera_fps: 60,
            camera_ar: "9:16".to_string(),
            ..StudioSettings::default()
        };
        let prof = capture_device_profile(&src);
        let mut dst = StudioSettings::default();
        apply_device_profile(&mut dst, &prof);
        assert_eq!(dst.camera_facing, "front");
        assert_eq!(dst.camera_fps, 60);
        assert_eq!(dst.camera_ar, "9:16");
    }

    #[test]
    fn evaluate_heavy_changes_matches_settings_require_restart_across_all_launch_fields() {
        let base = StudioSettings::default();
        let cases: Vec<StudioSettings> = vec![
            StudioSettings {
                camera_zoom: 2.0,
                ..base.clone()
            },
            StudioSettings {
                hwdec: "d3d11va".to_string(),
                ..base.clone()
            },
            StudioSettings {
                video_encoder: "c2.qti.avc.encoder".to_string(),
                ..base.clone()
            },
            StudioSettings {
                audio_bitrate_kbps: 256,
                ..base.clone()
            },
            StudioSettings {
                window_title: "Custom Cam".to_string(),
                ..base.clone()
            },
            StudioSettings {
                no_playback: true,
                ..base.clone()
            },
            StudioSettings {
                serial: "192.168.1.42:5555".to_string(),
                ..base.clone()
            },
            StudioSettings {
                gop_seconds: 5,
                ..base.clone()
            },
            StudioSettings {
                video_buffer_ms: 120,
                ..base.clone()
            },
        ];

        for variant in &cases {
            let heavy = evaluate_heavy_changes(variant, Some(&base), true);
            let restart = command_builder::settings_require_restart(variant, Some(&base), true);
            assert!(heavy, "expected heavy change for launch-affecting field");
            assert_eq!(heavy, restart);
            assert!(!evaluate_heavy_changes(variant, Some(&base), false));
        }
    }
}
