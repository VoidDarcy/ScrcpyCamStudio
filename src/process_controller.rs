use crate::command_builder::{self, quote_arg};
use crate::error::{AppError, AppResult};
use crate::models::{
    CameraInfo, DeviceInfo, EncoderInfo, PhoneHealth, ProbeResult, ResolvedBinaries, StudioSettings,
};
use crate::parsers;
use crate::platform::{self, DetectedWindowInfo, DockedGeometry, OwnedJobObject};
use crate::storage;
use regex::Regex;
use std::path::Path;
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::TcpStream;
use tokio::process::Command;
use tokio::sync::{mpsc, Mutex};

#[derive(Debug, Clone)]
pub enum SessionEvent {
    Log {
        level: String,
        message: String,
    },
    StateChanged {
        running: bool,
        recording: bool,
        launched_without_obs: bool,
        status_text: String,
    },
    CameraWindowDetected(Option<DetectedWindowInfo>),
    RecordingFinished(String),
}

#[derive(Debug, Clone)]
pub struct ToolOutput {
    pub exit_code: i32,
    pub stdout: String,
    pub stderr: String,
}

pub async fn run_tool_async(exe_path: &str, args: &[&str], timeout_ms: u64) -> ToolOutput {
    if exe_path.trim().is_empty() || !Path::new(exe_path).is_file() {
        return ToolOutput {
            exit_code: -1,
            stdout: String::new(),
            stderr: format!("Binary not found: {exe_path}"),
        };
    }

    let mut cmd = Command::new(exe_path);
    cmd.args(args)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    if let Some(dir) = Path::new(exe_path).parent() {
        cmd.current_dir(dir);
    }
    platform::configure_no_window(&mut cmd);

    match tokio::time::timeout(Duration::from_millis(timeout_ms), cmd.output()).await {
        Ok(Ok(out)) => ToolOutput {
            exit_code: out.status.code().unwrap_or(-1),
            stdout: String::from_utf8_lossy(&out.stdout).into_owned(),
            stderr: String::from_utf8_lossy(&out.stderr).into_owned(),
        },
        Ok(Err(e)) => ToolOutput {
            exit_code: -1,
            stdout: String::new(),
            stderr: e.to_string(),
        },
        Err(_) => ToolOutput {
            exit_code: -2,
            stdout: String::new(),
            stderr: "Timed out.".to_string(),
        },
    }
}

const ADB_SERVER_PORT: u16 = 5037;
const ADB_MAX_FRAME_BYTES: usize = 256 * 1024;

fn encode_adb_smart_request(cmd: &str) -> Result<Vec<u8>, String> {
    if cmd.len() > 0xFFFF {
        return Err("ADB smart-socket request exceeds 64 KiB limit".to_string());
    }
    let mut buf = Vec::with_capacity(4 + cmd.len());
    use std::fmt::Write as _;
    let mut hdr = String::with_capacity(4);
    let _ = write!(hdr, "{:04x}", cmd.len());
    buf.extend_from_slice(hdr.as_bytes());
    buf.extend_from_slice(cmd.as_bytes());
    Ok(buf)
}

async fn adb_read_length_prefixed(
    stream: &mut TcpStream,
    max_len: usize,
    timeout: Duration,
) -> Result<String, String> {
    let mut len_buf = [0u8; 4];
    tokio::time::timeout(timeout, stream.read_exact(&mut len_buf))
        .await
        .map_err(|_| "Timed out reading ADB response length".to_string())?
        .map_err(|e| format!("Failed reading ADB response length: {e}"))?;
    let Some(len) = parse_track_devices_frame_len(&len_buf) else {
        return Err("Malformed ADB frame length header".to_string());
    };
    if len > max_len {
        return Err("ADB response exceeded safety cap".to_string());
    }
    let mut payload = vec![0u8; len];
    if len > 0 {
        tokio::time::timeout(timeout, stream.read_exact(&mut payload))
            .await
            .map_err(|_| "Timed out reading ADB response payload".to_string())?
            .map_err(|e| format!("Failed reading ADB response payload: {e}"))?;
    }
    Ok(String::from_utf8_lossy(&payload).into_owned())
}

async fn adb_send_and_expect_okay(
    stream: &mut TcpStream,
    cmd: &str,
    timeout: Duration,
) -> Result<(), String> {
    let req = encode_adb_smart_request(cmd)?;
    tokio::time::timeout(timeout, stream.write_all(&req))
        .await
        .map_err(|_| format!("Timed out sending ADB command: {cmd}"))?
        .map_err(|e| format!("Failed sending ADB command {cmd}: {e}"))?;
    let mut status = [0u8; 4];
    tokio::time::timeout(timeout, stream.read_exact(&mut status))
        .await
        .map_err(|_| format!("Timed out awaiting ADB status for {cmd}"))?
        .map_err(|e| format!("Failed reading ADB status for {cmd}: {e}"))?;
    if &status == b"OKAY" {
        return Ok(());
    }
    if &status == b"FAIL" {
        let msg = adb_read_length_prefixed(stream, 4096, timeout)
            .await
            .unwrap_or_else(|_| "ADB server returned FAIL".to_string());
        return Err(msg);
    }
    Err(format!(
        "Unexpected ADB status for {cmd}: {}",
        String::from_utf8_lossy(&status)
    ))
}

/// Queries `host:devices-l` directly over an ADB smart-socket TCP address (e.g. `127.0.0.1:5037`)
/// with `TCP_NODELAY`, avoiding spawning `adb.exe`.
pub async fn adb_smart_query_devices_at(
    addr: std::net::SocketAddr,
) -> Result<Vec<DeviceInfo>, String> {
    let timeout = Duration::from_millis(1500);
    let mut stream = tokio::time::timeout(timeout, TcpStream::connect(addr))
        .await
        .map_err(|_| "Timed out connecting to ADB server".to_string())?
        .map_err(|e| format!("Could not connect to ADB server: {e}"))?;
    let _ = stream.set_nodelay(true);
    adb_send_and_expect_okay(&mut stream, "host:devices-l", timeout).await?;
    let payload = adb_read_length_prefixed(&mut stream, ADB_MAX_FRAME_BYTES, timeout).await?;
    Ok(parsers::parse_adb_devices(&payload))
}

pub async fn adb_smart_query_devices() -> Result<Vec<DeviceInfo>, String> {
    adb_smart_query_devices_at(std::net::SocketAddr::from((
        [127, 0, 0, 1],
        ADB_SERVER_PORT,
    )))
    .await
}

/// Executes a `shell:<shell_cmd>` query directly against an ADB smart-socket TCP server
/// (`host:transport:<serial>` or `host:transport-any`) with `TCP_NODELAY`.
pub async fn adb_smart_shell_query_at(
    addr: std::net::SocketAddr,
    serial: &str,
    shell_cmd: &str,
    timeout_ms: u64,
) -> Result<String, String> {
    let timeout = Duration::from_millis(timeout_ms.max(200));
    let connect_timeout = timeout.min(Duration::from_millis(1500));
    let mut stream = tokio::time::timeout(connect_timeout, TcpStream::connect(addr))
        .await
        .map_err(|_| "Timed out connecting to ADB server".to_string())?
        .map_err(|e| format!("Could not connect to ADB server: {e}"))?;
    let _ = stream.set_nodelay(true);

    let trimmed = serial.trim();
    let transport_cmd = if trimmed.is_empty() {
        "host:transport-any".to_string()
    } else {
        format!("host:transport:{trimmed}")
    };
    adb_send_and_expect_okay(&mut stream, &transport_cmd, timeout).await?;

    let shell_req = format!("shell:{shell_cmd}");
    adb_send_and_expect_okay(&mut stream, &shell_req, timeout).await?;

    let mut out = Vec::new();
    tokio::time::timeout(
        timeout,
        stream
            .take(ADB_MAX_FRAME_BYTES as u64)
            .read_to_end(&mut out),
    )
    .await
    .map_err(|_| format!("Timed out reading ADB shell output for {shell_cmd}"))?
    .map_err(|e| format!("Failed reading ADB shell output for {shell_cmd}: {e}"))?;
    Ok(String::from_utf8_lossy(&out).into_owned())
}

pub async fn adb_smart_shell_query(
    serial: &str,
    shell_cmd: &str,
    timeout_ms: u64,
) -> Result<String, String> {
    adb_smart_shell_query_at(
        std::net::SocketAddr::from(([127, 0, 0, 1], ADB_SERVER_PORT)),
        serial,
        shell_cmd,
        timeout_ms,
    )
    .await
}

pub async fn scan_adb_devices(adb_path: &str) -> Result<Vec<DeviceInfo>, String> {
    if adb_path.trim().is_empty() || !Path::new(adb_path).is_file() {
        return Err("ADB binary not found".to_string());
    }
    if let Ok(devs) = adb_smart_query_devices().await {
        return Ok(devs);
    }
    let out = run_tool_async(adb_path, &["devices", "-l"], 5000).await;
    if out.exit_code == -1 || out.exit_code == -2 {
        return Err(out.stderr);
    }
    Ok(parsers::parse_adb_devices(&out.stdout))
}

pub fn parse_dumpsys_battery(output: &str) -> PhoneHealth {
    let mut health = PhoneHealth::default();
    for line in output.lines() {
        let t = line.trim();
        let Some((k, v)) = t.split_once(':') else {
            continue;
        };
        let key = k.trim().to_ascii_lowercase();
        let val = v.trim();
        match key.as_str() {
            "level" => {
                if let Ok(lvl) = val.parse::<i32>() {
                    health.battery_pct = Some(lvl.clamp(0, 100));
                }
            }
            "temperature" => {
                if let Ok(tenths) = val.parse::<f32>() {
                    if tenths.is_finite() && (-200.0..=1500.0).contains(&tenths) {
                        health.temp_c = Some((tenths / 10.0 * 10.0).round() / 10.0);
                    }
                }
            }
            "ac powered" | "usb powered" | "wireless powered"
                if val.eq_ignore_ascii_case("true") =>
            {
                health.plugged = true;
            }
            _ => {}
        }
    }
    health
}

pub async fn query_phone_health(adb_path: &str, serial: &str) -> PhoneHealth {
    if adb_path.trim().is_empty() || !Path::new(adb_path).is_file() {
        return PhoneHealth::default();
    }
    if let Ok(output) = adb_smart_shell_query(serial.trim(), "dumpsys battery", 3000).await {
        return parse_dumpsys_battery(&output);
    }
    let out = if !serial.trim().is_empty() {
        run_tool_async(
            adb_path,
            &["-s", serial.trim(), "shell", "dumpsys", "battery"],
            3000,
        )
        .await
    } else {
        run_tool_async(adb_path, &["shell", "dumpsys", "battery"], 3000).await
    };
    if out.exit_code != 0 {
        return PhoneHealth::default();
    }
    parse_dumpsys_battery(&out.stdout)
}

pub fn parse_track_devices_frame_len(header: &[u8; 4]) -> Option<usize> {
    let s = std::str::from_utf8(header).ok()?;
    usize::from_str_radix(s, 16).ok()
}

pub async fn track_adb_devices_once<F, Fut>(adb_path: &str, mut on_change: F) -> Result<(), String>
where
    F: FnMut(Vec<DeviceInfo>) -> Fut,
    Fut: std::future::Future<Output = ()>,
{
    let addr = "127.0.0.1:5037";
    let mut stream =
        match tokio::time::timeout(Duration::from_secs(2), TcpStream::connect(addr)).await {
            Ok(Ok(s)) => s,
            _ => {
                if adb_path.trim().is_empty() || !Path::new(adb_path).is_file() {
                    return Err("ADB binary not found".to_string());
                }
                let _ = run_tool_async(adb_path, &["start-server"], 8000).await;
                tokio::time::timeout(Duration::from_secs(3), TcpStream::connect(addr))
                    .await
                    .map_err(|_| "Timed out connecting to ADB server".to_string())?
                    .map_err(|e| format!("Could not connect to ADB server: {e}"))?
            }
        };

    tokio::time::timeout(
        Duration::from_secs(3),
        stream.write_all(b"0014host:track-devices-l"),
    )
    .await
    .map_err(|_| "Timed out sending host:track-devices-l".to_string())?
    .map_err(|e| format!("Failed writing host:track-devices-l: {e}"))?;

    let mut status = [0u8; 4];
    tokio::time::timeout(Duration::from_secs(3), stream.read_exact(&mut status))
        .await
        .map_err(|_| "Timed out awaiting ADB OKAY".to_string())?
        .map_err(|e| format!("Failed reading ADB status: {e}"))?;
    let mut use_direct_parse = true;
    if &status != b"OKAY" {
        use_direct_parse = false;
        // Fallback to legacy `host:track-devices` on very old ADB servers.
        let mut fallback_stream =
            tokio::time::timeout(Duration::from_secs(2), TcpStream::connect(addr))
                .await
                .map_err(|_| "Timed out reconnecting to ADB server".to_string())?
                .map_err(|e| format!("Could not reconnect to ADB server: {e}"))?;
        tokio::time::timeout(
            Duration::from_secs(3),
            fallback_stream.write_all(b"0012host:track-devices"),
        )
        .await
        .map_err(|_| "Timed out sending host:track-devices".to_string())?
        .map_err(|e| format!("Failed writing host:track-devices: {e}"))?;
        tokio::time::timeout(
            Duration::from_secs(3),
            fallback_stream.read_exact(&mut status),
        )
        .await
        .map_err(|_| "Timed out awaiting ADB OKAY".to_string())?
        .map_err(|e| format!("Failed reading ADB status: {e}"))?;
        if &status != b"OKAY" {
            return Err(format!(
                "ADB rejected host:track-devices: {}",
                String::from_utf8_lossy(&status)
            ));
        }
        stream = fallback_stream;
    }

    loop {
        let mut len_buf = [0u8; 4];
        stream
            .read_exact(&mut len_buf)
            .await
            .map_err(|e| format!("ADB track-devices stream closed: {e}"))?;
        let Some(len) = parse_track_devices_frame_len(&len_buf) else {
            return Err("Malformed ADB track-devices frame length".to_string());
        };
        if len > 256 * 1024 {
            return Err("ADB track-devices frame exceeded safety cap".to_string());
        }
        let mut payload = vec![0u8; len];
        if len > 0 {
            stream
                .read_exact(&mut payload)
                .await
                .map_err(|e| format!("ADB track-devices payload error: {e}"))?;
        }
        if use_direct_parse {
            let text = String::from_utf8_lossy(&payload);
            on_change(parsers::parse_adb_devices(&text)).await;
        } else if let Ok(devs) = scan_adb_devices(adb_path).await {
            on_change(devs).await;
        }
    }
}

pub fn escape_ffmpeg_filter_path(path: &str) -> String {
    let mut out = String::with_capacity(path.len() + 16);
    for ch in path.chars() {
        match ch {
            '\\' => out.push('/'),
            ':' | '\'' | '[' | ']' | ',' | ';' | '%' => {
                out.push('\\');
                out.push(ch);
            }
            _ => out.push(ch),
        }
    }
    out
}

fn finalize_temp_video(tmp_path: &Path, final_path: &Path) -> AppResult<()> {
    let meta = std::fs::metadata(tmp_path)
        .map_err(|e| AppError::Process(format!("Output file missing after FFmpeg: {e}")))?;
    if !meta.is_file() || meta.len() == 0 {
        let _ = std::fs::remove_file(tmp_path);
        return Err(AppError::Process(
            "FFmpeg produced an empty output file.".to_string(),
        ));
    }
    if std::fs::rename(tmp_path, final_path).is_err() {
        let _ = std::fs::remove_file(final_path);
        if let Err(e) = std::fs::rename(tmp_path, final_path) {
            let _ = std::fs::remove_file(tmp_path);
            return Err(AppError::Process(format!(
                "Could not finalize output file: {e}"
            )));
        }
    }
    Ok(())
}

fn build_device_flag_args(settings: &StudioSettings) -> Vec<String> {
    if !settings.serial.trim().is_empty() {
        vec!["-s".to_string(), settings.serial.trim().to_string()]
    } else if settings.connection_mode == "usb" {
        vec!["-d".to_string()]
    } else if settings.connection_mode == "tcpip" {
        vec!["-e".to_string()]
    } else {
        Vec::new()
    }
}

static PROBE_CACHE: OnceLock<Mutex<std::collections::HashMap<String, ProbeResult>>> =
    OnceLock::new();

pub async fn clear_probe_cache() {
    let cache = PROBE_CACHE.get_or_init(|| Mutex::new(std::collections::HashMap::new()));
    cache.lock().await.clear();
}

pub async fn probe_cameras_quick(
    settings: &StudioSettings,
    bins: &ResolvedBinaries,
) -> Vec<CameraInfo> {
    if bins.scrcpy_path.trim().is_empty() || !Path::new(&bins.scrcpy_path).is_file() {
        return Vec::new();
    }

    let serial = settings.serial.trim();
    if !serial.is_empty() {
        let cache_key = format!("{serial}::{}", bins.scrcpy_version.trim());
        let cache = PROBE_CACHE.get_or_init(|| Mutex::new(std::collections::HashMap::new()));
        if let Some(hit) = cache.lock().await.get(&cache_key) {
            return hit.cameras.clone();
        }
    }

    let dev_flags = build_device_flag_args(settings);
    let mut cam_args: Vec<&str> = dev_flags.iter().map(String::as_str).collect();
    cam_args.extend(["--video-source=camera", "--list-cameras"]);

    let mut size_args: Vec<&str> = dev_flags.iter().map(String::as_str).collect();
    size_args.extend(["--video-source=camera", "--list-camera-sizes"]);

    let (cam_out, size_out) = tokio::join!(
        run_tool_async(&bins.scrcpy_path, &cam_args, 8000),
        run_tool_async(&bins.scrcpy_path, &size_args, 8000)
    );
    let cam_text = format!("{}\n{}", cam_out.stdout, cam_out.stderr);
    let mut cams = parsers::parse_cameras(&cam_text);

    let size_text = format!("{}\n{}", size_out.stdout, size_out.stderr);
    if cams.is_empty() {
        cams = parsers::parse_cameras(&size_text);
    }
    parsers::attach_camera_sizes(&mut cams, &size_text);
    cams
}

pub async fn probe_device_full(settings: &StudioSettings, bins: &ResolvedBinaries) -> ProbeResult {
    let cache_key = format!("{}::{}", settings.serial.trim(), bins.scrcpy_version.trim());
    if !settings.serial.trim().is_empty() {
        let cache = PROBE_CACHE.get_or_init(|| Mutex::new(std::collections::HashMap::new()));
        if let Some(hit) = cache.lock().await.get(&cache_key).cloned() {
            return hit;
        }
    }

    let mut res = ProbeResult::default();
    if bins.scrcpy_path.trim().is_empty() || !Path::new(&bins.scrcpy_path).is_file() {
        res.ok = false;
        res.error_message =
            "scrcpy.exe not found. Please locate or download scrcpy first.".to_string();
        return res;
    }

    let dev_flags = build_device_flag_args(settings);
    let mut cam_args: Vec<&str> = dev_flags.iter().map(String::as_str).collect();
    cam_args.extend(["--video-source=camera", "--list-cameras"]);
    let mut size_args: Vec<&str> = dev_flags.iter().map(String::as_str).collect();
    size_args.extend(["--video-source=camera", "--list-camera-sizes"]);
    let mut enc_args: Vec<&str> = dev_flags.iter().map(String::as_str).collect();
    enc_args.push("--list-encoders");

    let (cam_run, size_run, enc_run) = tokio::join!(
        run_tool_async(&bins.scrcpy_path, &cam_args, 15000),
        run_tool_async(&bins.scrcpy_path, &size_args, 15000),
        run_tool_async(&bins.scrcpy_path, &enc_args, 15000)
    );

    let cam_text = format!("{}\n{}", cam_run.stdout, cam_run.stderr)
        .trim()
        .to_string();
    let size_text = format!("{}\n{}", size_run.stdout, size_run.stderr)
        .trim()
        .to_string();
    let enc_text = format!("{}\n{}", enc_run.stdout, enc_run.stderr)
        .trim()
        .to_string();

    let mut cams = parsers::parse_cameras(&cam_text);
    if cams.is_empty() {
        cams = parsers::parse_cameras(&size_text);
    }
    parsers::attach_camera_sizes(&mut cams, &size_text);
    let (v_enc, a_enc) = parsers::parse_encoders(&enc_text);

    res.cameras = cams;
    res.video_encoders = v_enc;
    res.audio_encoders = a_enc;
    res.raw_output = format!(
        "=== CAMERAS ===\r\n{cam_text}\r\n\r\n=== CAMERA SIZES ===\r\n{size_text}\r\n\r\n=== ENCODERS ===\r\n{enc_text}"
    );
    res.ok = !res.cameras.is_empty();
    if !res.ok {
        res.error_message = if cam_text.is_empty() {
            "No cameras returned. Ensure phone is unlocked, USB Debugging is authorized, and Android is 12+."
                .to_string()
        } else {
            cam_text
        };
    } else if !settings.serial.trim().is_empty() {
        let cache = PROBE_CACHE.get_or_init(|| Mutex::new(std::collections::HashMap::new()));
        cache.lock().await.insert(cache_key, res.clone());
    }
    res
}

pub async fn remux_recording_faststart(ffmpeg_path: &str, input_path: &str) -> AppResult<String> {
    if ffmpeg_path.trim().is_empty() || !Path::new(ffmpeg_path).is_file() {
        return Err(AppError::Message(
            "ffmpeg not found. Set ffmpeg path in Settings -> Tool Paths.".to_string(),
        ));
    }

    let in_p = Path::new(input_path);
    let parent = in_p.parent().unwrap_or_else(|| Path::new("."));
    let stem = in_p.file_stem().and_then(|s| s.to_str()).unwrap_or("clip");
    let out_path = parent.join(format!("{stem}_YouTube.mp4"));
    let tmp_path = parent.join(format!("{stem}_YouTube.tmp.mp4"));
    let out_str = out_path.to_string_lossy().into_owned();
    let tmp_str = tmp_path.to_string_lossy().into_owned();
    let _ = std::fs::remove_file(&tmp_path);

    let out = run_tool_async(
        ffmpeg_path,
        &[
            "-y",
            "-i",
            input_path,
            "-c",
            "copy",
            "-movflags",
            "+faststart",
            &tmp_str,
        ],
        120_000,
    )
    .await;

    if out.exit_code == 0 {
        finalize_temp_video(&tmp_path, &out_path)?;
        Ok(out_str)
    } else {
        let _ = std::fs::remove_file(&tmp_path);
        Err(AppError::Process(format!(
            "FFmpeg remux failed: {}",
            out.stderr.trim()
        )))
    }
}

pub async fn export_graded_recording(
    ffmpeg_path: &str,
    input_path: &str,
    cube_lut_path: &str,
) -> AppResult<String> {
    if ffmpeg_path.trim().is_empty() || !Path::new(ffmpeg_path).is_file() {
        return Err(AppError::Message(
            "ffmpeg not found. Set ffmpeg path in Settings -> Tool Paths.".to_string(),
        ));
    }
    if cube_lut_path.trim().is_empty() || !Path::new(cube_lut_path).is_file() {
        return Err(AppError::Message(
            "Active color grade LUT file is missing.".to_string(),
        ));
    }

    let in_p = Path::new(input_path);
    let parent = in_p.parent().unwrap_or_else(|| Path::new("."));
    let stem = in_p.file_stem().and_then(|s| s.to_str()).unwrap_or("clip");
    let out_path = parent.join(format!("{stem}_Graded.mp4"));
    let tmp_path = parent.join(format!("{stem}_Graded.tmp.mp4"));
    let out_str = out_path.to_string_lossy().into_owned();
    let tmp_str = tmp_path.to_string_lossy().into_owned();
    let _ = std::fs::remove_file(&tmp_path);

    let escaped = escape_ffmpeg_filter_path(cube_lut_path);
    let vf = format!("lut3d=file='{escaped}':interp=tetrahedral");

    let out = run_tool_async(
        ffmpeg_path,
        &[
            "-y",
            "-i",
            input_path,
            "-vf",
            &vf,
            "-c:v",
            "libx264",
            "-crf",
            "18",
            "-preset",
            "fast",
            "-pix_fmt",
            "yuv420p",
            "-c:a",
            "copy",
            "-movflags",
            "+faststart",
            &tmp_str,
        ],
        180_000,
    )
    .await;

    if out.exit_code == 0 {
        finalize_temp_video(&tmp_path, &out_path)?;
        Ok(out_str)
    } else {
        let _ = std::fs::remove_file(&tmp_path);
        Err(AppError::Process(format!(
            "FFmpeg graded export failed: {}",
            out.stderr.trim()
        )))
    }
}

static FFMPEG_HW_ENCODER_CACHE: OnceLock<Mutex<Option<(String, String)>>> = OnceLock::new();

async fn ffmpeg_encoder_can_initialize(ffmpeg_path: &str, encoder: &str) -> bool {
    let out = run_tool_async(
        ffmpeg_path,
        &[
            "-hide_banner",
            "-loglevel",
            "error",
            "-f",
            "lavfi",
            "-i",
            "color=c=black:s=256x256:d=0.04:r=25",
            "-frames:v",
            "1",
            "-c:v",
            encoder,
            "-pix_fmt",
            "yuv420p",
            "-f",
            "null",
            "-",
        ],
        5_000,
    )
    .await;
    out.exit_code == 0
}

pub async fn probe_ffmpeg_hw_h264_encoder(ffmpeg_path: &str) -> String {
    let cache = FFMPEG_HW_ENCODER_CACHE.get_or_init(|| Mutex::new(None));
    if let Some((cached_path, cached_enc)) = cache.lock().await.clone() {
        if cached_path == ffmpeg_path {
            return cached_enc;
        }
    }
    let out = run_tool_async(ffmpeg_path, &["-hide_banner", "-encoders"], 5_000).await;
    let mut selected = "libx264".to_string();
    if out.exit_code == 0 {
        let txt = out.stdout.as_str();
        for cand in ["h264_nvenc", "h264_qsv", "h264_amf"] {
            if txt.contains(cand) && ffmpeg_encoder_can_initialize(ffmpeg_path, cand).await {
                selected = cand.to_string();
                break;
            }
        }
    }
    *cache.lock().await = Some((ffmpeg_path.to_string(), selected.clone()));
    selected
}

#[allow(clippy::too_many_arguments)]
async fn run_ffmpeg_graded_export_once<F>(
    ffmpeg_path: &str,
    input_path: &str,
    vf: &str,
    tmp_path: &Path,
    tmp_str: &str,
    encoder: &str,
    cancel_flag: &Arc<AtomicBool>,
    on_progress: &mut F,
) -> Result<(), (bool, String)>
where
    F: FnMut(f64, &str) + Send,
{
    let _ = std::fs::remove_file(tmp_path);

    let mut cmd = Command::new(ffmpeg_path);
    cmd.args(["-y", "-i", input_path, "-vf", vf, "-c:v", encoder]);
    match encoder {
        "h264_nvenc" => {
            cmd.args(["-cq", "19", "-preset", "p4"]);
        }
        "h264_qsv" => {
            cmd.args(["-global_quality", "19", "-preset", "fast"]);
        }
        "h264_amf" => {
            cmd.args(["-qp_i", "19", "-qp_p", "19", "-quality", "balanced"]);
        }
        _ => {
            cmd.args(["-crf", "18", "-preset", "fast"]);
        }
    }
    cmd.args([
        "-pix_fmt",
        "yuv420p",
        "-c:a",
        "copy",
        "-movflags",
        "+faststart",
        "-progress",
        "pipe:1",
        "-nostats",
        tmp_str,
    ])
    .stdout(Stdio::piped())
    .stderr(Stdio::piped())
    .kill_on_drop(true);
    platform::configure_no_window(&mut cmd);

    let mut child = cmd
        .spawn()
        .map_err(|e| (false, format!("Failed spawning ffmpeg export: {e}")))?;
    let stdout = child.stdout.take();
    let stderr = child.stderr.take();
    let stderr_task = stderr.map(|se| {
        tokio::spawn(async move {
            let mut buf = String::new();
            let mut reader = BufReader::new(se);
            let _ = reader.read_to_string(&mut buf).await;
            buf
        })
    });

    on_progress(0.0, encoder);
    if let Some(so) = stdout {
        let mut lines = BufReader::new(so).lines();
        loop {
            if cancel_flag.load(Ordering::SeqCst) {
                let _ = child.kill().await;
                let _ = std::fs::remove_file(tmp_path);
                return Err((true, "Export canceled.".to_string()));
            }
            match tokio::time::timeout(Duration::from_millis(250), lines.next_line()).await {
                Ok(Ok(Some(line))) => {
                    if let Some(val) = line.strip_prefix("out_time_us=") {
                        if let Ok(us) = val.trim().parse::<f64>() {
                            on_progress((us / 1_000_000.0).max(0.0), encoder);
                        }
                    } else if line.trim() == "progress=end" {
                        break;
                    }
                }
                Ok(Ok(None)) | Ok(Err(_)) => break,
                Err(_) => continue,
            }
        }
    }

    if cancel_flag.load(Ordering::SeqCst) {
        let _ = child.kill().await;
        let _ = std::fs::remove_file(tmp_path);
        return Err((true, "Export canceled.".to_string()));
    }

    let status = child
        .wait()
        .await
        .map_err(|e| (false, format!("FFmpeg wait failed: {e}")))?;
    let stderr_txt = if let Some(t) = stderr_task {
        t.await.unwrap_or_default()
    } else {
        String::new()
    };

    if status.success() {
        Ok(())
    } else {
        let _ = std::fs::remove_file(tmp_path);
        Err((
            false,
            format!(
                "FFmpeg graded export failed ({encoder}): {}",
                stderr_txt.trim()
            ),
        ))
    }
}

/// Graded FFmpeg export with HW encoder auto-detection (`nvenc -> qsv -> amf -> libx264`),
/// runtime fallback to `libx264` on HW failure, `-progress pipe:1` streaming progress updates,
/// no fixed 180s timeout, and cancellation support.
pub async fn export_graded_recording_with_progress<F>(
    ffmpeg_path: &str,
    input_path: &str,
    cube_lut_path: &str,
    cancel_flag: Arc<AtomicBool>,
    mut on_progress: F,
) -> AppResult<String>
where
    F: FnMut(f64, &str) + Send,
{
    if ffmpeg_path.trim().is_empty() || !Path::new(ffmpeg_path).is_file() {
        return Err(AppError::Message(
            "ffmpeg not found. Set ffmpeg path in Settings -> Tool Paths.".to_string(),
        ));
    }
    if cube_lut_path.trim().is_empty() || !Path::new(cube_lut_path).is_file() {
        return Err(AppError::Message(
            "Active color grade LUT file is missing.".to_string(),
        ));
    }

    let encoder = probe_ffmpeg_hw_h264_encoder(ffmpeg_path).await;
    let in_p = Path::new(input_path);
    let parent = in_p.parent().unwrap_or_else(|| Path::new("."));
    let stem = in_p.file_stem().and_then(|s| s.to_str()).unwrap_or("clip");
    let out_path = parent.join(format!("{stem}_Graded.mp4"));
    let tmp_path = parent.join(format!("{stem}_Graded.tmp.mp4"));
    let out_str = out_path.to_string_lossy().into_owned();
    let tmp_str = tmp_path.to_string_lossy().into_owned();

    let escaped = escape_ffmpeg_filter_path(cube_lut_path);
    let vf = format!("lut3d=file='{escaped}':interp=tetrahedral");

    match run_ffmpeg_graded_export_once(
        ffmpeg_path,
        input_path,
        &vf,
        &tmp_path,
        &tmp_str,
        &encoder,
        &cancel_flag,
        &mut on_progress,
    )
    .await
    {
        Ok(()) => {
            finalize_temp_video(&tmp_path, &out_path)?;
            Ok(out_str)
        }
        Err((canceled, _)) if canceled => Err(AppError::Process("Export canceled.".to_string())),
        Err((_, hw_err)) if encoder != "libx264" => {
            if let Some(cache) = FFMPEG_HW_ENCODER_CACHE.get() {
                *cache.lock().await = Some((ffmpeg_path.to_string(), "libx264".to_string()));
            }
            match run_ffmpeg_graded_export_once(
                ffmpeg_path,
                input_path,
                &vf,
                &tmp_path,
                &tmp_str,
                "libx264",
                &cancel_flag,
                &mut on_progress,
            )
            .await
            {
                Ok(()) => {
                    finalize_temp_video(&tmp_path, &out_path)?;
                    Ok(out_str)
                }
                Err((canceled, _)) if canceled => {
                    Err(AppError::Process("Export canceled.".to_string()))
                }
                Err((_, sw_err)) => Err(AppError::Process(format!(
                    "{hw_err}; libx264 fallback also failed: {sw_err}"
                ))),
            }
        }
        Err((_, err)) => Err(AppError::Process(err)),
    }
}

struct ActiveSession {
    pid: u32,
    kill_notify: Arc<tokio::sync::Notify>,
    exit_rx: tokio::sync::watch::Receiver<Option<i32>>,
    job: Option<OwnedJobObject>,
    camera_hwnd: isize,
    original_cam_style: isize,
    geometry: DockedGeometry,
    is_embedded: bool,
    is_recording: bool,
    launched_without_obs: bool,
    started_at: Instant,
    stopping: Arc<AtomicBool>,
}

#[derive(Clone)]
pub struct ScrcpyManager {
    inner: Arc<Mutex<Option<ActiveSession>>>,
    events_tx: mpsc::UnboundedSender<SessionEvent>,
}

impl ScrcpyManager {
    pub fn new(events_tx: mpsc::UnboundedSender<SessionEvent>) -> Self {
        Self {
            inner: Arc::new(Mutex::new(None)),
            events_tx,
        }
    }

    pub async fn is_running(&self) -> bool {
        let guard = self.inner.lock().await;
        guard.is_some()
    }

    pub async fn status_snapshot(&self) -> (bool, bool, bool, Option<Instant>) {
        let guard = self.inner.lock().await;
        match guard.as_ref() {
            Some(s) => (true, s.is_recording, s.is_embedded, Some(s.started_at)),
            None => (false, false, false, None),
        }
    }

    pub async fn docked_hwnd_and_geom(&self) -> Option<(isize, DockedGeometry)> {
        let guard = self.inner.lock().await;
        guard.as_ref().and_then(|s| {
            if s.is_embedded && s.camera_hwnd != 0 {
                Some((s.camera_hwnd, s.geometry))
            } else {
                None
            }
        })
    }

    pub async fn camera_hwnd(&self) -> Option<isize> {
        let guard = self.inner.lock().await;
        guard.as_ref().and_then(|s| {
            if s.camera_hwnd != 0 {
                Some(s.camera_hwnd)
            } else {
                None
            }
        })
    }

    pub fn emit_log(&self, level: &str, msg: impl Into<String>) {
        let _ = self.events_tx.send(SessionEvent::Log {
            level: level.to_string(),
            message: msg.into(),
        });
    }

    fn emit_state(&self, running: bool, recording: bool, launched_without_obs: bool, text: &str) {
        let _ = self.events_tx.send(SessionEvent::StateChanged {
            running,
            recording,
            launched_without_obs,
            status_text: text.to_string(),
        });
    }

    pub async fn start(
        &self,
        settings: StudioSettings,
        bins: ResolvedBinaries,
        record_dir: String,
        probed_cameras: Vec<CameraInfo>,
        skip_obs_auto_launch: bool,
    ) -> Result<(), String> {
        self.start_with_encoders(
            settings,
            bins,
            record_dir,
            probed_cameras,
            Vec::new(),
            skip_obs_auto_launch,
        )
        .await
    }

    pub async fn start_with_encoders(
        &self,
        settings: StudioSettings,
        bins: ResolvedBinaries,
        record_dir: String,
        probed_cameras: Vec<CameraInfo>,
        probed_video_encoders: Vec<EncoderInfo>,
        skip_obs_auto_launch: bool,
    ) -> Result<(), String> {
        self.start_internal(
            settings,
            bins,
            record_dir,
            probed_cameras,
            probed_video_encoders,
            skip_obs_auto_launch,
            0,
        )
        .await
    }

    #[allow(clippy::too_many_arguments)]
    fn start_internal<'a>(
        &'a self,
        settings: StudioSettings,
        bins: ResolvedBinaries,
        record_dir: String,
        probed_cameras: Vec<CameraInfo>,
        probed_video_encoders: Vec<EncoderInfo>,
        skip_obs_auto_launch: bool,
        retry_stage: u8,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<(), String>> + Send + 'a>> {
        Box::pin(async move {
            {
                let guard = self.inner.lock().await;
                if guard.is_some() {
                    return Err(
                        "A scrcpy camera session is already running. Stop it first.".to_string()
                    );
                }
            }

            if bins.scrcpy_path.trim().is_empty() || !Path::new(&bins.scrcpy_path).is_file() {
                return Err(
                    "scrcpy.exe not found. Download scrcpy or point to it in Settings.".to_string(),
                );
            }

            let eff_rec_dir = if record_dir.trim().is_empty() {
                storage::default_recordings_dir()
                    .to_string_lossy()
                    .into_owned()
            } else {
                record_dir
            };
            if settings.record_enabled {
                let _ = std::fs::create_dir_all(&eff_rec_dir);
            }

            let built = command_builder::build_scrcpy_command_with_version(
                &settings,
                &bins.scrcpy_path,
                &eff_rec_dir,
                bins.scrcpy_major,
                bins.scrcpy_minor,
                None,
                Some(&probed_cameras),
            );
            self.emit_log("info", format!("Launching: {}", built.full_command_line));
            for w in &built.warnings {
                self.emit_log("warn", format!("Heads-up: {w}"));
            }

            let mut cmd = Command::new(&bins.scrcpy_path);
            cmd.args(&built.args)
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .kill_on_drop(true);
            if let Some(dir) = Path::new(&bins.scrcpy_path).parent() {
                cmd.current_dir(dir);
            }
            if !bins.adb_path.trim().is_empty() && Path::new(&bins.adb_path).is_file() {
                cmd.env("ADB", &bins.adb_path);
            }
            platform::configure_process_spawn(&mut cmd, settings.hide_terminal_window);

            let mut child = cmd
                .spawn()
                .map_err(|e| format!("Failed to start scrcpy: {e}"))?;
            let pid = child.id().unwrap_or(0);

            let job = match OwnedJobObject::new() {
                Ok(j) => {
                    if pid > 0 {
                        let _ = j.assign_pid(pid);
                    }
                    Some(j)
                }
                Err(_) => None,
            };

            let stdout = child.stdout.take();
            let stderr = child.stderr.take();
            let ready_signaled = Arc::new(AtomicBool::new(false));
            let stopping = Arc::new(AtomicBool::new(false));
            let kill_notify = Arc::new(tokio::sync::Notify::new());
            let (exit_tx, exit_rx) = tokio::sync::watch::channel::<Option<i32>>(None);
            let rec_path = built.record_file_path.clone();

            let without_obs = skip_obs_auto_launch || !settings.auto_open_obs;
            {
                let mut guard = self.inner.lock().await;
                *guard = Some(ActiveSession {
                    pid,
                    kill_notify: Arc::clone(&kill_notify),
                    exit_rx,
                    job,
                    camera_hwnd: 0,
                    original_cam_style: 0,
                    geometry: DockedGeometry::default(),
                    is_embedded: false,
                    is_recording: settings.record_enabled,
                    launched_without_obs: without_obs,
                    started_at: Instant::now(),
                    stopping: Arc::clone(&stopping),
                });
            }

            self.emit_state(
                true,
                settings.record_enabled,
                without_obs,
                if settings.record_enabled {
                    "STARTING REC..."
                } else {
                    "WAITING FOR CAMERA..."
                },
            );

            // Pipe stdout/stderr without blocking UI
            if let Some(out) = stdout {
                let tx = self.events_tx.clone();
                tokio::spawn(pipe_log_stream(out, false, tx));
            }
            if let Some(err) = stderr {
                let tx = self.events_tx.clone();
                tokio::spawn(pipe_log_stream(err, true, tx));
            }

            // Watch SDL_app window emergence
            if pid > 0 {
                let mgr = self.clone();
                let s_clone = settings.clone();
                let b_clone = bins.clone();
                let ready_flag = Arc::clone(&ready_signaled);
                tokio::spawn(async move {
                    if s_clone.no_playback {
                        tokio::time::sleep(Duration::from_millis(1500)).await;
                        if mgr.is_running().await && !ready_flag.swap(true, Ordering::SeqCst) {
                            mgr.emit_log(
                                "success",
                                "Phone camera stream is live (headless recording).",
                            );
                            mgr.emit_state(
                                true,
                                s_clone.record_enabled,
                                without_obs,
                                if s_clone.record_enabled {
                                    "REC + LIVE"
                                } else {
                                    "LIVE FOR OBS"
                                },
                            );
                        }
                        return;
                    }

                    for _ in 0..300 {
                        tokio::time::sleep(Duration::from_millis(50)).await;
                        if !mgr.is_running().await {
                            return;
                        }
                        let win = tokio::task::spawn_blocking(move || {
                            platform::find_camera_window_for_pid(pid)
                        })
                        .await
                        .ok()
                        .flatten();
                        if let Some(w) = win {
                            let cam_size = s_clone.camera_size.clone();
                            let cap_ori = s_clone.capture_orientation.clone();
                            let mut refreshed = w;
                            let mut geom = DockedGeometry::default();
                            let mut prev_aspect: Option<f64> = None;

                            // Poll every 50ms (max 800ms) instead of sleeping 800ms unconditionally
                            for attempt in 0..16 {
                                if !mgr.is_running().await {
                                    return;
                                }
                                let next_win = tokio::task::spawn_blocking(move || {
                                    platform::find_camera_window_for_pid(pid)
                                })
                                .await
                                .ok()
                                .flatten();
                                if let Some(nw) = next_win {
                                    refreshed = nw;
                                }
                                let hwnd = refreshed.handle;
                                let cs = cam_size.clone();
                                let co = cap_ori.clone();
                                geom = tokio::task::spawn_blocking(move || {
                                    platform::ensure_obs_capturable_style(hwnd);
                                    platform::capture_native_geometry(hwnd, &cs, &co)
                                })
                                .await
                                .unwrap_or_default();

                                let settled = refreshed.class_name.eq_ignore_ascii_case("SDL_app")
                                    && prev_aspect.is_some_and(|pa| {
                                        (pa - geom.native_client_aspect).abs() < 0.001
                                    });
                                if settled || attempt == 15 {
                                    break;
                                }
                                prev_aspect = Some(geom.native_client_aspect);
                                tokio::time::sleep(Duration::from_millis(50)).await;
                            }
                            let hwnd = refreshed.handle;

                            if ready_flag.swap(true, Ordering::SeqCst) {
                                return;
                            }
                            {
                                let mut guard = mgr.inner.lock().await;
                                if let Some(sess) = guard.as_mut() {
                                    sess.camera_hwnd = hwnd;
                                    sess.geometry = geom;
                                }
                            }

                            let aspect = if geom.native_client_aspect > 0.0 {
                                geom.native_client_aspect
                            } else {
                                16.0 / 9.0
                            };
                            mgr.emit_log(
                                "success",
                                format!(
                                    "Camera window live: {} (Class: {}, Aspect: {aspect:.3}:1)",
                                    refreshed.obs_display_target(),
                                    refreshed.class_name
                                ),
                            );

                            match s_clone.camera_window_mode {
                                crate::models::WindowMode::Tuck => {
                                    tokio::task::spawn_blocking(move || {
                                        platform::tuck_camera_behind(hwnd);
                                    });
                                }
                                crate::models::WindowMode::Minimize => {
                                    tokio::task::spawn_blocking(move || {
                                        platform::minimize_camera_window(hwnd);
                                    });
                                }
                                _ => {}
                            }

                            let _ = mgr
                                .events_tx
                                .send(SessionEvent::CameraWindowDetected(Some(refreshed)));
                            mgr.emit_state(
                                true,
                                s_clone.record_enabled,
                                without_obs,
                                if s_clone.record_enabled {
                                    "REC + LIVE"
                                } else {
                                    "LIVE FOR OBS"
                                },
                            );

                            if s_clone.auto_open_obs
                                && !s_clone.no_playback
                                && !skip_obs_auto_launch
                            {
                                let obs_args: Vec<String> = command_builder::tokenize_args(
                                    &command_builder::build_obs_arguments(&s_clone),
                                );
                                let obs_path = b_clone.obs_path.clone();
                                let obs_res = tokio::task::spawn_blocking(move || {
                                    platform::launch_or_focus_obs(&obs_path, &obs_args)
                                })
                                .await
                                .ok();
                                if let Some(Ok(msg)) = obs_res {
                                    mgr.emit_log("success", msg);
                                } else if let Some(Err(msg)) = obs_res {
                                    mgr.emit_log("warn", msg);
                                }
                            }
                            return;
                        }
                    }
                });
            }

            // Event-driven exit watcher: awaits child exit directly without polling or holding mutex
            let mgr_exit = self.clone();
            let exit_kill_rx = Arc::clone(&kill_notify);
            tokio::spawn(async move {
                let status_res = tokio::select! {
                    res = child.wait() => res,
                    () = exit_kill_rx.notified() => {
                        let _ = child.kill().await;
                        child.wait().await
                    }
                };
                let code = status_res.ok().and_then(|s| s.code()).unwrap_or(-1);
                let _ = exit_tx.send(Some(code));

                let was_rec = settings.record_enabled;
                let was_ready = ready_signaled.load(Ordering::SeqCst);
                let was_stopping = stopping.load(Ordering::SeqCst);

                if was_stopping {
                    // stop() already owns teardown and state reset cleanly
                    return;
                }

                mgr_exit.emit_log(
                    if code == 0 { "info" } else { "error" },
                    format!("scrcpy exited (code={code})."),
                );

                if was_rec && !rec_path.is_empty() {
                    match std::fs::metadata(&rec_path) {
                        Ok(meta) if meta.is_file() && meta.len() > 0 => {
                            mgr_exit.emit_log("success", format!("Recording saved: {rec_path}"));
                            let _ = mgr_exit
                                .events_tx
                                .send(SessionEvent::RecordingFinished(rec_path.clone()));
                        }
                        Ok(_) => {
                            mgr_exit.emit_log(
                                "warn",
                                format!("Recording file is empty and was not indexed: {rec_path}"),
                            );
                        }
                        Err(_) => {}
                    }
                }

                {
                    let mut guard = mgr_exit.inner.lock().await;
                    if guard.as_ref().is_some_and(|s| s.pid == pid) {
                        *guard = None;
                    }
                }
                let _ = mgr_exit
                    .events_tx
                    .send(SessionEvent::CameraWindowDetected(None));

                if code != 0 && !was_ready && retry_stage < 2 {
                    let next_stage = retry_stage + 1;
                    let mut safe = command_builder::build_safe_fallback_settings(
                        &settings,
                        Some(&probed_cameras),
                    );
                    if next_stage == 1 {
                        mgr_exit.emit_log(
                            "warn",
                            format!(
                                "Camera launch failed on this phone (exit code {code}) — retrying with universal minimal compatible settings..."
                            ),
                        );
                    } else {
                        let picked = pick_software_fallback_encoder(&probed_video_encoders);
                        let enc_desc = picked
                            .as_deref()
                            .unwrap_or("Android default encoder")
                            .to_string();
                        safe.video_encoder = picked.unwrap_or_default();
                        mgr_exit.emit_log(
                            "warn",
                            format!(
                                "Hardware camera encoder failed (exit code {code}) — retrying with {enc_desc}..."
                            ),
                        );
                    }
                    tokio::time::sleep(Duration::from_millis(250)).await;
                    if let Err(err) = mgr_exit
                        .start_internal(
                            safe,
                            bins,
                            eff_rec_dir,
                            probed_cameras,
                            probed_video_encoders,
                            skip_obs_auto_launch,
                            next_stage,
                        )
                        .await
                    {
                        mgr_exit.emit_log("error", err);
                        mgr_exit.emit_state(false, false, false, "IDLE");
                    }
                    return;
                }

                mgr_exit.emit_state(false, false, false, "IDLE");
            });

            Ok(())
        })
    }

    pub async fn stop(&self) {
        let (kill_notify, mut exit_rx, cam_hwnd, pid, was_without_obs) = {
            let guard = self.inner.lock().await;
            let Some(sess) = guard.as_ref() else {
                return;
            };
            sess.stopping.store(true, Ordering::SeqCst);
            (
                Arc::clone(&sess.kill_notify),
                sess.exit_rx.clone(),
                sess.camera_hwnd,
                sess.pid,
                sess.launched_without_obs,
            )
        };

        self.emit_state(true, false, was_without_obs, "STOPPING...");
        self.emit_log(
            "info",
            "Stopping scrcpy cleanly so MP4/MKV headers finalize...",
        );

        if exit_rx.borrow().is_none() {
            if cam_hwnd != 0 {
                let _ =
                    tokio::task::spawn_blocking(move || platform::post_wm_close(cam_hwnd)).await;
            } else if pid > 0 {
                let _ =
                    tokio::task::spawn_blocking(move || platform::send_graceful_ctrl_break(pid))
                        .await;
            }
            let wait_graceful = tokio::time::timeout(Duration::from_secs(4), async {
                while exit_rx.borrow().is_none() {
                    if exit_rx.changed().await.is_err() {
                        break;
                    }
                }
            })
            .await;
            if wait_graceful.is_err() {
                self.emit_log("warn", "Graceful stop timed out; forcing process close...");
                kill_notify.notify_waiters();
                let _ = tokio::time::timeout(Duration::from_secs(2), async {
                    while exit_rx.borrow().is_none() {
                        if exit_rx.changed().await.is_err() {
                            break;
                        }
                    }
                })
                .await;
            }
        }

        let mut guard = self.inner.lock().await;
        if let Some(mut sess) = guard.take() {
            sess.job.take();
        }
        let _ = self
            .events_tx
            .send(SessionEvent::CameraWindowDetected(None));
        self.emit_state(false, false, false, "IDLE");
    }

    pub async fn restart(
        &self,
        settings: StudioSettings,
        bins: ResolvedBinaries,
        record_dir: String,
        probed_cameras: Vec<CameraInfo>,
    ) -> Result<(), String> {
        self.emit_log(
            "info",
            "Restarting camera with new resolution/preset (keeping locked OBS window title)...",
        );
        self.stop().await;
        tokio::time::sleep(Duration::from_millis(250)).await;
        self.start(settings, bins, record_dir, probed_cameras, true)
            .await
    }

    pub async fn embed_camera_window(
        &self,
        host_hwnd: isize,
        sx: i32,
        sy: i32,
        w: i32,
        h: i32,
    ) -> bool {
        let (mut cam, pid, geom) = {
            let guard = self.inner.lock().await;
            let Some(sess) = guard.as_ref() else {
                return false;
            };
            (sess.camera_hwnd, sess.pid, sess.geometry)
        };
        if cam == 0 && pid > 0 {
            if let Some(win) =
                tokio::task::spawn_blocking(move || platform::find_camera_window_for_pid(pid))
                    .await
                    .ok()
                    .flatten()
            {
                cam = win.handle;
                let mut guard = self.inner.lock().await;
                if let Some(sess) = guard.as_mut() {
                    if sess.pid == pid && sess.camera_hwnd == 0 {
                        sess.camera_hwnd = cam;
                    }
                }
            }
        }
        if cam == 0 {
            return false;
        }
        let orig = tokio::task::spawn_blocking(move || {
            platform::embed_camera_window(cam, host_hwnd, sx, sy, w, h, geom)
        })
        .await
        .ok()
        .flatten();
        if let Some(style) = orig {
            let mut guard = self.inner.lock().await;
            let Some(sess) = guard.as_mut() else {
                return false;
            };
            if sess.pid != pid || sess.camera_hwnd != cam {
                return false;
            }
            if sess.original_cam_style == 0 {
                sess.original_cam_style = style;
            }
            sess.is_embedded = true;
            drop(guard);
            self.emit_log(
                "success",
                "Docked live camera inside Studio stage at native aspect ratio (OBS-safe).",
            );
            true
        } else {
            false
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn align_docked(
        &self,
        host_hwnd: isize,
        sx: i32,
        sy: i32,
        w: i32,
        h: i32,
        show_on_top: bool,
        host_minimized: bool,
    ) {
        if let Some((cam, geom)) = self.docked_hwnd_and_geom().await {
            platform::align_docked_camera(
                cam,
                host_hwnd,
                sx,
                sy,
                w,
                h,
                geom,
                show_on_top,
                host_minimized,
            );
        }
    }

    pub async fn undock(&self) {
        let (cam, orig) = {
            let mut guard = self.inner.lock().await;
            let Some(sess) = guard.as_mut() else {
                return;
            };
            if !sess.is_embedded || sess.camera_hwnd == 0 {
                return;
            }
            sess.is_embedded = false;
            (sess.camera_hwnd, sess.original_cam_style)
        };
        platform::undock_camera_window(cam, orig);
        self.emit_log(
            "info",
            "Popped camera window out as a standalone floating window.",
        );
    }

    pub async fn focus_camera(&self) {
        self.undock().await;
        let guard = self.inner.lock().await;
        if let Some(sess) = guard.as_ref() {
            if sess.camera_hwnd != 0 {
                platform::focus_camera_window(sess.camera_hwnd);
            }
        }
    }

    pub async fn launch_obs_only(
        &self,
        settings: &StudioSettings,
        obs_path: &str,
    ) -> Result<String, String> {
        let obs_args =
            command_builder::tokenize_args(&command_builder::build_obs_arguments(settings));
        let path = obs_path.to_string();
        let res =
            tokio::task::spawn_blocking(move || platform::launch_or_focus_obs(&path, &obs_args))
                .await
                .map_err(|e| format!("Failed to spawn OBS task: {e}"))?;
        match &res {
            Ok(msg) => self.emit_log("success", msg),
            Err(msg) => self.emit_log("warn", msg),
        }
        res
    }
}

async fn pipe_log_stream<R: tokio::io::AsyncRead + Unpin>(
    reader: R,
    is_err: bool,
    tx: mpsc::UnboundedSender<SessionEvent>,
) {
    static RX_ERR: OnceLock<Option<Regex>> = OnceLock::new();
    static RX_WARN: OnceLock<Option<Regex>> = OnceLock::new();

    let rx_err = RX_ERR
        .get_or_init(|| Regex::new(r"(?i)\bERROR\b").ok())
        .as_ref();
    let rx_warn = RX_WARN
        .get_or_init(|| Regex::new(r"(?i)\bWARN\b").ok())
        .as_ref();

    let mut lines = BufReader::new(reader).lines();
    while let Ok(Some(line)) = lines.next_line().await {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let level = if rx_err.is_some_and(|r| r.is_match(trimmed)) {
            "error"
        } else if rx_warn.is_some_and(|r| r.is_match(trimmed)) {
            "warn"
        } else if trimmed.to_lowercase().contains("recording complete") {
            "success"
        } else if is_err {
            "warn"
        } else {
            "info"
        };
        let _ = tx.send(SessionEvent::Log {
            level: level.to_string(),
            message: line,
        });
    }
}

pub fn pick_software_fallback_encoder(probed: &[EncoderInfo]) -> Option<String> {
    if probed.is_empty() {
        return Some("c2.android.avc.encoder".to_string());
    }
    if let Some(enc) = probed
        .iter()
        .find(|e| e.encoder.eq_ignore_ascii_case("c2.android.avc.encoder"))
    {
        return Some(enc.encoder.clone());
    }
    if let Some(enc) = probed
        .iter()
        .find(|e| e.encoder.eq_ignore_ascii_case("OMX.google.h264.encoder"))
    {
        return Some(enc.encoder.clone());
    }
    None
}

pub fn full_command_line_quote_note(exe: &str, args: &[String]) -> String {
    format!(
        "{} {}",
        quote_arg(exe),
        command_builder::join_arguments(args)
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn escape_ffmpeg_filter_path_escapes_special_filtergraph_chars() {
        let raw = r"C:\LUTs\My [Grade], v1; 100%'s.cube";
        let escaped = escape_ffmpeg_filter_path(raw);
        assert_eq!(escaped, r"C\:/LUTs/My \[Grade\]\, v1\; 100\%\'s.cube");
    }

    #[test]
    fn parse_track_devices_frame_len_handles_hex_and_rejects_garbage() {
        assert_eq!(parse_track_devices_frame_len(b"0000"), Some(0));
        assert_eq!(parse_track_devices_frame_len(b"001a"), Some(26));
        assert_eq!(parse_track_devices_frame_len(b"ZZZZ"), None);
    }

    #[test]
    fn parse_dumpsys_battery_extracts_level_temp_and_power() {
        let sample = "Current Battery Service state:\n  AC powered: false\n  USB powered: true\n  level: 84\n  temperature: 345\n";
        let h = parse_dumpsys_battery(sample);
        assert_eq!(h.battery_pct, Some(84));
        assert_eq!(h.temp_c, Some(34.5));
        assert!(h.plugged);
    }

    #[test]
    fn pick_software_fallback_encoder_prefers_c2_then_omx_then_default() {
        assert_eq!(
            pick_software_fallback_encoder(&[]).as_deref(),
            Some("c2.android.avc.encoder")
        );

        let both = vec![
            EncoderInfo {
                codec: "h264".to_string(),
                encoder: "OMX.google.h264.encoder".to_string(),
                is_video: true,
            },
            EncoderInfo {
                codec: "h264".to_string(),
                encoder: "c2.android.avc.encoder".to_string(),
                is_video: true,
            },
        ];
        assert_eq!(
            pick_software_fallback_encoder(&both).as_deref(),
            Some("c2.android.avc.encoder")
        );

        let omx_only = vec![EncoderInfo {
            codec: "h264".to_string(),
            encoder: "OMX.google.h264.encoder".to_string(),
            is_video: true,
        }];
        assert_eq!(
            pick_software_fallback_encoder(&omx_only).as_deref(),
            Some("OMX.google.h264.encoder")
        );

        let hw_only = vec![EncoderInfo {
            codec: "h264".to_string(),
            encoder: "c2.qti.avc.encoder".to_string(),
            is_video: true,
        }];
        assert_eq!(pick_software_fallback_encoder(&hw_only), None);
    }

    #[tokio::test]
    async fn adb_smart_socket_queries_devices_and_battery_over_tcp() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind mock adb");
        let addr = listener.local_addr().expect("mock adb addr");

        let server = tokio::spawn(async move {
            for _ in 0..2 {
                let (mut sock, _) = listener.accept().await.expect("accept");
                let mut len_buf = [0u8; 4];
                sock.read_exact(&mut len_buf).await.expect("read cmd len");
                let cmd_len = parse_track_devices_frame_len(&len_buf).expect("valid hex len");
                let mut cmd = vec![0u8; cmd_len];
                sock.read_exact(&mut cmd).await.expect("read cmd");
                if cmd == b"host:devices-l" {
                    let body = b"ABCDEF012345\tdevice product:oriole model:Pixel_6 device:oriole transport_id:1\n";
                    let resp = format!("OKAY{:04x}{}", body.len(), String::from_utf8_lossy(body));
                    sock.write_all(resp.as_bytes())
                        .await
                        .expect("write devices");
                } else if cmd == b"host:transport:ABCDEF012345" {
                    sock.write_all(b"OKAY").await.expect("write transport okay");
                    sock.read_exact(&mut len_buf).await.expect("read shell len");
                    let sh_len =
                        parse_track_devices_frame_len(&len_buf).expect("valid shell hex len");
                    let mut sh_cmd = vec![0u8; sh_len];
                    sock.read_exact(&mut sh_cmd).await.expect("read shell cmd");
                    assert_eq!(sh_cmd, b"shell:dumpsys battery");
                    sock.write_all(b"OKAY").await.expect("write shell okay");
                    sock.write_all(
                        b"Current Battery Service state:\n  USB powered: true\n  level: 91\n  temperature: 312\n",
                    )
                    .await
                    .expect("write battery body");
                } else {
                    panic!(
                        "Unexpected mock ADB command: {}",
                        String::from_utf8_lossy(&cmd)
                    );
                }
            }
        });

        let devs = adb_smart_query_devices_at(addr)
            .await
            .expect("query devices");
        assert_eq!(devs.len(), 1);
        assert_eq!(devs[0].serial, "ABCDEF012345");
        assert_eq!(devs[0].state, "device");
        assert_eq!(devs[0].model, "Pixel 6");

        let battery_raw = adb_smart_shell_query_at(addr, "ABCDEF012345", "dumpsys battery", 2000)
            .await
            .expect("query battery");
        let health = parse_dumpsys_battery(&battery_raw);
        assert_eq!(health.battery_pct, Some(91));
        assert_eq!(health.temp_c, Some(31.2));
        assert!(health.plugged);

        server.await.expect("mock server task");
    }
}
