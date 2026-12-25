use crate::models::{CameraInfo, CameraSizeEntry, DeviceInfo, EncoderInfo};
use regex::{Regex, RegexBuilder};
use std::collections::HashMap;
use std::sync::OnceLock;

fn regex_cached(
    cell: &'static OnceLock<Option<Regex>>,
    pattern: &str,
    ignore_case: bool,
) -> Option<&'static Regex> {
    cell.get_or_init(|| {
        RegexBuilder::new(pattern)
            .case_insensitive(ignore_case)
            .build()
            .ok()
    })
    .as_ref()
}

pub fn parse_adb_devices(output: &str) -> Vec<DeviceInfo> {
    let mut devices = Vec::new();
    if output.is_empty() {
        return devices;
    }

    for raw in output.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with("List of devices") || line.starts_with('*') {
            continue;
        }

        let parts: Vec<&str> = line.split_whitespace().collect();
        if parts.len() < 2 {
            continue;
        }

        let serial = parts[0].to_string();
        let (state, attr_start) = if parts[1] == "no" && parts.get(2) == Some(&"permissions") {
            ("no permissions".to_string(), 3)
        } else {
            (parts[1].to_string(), 2)
        };
        let mut model = serial.clone();

        for part in &parts[attr_start..] {
            if let Some((k, v)) = part.split_once(':') {
                if k == "model" || (k == "device" && model == serial) {
                    model = v.replace('_', " ");
                }
            }
        }

        let is_tcp = serial.contains(':') || serial.contains("._adb-tls");
        devices.push(DeviceInfo {
            serial,
            state,
            model,
            connection_type: if is_tcp {
                "wifi".to_string()
            } else {
                "usb".to_string()
            },
        });
    }

    devices
}

pub fn parse_cameras(output: &str) -> Vec<CameraInfo> {
    static RX_CAM_LINE: OnceLock<Option<Regex>> = OnceLock::new();
    static RX_FACING: OnceLock<Option<Regex>> = OnceLock::new();
    static RX_SIZE: OnceLock<Option<Regex>> = OnceLock::new();
    static RX_FPS: OnceLock<Option<Regex>> = OnceLock::new();

    let mut list = Vec::new();
    if output.is_empty() {
        return list;
    }

    let Some(rx_cam_line) = regex_cached(&RX_CAM_LINE, r"--camera-id=([^\s]+)\s*\(([^)]+)\)", true)
    else {
        return list;
    };
    let rx_facing = regex_cached(&RX_FACING, r"\b(front|back|external)\b", true);
    let rx_size = regex_cached(&RX_SIZE, r"(\d+x\d+)", false);
    let rx_fps = regex_cached(&RX_FPS, r"fps=\[([^\]]+)\]", true);

    for raw in output.lines() {
        let trimmed = raw.trim();
        let Some(caps) = rx_cam_line.captures(trimmed) else {
            continue;
        };

        let id = caps
            .get(1)
            .map(|m| m.as_str())
            .unwrap_or_default()
            .to_string();
        let details = caps.get(2).map(|m| m.as_str()).unwrap_or_default();

        let facing = rx_facing
            .and_then(|rx| rx.captures(details))
            .and_then(|c| c.get(1))
            .map(|m| m.as_str().to_lowercase())
            .unwrap_or_else(|| "unknown".to_string());

        let sensor_size = rx_size
            .and_then(|rx| rx.captures(details))
            .and_then(|c| c.get(1))
            .map(|m| m.as_str().to_string())
            .unwrap_or_default();

        let mut fps = Vec::new();
        if let Some(fps_caps) = rx_fps.and_then(|rx| rx.captures(details)) {
            if let Some(m) = fps_caps.get(1) {
                for token in m.as_str().split(',') {
                    if let Ok(val) = token.trim().parse::<i32>() {
                        if val > 0 {
                            fps.push(val);
                        }
                    }
                }
            }
        }

        list.push(CameraInfo {
            id,
            facing,
            sensor_size,
            fps,
            standard_sizes: Vec::new(),
            high_speed_sizes: Vec::new(),
        });
    }

    list
}

pub fn attach_camera_sizes(cameras: &mut [CameraInfo], size_output: &str) {
    static RX_CAM_HEADER: OnceLock<Option<Regex>> = OnceLock::new();
    static RX_HIGH_SPEED: OnceLock<Option<Regex>> = OnceLock::new();
    static RX_SIZE_ENTRY: OnceLock<Option<Regex>> = OnceLock::new();

    if cameras.is_empty() || size_output.is_empty() {
        return;
    }

    let Some(rx_header) = regex_cached(&RX_CAM_HEADER, r"--camera-id=([^\s]+)", true) else {
        return;
    };
    let Some(rx_high_speed) = regex_cached(&RX_HIGH_SPEED, r"high[\s-]?speed", true) else {
        return;
    };
    let Some(rx_size_entry) = regex_cached(
        &RX_SIZE_ENTRY,
        r"^-\s*(\d+)x(\d+)(?:\s*\(fps=\[([^\]]+)\]\))?",
        true,
    ) else {
        return;
    };

    let mut id_to_idx: HashMap<String, usize> = HashMap::with_capacity(cameras.len());
    for (idx, cam) in cameras.iter().enumerate() {
        id_to_idx.insert(cam.id.to_lowercase(), idx);
    }

    let mut current_idx: Option<usize> = None;
    let mut in_high_speed = false;

    for raw in size_output.lines() {
        let line = raw.trim();
        if line.is_empty() {
            continue;
        }

        if let Some(caps) = rx_header.captures(line) {
            let key = caps
                .get(1)
                .map(|m| m.as_str().to_lowercase())
                .unwrap_or_default();
            current_idx = id_to_idx.get(&key).copied();
            in_high_speed = false;
            continue;
        }

        let Some(idx) = current_idx else {
            continue;
        };

        if rx_high_speed.is_match(line) {
            in_high_speed = true;
            continue;
        }

        if let Some(caps) = rx_size_entry.captures(line) {
            let w = caps
                .get(1)
                .and_then(|m| m.as_str().parse::<i32>().ok())
                .unwrap_or(0);
            let h = caps
                .get(2)
                .and_then(|m| m.as_str().parse::<i32>().ok())
                .unwrap_or(0);
            let mut fps = Vec::new();
            if let Some(fps_m) = caps.get(3) {
                for tok in fps_m.as_str().split(',') {
                    if let Ok(fv) = tok.trim().parse::<i32>() {
                        if fv > 0 {
                            fps.push(fv);
                        }
                    }
                }
            }

            let entry = CameraSizeEntry {
                size: format!("{w}x{h}"),
                width: w,
                height: h,
                fps,
                is_high_speed: in_high_speed,
            };

            if in_high_speed {
                cameras[idx].high_speed_sizes.push(entry);
            } else {
                cameras[idx].standard_sizes.push(entry);
            }
        }
    }
}

pub fn parse_encoders(output: &str) -> (Vec<EncoderInfo>, Vec<EncoderInfo>) {
    static RX_VIDEO_ENC: OnceLock<Option<Regex>> = OnceLock::new();
    static RX_AUDIO_ENC: OnceLock<Option<Regex>> = OnceLock::new();

    let mut video_out = Vec::new();
    let mut audio_out = Vec::new();
    if output.is_empty() {
        return (video_out, audio_out);
    }

    let rx_video = regex_cached(
        &RX_VIDEO_ENC,
        r"--video-codec=([^\s]+)\s+--video-encoder=([^\s]+)",
        true,
    );
    let rx_audio = regex_cached(
        &RX_AUDIO_ENC,
        r"--audio-codec=([^\s]+)\s+--audio-encoder=([^\s]+)",
        true,
    );

    for raw in output.lines() {
        let line = raw.trim();
        if let Some(caps) = rx_video.and_then(|rx| rx.captures(line)) {
            video_out.push(EncoderInfo {
                codec: caps
                    .get(1)
                    .map(|m| m.as_str())
                    .unwrap_or_default()
                    .to_string(),
                encoder: caps
                    .get(2)
                    .map(|m| m.as_str())
                    .unwrap_or_default()
                    .to_string(),
                is_video: true,
            });
            continue;
        }

        if let Some(caps) = rx_audio.and_then(|rx| rx.captures(line)) {
            audio_out.push(EncoderInfo {
                codec: caps
                    .get(1)
                    .map(|m| m.as_str())
                    .unwrap_or_default()
                    .to_string(),
                encoder: caps
                    .get(2)
                    .map(|m| m.as_str())
                    .unwrap_or_default()
                    .to_string(),
                is_video: false,
            });
        }
    }

    (video_out, audio_out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_adb_devices_extracts_model_and_connection() {
        let input = "List of devices attached\nDEVICE123456 device model:Android_Phone transport_id:2\n192.168.1.50:5555 device product:sample model:Pixel_8\n";
        let devs = parse_adb_devices(input);
        assert_eq!(devs.len(), 2);
        assert_eq!(devs[0].model, "Android Phone");
        assert_eq!(devs[0].connection_type, "usb");
        assert_eq!(devs[1].model, "Pixel 8");
        assert_eq!(devs[1].connection_type, "wifi");
    }

    #[test]
    fn parse_cameras_and_sizes_handles_standard_and_high_speed() {
        let cam_out = "--camera-id=0 (back, 4000x3000, fps=[30, 60])\n--camera-id=1 (front, 3264x2448, fps=[30])";
        let size_out = "--camera-id=0 (back)\n  - 1920x1080\n  High speed capture:\n  - 1920x1080 (fps=[120, 240])\n";
        let mut cams = parse_cameras(cam_out);
        attach_camera_sizes(&mut cams, size_out);

        assert_eq!(cams.len(), 2);
        assert_eq!(cams[0].standard_sizes.len(), 1);
        assert_eq!(cams[0].high_speed_sizes.len(), 1);
        assert_eq!(cams[0].high_speed_sizes[0].fps, vec![120, 240]);
    }

    #[test]
    fn parse_encoders_splits_video_and_audio() {
        let out = "--video-codec=h264 --video-encoder=c2.android.avc.encoder\n--audio-codec=aac --audio-encoder=c2.android.aac.encoder";
        let (v, a) = parse_encoders(out);
        assert_eq!(v.len(), 1);
        assert_eq!(a.len(), 1);
        assert_eq!(v[0].codec, "h264");
        assert_eq!(a[0].encoder, "c2.android.aac.encoder");
    }

    #[test]
    fn parse_adb_devices_handles_no_permissions_state() {
        let input =
            "List of devices attached\nR58M123456\tno permissions\tusb:1-2\ttransport_id:4\n";
        let devs = parse_adb_devices(input);
        assert_eq!(devs.len(), 1);
        assert_eq!(devs[0].serial, "R58M123456");
        assert_eq!(devs[0].state, "no permissions");
        assert_eq!(devs[0].connection_type, "usb");
    }
}
