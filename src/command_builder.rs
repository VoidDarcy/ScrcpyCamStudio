use crate::models::{
    CameraInfo, CameraMode, CameraSizeEntry, SizingMode, StudioSettings, TorchMode,
};
use chrono::{DateTime, Datelike as _, Local, Timelike as _};
use serde::{Deserialize, Serialize};
use std::fmt::Write as _;
use std::path::Path;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct BuiltCommand {
    pub args: Vec<String>,
    pub arguments_line: String,
    pub full_command_line: String,
    pub record_file_path: String,
    pub warnings: Vec<String>,
}

pub fn is_torch_active_for_settings(s: &StudioSettings) -> bool {
    match s.camera_torch_mode {
        TorchMode::Always => true,
        TorchMode::Recording => s.record_enabled || s.obs_start_recording,
        TorchMode::Off => false,
    }
}

pub fn build_scrcpy_command(
    s: &StudioSettings,
    scrcpy_path: &str,
    record_dir: &str,
    scrcpy_major: i32,
    now_override: Option<DateTime<Local>>,
    probed_cameras: Option<&[CameraInfo]>,
) -> BuiltCommand {
    let inferred_minor = if scrcpy_major >= 4 { 1 } else { 0 };
    build_scrcpy_command_with_version(
        s,
        scrcpy_path,
        record_dir,
        scrcpy_major,
        inferred_minor,
        now_override,
        probed_cameras,
    )
}

pub fn build_scrcpy_command_with_version(
    s: &StudioSettings,
    scrcpy_path: &str,
    record_dir: &str,
    scrcpy_major: i32,
    scrcpy_minor: i32,
    now_override: Option<DateTime<Local>>,
    probed_cameras: Option<&[CameraInfo]>,
) -> BuiltCommand {
    // Conservatively treat unknown version (0.0) as scrcpy 3.0 so v4/v5 flags do not crash older installs.
    let eff_ver = if scrcpy_major <= 0 {
        (3, 0)
    } else {
        (scrcpy_major, scrcpy_minor.max(0))
    };
    let mut result = BuiltCommand::default();
    let args = &mut result.args;

    args.push("--video-source=camera".to_string());

    // 1. Device Connection
    if !s.serial.trim().is_empty() {
        args.push("-s".to_string());
        args.push(s.serial.trim().to_string());
    } else if s.connection_mode == "usb" {
        args.push("-d".to_string());
    } else if s.connection_mode == "tcpip" {
        args.push("-e".to_string());
    }

    // 2. Camera Selection (adapt if a probed phone lacks the saved camera ID)
    let (cam, id_fallback_used) = find_matching_camera(s, probed_cameras);
    if let Some(c) = cam {
        if id_fallback_used {
            args.push(format!("--camera-id={}", c.id));
            result.warnings.push(format!(
                "Camera ID '{}' is not present on this phone — using camera ID {} ({}).",
                s.camera_id, c.id, c.facing
            ));
        } else if s.camera_select_mode == "id" && !s.camera_id.trim().is_empty() {
            args.push(format!("--camera-id={}", s.camera_id.trim()));
        } else if !s.camera_facing.trim().is_empty() {
            args.push(format!(
                "--camera-facing={}",
                s.camera_facing.trim().to_lowercase()
            ));
        }
    } else if s.camera_select_mode == "id" && !s.camera_id.trim().is_empty() {
        args.push(format!("--camera-id={}", s.camera_id.trim()));
    } else if !s.camera_facing.trim().is_empty() {
        args.push(format!(
            "--camera-facing={}",
            s.camera_facing.trim().to_lowercase()
        ));
    }

    // 3. Resolution / Aspect Ratio / FPS (hardware-aware for any Android Camera2 HAL)
    let cap_ori = if s.capture_orientation.trim().is_empty() {
        "0"
    } else {
        s.capture_orientation.trim()
    };
    let cap_deg = parse_orientation_deg(cap_ori);
    let is_cap_rotated = cap_deg == 90 || cap_deg == 270;
    let mut auto_crop: Option<String> = None;

    let mut use_high_speed = s.camera_high_speed;
    if let Some(c) = cam {
        if use_high_speed && c.high_speed_sizes.is_empty() {
            use_high_speed = false;
            result.warnings.push(format!(
                "Camera ID {} ({}) does not report high-speed sizes — using standard capture mode.",
                c.id, c.facing
            ));
        }
    }

    let candidates: Vec<&CameraSizeEntry> = if let Some(c) = cam {
        let raw_list = if use_high_speed {
            &c.high_speed_sizes
        } else {
            &c.standard_sizes
        };
        raw_list
            .iter()
            .filter(|entry| entry.width >= 160 && entry.height >= 120)
            .collect()
    } else {
        Vec::new()
    };

    let mut chosen_entry: Option<&CameraSizeEntry> = None;

    if cam.is_some() && !candidates.is_empty() {
        match s.camera_sizing_mode {
            SizingMode::Size if !s.camera_size.trim().is_empty() => {
                let sz_trim = s.camera_size.trim();
                if let Some((pw, ph)) = parse_pixel_pair(sz_trim) {
                    let want_w = if is_cap_rotated { ph } else { pw };
                    let want_h = if is_cap_rotated { pw } else { ph };
                    let pre_rot_ar = f64::from(want_w) / f64::from(want_h);

                    let exact = candidates.iter().copied().find(|c| {
                        (c.width == want_w && c.height == want_h)
                            || (!is_cap_rotated && c.width == pw && c.height == ph)
                    });

                    if let Some(m) = exact {
                        chosen_entry = Some(m);
                        args.push(format!("--camera-size={}x{}", m.width, m.height));
                    } else {
                        let max_want_dim = want_w.max(want_h);
                        let cap_limit = if max_want_dim <= 1920 {
                            1920
                        } else {
                            max_want_dim
                        };
                        let mut pool: Vec<&CameraSizeEntry> = candidates
                            .iter()
                            .copied()
                            .filter(|c| c.width.max(c.height) <= cap_limit)
                            .collect();
                        if pool.is_empty() {
                            pool = candidates.clone();
                        }

                        if let Some((best, cropped, cw, ch, cx, cy)) =
                            pick_best_size_for_target(&pool, want_w, want_h, pre_rot_ar)
                        {
                            chosen_entry = Some(best);
                            args.push(format!("--camera-size={}x{}", best.width, best.height));
                            if cropped {
                                auto_crop = Some(format!("{cw}:{ch}:{cx}:{cy}"));
                                result.warnings.push(format!(
                                    "Phone camera lacks native {sz_trim} — auto-adapted via {}x{} + crop {cw}x{ch}.",
                                    best.width, best.height
                                ));
                            } else if best.width != want_w || best.height != want_h {
                                result.warnings.push(format!(
                                    "Phone camera lacks native {sz_trim} — stepped to nearest supported size {}x{}.",
                                    best.width, best.height
                                ));
                            }
                        }
                    }
                } else {
                    args.push(format!("--camera-size={sz_trim}"));
                }
            }
            SizingMode::Ar if !s.camera_ar.trim().is_empty() => {
                let ar_trim = s.camera_ar.trim();
                if ar_trim.eq_ignore_ascii_case("sensor") {
                    args.push("--camera-ar=sensor".to_string());
                } else if let Some(ar_ratio) = try_parse_aspect_ratio(ar_trim) {
                    let pre_rot_ar = if is_cap_rotated {
                        1.0 / ar_ratio
                    } else {
                        ar_ratio
                    };
                    let pool: Vec<&CameraSizeEntry> = candidates.clone();

                    let native_match = pool
                        .iter()
                        .copied()
                        .filter(|c| {
                            let c_ar = f64::from(c.width) / f64::from(c.height);
                            (c_ar / pre_rot_ar - 1.0).abs() <= 0.015
                        })
                        .max_by_key(|c| i64::from(c.width) * i64::from(c.height));

                    if let Some(m) = native_match {
                        chosen_entry = Some(m);
                        args.push(format!("--camera-size={}x{}", m.width, m.height));
                    } else if let Some((best, cropped, cw, ch, cx, cy)) =
                        pick_best_size_for_ar(&pool, pre_rot_ar)
                    {
                        chosen_entry = Some(best);
                        args.push(format!("--camera-size={}x{}", best.width, best.height));
                        if cropped {
                            auto_crop = Some(format!("{cw}:{ch}:{cx}:{cy}"));
                            result.warnings.push(format!(
                                "Phone camera lacks native {ar_trim} — auto-adapted via {}x{} + crop {cw}x{ch}.",
                                best.width, best.height
                            ));
                        }
                    }
                } else {
                    args.push(format!("--camera-ar={ar_trim}"));
                }
            }
            _ => {}
        }
    } else {
        match s.camera_sizing_mode {
            SizingMode::Size if !s.camera_size.trim().is_empty() => {
                let sz_trim = s.camera_size.trim();
                if let Some((pw, ph)) = parse_pixel_pair(sz_trim) {
                    if pw < ph {
                        if is_cap_rotated {
                            args.push(format!("--camera-size={ph}x{pw}"));
                        } else {
                            let base_w = if ph <= 720 { 1280 } else { 1920 };
                            let base_h = if ph <= 720 { 720 } else { 1080 };
                            args.push(format!("--camera-size={base_w}x{base_h}"));
                            let crop_w = round_to_multiple(
                                f64::from(base_h) * (f64::from(pw) / f64::from(ph)),
                                8,
                                64,
                                base_w,
                            );
                            let crop_x = round_to_multiple(
                                f64::from(base_w - crop_w) / 2.0,
                                2,
                                0,
                                base_w - crop_w,
                            );
                            auto_crop = Some(format!("{crop_w}:{base_h}:{crop_x}:0"));
                        }
                    } else {
                        args.push(format!("--camera-size={sz_trim}"));
                    }
                } else {
                    args.push(format!("--camera-size={sz_trim}"));
                }
            }
            SizingMode::Ar if !s.camera_ar.trim().is_empty() => {
                let ar_trim = s.camera_ar.trim();
                if let Some(ar_ratio) = try_parse_aspect_ratio(ar_trim) {
                    if ar_ratio > 0.05 && ar_ratio < 0.995 {
                        if is_cap_rotated {
                            let inv_ar = invert_ar_string(ar_trim, ar_ratio);
                            args.push(format!("--camera-ar={inv_ar}"));
                        } else {
                            args.push("--camera-size=1920x1080".to_string());
                            let crop_w = round_to_multiple(1080.0 * ar_ratio, 8, 64, 1920);
                            let crop_x = round_to_multiple(
                                f64::from(1920 - crop_w) / 2.0,
                                2,
                                0,
                                1920 - crop_w,
                            );
                            auto_crop = Some(format!("{crop_w}:1080:{crop_x}:0"));
                        }
                    } else if ar_ratio > 0.05 && ((ar_ratio - 1.0).abs() < 0.05 || ar_ratio > 2.05)
                    {
                        let pre_rot_ar = if is_cap_rotated {
                            1.0 / ar_ratio
                        } else {
                            ar_ratio
                        };
                        args.push("--camera-size=1920x1080".to_string());
                        if let Some((cw, ch, cx, cy)) = compute_center_crop(1920, 1080, pre_rot_ar)
                        {
                            auto_crop = Some(format!("{cw}:{ch}:{cx}:{cy}"));
                        }
                    } else {
                        args.push(format!("--camera-ar={ar_trim}"));
                    }
                } else {
                    args.push(format!("--camera-ar={ar_trim}"));
                }
            }
            _ => {}
        }
    }

    let mut effective_fps = s.camera_fps;
    if let Some(c) = cam {
        if effective_fps > 0 {
            let supported_fps: &[i32] = if use_high_speed {
                chosen_entry
                    .filter(|e| !e.fps.is_empty())
                    .map(|e| e.fps.as_slice())
                    .unwrap_or(&c.fps)
            } else {
                &c.fps
            };

            if !supported_fps.is_empty() && !supported_fps.contains(&effective_fps) {
                let best_below = supported_fps
                    .iter()
                    .copied()
                    .filter(|&f| f <= effective_fps)
                    .max();
                let min_avail = supported_fps.iter().copied().min().unwrap_or(effective_fps);
                effective_fps = best_below.unwrap_or(min_avail);
                let fps_list: Vec<String> = supported_fps.iter().map(ToString::to_string).collect();
                result.warnings.push(format!(
                    "Camera ID {} ({}) does not support {} fps (supported: {}) — stepped down to {} fps.",
                    c.id,
                    c.facing,
                    s.camera_fps,
                    fps_list.join(", "),
                    effective_fps
                ));
            }
        }
    }

    if effective_fps > 0 {
        args.push(format!("--camera-fps={effective_fps}"));
    }

    if use_high_speed {
        args.push("--camera-high-speed".to_string());
        if effective_fps > 0 && effective_fps < 120 {
            result.warnings.push(
                "High-speed capture mode is typically for 120/240fps. Verify supported sizes with Probe Cameras."
                    .to_string(),
            );
        }
    }

    if is_torch_active_for_settings(s) {
        if s.camera_select_mode != "id" && !s.camera_facing.eq_ignore_ascii_case("back") {
            result
                .warnings
                .push("Camera torch only works with the rear camera.".to_string());
        } else if eff_ver < (4, 0) {
            result
                .warnings
                .push("Camera torch (--camera-torch) requires scrcpy 4.0+.".to_string());
        } else {
            args.push("--camera-torch".to_string());
        }
    }

    if (s.camera_zoom - 1.0).abs() > 0.01 && s.camera_zoom.is_finite() {
        let z = s.camera_zoom.clamp(1.0, 10.0);
        if eff_ver < (4, 0) {
            result
                .warnings
                .push("Camera zoom (--camera-zoom) requires scrcpy 4.0+.".to_string());
        } else {
            args.push(format!("--camera-zoom={z:.2}"));
        }
    }

    let hwdec = s.hwdec.trim();
    if !hwdec.is_empty() && !hwdec.eq_ignore_ascii_case("auto") {
        if eff_ver < (5, 0) {
            result
                .warnings
                .push("Hardware decoder (--hwdec) requires scrcpy 5.0+.".to_string());
        } else {
            args.push(format!("--hwdec={hwdec}"));
        }
    }

    // 4. Orientation, Flip, Leveling & Crop
    if cap_ori != "0" || s.capture_orientation_lock {
        let ori_val = if s.capture_orientation_lock {
            format!("@{cap_ori}")
        } else {
            cap_ori.to_string()
        };
        args.push(format!("--capture-orientation={ori_val}"));
    }

    let disp_ori = if s.display_orientation.trim().is_empty() {
        "0"
    } else {
        s.display_orientation.trim()
    };
    if disp_ori != "0" {
        if eff_ver < (3, 0) {
            args.push(format!("--display-orientation={disp_ori}"));
        } else {
            args.push(format!("--orientation={disp_ori}"));
        }
    }

    if s.angle.abs() > 0.001 {
        args.push(format!("--angle={}", format_trimmed_float(s.angle)));
    }

    if s.crop_enabled && !s.crop.trim().is_empty() {
        args.push(format!("--crop={}", s.crop.trim()));
    } else if let Some(crop_val) = auto_crop {
        args.push(format!("--crop={crop_val}"));
    }

    // 5. Video Encoding
    if !s.video_codec.trim().is_empty() {
        let vc = s.video_codec.trim().to_lowercase();
        if matches!(vc.as_str(), "vp8" | "vp9") && eff_ver < (4, 1) {
            result.warnings.push(format!(
                "Codec '{vc}' requires scrcpy 4.1+ — falling back to h264."
            ));
            args.push("--video-codec=h264".to_string());
        } else {
            args.push(format!("--video-codec={vc}"));
        }
    }
    if !s.video_encoder.trim().is_empty() {
        args.push(format!("--video-encoder={}", s.video_encoder.trim()));
    }
    if s.video_bitrate_mbps > 0 {
        args.push(format!("--video-bit-rate={}M", s.video_bitrate_mbps));
    }
    if s.max_fps > 0 {
        args.push(format!("--max-fps={}", s.max_fps));
    }
    if s.video_buffer_ms > 0 {
        args.push(format!("--video-buffer={}", s.video_buffer_ms));
    }
    if s.ignore_encoder_constraints {
        if eff_ver >= (4, 1) {
            args.push("--ignore-video-encoder-constraints".to_string());
        } else {
            result.warnings.push(
                "--ignore-video-encoder-constraints requires scrcpy 4.1+ and was skipped."
                    .to_string(),
            );
        }
    }
    if s.print_fps {
        args.push("--print-fps".to_string());
    }

    let mut codec_opts = Vec::new();
    if s.gop_seconds > 0 {
        codec_opts.push(format!("i-frame-interval={}", s.gop_seconds));
    }
    if s.h264_high_profile
        && (s.video_codec.is_empty() || s.video_codec.eq_ignore_ascii_case("h264"))
    {
        codec_opts.push("profile=8".to_string());
    } else if !s.video_codec.is_empty() && s.video_codec.eq_ignore_ascii_case("h265") {
        // Lock HEVC to 8-bit SDR Main profile (HEVCProfileMain = 1)
        if !s.video_codec_options.to_lowercase().contains("profile=") {
            codec_opts.push("profile=1".to_string());
        }
    }
    if !s.video_codec_options.trim().is_empty() {
        codec_opts.push(s.video_codec_options.trim().to_string());
    }
    if !codec_opts.is_empty() {
        args.push(format!("--video-codec-options={}", codec_opts.join(",")));
    }

    // 6. Audio
    if !s.audio_enabled {
        args.push("--no-audio".to_string());
    } else {
        if !s.audio_source.trim().is_empty() {
            args.push(format!("--audio-source={}", s.audio_source.trim()));
        }
        if !s.audio_codec.trim().is_empty() {
            let ac = s.audio_codec.trim().to_lowercase();
            args.push(format!("--audio-codec={ac}"));
            if s.record_enabled && s.record_format == "mp4" && ac == "raw" {
                result.warnings.push(
                    "RAW audio cannot be muxed into MP4. Switch container to MKV or audio codec to AAC."
                        .to_string(),
                );
            }
            if s.record_enabled && s.record_format == "mp4" && ac == "flac" {
                result.warnings.push(
                    "AAC is recommended for MP4 YouTube uploads; FLAC works best in MKV."
                        .to_string(),
                );
            }
        }
        if !s.audio_encoder.trim().is_empty() {
            args.push(format!("--audio-encoder={}", s.audio_encoder.trim()));
        }
        if s.audio_bitrate_kbps > 0 && s.audio_codec != "flac" && s.audio_codec != "raw" {
            args.push(format!("--audio-bit-rate={}K", s.audio_bitrate_kbps));
        }
        if s.audio_buffer_ms > 0 && s.audio_buffer_ms != 50 {
            args.push(format!("--audio-buffer={}", s.audio_buffer_ms));
        }
        if s.audio_output_buffer_ms > 0 && s.audio_output_buffer_ms != 5 {
            args.push(format!(
                "--audio-output-buffer={}",
                s.audio_output_buffer_ms
            ));
        }
        if s.no_audio_playback {
            args.push("--no-audio-playback".to_string());
        }
    }

    // 7. OBS Window & Playback
    if s.no_playback {
        args.push("--no-playback".to_string());
        if !s.record_enabled {
            result
                .warnings
                .push("Headless mode (--no-playback) is ON without Recording enabled.".to_string());
        }
        if s.auto_open_obs {
            result.warnings.push(
                "OBS cannot Window-Capture scrcpy when --no-playback is enabled.".to_string(),
            );
        }
    } else {
        if !s.window_title.trim().is_empty() {
            args.push(format!("--window-title={}", s.window_title.trim()));
        }
        if s.window_borderless {
            args.push("--window-borderless".to_string());
            result.warnings.push(
                "Borderless hides the title bar (window cannot be dragged and may not show in OBS Window Capture). Leave unchecked for OBS."
                    .to_string(),
            );
        }
        if s.always_on_top {
            args.push("--always-on-top".to_string());
        }
        if s.fullscreen {
            args.push("--fullscreen".to_string());
        }
        if s.window_width > 0 {
            args.push(format!("--window-width={}", s.window_width));
        }
        if s.window_height > 0 {
            args.push(format!("--window-height={}", s.window_height));
        }
        if let Ok(wx) = s.window_x.trim().parse::<i32>() {
            args.push(format!("--window-x={wx}"));
        }
        if let Ok(wy) = s.window_y.trim().parse::<i32>() {
            args.push(format!("--window-y={wy}"));
        }
        let rd = s.render_driver.trim();
        if !rd.is_empty() && !rd.eq_ignore_ascii_case("auto") {
            args.push(format!("--render-driver={rd}"));
        }
        let hex = s.background_color.trim().trim_start_matches('#');
        if !hex.is_empty() {
            if eff_ver >= (4, 0) {
                args.push(format!("--background-color={hex}"));
            } else {
                result
                    .warnings
                    .push("--background-color requires scrcpy 4.0+ and was skipped.".to_string());
            }
        }
        if s.disable_screensaver {
            args.push("--disable-screensaver".to_string());
        }
        if s.keep_active {
            if eff_ver >= (4, 0) {
                args.push("--keep-active".to_string());
            } else {
                result
                    .warnings
                    .push("--keep-active requires scrcpy 4.0+ and was skipped.".to_string());
            }
        }
    }

    // 8. Recording
    if s.record_enabled {
        let rec_path = resolve_record_path(s, record_dir, now_override.unwrap_or_else(Local::now));
        result.record_file_path = rec_path.clone();
        args.push(format!("--record={rec_path}"));

        let fmt = if s.record_format == "mkv" {
            "mkv"
        } else {
            "mp4"
        };
        args.push(format!("--record-format={fmt}"));

        if !s.record_orientation.trim().is_empty() && s.record_orientation != "0" {
            args.push(format!(
                "--record-orientation={}",
                s.record_orientation.trim()
            ));
        }
    }

    if s.time_limit_sec > 0 {
        args.push(format!("--time-limit={}", s.time_limit_sec));
    }

    // 9. Extra Custom Flags
    if !s.extra_args.trim().is_empty() {
        args.extend(tokenize_args(&s.extra_args));
    }

    result.arguments_line = join_arguments(args);
    let exe = if scrcpy_path.trim().is_empty() {
        "scrcpy"
    } else {
        scrcpy_path
    };
    result.full_command_line = format!("{} {}", quote_arg(exe), result.arguments_line);
    result
}

pub fn build_safe_fallback_settings(
    s: &StudioSettings,
    probed_cameras: Option<&[CameraInfo]>,
) -> StudioSettings {
    let mut safe = s.clone();
    safe.camera_high_speed = false;
    safe.camera_fps = 0;
    safe.gop_seconds = 0;
    safe.video_bitrate_mbps = 0;
    safe.h264_high_profile = false;
    safe.video_codec = String::new();
    safe.video_encoder = String::new();
    safe.video_codec_options = String::new();
    if safe.camera_select_mode == "id" {
        safe.camera_select_mode = "facing".to_string();
    }

    let (cam, _) = find_matching_camera(&safe, probed_cameras);
    let mut best: Option<&CameraSizeEntry> = None;

    if let Some(c) = cam {
        let mut best_area_under_1280 = -1_i64;
        let mut smallest_area = i64::MAX;
        let mut smallest: Option<&CameraSizeEntry> = None;

        for entry in &c.standard_sizes {
            if entry.width < 160 || entry.height < 120 {
                continue;
            }
            let area = i64::from(entry.width) * i64::from(entry.height);
            if entry.width.max(entry.height) <= 1280 && area > best_area_under_1280 {
                best_area_under_1280 = area;
                best = Some(entry);
            }
            if area < smallest_area {
                smallest_area = area;
                smallest = Some(entry);
            }
        }
        if best.is_none() {
            best = smallest;
        }
    }

    if let Some(b) = best {
        let cap_ori = if safe.capture_orientation.trim().is_empty() {
            "0"
        } else {
            safe.capture_orientation.trim()
        };
        let cap_deg = parse_orientation_deg(cap_ori);
        let is_cap_rotated = cap_deg == 90 || cap_deg == 270;

        let mut target_ar: Option<f64> = None;
        if safe.camera_sizing_mode == SizingMode::Ar
            && !safe.camera_ar.trim().is_empty()
            && !safe.camera_ar.trim().eq_ignore_ascii_case("sensor")
        {
            target_ar = try_parse_aspect_ratio(safe.camera_ar.trim());
        } else if safe.camera_sizing_mode == SizingMode::Size && !safe.camera_size.trim().is_empty()
        {
            if let Some((pw, ph)) = parse_pixel_pair(safe.camera_size.trim()) {
                if pw < ph {
                    target_ar = Some(f64::from(pw) / f64::from(ph));
                }
            }
        }

        if let Some(ar) = target_ar {
            let pre_rot_ar = if is_cap_rotated { 1.0 / ar } else { ar };
            if let Some((cw, ch, cx, cy)) = compute_center_crop(b.width, b.height, pre_rot_ar) {
                safe.crop_enabled = true;
                safe.crop = format!("{cw}:{ch}:{cx}:{cy}");
            }
        }

        safe.camera_sizing_mode = SizingMode::Size;
        safe.camera_size = b.size.clone();
    } else {
        safe.camera_sizing_mode = SizingMode::Auto;
    }

    safe
}

fn normalized_capture_orientation_for_photo(val: &str) -> &str {
    let t = val.trim();
    t.strip_prefix("flip").unwrap_or(t)
}

pub fn settings_require_restart(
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
        || (s.camera_zoom - applied.camera_zoom).abs() > 0.01
        || s.hwdec != applied.hwdec
        || ori_changed
        || s.capture_orientation_lock != applied.capture_orientation_lock
        || s.display_orientation != applied.display_orientation
        || (s.angle - applied.angle).abs() > 0.01
        || s.crop_enabled != applied.crop_enabled
        || s.crop != applied.crop
        || s.video_codec != applied.video_codec
        || s.video_encoder != applied.video_encoder
        || s.video_codec_options != applied.video_codec_options
        || s.video_bitrate_mbps != applied.video_bitrate_mbps
        || s.gop_seconds != applied.gop_seconds
        || s.max_fps != applied.max_fps
        || s.video_buffer_ms != applied.video_buffer_ms
        || s.h264_high_profile != applied.h264_high_profile
        || s.ignore_encoder_constraints != applied.ignore_encoder_constraints
        || s.print_fps != applied.print_fps
        || s.audio_enabled != applied.audio_enabled
        || s.audio_source != applied.audio_source
        || s.audio_codec != applied.audio_codec
        || s.audio_encoder != applied.audio_encoder
        || s.audio_bitrate_kbps != applied.audio_bitrate_kbps
        || s.window_title != applied.window_title
        || s.window_borderless != applied.window_borderless
        || s.always_on_top != applied.always_on_top
        || s.fullscreen != applied.fullscreen
        || s.window_width != applied.window_width
        || s.window_height != applied.window_height
        || s.render_driver != applied.render_driver
        || s.background_color != applied.background_color
        || s.disable_screensaver != applied.disable_screensaver
        || s.keep_active != applied.keep_active
        || s.no_playback != applied.no_playback
        || s.serial != applied.serial
        || s.connection_mode != applied.connection_mode
        || s.record_enabled != applied.record_enabled
        || s.record_format != applied.record_format
        || s.extra_args != applied.extra_args
}

pub fn resolve_record_path(s: &StudioSettings, record_dir: &str, now: DateTime<Local>) -> String {
    let tmpl = if s.record_filename_template.trim().is_empty() {
        "YT_{date}_{time}"
    } else {
        &s.record_filename_template
    };

    let mut name = render_recording_filename_template(tmpl, s, now);
    if needs_filename_sanitization(&name) {
        name = sanitize_filename(&name);
    }
    if name.is_empty() {
        let _ = write!(
            name,
            "YT_{:04}-{:02}-{:02}_{:02}-{:02}-{:02}",
            now.year(),
            now.month(),
            now.day(),
            now.hour(),
            now.minute(),
            now.second()
        );
    }

    let ext = if s.record_format == "mkv" {
        ".mkv"
    } else {
        ".mp4"
    };
    if !ends_with_ascii_ci(&name, ext) {
        name.push_str(ext);
    }

    let base = if record_dir.trim().is_empty() {
        "."
    } else {
        record_dir.trim()
    };
    Path::new(base).join(name).to_string_lossy().into_owned()
}

fn render_recording_filename_template(
    tmpl: &str,
    s: &StudioSettings,
    now: DateTime<Local>,
) -> String {
    let bytes = tmpl.as_bytes();
    let mut out = String::with_capacity(tmpl.len() + 32);
    let mut last = 0usize;
    let mut i = 0usize;

    while i < bytes.len() {
        if bytes[i] == b'{' {
            let rest = &bytes[i..];
            if starts_with_ascii_ci(rest, b"{date}") {
                out.push_str(&tmpl[last..i]);
                let _ = write!(out, "{:04}-{:02}-{:02}", now.year(), now.month(), now.day());
                i += 6;
                last = i;
                continue;
            }
            if starts_with_ascii_ci(rest, b"{time}") {
                out.push_str(&tmpl[last..i]);
                let _ = write!(
                    out,
                    "{:02}-{:02}-{:02}",
                    now.hour(),
                    now.minute(),
                    now.second()
                );
                i += 6;
                last = i;
                continue;
            }
            if starts_with_ascii_ci(rest, b"{preset}") {
                out.push_str(&tmpl[last..i]);
                let preset_raw = if s.preset_slug.trim().is_empty() {
                    "scrcpy"
                } else {
                    &s.preset_slug
                };
                push_sanitized_slug(&mut out, preset_raw);
                i += 8;
                last = i;
                continue;
            }
            if starts_with_ascii_ci(rest, b"{res}") {
                out.push_str(&tmpl[last..i]);
                let res_raw = if s.camera_size.trim().is_empty() {
                    if s.camera_ar.trim().is_empty() {
                        "auto"
                    } else {
                        &s.camera_ar
                    }
                } else {
                    &s.camera_size
                };
                push_sanitized_slug(&mut out, res_raw);
                i += 5;
                last = i;
                continue;
            }
            if starts_with_ascii_ci(rest, b"{fps}") {
                out.push_str(&tmpl[last..i]);
                if s.camera_fps > 0 {
                    let _ = write!(out, "{}fps", s.camera_fps);
                } else {
                    out.push_str("auto");
                }
                i += 5;
                last = i;
                continue;
            }
        }
        i += 1;
    }

    out.push_str(&tmpl[last..]);
    out
}

pub fn build_obs_arguments(s: &StudioSettings) -> String {
    let mut args = Vec::new();
    if !s.obs_scene_name.trim().is_empty() {
        args.push("--scene".to_string());
        args.push(s.obs_scene_name.trim().to_string());
    }
    if s.obs_start_virtual_cam {
        args.push("--startvirtualcam".to_string());
    }
    if s.obs_start_recording {
        args.push("--startrecording".to_string());
    }
    join_arguments(&args)
}

pub fn tokenize_args(input: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    if input.trim().is_empty() {
        return tokens;
    }

    let mut cur = String::new();
    let mut quote: Option<char> = None;

    for ch in input.chars() {
        if let Some(q) = quote {
            if ch == q {
                quote = None;
            } else {
                cur.push(ch);
            }
        } else if ch == '"' || ch == '\'' {
            quote = Some(ch);
        } else if ch.is_whitespace() {
            if !cur.is_empty() {
                tokens.push(std::mem::take(&mut cur));
            }
        } else {
            cur.push(ch);
        }
    }
    if !cur.is_empty() {
        tokens.push(cur);
    }
    tokens
}

pub fn join_arguments(args: &[String]) -> String {
    args.iter()
        .map(|a| quote_arg(a))
        .collect::<Vec<_>>()
        .join(" ")
}

pub fn quote_arg(val: &str) -> String {
    if val.is_empty() {
        return "\"\"".to_string();
    }
    if val
        .chars()
        .any(|c| c.is_whitespace() || matches!(c, '"' | '&' | '|' | '<' | '>' | '^' | '(' | ')'))
    {
        format!("\"{}\"", val.replace('"', "\\\""))
    } else {
        val.to_string()
    }
}

fn find_matching_camera<'a>(
    s: &StudioSettings,
    probed_cameras: Option<&'a [CameraInfo]>,
) -> (Option<&'a CameraInfo>, bool) {
    let Some(cams) = probed_cameras else {
        return (None, false);
    };
    if cams.is_empty() {
        return (None, false);
    }

    let mut id_fallback_used = false;
    if s.camera_select_mode == "id" && !s.camera_id.trim().is_empty() {
        let target_id = s.camera_id.trim();
        if let Some(found) = cams.iter().find(|c| c.id.eq_ignore_ascii_case(target_id)) {
            return (Some(found), false);
        }
        id_fallback_used = true;
    }

    let facing = if s.camera_facing.trim().is_empty() {
        "back"
    } else {
        s.camera_facing.trim()
    };
    let found = cams
        .iter()
        .find(|c| c.facing.eq_ignore_ascii_case(facing))
        .or_else(|| cams.first());
    (found, id_fallback_used)
}

fn pick_best_size_for_target<'a>(
    pool: &[&'a CameraSizeEntry],
    want_w: i32,
    want_h: i32,
    pre_rot_ar: f64,
) -> Option<(&'a CameraSizeEntry, bool, i32, i32, i32, i32)> {
    let mut best: Option<(&'a CameraSizeEntry, bool, i32, i32, i32, i32)> = None;
    let mut best_enough = false;
    let mut best_raw_area = i64::MAX;
    let mut best_crop_area = -1_i64;
    let mut best_ar_diff = f64::MAX;

    for &c in pool {
        let (cropped, cw, ch, cx, cy) = match compute_center_crop(c.width, c.height, pre_rot_ar) {
            Some(vals) => (true, vals.0, vals.1, vals.2, vals.3),
            None => (false, c.width, c.height, 0, 0),
        };
        let enough = cw >= want_w && ch >= want_h;
        let raw_area = i64::from(c.width) * i64::from(c.height);
        let crop_area = i64::from(cw) * i64::from(ch);
        let ar_diff = ((f64::from(c.width) / f64::from(c.height)) - pre_rot_ar).abs();

        let take = if best.is_none() {
            true
        } else if enough != best_enough {
            enough
        } else if enough {
            raw_area < best_raw_area || (raw_area == best_raw_area && ar_diff < best_ar_diff)
        } else {
            crop_area > best_crop_area
                || (crop_area == best_crop_area && raw_area < best_raw_area)
                || (crop_area == best_crop_area
                    && raw_area == best_raw_area
                    && ar_diff < best_ar_diff)
        };

        if take {
            best = Some((c, cropped, cw, ch, cx, cy));
            best_enough = enough;
            best_raw_area = raw_area;
            best_crop_area = crop_area;
            best_ar_diff = ar_diff;
        }
    }

    best
}

fn pick_best_size_for_ar<'a>(
    pool: &[&'a CameraSizeEntry],
    pre_rot_ar: f64,
) -> Option<(&'a CameraSizeEntry, bool, i32, i32, i32, i32)> {
    let mut best: Option<(&'a CameraSizeEntry, bool, i32, i32, i32, i32)> = None;
    let mut best_crop_area = -1_i64;
    let mut best_raw_area = i64::MAX;
    let mut best_ar_diff = f64::MAX;

    for &c in pool {
        let (cropped, cw, ch, cx, cy) = match compute_center_crop(c.width, c.height, pre_rot_ar) {
            Some(vals) => (true, vals.0, vals.1, vals.2, vals.3),
            None => (false, c.width, c.height, 0, 0),
        };
        let crop_area = i64::from(cw) * i64::from(ch);
        let raw_area = i64::from(c.width) * i64::from(c.height);
        let ar_diff = ((f64::from(c.width) / f64::from(c.height)) - pre_rot_ar).abs();

        let take = best.is_none()
            || crop_area > best_crop_area
            || (crop_area == best_crop_area && raw_area < best_raw_area)
            || (crop_area == best_crop_area && raw_area == best_raw_area && ar_diff < best_ar_diff);

        if take {
            best = Some((c, cropped, cw, ch, cx, cy));
            best_crop_area = crop_area;
            best_raw_area = raw_area;
            best_ar_diff = ar_diff;
        }
    }

    best
}

pub fn compute_center_crop(src_w: i32, src_h: i32, target_ar: f64) -> Option<(i32, i32, i32, i32)> {
    if src_w <= 0 || src_h <= 0 || target_ar <= 0.01 {
        return None;
    }

    let src_ar = f64::from(src_w) / f64::from(src_h);
    if (src_ar / target_ar - 1.0).abs() <= 0.015 {
        return None;
    }

    let (crop_w, crop_h) = if src_ar > target_ar {
        let ch = round_to_multiple(f64::from(src_h), 8, 64, src_h);
        let cw = round_to_multiple(f64::from(ch) * target_ar, 8, 64, src_w);
        (cw, ch)
    } else {
        let cw = round_to_multiple(f64::from(src_w), 8, 64, src_w);
        let ch = round_to_multiple(f64::from(cw) / target_ar, 8, 64, src_h);
        (cw, ch)
    };

    let crop_x = round_to_multiple(
        f64::from(src_w - crop_w) / 2.0,
        2,
        0,
        (src_w - crop_w).max(0),
    );
    let crop_y = round_to_multiple(
        f64::from(src_h - crop_h) / 2.0,
        2,
        0,
        (src_h - crop_h).max(0),
    );

    if crop_w < src_w || crop_h < src_h {
        Some((crop_w, crop_h, crop_x, crop_y))
    } else {
        None
    }
}

fn round_to_multiple(val: f64, mult: i32, min: i32, max: i32) -> i32 {
    let mut max_aligned = (max / mult) * mult;
    if max_aligned <= 0 {
        max_aligned = max;
    }
    let min_clamped = min.min(max_aligned);
    let rounded = (round_half_to_even(val / f64::from(mult)) as i32) * mult;
    rounded.clamp(min_clamped, max_aligned)
}

fn round_half_to_even(x: f64) -> f64 {
    let floor = x.floor();
    let frac = x - floor;
    if (frac - 0.5).abs() < 1e-9 {
        if (floor as i64) % 2 == 0 {
            floor
        } else {
            floor + 1.0
        }
    } else {
        x.round()
    }
}

fn parse_pixel_pair(text: &str) -> Option<(i32, i32)> {
    let (w_str, h_str) = text.split_once(['x', 'X'])?;
    if w_str.is_empty()
        || h_str.is_empty()
        || !w_str.bytes().all(|b| b.is_ascii_digit())
        || !h_str.bytes().all(|b| b.is_ascii_digit())
    {
        return None;
    }
    let w = w_str.parse::<i32>().ok()?;
    let h = h_str.parse::<i32>().ok()?;
    if w > 0 && h > 0 {
        Some((w, h))
    } else {
        None
    }
}

pub fn try_parse_aspect_ratio(ar_trim: &str) -> Option<f64> {
    if ar_trim.is_empty() {
        return None;
    }
    if let Some((a, b)) = ar_trim.split_once(':') {
        let aw = a.trim().parse::<f64>().ok()?;
        let ah = b.trim().parse::<f64>().ok()?;
        if aw > 0.0 && ah > 0.0 {
            return Some(aw / ah);
        }
        return None;
    }
    let single = ar_trim.parse::<f64>().ok()?;
    if single > 0.05 {
        Some(single)
    } else {
        None
    }
}

fn invert_ar_string(ar_trim: &str, ar_ratio: f64) -> String {
    if let Some((a, b)) = ar_trim.split_once(':') {
        format!("{}:{}", b.trim(), a.trim())
    } else {
        format_trimmed_float(1.0 / ar_ratio)
    }
}

pub fn parse_orientation_deg(orient: &str) -> i32 {
    let trimmed = orient.trim();
    let raw = if starts_with_ascii_ci(trimmed.as_bytes(), b"flip") {
        &trimmed[4..]
    } else {
        trimmed
    };
    raw.parse::<i32>().map(|d| d % 360).unwrap_or(0)
}

fn format_trimmed_float(v: f64) -> String {
    let s = format!("{v:.2}");
    let s = s.trim_end_matches('0').trim_end_matches('.');
    if s.is_empty() {
        "0".to_string()
    } else {
        s.to_string()
    }
}

#[inline]
fn starts_with_ascii_ci(haystack: &[u8], prefix: &[u8]) -> bool {
    haystack.len() >= prefix.len() && haystack[..prefix.len()].eq_ignore_ascii_case(prefix)
}

#[inline]
fn ends_with_ascii_ci(haystack: &str, suffix: &str) -> bool {
    let h = haystack.as_bytes();
    let s = suffix.as_bytes();
    h.len() >= s.len() && h[h.len() - s.len()..].eq_ignore_ascii_case(s)
}

fn push_sanitized_slug(out: &mut String, raw: &str) {
    let mut prev_us = false;
    for ch in raw.chars() {
        if ch.is_ascii_alphanumeric() || ch == '_' || ch == '-' {
            out.push(ch);
            prev_us = false;
        } else if !prev_us {
            out.push('_');
            prev_us = true;
        }
    }
}

#[inline]
fn needs_filename_sanitization(raw: &str) -> bool {
    raw.trim().len() != raw.len()
        || raw.bytes().any(|b| {
            matches!(
                b,
                b'<' | b'>' | b':' | b'"' | b'/' | b'\\' | b'|' | b'?' | b'*'
            )
        })
}

fn sanitize_filename(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut prev_us = false;
    for ch in raw.chars() {
        if matches!(ch, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*') {
            if !prev_us {
                out.push('_');
                prev_us = true;
            }
        } else {
            out.push(ch);
            prev_us = false;
        }
    }
    out.trim().to_string()
}

#[allow(dead_code)]
fn replace_case_insensitive(haystack: &str, needle: &str, replacement: &str) -> String {
    if needle.is_empty() {
        return haystack.to_string();
    }
    if needle.is_ascii() {
        let h_bytes = haystack.as_bytes();
        let n_bytes = needle.as_bytes();
        let n_len = n_bytes.len();
        if h_bytes.len() < n_len {
            return haystack.to_string();
        }
        let first = n_bytes[0];
        let mut out = String::with_capacity(haystack.len());
        let mut last = 0usize;
        let mut i = 0usize;
        while i + n_len <= h_bytes.len() {
            if h_bytes[i].eq_ignore_ascii_case(&first)
                && h_bytes[i..i + n_len].eq_ignore_ascii_case(n_bytes)
            {
                out.push_str(&haystack[last..i]);
                out.push_str(replacement);
                i += n_len;
                last = i;
            } else {
                i += 1;
            }
        }
        if last == 0 {
            return haystack.to_string();
        }
        out.push_str(&haystack[last..]);
        return out;
    }

    let needle_lower: Vec<char> = needle.chars().flat_map(char::to_lowercase).collect();
    if needle_lower.is_empty() {
        return haystack.to_string();
    }
    let chars: Vec<(usize, char)> = haystack.char_indices().collect();
    let mut out = String::with_capacity(haystack.len());
    let mut last_byte = 0usize;
    let mut idx = 0usize;
    while idx < chars.len() {
        let mut ci = idx;
        let mut ni = 0usize;
        let mut matched = true;
        while ni < needle_lower.len() {
            if ci >= chars.len() {
                matched = false;
                break;
            }
            for lc in chars[ci].1.to_lowercase() {
                if ni >= needle_lower.len() || lc != needle_lower[ni] {
                    matched = false;
                    break;
                }
                ni += 1;
            }
            if !matched {
                break;
            }
            ci += 1;
        }
        if matched && ni == needle_lower.len() {
            let start_byte = chars[idx].0;
            let end_byte = if ci < chars.len() {
                chars[ci].0
            } else {
                haystack.len()
            };
            out.push_str(&haystack[last_byte..start_byte]);
            out.push_str(replacement);
            last_byte = end_byte;
            idx = ci;
        } else {
            idx += 1;
        }
    }
    if last_byte == 0 {
        return haystack.to_string();
    }
    out.push_str(&haystack[last_byte..]);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::builtin_presets;
    use chrono::TimeZone;

    #[test]
    fn preset_and_v4_flags_generate_cleanly() {
        let presets = builtin_presets();
        assert!(presets.len() >= 7);
        assert_eq!(presets[0].id, "studio-default");

        let fixed_dt = Local.with_ymd_and_hms(2026, 12, 1, 21, 55, 0).unwrap();
        let b1 = build_scrcpy_command(
            &presets[0].settings,
            r"C:\scrcpy\scrcpy.exe",
            r"C:\Rec",
            4,
            Some(fixed_dt),
            None,
        );
        assert!(b1.args.contains(&"--video-source=camera".to_string()));
        assert!(b1.args.contains(&"--camera-ar=16:10".to_string()));
        assert!(b1.args.contains(&"--no-audio".to_string()));

        let s41 = StudioSettings {
            camera_facing: "back".to_string(),
            camera_select_mode: "id".to_string(),
            camera_id: "2".to_string(),
            camera_sizing_mode: SizingMode::Size,
            camera_size: "1920x1200".to_string(),
            camera_fps: 60,
            camera_torch_mode: TorchMode::Always,
            angle: 1.5,
            video_codec: "h265".to_string(),
            h264_high_profile: false,
            background_color: "#000000".to_string(),
            obs_scene_name: "YouTube Facecam".to_string(),
            obs_start_virtual_cam: true,
            ..StudioSettings::default()
        };
        let b2 = build_scrcpy_command(&s41, "scrcpy", r"C:\Rec", 4, Some(fixed_dt), None);
        assert!(b2.args.contains(&"--camera-id=2".to_string()));
        assert!(b2.args.contains(&"--camera-size=1920x1200".to_string()));
        assert!(b2.args.contains(&"--camera-torch".to_string()));
        assert!(b2.args.contains(&"--angle=1.5".to_string()));
        assert!(b2.args.contains(&"--background-color=000000".to_string()));
        assert!(b2
            .args
            .contains(&"--video-codec-options=i-frame-interval=2,profile=1".to_string()));

        let obs_args = build_obs_arguments(&s41);
        assert!(obs_args.contains("--scene \"YouTube Facecam\""));
        assert!(obs_args.contains("--startvirtualcam"));
    }

    #[test]
    fn torch_modes_respect_recording_state() {
        let always = StudioSettings {
            camera_facing: "back".to_string(),
            camera_torch_mode: TorchMode::Always,
            ..StudioSettings::default()
        };
        assert!(
            build_scrcpy_command(&always, "scrcpy.exe", ".", 4, None, None)
                .args
                .contains(&"--camera-torch".to_string())
        );

        let rec_off = StudioSettings {
            camera_facing: "back".to_string(),
            camera_torch_mode: TorchMode::Recording,
            record_enabled: false,
            obs_start_recording: false,
            ..StudioSettings::default()
        };
        assert!(
            !build_scrcpy_command(&rec_off, "scrcpy.exe", ".", 4, None, None)
                .args
                .contains(&"--camera-torch".to_string())
        );

        let rec_on = StudioSettings {
            camera_facing: "back".to_string(),
            camera_torch_mode: TorchMode::Recording,
            record_enabled: true,
            ..StudioSettings::default()
        };
        assert!(
            build_scrcpy_command(&rec_on, "scrcpy.exe", ".", 4, None, None)
                .args
                .contains(&"--camera-torch".to_string())
        );
    }

    #[test]
    fn unprobed_portrait_modes_adapt_cleanly() {
        let p_ar0 = build_scrcpy_command(
            &StudioSettings {
                camera_sizing_mode: SizingMode::Ar,
                camera_ar: "9:16".to_string(),
                capture_orientation: "0".to_string(),
                ..StudioSettings::default()
            },
            "scrcpy.exe",
            ".",
            4,
            None,
            None,
        );
        assert!(p_ar0.args.contains(&"--camera-size=1920x1080".to_string()));
        assert!(p_ar0.args.contains(&"--crop=608:1080:656:0".to_string()));
        assert!(!p_ar0.args.contains(&"--camera-ar=9:16".to_string()));

        let p_ar90 = build_scrcpy_command(
            &StudioSettings {
                camera_sizing_mode: SizingMode::Ar,
                camera_ar: "9:16".to_string(),
                capture_orientation: "90".to_string(),
                ..StudioSettings::default()
            },
            "scrcpy.exe",
            ".",
            4,
            None,
            None,
        );
        assert!(p_ar90.args.contains(&"--camera-ar=16:9".to_string()));
        assert!(!p_ar90.args.iter().any(|a| a.starts_with("--crop=")));

        let p_size0 = build_scrcpy_command(
            &StudioSettings {
                camera_sizing_mode: SizingMode::Size,
                camera_size: "1080x1920".to_string(),
                capture_orientation: "0".to_string(),
                ..StudioSettings::default()
            },
            "scrcpy.exe",
            ".",
            4,
            None,
            None,
        );
        assert!(p_size0
            .args
            .contains(&"--camera-size=1920x1080".to_string()));
        assert!(p_size0.args.contains(&"--crop=608:1080:656:0".to_string()));
    }

    #[test]
    fn multi_phone_hardware_aware_adaptation_covers_diverse_devices() {
        let rear_16x9 = CameraInfo {
            id: "0".to_string(),
            facing: "back".to_string(),
            sensor_size: "4000x3000".to_string(),
            fps: vec![15, 30],
            standard_sizes: vec![
                CameraSizeEntry {
                    size: "1920x1080".to_string(),
                    width: 1920,
                    height: 1080,
                    fps: vec![],
                    is_high_speed: false,
                },
                CameraSizeEntry {
                    size: "1280x720".to_string(),
                    width: 1280,
                    height: 720,
                    fps: vec![],
                    is_high_speed: false,
                },
            ],
            high_speed_sizes: vec![],
        };
        let front_4x3 = CameraInfo {
            id: "1".to_string(),
            facing: "front".to_string(),
            sensor_size: "3264x2448".to_string(),
            fps: vec![15, 30],
            standard_sizes: vec![
                CameraSizeEntry {
                    size: "1600x1200".to_string(),
                    width: 1600,
                    height: 1200,
                    fps: vec![],
                    is_high_speed: false,
                },
                CameraSizeEntry {
                    size: "640x480".to_string(),
                    width: 640,
                    height: 480,
                    fps: vec![],
                    is_high_speed: false,
                },
            ],
            high_speed_sizes: vec![],
        };
        let mixed = vec![rear_16x9, front_4x3];

        // 1. 16:10 @ 60fps on 16:9-only 30fps phone
        let cmd_16x10 = build_scrcpy_command(
            &StudioSettings {
                camera_facing: "back".to_string(),
                camera_sizing_mode: SizingMode::Ar,
                camera_ar: "16:10".to_string(),
                camera_fps: 60,
                ..StudioSettings::default()
            },
            "scrcpy.exe",
            ".",
            4,
            None,
            Some(&mixed),
        );
        assert!(cmd_16x10
            .args
            .contains(&"--camera-size=1920x1080".to_string()));
        assert!(cmd_16x10
            .args
            .contains(&"--crop=1728:1080:96:0".to_string()));
        assert!(cmd_16x10.args.contains(&"--camera-fps=30".to_string()));

        // 2. 9:16 Shorts at 90deg on 4:3-only 30fps front cam
        let cmd_shorts = build_scrcpy_command(
            &StudioSettings {
                camera_facing: "front".to_string(),
                camera_sizing_mode: SizingMode::Ar,
                camera_ar: "9:16".to_string(),
                capture_orientation: "90".to_string(),
                camera_fps: 60,
                ..StudioSettings::default()
            },
            "scrcpy.exe",
            ".",
            4,
            None,
            Some(&mixed),
        );
        assert!(cmd_shorts
            .args
            .contains(&"--camera-size=1600x1200".to_string()));
        assert!(cmd_shorts
            .args
            .contains(&"--crop=1600:896:0:152".to_string()));
        assert!(cmd_shorts.args.contains(&"--camera-fps=30".to_string()));

        // 3. 720p-max budget camera with 9:16 Shorts
        let budget = vec![CameraInfo {
            id: "0".to_string(),
            facing: "back".to_string(),
            sensor_size: "1280x720".to_string(),
            fps: vec![30],
            standard_sizes: vec![CameraSizeEntry {
                size: "1280x720".to_string(),
                width: 1280,
                height: 720,
                fps: vec![],
                is_high_speed: false,
            }],
            high_speed_sizes: vec![],
        }];
        let cmd_720 = build_scrcpy_command(
            &StudioSettings {
                camera_facing: "back".to_string(),
                camera_sizing_mode: SizingMode::Ar,
                camera_ar: "9:16".to_string(),
                capture_orientation: "0".to_string(),
                camera_fps: 30,
                ..StudioSettings::default()
            },
            "scrcpy.exe",
            ".",
            4,
            None,
            Some(&budget),
        );
        assert!(cmd_720.args.contains(&"--camera-size=1280x720".to_string()));
        assert!(cmd_720.args.contains(&"--crop=408:720:436:0".to_string()));

        // 4. 4K and 1200p requests on 1080p-max phone
        let cmd_4k = build_scrcpy_command(
            &StudioSettings {
                camera_sizing_mode: SizingMode::Size,
                camera_size: "3840x2160".to_string(),
                camera_fps: 30,
                ..StudioSettings::default()
            },
            "scrcpy.exe",
            ".",
            4,
            None,
            Some(&mixed),
        );
        assert!(cmd_4k.args.contains(&"--camera-size=1920x1080".to_string()));
        assert!(!cmd_4k.args.iter().any(|a| a.starts_with("--crop=")));

        let cmd_1200 = build_scrcpy_command(
            &StudioSettings {
                camera_sizing_mode: SizingMode::Size,
                camera_size: "1920x1200".to_string(),
                camera_fps: 30,
                ..StudioSettings::default()
            },
            "scrcpy.exe",
            ".",
            4,
            None,
            Some(&mixed),
        );
        assert!(cmd_1200
            .args
            .contains(&"--camera-size=1920x1080".to_string()));
        assert!(cmd_1200.args.contains(&"--crop=1728:1080:96:0".to_string()));

        // 5. Stale camera ID falls back cleanly
        let cmd_id = build_scrcpy_command(
            &StudioSettings {
                camera_select_mode: "id".to_string(),
                camera_id: "5".to_string(),
                camera_facing: "back".to_string(),
                ..StudioSettings::default()
            },
            "scrcpy.exe",
            ".",
            4,
            None,
            Some(&mixed),
        );
        assert!(cmd_id.args.contains(&"--camera-id=0".to_string()));
        assert!(!cmd_id.args.contains(&"--camera-id=5".to_string()));

        // 6. High-speed request without high-speed sizes drops flag & clamps FPS
        let cmd_hs = build_scrcpy_command(
            &StudioSettings {
                camera_facing: "back".to_string(),
                camera_high_speed: true,
                camera_fps: 120,
                ..StudioSettings::default()
            },
            "scrcpy.exe",
            ".",
            4,
            None,
            Some(&mixed),
        );
        assert!(!cmd_hs.args.contains(&"--camera-high-speed".to_string()));
        assert!(cmd_hs.args.contains(&"--camera-fps=30".to_string()));

        // 7. Safe fallback clears risky options
        let safe = build_safe_fallback_settings(
            &StudioSettings {
                camera_select_mode: "id".to_string(),
                camera_id: "5".to_string(),
                camera_high_speed: true,
                camera_fps: 120,
                h264_high_profile: true,
                camera_sizing_mode: SizingMode::Ar,
                camera_ar: "9:16".to_string(),
                ..StudioSettings::default()
            },
            Some(&mixed),
        );
        assert!(!safe.camera_high_speed);
        assert_eq!(safe.camera_fps, 0);
        assert!(!safe.h264_high_profile);
        assert_eq!(safe.camera_select_mode, "facing");
    }

    #[test]
    fn high_res_presets_emit_explicit_dimensions_and_ignore_auto_render_driver() {
        let presets = builtin_presets();
        let p1600 = presets.iter().find(|p| p.id == "youtube-1440p60").unwrap();
        let p4k = presets.iter().find(|p| p.id == "youtube-4k-uhd").unwrap();
        let cmd1600 = build_scrcpy_command(&p1600.settings, "scrcpy.exe", ".", 4, None, None);
        let cmd4k = build_scrcpy_command(&p4k.settings, "scrcpy.exe", ".", 4, None, None);
        assert!(cmd1600
            .args
            .contains(&"--camera-size=2560x1600".to_string()));
        assert!(cmd4k.args.contains(&"--camera-size=3840x2160".to_string()));

        let auto_rd = StudioSettings {
            render_driver: "auto".to_string(),
            ..StudioSettings::default()
        };
        let cmd_rd = build_scrcpy_command(&auto_rd, "scrcpy.exe", ".", 4, None, None);
        assert!(!cmd_rd.args.iter().any(|a| a.starts_with("--render-driver")));
    }

    #[test]
    fn replace_case_insensitive_handles_unicode_length_changes_without_panicking() {
        assert_eq!(
            replace_case_insensitive("İSTANBUL_{DATE}_cam", "{date}", "2026-12-25"),
            "İSTANBUL_2026-12-25_cam"
        );
        assert_eq!(
            replace_case_insensitive("straße_ẞ_{TIME}", "{time}", "120000"),
            "straße_ẞ_120000"
        );
    }

    #[test]
    fn scrcpy_version_gating_covers_unknown_3_4_and_5() {
        let s = StudioSettings {
            camera_facing: "back".to_string(),
            camera_torch_mode: TorchMode::Always,
            background_color: "#112233".to_string(),
            keep_active: true,
            video_codec: "vp9".to_string(),
            ignore_encoder_constraints: true,
            ..StudioSettings::default()
        };

        // Unknown (0, 0) treated conservatively as 3.0
        let v0 = build_scrcpy_command_with_version(&s, "scrcpy", ".", 0, 0, None, None);
        assert!(!v0.args.contains(&"--camera-torch".to_string()));
        assert!(!v0.args.iter().any(|a| a.starts_with("--background-color=")));
        assert!(!v0.args.contains(&"--keep-active".to_string()));
        assert!(v0.args.contains(&"--video-codec=h264".to_string()));
        assert!(!v0
            .args
            .contains(&"--ignore-video-encoder-constraints".to_string()));

        // scrcpy 3.3
        let v3 = build_scrcpy_command_with_version(&s, "scrcpy", ".", 3, 3, None, None);
        assert!(!v3.args.contains(&"--camera-torch".to_string()));
        assert!(v3.args.contains(&"--video-codec=h264".to_string()));

        // scrcpy 4.0 enables torch/bg/keep-active, still gates vp9 & ignore-encoder-constraints to 4.1
        let v40 = build_scrcpy_command_with_version(&s, "scrcpy", ".", 4, 0, None, None);
        assert!(v40.args.contains(&"--camera-torch".to_string()));
        assert!(v40.args.contains(&"--background-color=112233".to_string()));
        assert!(v40.args.contains(&"--keep-active".to_string()));
        assert!(v40.args.contains(&"--video-codec=h264".to_string()));
        assert!(!v40
            .args
            .contains(&"--ignore-video-encoder-constraints".to_string()));

        // scrcpy 4.1 and 5.0 enable everything
        for (maj, min) in [(4, 1), (5, 0)] {
            let v = build_scrcpy_command_with_version(&s, "scrcpy", ".", maj, min, None, None);
            assert!(v.args.contains(&"--camera-torch".to_string()));
            assert!(v.args.contains(&"--video-codec=vp9".to_string()));
            assert!(v
                .args
                .contains(&"--ignore-video-encoder-constraints".to_string()));
        }
    }

    #[test]
    fn settings_require_restart_detects_all_launch_fields_and_ignores_obs() {
        let base = StudioSettings::default();
        assert!(!settings_require_restart(&base, Some(&base), true));

        // Non-restart OBS / color-grade fields
        let mut obs_only = base.clone();
        obs_only.live_zoom = 1.8;
        obs_only.obs_color_brightness = 0.2;
        obs_only.color_grade.pro_mode_enabled = true;
        obs_only.color_grade.exposure = 0.4;
        obs_only.camera_mode = CameraMode::Photo;
        assert!(!settings_require_restart(&obs_only, Some(&base), true));

        // Newly covered launch fields must trigger restart while running
        let mut m = base.clone();
        m.video_encoder = "c2.android.avc.encoder".to_string();
        assert!(settings_require_restart(&m, Some(&base), true));
        assert!(!settings_require_restart(&m, Some(&base), false));

        let mut m = base.clone();
        m.max_fps = 30;
        assert!(settings_require_restart(&m, Some(&base), true));

        let mut m = base.clone();
        m.audio_codec = "opus".to_string();
        assert!(settings_require_restart(&m, Some(&base), true));

        let mut m = base.clone();
        m.audio_encoder = "c2.android.aac.encoder".to_string();
        assert!(settings_require_restart(&m, Some(&base), true));

        let mut m = base.clone();
        m.no_playback = true;
        assert!(settings_require_restart(&m, Some(&base), true));

        let mut m = base.clone();
        m.serial = "ABC123".to_string();
        assert!(settings_require_restart(&m, Some(&base), true));

        let mut m = base.clone();
        m.connection_mode = "tcpip".to_string();
        assert!(settings_require_restart(&m, Some(&base), true));

        let mut m = base.clone();
        m.window_title = "CustomCam".to_string();
        assert!(settings_require_restart(&m, Some(&base), true));

        let mut m = base.clone();
        m.render_driver = "vulkan".to_string();
        assert!(settings_require_restart(&m, Some(&base), true));

        // Photo mode horizontal flip does not force restart
        let mut p1 = base.clone();
        p1.camera_mode = CameraMode::Photo;
        p1.capture_orientation = "90".to_string();
        let mut p2 = p1.clone();
        p2.capture_orientation = "flip90".to_string();
        assert!(!settings_require_restart(&p2, Some(&p1), true));
    }

    #[test]
    fn zoom_and_hwdec_gating_and_restart_checks() {
        let base = StudioSettings {
            camera_zoom: 2.25,
            hwdec: "d3d11va".to_string(),
            ..StudioSettings::default()
        };

        // scrcpy 3 omits both zoom and hwdec
        let v3 = build_scrcpy_command(&base, "scrcpy.exe", "/tmp", 3, None, None);
        assert!(!v3.args.iter().any(|a| a.starts_with("--camera-zoom=")));
        assert!(!v3.args.iter().any(|a| a.starts_with("--hwdec=")));

        // scrcpy 4 includes --camera-zoom but omits --hwdec
        let v4 = build_scrcpy_command(&base, "scrcpy.exe", "/tmp", 4, None, None);
        assert!(v4.args.contains(&"--camera-zoom=2.25".to_string()));
        assert!(!v4.args.iter().any(|a| a.starts_with("--hwdec=")));

        // scrcpy 5 includes both --camera-zoom and --hwdec
        let v5 = build_scrcpy_command(&base, "scrcpy.exe", "/tmp", 5, None, None);
        assert!(v5.args.contains(&"--camera-zoom=2.25".to_string()));
        assert!(v5.args.contains(&"--hwdec=d3d11va".to_string()));

        // zoom=1.0 is default and omitted
        let mut unit_zoom = base.clone();
        unit_zoom.camera_zoom = 1.0;
        let v5_unit = build_scrcpy_command(&unit_zoom, "scrcpy.exe", "/tmp", 5, None, None);
        assert!(!v5_unit.args.iter().any(|a| a.starts_with("--camera-zoom=")));

        // Both fields trigger restart when running
        let def = StudioSettings::default();
        let mut z = def.clone();
        z.camera_zoom = 1.5;
        assert!(settings_require_restart(&z, Some(&def), true));
        assert!(!settings_require_restart(&z, Some(&def), false));

        let mut h = def.clone();
        h.hwdec = "dxva2".to_string();
        assert!(settings_require_restart(&h, Some(&def), true));
        assert!(!settings_require_restart(&h, Some(&def), false));
    }

    #[test]
    fn resolve_record_path_handles_mixed_case_repeated_unknown_and_nested_tokens() {
        let fixed_dt = Local.with_ymd_and_hms(2026, 12, 30, 8, 5, 9).unwrap();
        let s = StudioSettings {
            record_filename_template: "{DATE}_{TiMe}_{Preset}_{RES}_{Fps}_{DATE}_{unknown}_{{fps}}"
                .to_string(),
            preset_slug: "YouTube 4K!".to_string(),
            camera_size: "1920x1080".to_string(),
            camera_fps: 60,
            record_format: "mkv".to_string(),
            ..StudioSettings::default()
        };
        let path = resolve_record_path(&s, "/recs", fixed_dt);
        assert!(
            path.ends_with(
                "2026-12-30_08-05-09_YouTube_4K__1920x1080_60fps_2026-12-30_{unknown}_{60fps}.mkv"
            ),
            "unexpected resolved path: {path}"
        );

        // Empty / whitespace template falls back to YT_{date}_{time}
        let empty_tmpl = StudioSettings {
            record_filename_template: "   ".to_string(),
            record_format: "mp4".to_string(),
            ..StudioSettings::default()
        };
        let fallback_path = resolve_record_path(&empty_tmpl, "/recs", fixed_dt);
        assert!(
            fallback_path.ends_with("YT_2026-12-30_08-05-09.mp4"),
            "unexpected fallback path: {fallback_path}"
        );

        // Existing uppercase extension is not duplicated
        let has_ext = StudioSettings {
            record_filename_template: "clip_{DATE}.MKV".to_string(),
            record_format: "mkv".to_string(),
            ..StudioSettings::default()
        };
        let ext_path = resolve_record_path(&has_ext, "/recs", fixed_dt);
        assert!(ext_path.ends_with("clip_2026-12-30.MKV"));
        assert!(!ext_path.ends_with(".MKV.mkv"));

        // replace_case_insensitive edge cases
        assert_eq!(replace_case_insensitive("", "{date}", "x"), "");
        assert_eq!(replace_case_insensitive("abc", "", "x"), "abc");
        assert_eq!(
            replace_case_insensitive("{FPS}-{fps}-{Fps}-{foo}", "{fps}", "60fps"),
            "60fps-60fps-60fps-{foo}"
        );
    }
}
