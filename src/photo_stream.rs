use crate::command_builder;
use crate::models::{CameraInfo, EncoderInfo, ResolvedBinaries, StudioSettings};
use crate::platform;
use futures_util::SinkExt;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::{TcpListener, TcpStream};
use tokio::process::{Child, Command};
use tokio::sync::{broadcast, mpsc, Mutex, Notify};
use tokio_tungstenite::tungstenite::handshake::server::{ErrorResponse, Request, Response};
use tokio_tungstenite::tungstenite::Message;

static SCID_COUNTER: AtomicU64 = AtomicU64::new(0x1020_3040);
static PUSHED_SERVERS: OnceLock<Mutex<HashMap<String, u64>>> = OnceLock::new();

#[derive(Debug, Clone)]
pub enum PhotoStreamEvent {
    Log { level: String, message: String },
    StateChanged { running: bool, ws_url: String },
}

/// Streaming H.264 Annex-B parser that reassembles complete Access Units
/// from `scrcpy-server --raw-stream` TCP chunks and prepends SPS/PPS before
/// every IDR keyframe so `VideoDecoder` can start/recover cleanly.
#[derive(Debug)]
pub struct AnnexBAssembler {
    buf: Vec<u8>,
    read_pos: usize,
    scan_pos: usize,
    sps: Option<Vec<u8>>,
    pps: Option<Vec<u8>>,
    codec_triple: [u8; 3],
    pending_au: Vec<u8>,
    pending_is_key: bool,
    frame_index: u64,
}

impl Default for AnnexBAssembler {
    fn default() -> Self {
        Self::new()
    }
}

impl AnnexBAssembler {
    const MAX_BUFFER_BYTES: usize = 8 * 1024 * 1024;
    const MAX_AU_BYTES: usize = 4 * 1024 * 1024;
    const FRAME_STEP_US: u64 = 16_666;
    const COMPACT_THRESHOLD: usize = 64 * 1024;

    pub fn new() -> Self {
        Self {
            buf: Vec::with_capacity(64 * 1024),
            read_pos: 0,
            scan_pos: 0,
            sps: None,
            pps: None,
            codec_triple: [0x64, 0x00, 0x2A],
            pending_au: Vec::with_capacity(64 * 1024),
            pending_is_key: false,
            frame_index: 0,
        }
    }

    fn maybe_compact(&mut self) {
        if self.read_pos == 0 {
            return;
        }
        if self.read_pos >= self.buf.len() {
            self.buf.clear();
            self.read_pos = 0;
            self.scan_pos = 0;
        } else if self.read_pos >= Self::COMPACT_THRESHOLD && self.read_pos * 2 >= self.buf.len() {
            self.buf.copy_within(self.read_pos.., 0);
            let remaining = self.buf.len() - self.read_pos;
            self.buf.truncate(remaining);
            self.scan_pos = self.scan_pos.saturating_sub(self.read_pos);
            self.read_pos = 0;
        }
    }

    /// Feeds raw bytes from `scrcpy-server` and returns finished WebSocket
    /// packets (`[flags(1) | avc_triple(3) | timestamp_us_le(8) | AnnexB_AU...]`).
    pub fn push(&mut self, chunk: &[u8]) -> Vec<Vec<u8>> {
        let mut out = Vec::new();
        if chunk.is_empty() {
            return out;
        }
        let unread = self.buf.len().saturating_sub(self.read_pos);
        if unread + chunk.len() > Self::MAX_BUFFER_BYTES {
            self.buf.clear();
            self.read_pos = 0;
            self.scan_pos = 0;
            self.pending_au.clear();
            self.pending_is_key = false;
        }
        self.buf.extend_from_slice(chunk);

        let Some((mut cur_pos, mut sc_len)) = find_start_code(&self.buf, self.read_pos) else {
            // Retain trailing zeroes in case a start code straddles TCP reads.
            let len = self.buf.len().saturating_sub(self.read_pos);
            let keep = len.min(3);
            self.read_pos = self.buf.len().saturating_sub(keep);
            self.scan_pos = self.read_pos;
            self.maybe_compact();
            return out;
        };
        self.read_pos = cur_pos;

        loop {
            let nal_start = cur_pos + sc_len;
            let search_from = self.scan_pos.max(nal_start);
            let Some((next_pos, next_sc_len)) = find_start_code(&self.buf, search_from) else {
                // Retain up to 3 bytes before end so start codes straddling chunks match next push.
                self.scan_pos = self.buf.len().saturating_sub(3).max(nal_start);
                break;
            };
            self.handle_nal_range(nal_start, next_pos, &mut out);
            cur_pos = next_pos;
            sc_len = next_sc_len;
            self.read_pos = cur_pos;
            self.scan_pos = cur_pos + sc_len;
        }
        self.maybe_compact();

        out
    }

    pub fn flush(&mut self) -> Vec<Vec<u8>> {
        let mut out = Vec::new();
        if let Some((cur_pos, sc_len)) = find_start_code(&self.buf, self.read_pos) {
            let start = cur_pos + sc_len;
            let end = self.buf.len();
            if start < end {
                self.handle_nal_range(start, end, &mut out);
            }
        }
        self.buf.clear();
        self.read_pos = 0;
        self.scan_pos = 0;
        self.flush_au(&mut out);
        out
    }

    fn handle_nal_range(&mut self, nal_start: usize, nal_end: usize, out: &mut Vec<Vec<u8>>) {
        if nal_start >= nal_end || nal_end > self.buf.len() {
            return;
        }
        let nal_header = self.buf[nal_start];
        let nal_type = nal_header & 0x1F;
        match nal_type {
            7 => {
                // SPS
                self.flush_au(out);
                let nal = &self.buf[nal_start..nal_end];
                match self.sps.as_mut() {
                    Some(buf) => {
                        buf.clear();
                        buf.extend_from_slice(nal);
                    }
                    None => self.sps = Some(nal.to_vec()),
                }
                if nal.len() >= 4 {
                    self.codec_triple = [nal[1], nal[2], nal[3]];
                }
            }
            8 => {
                // PPS
                self.flush_au(out);
                let nal = &self.buf[nal_start..nal_end];
                match self.pps.as_mut() {
                    Some(buf) => {
                        buf.clear();
                        buf.extend_from_slice(nal);
                    }
                    None => self.pps = Some(nal.to_vec()),
                }
            }
            6 | 9 => {
                // SEI / AUD boundary
                self.flush_au(out);
            }
            1..=5 => {
                let nal_len = nal_end - nal_start;
                let first_mb_zero = nal_len >= 2 && (self.buf[nal_start + 1] & 0x80) != 0;
                let is_idr = nal_type == 5;
                if !self.pending_au.is_empty()
                    && (first_mb_zero || (is_idr && !self.pending_is_key))
                {
                    self.flush_au(out);
                }
                if is_idr {
                    self.pending_is_key = true;
                }
                if self.pending_au.len() + 4 + nal_len <= Self::MAX_AU_BYTES {
                    self.pending_au.extend_from_slice(&[0, 0, 0, 1]);
                    self.pending_au
                        .extend_from_slice(&self.buf[nal_start..nal_end]);
                }
            }
            _ => {}
        }
    }

    fn flush_au(&mut self, out: &mut Vec<Vec<u8>>) {
        if self.pending_au.is_empty() {
            self.pending_is_key = false;
            return;
        }

        let is_key = self.pending_is_key;
        let extra_param_bytes = if is_key {
            self.sps.as_ref().map_or(0, |s| 4 + s.len())
                + self.pps.as_ref().map_or(0, |p| 4 + p.len())
        } else {
            0
        };

        let mut packet = Vec::with_capacity(12 + extra_param_bytes + self.pending_au.len());
        packet.push(u8::from(is_key));
        packet.extend_from_slice(&self.codec_triple);
        let ts_us = self.frame_index.saturating_mul(Self::FRAME_STEP_US);
        self.frame_index = self.frame_index.saturating_add(1);
        packet.extend_from_slice(&ts_us.to_le_bytes());

        if is_key {
            if let Some(sps) = &self.sps {
                packet.extend_from_slice(&[0, 0, 0, 1]);
                packet.extend_from_slice(sps);
            }
            if let Some(pps) = &self.pps {
                packet.extend_from_slice(&[0, 0, 0, 1]);
                packet.extend_from_slice(pps);
            }
        }
        packet.extend_from_slice(&self.pending_au);
        self.pending_au.clear();
        self.pending_is_key = false;
        out.push(packet);
    }
}

/// Parses scrcpy's framed video stream (`raw_stream=false`, 12-byte big-endian
/// `[pts_flags: u64 | size: u32]` header per packet), preserving real microsecond PTS,
/// caching config SPS/PPS, and emitting `[is_key(1) | avc_triple(3) | pts_us_le(8) | AnnexB...]`.
#[derive(Debug)]
pub struct FramedPacketDecoder {
    sps: Option<Vec<u8>>,
    pps: Option<Vec<u8>>,
    codec_triple: [u8; 3],
}

impl Default for FramedPacketDecoder {
    fn default() -> Self {
        Self::new()
    }
}

impl FramedPacketDecoder {
    pub const FLAG_CONFIG: u64 = 1 << 63;
    pub const FLAG_KEY_FRAME: u64 = 1 << 62;
    pub const PTS_MASK: u64 = 0x3FFF_FFFF_FFFF_FFFF;
    pub const MAX_PACKET_BYTES: usize = 8 * 1024 * 1024;

    pub fn new() -> Self {
        Self {
            sps: None,
            pps: None,
            codec_triple: [0x64, 0x00, 0x2A],
        }
    }

    pub fn push_packet(&mut self, pts_flags: u64, payload: &[u8]) -> Option<Vec<u8>> {
        if payload.is_empty() || payload.len() > Self::MAX_PACKET_BYTES {
            return None;
        }
        let is_config = (pts_flags & Self::FLAG_CONFIG) != 0;
        if is_config {
            let mut pos = 0usize;
            while let Some((start, sc_len)) = find_start_code(payload, pos) {
                let nal_start = start + sc_len;
                let nal_end =
                    find_start_code(payload, nal_start).map_or(payload.len(), |(next, _)| next);
                let nal = &payload[nal_start..nal_end];
                if !nal.is_empty() {
                    match nal[0] & 0x1F {
                        7 => {
                            self.sps = Some(nal.to_vec());
                            if nal.len() >= 4 {
                                self.codec_triple = [nal[1], nal[2], nal[3]];
                            }
                        }
                        8 => {
                            self.pps = Some(nal.to_vec());
                        }
                        _ => {}
                    }
                }
                pos = nal_end;
            }
            return None;
        }

        let is_key = (pts_flags & Self::FLAG_KEY_FRAME) != 0;
        let pts_us = pts_flags & Self::PTS_MASK;
        let extra = if is_key {
            self.sps.as_ref().map_or(0, |s| 4 + s.len())
                + self.pps.as_ref().map_or(0, |p| 4 + p.len())
        } else {
            0
        };

        let mut out = Vec::with_capacity(12 + extra + payload.len());
        out.push(u8::from(is_key));
        out.extend_from_slice(&self.codec_triple);
        out.extend_from_slice(&pts_us.to_le_bytes());
        if is_key {
            if let Some(sps) = &self.sps {
                out.extend_from_slice(&[0, 0, 0, 1]);
                out.extend_from_slice(sps);
            }
            if let Some(pps) = &self.pps {
                out.extend_from_slice(&[0, 0, 0, 1]);
                out.extend_from_slice(pps);
            }
        }
        out.extend_from_slice(payload);
        Some(out)
    }
}

pub(crate) fn find_start_code(data: &[u8], from: usize) -> Option<(usize, usize)> {
    let len = data.len();
    if len.saturating_sub(from) < 3 {
        return None;
    }
    let mut i = from + 2;
    while i < len {
        let b = data[i];
        if b > 1 {
            i += 3;
        } else if b == 1 {
            if data[i - 1] == 0 && data[i - 2] == 0 {
                if i >= from + 3 && data[i - 3] == 0 {
                    return Some((i - 3, 4));
                }
                return Some((i - 2, 3));
            }
            i += 3;
        } else {
            i += 1;
        }
    }
    None
}

/// Strips horizontal `flip` from `--capture-orientation` values while preserving
/// rotation angles and `@` lock prefixes (mirroring is zero-cost on `<canvas>`).
fn strip_flip_from_orientation(val: &str) -> String {
    let trimmed = val.trim();
    let (locked, rest) = if let Some(r) = trimmed.strip_prefix('@') {
        (true, r)
    } else {
        (false, trimmed)
    };
    let deg = rest.strip_prefix("flip").unwrap_or(rest);
    if locked {
        format!("@{deg}")
    } else {
        deg.to_string()
    }
}

/// Computes the exact `/proc/self/cmdline` byte length of `app_process / com.genymobile.scrcpy.Server <args...>`.
/// Samsung Exynos media HALs (e.g. Galaxy M12/A12/A13/M13) copy `/proc/self/cmdline` into a
/// fixed 256-byte stack buffer and abort with `stack corruption detected (-fstack-protector)`
/// if the command line exceeds ~255 bytes.
pub fn estimate_server_cmdline_bytes(server_args: &[String]) -> usize {
    let prefix = "app_process / com.genymobile.scrcpy.Server";
    let mut len = prefix.len();
    for a in server_args {
        len = len.saturating_add(1).saturating_add(a.len());
    }
    len
}

/// Translates `StudioSettings` + probed camera table into exact `com.genymobile.scrcpy.Server`
/// arguments (`key=value`, raw H.264 Annex-B over `tunnel_forward=true`), keeping the on-device
/// `app_process` command line strictly under Samsung's 256-byte `/proc/self/cmdline` limit.
pub fn build_server_args(
    s: &StudioSettings,
    scrcpy_version: &str,
    scid: &str,
    scrcpy_major: i32,
    probed_cameras: Option<&[CameraInfo]>,
) -> (Vec<String>, Vec<String>) {
    let inferred_minor = if scrcpy_major >= 4 { 1 } else { 0 };
    build_server_args_with_minor(
        s,
        scrcpy_version,
        scid,
        scrcpy_major,
        inferred_minor,
        probed_cameras,
    )
}

pub fn build_server_args_with_minor(
    s: &StudioSettings,
    scrcpy_version: &str,
    scid: &str,
    scrcpy_major: i32,
    scrcpy_minor: i32,
    probed_cameras: Option<&[CameraInfo]>,
) -> (Vec<String>, Vec<String>) {
    let mut photo_s = s.clone();
    photo_s.video_codec = "h264".to_string();
    photo_s.audio_enabled = false;
    photo_s.record_enabled = false;
    photo_s.no_playback = false;
    photo_s.max_fps = 0;

    let built = command_builder::build_scrcpy_command_with_version(
        &photo_s,
        "scrcpy",
        "",
        scrcpy_major,
        scrcpy_minor,
        None,
        probed_cameras,
    );

    let ver = if scrcpy_version.trim().is_empty() {
        "3.0"
    } else {
        scrcpy_version.trim()
    };

    // Omit redundant scrcpy-server defaults (`log_level=info`, `video_codec=h264`, `cleanup=false`)
    // so `/proc/self/cmdline` stays well below 256 bytes on Samsung Exynos devices.
    let mut args = vec![
        ver.to_string(),
        format!("scid={scid}"),
        "video_source=camera".to_string(),
    ];

    if photo_s.video_bitrate_mbps > 0 && photo_s.video_bitrate_mbps != 8 {
        let bps = u64::try_from(photo_s.video_bitrate_mbps.clamp(2, 120)).unwrap_or(16) * 1_000_000;
        args.push(format!("video_bit_rate={bps}"));
    }

    if !photo_s.video_encoder.trim().is_empty() {
        args.push(format!("video_encoder={}", photo_s.video_encoder.trim()));
    }

    let custom_opts: Vec<String> = photo_s
        .video_codec_options
        .split(',')
        .map(str::trim)
        .filter(|x| !x.is_empty())
        .map(ToString::to_string)
        .collect();
    if !custom_opts.is_empty() {
        args.push(format!("video_codec_options={}", custom_opts.join(",")));
    }

    for flag in &built.args {
        if let Some(v) = flag.strip_prefix("--camera-id=") {
            args.push(format!("camera_id={v}"));
        } else if let Some(v) = flag.strip_prefix("--camera-facing=") {
            args.push(format!("camera_facing={v}"));
        } else if let Some(v) = flag.strip_prefix("--camera-size=") {
            args.push(format!("camera_size={v}"));
        } else if let Some(v) = flag.strip_prefix("--camera-ar=") {
            args.push(format!("camera_ar={v}"));
        } else if let Some(v) = flag.strip_prefix("--camera-fps=") {
            args.push(format!("camera_fps={v}"));
        } else if flag == "--camera-high-speed" {
            args.push("camera_high_speed=true".to_string());
        } else if flag == "--camera-torch" {
            args.push("camera_torch=true".to_string());
        } else if let Some(v) = flag.strip_prefix("--crop=") {
            args.push(format!("crop={v}"));
        } else if let Some(v) = flag.strip_prefix("--angle=") {
            args.push(format!("angle={v}"));
        } else if let Some(v) = flag.strip_prefix("--capture-orientation=") {
            let clean = strip_flip_from_orientation(v);
            if !clean.is_empty() && clean != "0" {
                args.push(format!("capture_orientation={clean}"));
            }
        }
    }

    args.push("audio=false".to_string());
    args.push("control=false".to_string());
    args.push("tunnel_forward=true".to_string());
    // Omit `raw_stream=true` so scrcpy-server uses its native framed mode (12-byte
    // [pts_flags | size] headers with real microsecond PTS and config SPS/PPS),
    // saving 15 bytes on Samsung's 256-byte `/proc/self/cmdline` limit.

    // Hard safety cap: keep `/proc/self/cmdline` <= 240 bytes by shedding optional flags first
    const MAX_SAMSUNG_SAFE_CMDLINE: usize = 240;
    if estimate_server_cmdline_bytes(&args) > MAX_SAMSUNG_SAFE_CMDLINE {
        args.retain(|a| !a.starts_with("video_codec_options="));
    }
    if estimate_server_cmdline_bytes(&args) > MAX_SAMSUNG_SAFE_CMDLINE {
        args.retain(|a| !a.starts_with("video_bit_rate="));
    }

    (args, built.warnings)
}

struct ActivePhotoStream {
    adb_path: String,
    device_args: Vec<String>,
    forward_port: u16,
    child: Arc<Mutex<Option<Child>>>,
    stopping: Arc<AtomicBool>,
    shutdown_notify: Arc<Notify>,
    reader_task: Option<tokio::task::JoinHandle<()>>,
    ws_task: Option<tokio::task::JoinHandle<()>>,
    #[cfg(windows)]
    _job: Option<platform::OwnedJobObject>,
}

#[derive(Clone)]
pub struct PhotoStreamManager {
    active: Arc<Mutex<Option<ActivePhotoStream>>>,
    events: mpsc::UnboundedSender<PhotoStreamEvent>,
}

impl PhotoStreamManager {
    pub fn new(events: mpsc::UnboundedSender<PhotoStreamEvent>) -> Self {
        Self {
            active: Arc::new(Mutex::new(None)),
            events,
        }
    }

    pub async fn is_running(&self) -> bool {
        self.active.lock().await.is_some()
    }

    pub async fn start(
        &self,
        settings: StudioSettings,
        binaries: ResolvedBinaries,
        probed_cameras: Vec<CameraInfo>,
    ) -> Result<String, String> {
        self.start_with_encoders(settings, binaries, probed_cameras, Vec::new())
            .await
    }

    pub async fn start_with_encoders(
        &self,
        settings: StudioSettings,
        binaries: ResolvedBinaries,
        probed_cameras: Vec<CameraInfo>,
        probed_video_encoders: Vec<EncoderInfo>,
    ) -> Result<String, String> {
        self.stop().await;

        let scrcpy_exe = Path::new(binaries.scrcpy_path.trim());
        let scrcpy_dir = scrcpy_exe
            .parent()
            .ok_or_else(|| "scrcpy folder could not be resolved.".to_string())?;
        let server_path = scrcpy_dir.join("scrcpy-server");
        if !server_path.is_file() {
            return Err(format!(
                "scrcpy-server not found next to scrcpy.exe ({})",
                server_path.display()
            ));
        }

        let adb_path = resolve_adb_path(&binaries, scrcpy_dir)
            .ok_or_else(|| "adb.exe was not found next to scrcpy.".to_string())?;
        let device_args = build_adb_device_args(&settings);

        let cams_opt = if probed_cameras.is_empty() {
            None
        } else {
            Some(probed_cameras.as_slice())
        };

        let ws_listener = TcpListener::bind("127.0.0.1:0")
            .await
            .map_err(|e| format!("Could not bind local WebSocket listener: {e}"))?;
        let ws_port = ws_listener
            .local_addr()
            .map_err(|e| format!("Could not inspect WebSocket port: {e}"))?
            .port();

        let auth_token = crate::window_mirror::generate_ws_token()?;
        let ws_url = format!("ws://127.0.0.1:{ws_port}/?token={auth_token}");

        let (frame_tx, _) = broadcast::channel::<Arc<Vec<u8>>>(32);
        let last_keyframe: Arc<Mutex<Option<Arc<Vec<u8>>>>> = Arc::new(Mutex::new(None));

        let ws_task = {
            let expected = auth_token.clone();
            let bcast = frame_tx.clone();
            let kf_cache = last_keyframe.clone();
            tokio::spawn(async move {
                while let Ok((stream, _)) = ws_listener.accept().await {
                    let _ = stream.set_nodelay(true);
                    let tok = expected.clone();
                    let mut rx = bcast.subscribe();
                    let kf = kf_cache.clone();
                    tokio::spawn(async move {
                        let cb = |req: &Request,
                                  resp: Response|
                         -> Result<Response, ErrorResponse> {
                            let origin = req
                                .headers()
                                .get("origin")
                                .and_then(|v| v.to_str().ok())
                                .unwrap_or("");
                            let origin_ok = crate::window_mirror::is_allowed_ws_origin(origin);
                            let token_ok = crate::window_mirror::query_token(req.uri().query())
                                .is_some_and(|t| {
                                    crate::window_mirror::constant_time_eq(
                                        t.as_bytes(),
                                        tok.as_bytes(),
                                    )
                                });
                            if origin_ok && token_ok {
                                Ok(resp)
                            } else {
                                let mut err = ErrorResponse::new(Some("Unauthorized".to_string()));
                                *err.status_mut() =
                                    tokio_tungstenite::tungstenite::http::StatusCode::FORBIDDEN;
                                Err(err)
                            }
                        };
                        let Ok(mut ws) = tokio_tungstenite::accept_hdr_async(stream, cb).await
                        else {
                            return;
                        };
                        let initial = { kf.lock().await.clone() };
                        if let Some(bytes) = initial {
                            if ws.send(Message::Binary((*bytes).clone())).await.is_err() {
                                return;
                            }
                        }
                        loop {
                            match rx.recv().await {
                                Ok(bytes) => {
                                    if ws.send(Message::Binary((*bytes).clone())).await.is_err() {
                                        break;
                                    }
                                }
                                Err(broadcast::error::RecvError::Lagged(_)) => continue,
                                Err(broadcast::error::RecvError::Closed) => break,
                            }
                        }
                    });
                }
            })
        };

        // Push scrcpy-server only when absent or size changed on device
        let local_jar_size = std::fs::metadata(&server_path)
            .map(|m| m.len())
            .unwrap_or(0);
        let cache_key = if !settings.serial.trim().is_empty() {
            settings.serial.trim().to_string()
        } else {
            device_args.join(" ")
        };
        let mut need_push = true;
        if local_jar_size > 0 && !cache_key.is_empty() {
            let cache = PUSHED_SERVERS.get_or_init(|| Mutex::new(HashMap::new()));
            let cached_match = cache
                .lock()
                .await
                .get(&cache_key)
                .is_some_and(|&sz| sz == local_jar_size);
            if cached_match {
                let mut stat_cmd = Command::new(&adb_path);
                stat_cmd.kill_on_drop(true);
                for a in &device_args {
                    stat_cmd.arg(a);
                }
                stat_cmd.args([
                    "shell",
                    "stat",
                    "-c",
                    "%s",
                    "/data/local/tmp/scrcpy-server.jar",
                ]);
                platform::configure_no_window(&mut stat_cmd);
                if let Ok(Ok(out)) =
                    tokio::time::timeout(Duration::from_secs(4), stat_cmd.output()).await
                {
                    if out.status.success() {
                        let remote_sz = String::from_utf8_lossy(&out.stdout)
                            .trim()
                            .parse::<u64>()
                            .unwrap_or(0);
                        if remote_sz == local_jar_size {
                            need_push = false;
                        }
                    }
                }
            }
        }
        if need_push {
            run_adb_simple(
                &adb_path,
                &device_args,
                &[
                    "push",
                    &server_path.to_string_lossy(),
                    "/data/local/tmp/scrcpy-server.jar",
                ],
            )
            .await?;
            if local_jar_size > 0 && !cache_key.is_empty() {
                let cache = PUSHED_SERVERS.get_or_init(|| Mutex::new(HashMap::new()));
                cache.lock().await.insert(cache_key, local_jar_size);
            }
        }

        let launch_attempt = self
            .spawn_and_connect(
                &adb_path,
                &device_args,
                &settings,
                &binaries,
                cams_opt,
                false,
            )
            .await;

        let (forward_port, child_arc, tcp_stream, _job) = match launch_attempt {
            Ok(connected) => connected,
            Err(first_err) => {
                let _ = self.events.send(PhotoStreamEvent::Log {
                    level: "warn".to_string(),
                    message: format!(
                        "Photo stream primary launch failed ({first_err}); retrying with safe camera fallback..."
                    ),
                });
                let fallback = command_builder::build_safe_fallback_settings(&settings, cams_opt);
                match self
                    .spawn_and_connect(
                        &adb_path,
                        &device_args,
                        &fallback,
                        &binaries,
                        cams_opt,
                        true,
                    )
                    .await
                {
                    Ok(connected) => connected,
                    Err(second_err) => {
                        // Stage 3: Some Samsung Exynos / MediaTek hardware H.264 encoders crash
                        // with SIGABRT (-fstack-protector) on Camera2 input surfaces. Retry once
                        // using Android's universal software AVC encoder (`c2.android.avc.encoder`).
                        let picked = crate::process_controller::pick_software_fallback_encoder(
                            &probed_video_encoders,
                        );
                        let enc_desc = picked.as_deref().unwrap_or("Android default encoder");
                        let _ = self.events.send(PhotoStreamEvent::Log {
                            level: "warn".to_string(),
                            message: format!(
                                "Safe camera fallback failed ({second_err}); retrying with {enc_desc}..."
                            ),
                        });
                        let mut sw_fallback = fallback;
                        sw_fallback.video_encoder = picked.unwrap_or_default();
                        sw_fallback.video_bitrate_mbps = 0;
                        sw_fallback.video_codec_options.clear();
                        self.spawn_and_connect(
                            &adb_path,
                            &device_args,
                            &sw_fallback,
                            &binaries,
                            cams_opt,
                            true,
                        )
                        .await?
                    }
                }
            }
        };

        let stopping = Arc::new(AtomicBool::new(false));
        let stop_flag = stopping.clone();
        let shutdown_notify = Arc::new(Notify::new());
        let shutdown_rx = shutdown_notify.clone();
        let active_ref = self.active.clone();
        let events_tx = self.events.clone();
        let child_for_reader = child_arc.clone();
        let adb_cleanup = adb_path.clone();
        let dev_cleanup = device_args.clone();

        let reader_task = tokio::spawn(async move {
            let mut stream = BufReader::with_capacity(64 * 1024, tcp_stream);
            let mut decoder = FramedPacketDecoder::new();
            let mut hdr = [0u8; 12];
            let mut payload = Vec::with_capacity(64 * 1024);

            loop {
                let hdr_res = tokio::select! {
                    () = shutdown_rx.notified() => {
                        let _ = stream.get_mut().shutdown().await;
                        break;
                    }
                    res = stream.read_exact(&mut hdr) => res,
                };
                if hdr_res.is_err() {
                    break;
                }
                let pts_flags = u64::from_be_bytes([
                    hdr[0], hdr[1], hdr[2], hdr[3], hdr[4], hdr[5], hdr[6], hdr[7],
                ]);
                let pkt_len = u32::from_be_bytes([hdr[8], hdr[9], hdr[10], hdr[11]]) as usize;
                if pkt_len == 0 || pkt_len > FramedPacketDecoder::MAX_PACKET_BYTES {
                    break;
                }
                payload.resize(pkt_len, 0);
                let body_res = tokio::select! {
                    () = shutdown_rx.notified() => {
                        let _ = stream.get_mut().shutdown().await;
                        break;
                    }
                    res = stream.read_exact(&mut payload) => res,
                };
                if body_res.is_err() {
                    break;
                }
                if let Some(pkt) = decoder.push_packet(pts_flags, &payload) {
                    let pkt = Arc::new(pkt);
                    if pkt.first().copied() == Some(1) {
                        *last_keyframe.lock().await = Some(Arc::clone(&pkt));
                    }
                    let _ = frame_tx.send(pkt);
                }
                if stop_flag.load(Ordering::Relaxed) {
                    let _ = stream.get_mut().shutdown().await;
                    break;
                }
            }

            if !stop_flag.load(Ordering::Relaxed) {
                let _ = events_tx.send(PhotoStreamEvent::Log {
                    level: "warn".to_string(),
                    message: "Direct photo camera stream ended.".to_string(),
                });
                if let Some(mut c) = child_for_reader.lock().await.take() {
                    let _ = c.kill().await;
                }
                remove_adb_forward(&adb_cleanup, &dev_cleanup, forward_port).await;
                let mut guard = active_ref.lock().await;
                if let Some(mut act) = guard.take() {
                    if let Some(ws) = act.ws_task.take() {
                        ws.abort();
                    }
                }
                let _ = events_tx.send(PhotoStreamEvent::StateChanged {
                    running: false,
                    ws_url: String::new(),
                });
            }
        });

        {
            let mut guard = self.active.lock().await;
            *guard = Some(ActivePhotoStream {
                adb_path,
                device_args,
                forward_port,
                child: child_arc,
                stopping,
                shutdown_notify,
                reader_task: Some(reader_task),
                ws_task: Some(ws_task),
                #[cfg(windows)]
                _job,
            });
        }

        let _ = self.events.send(PhotoStreamEvent::StateChanged {
            running: true,
            ws_url: ws_url.clone(),
        });
        let _ = self.events.send(PhotoStreamEvent::Log {
            level: "success".to_string(),
            message: format!(
                "Fullscreen Photo Stream active ({}).",
                crate::window_mirror::redact_ws_url(&ws_url)
            ),
        });

        Ok(ws_url)
    }

    async fn spawn_and_connect(
        &self,
        adb_path: &str,
        device_args: &[String],
        settings: &StudioSettings,
        binaries: &ResolvedBinaries,
        cams_opt: Option<&[CameraInfo]>,
        is_fallback: bool,
    ) -> Result<
        (
            u16,
            Arc<Mutex<Option<Child>>>,
            TcpStream,
            Option<platform::OwnedJobObject>,
        ),
        String,
    > {
        let scid = format!("{:08x}", next_scid() & 0x7FFF_FFFF);
        let (server_args, warnings) = build_server_args_with_minor(
            settings,
            &binaries.scrcpy_version,
            &scid,
            binaries.scrcpy_major,
            binaries.scrcpy_minor,
            cams_opt,
        );
        if !is_fallback {
            let mut seen = HashSet::new();
            for w in warnings {
                if seen.insert(w.clone()) {
                    let _ = self.events.send(PhotoStreamEvent::Log {
                        level: "warn".to_string(),
                        message: w,
                    });
                }
            }
        }

        let forward_port = reserve_free_tcp_port()?;
        run_adb_simple(
            adb_path,
            device_args,
            &[
                "forward",
                &format!("tcp:{forward_port}"),
                &format!("localabstract:scrcpy_{scid}"),
            ],
        )
        .await?;

        let mut cmd = Command::new(adb_path);
        cmd.kill_on_drop(true);
        for a in device_args {
            cmd.arg(a);
        }
        cmd.arg("shell");
        cmd.arg("CLASSPATH=/data/local/tmp/scrcpy-server.jar");
        cmd.arg("app_process");
        cmd.arg("/");
        cmd.arg("com.genymobile.scrcpy.Server");
        for a in &server_args {
            let safe = match sanitize_server_arg(a) {
                Ok(v) => v,
                Err(msg) => {
                    remove_adb_forward(adb_path, device_args, forward_port).await;
                    return Err(msg);
                }
            };
            cmd.arg(safe);
        }
        cmd.stdout(Stdio::piped()).stderr(Stdio::piped());
        platform::configure_no_window(&mut cmd);

        let mut child = match cmd.spawn() {
            Ok(c) => c,
            Err(e) => {
                remove_adb_forward(adb_path, device_args, forward_port).await;
                return Err(format!("Failed to start scrcpy-server via adb: {e}"));
            }
        };

        #[cfg(windows)]
        let job = {
            let j = platform::OwnedJobObject::new().ok();
            if let (Some(ref job_obj), Some(pid)) = (&j, child.id()) {
                let _ = job_obj.assign_pid(pid);
            }
            j
        };
        #[cfg(not(windows))]
        let job: Option<platform::OwnedJobObject> = None;

        if let Some(stdout) = child.stdout.take() {
            let tx = self.events.clone();
            tokio::spawn(async move {
                let mut lines = BufReader::new(stdout).lines();
                while let Ok(Some(line)) = lines.next_line().await {
                    let level = if line.contains("ERROR") || line.contains("Exception") {
                        "error"
                    } else if line.contains("WARN") {
                        "warn"
                    } else {
                        "info"
                    };
                    let _ = tx.send(PhotoStreamEvent::Log {
                        level: level.to_string(),
                        message: line,
                    });
                }
            });
        }
        if let Some(stderr) = child.stderr.take() {
            let tx = self.events.clone();
            tokio::spawn(async move {
                let mut lines = BufReader::new(stderr).lines();
                while let Ok(Some(line)) = lines.next_line().await {
                    let level = if line.contains("WARN") {
                        "warn"
                    } else {
                        "error"
                    };
                    let _ = tx.send(PhotoStreamEvent::Log {
                        level: level.to_string(),
                        message: line,
                    });
                }
            });
        }

        let child_arc = Arc::new(Mutex::new(Some(child)));
        let connect_res = connect_and_await_first_byte(forward_port, &child_arc).await;
        match connect_res {
            Ok(stream) => Ok((forward_port, child_arc, stream, job)),
            Err(err) => {
                if let Some(mut c) = child_arc.lock().await.take() {
                    let _ = c.kill().await;
                }
                remove_adb_forward(adb_path, device_args, forward_port).await;
                Err(err)
            }
        }
    }

    pub async fn stop(&self) {
        let taken = { self.active.lock().await.take() };
        let Some(mut act) = taken else {
            return;
        };

        act.stopping.store(true, Ordering::SeqCst);
        act.shutdown_notify.notify_waiters();
        if let Some(mut t) = act.reader_task.take() {
            if tokio::time::timeout(Duration::from_millis(250), &mut t)
                .await
                .is_err()
            {
                t.abort();
            }
        }
        if let Some(t) = act.ws_task.take() {
            t.abort();
        }
        if let Some(mut c) = act.child.lock().await.take() {
            let _ = c.kill().await;
        }
        remove_adb_forward(&act.adb_path, &act.device_args, act.forward_port).await;
        let _ = self.events.send(PhotoStreamEvent::StateChanged {
            running: false,
            ws_url: String::new(),
        });
    }
}

async fn connect_and_await_first_byte(
    port: u16,
    child_arc: &Arc<Mutex<Option<Child>>>,
) -> Result<TcpStream, String> {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(15);
    let mut last_err = "Could not connect to scrcpy-server ADB socket".to_string();
    loop {
        let now = tokio::time::Instant::now();
        if now >= deadline {
            break;
        }
        let remaining = deadline.duration_since(now);
        let step_timeout = remaining.min(Duration::from_millis(1500));

        if let Some(ref mut c) = *child_arc.lock().await {
            if let Ok(Some(status)) = c.try_wait() {
                return Err(format!("scrcpy-server exited early ({status})"));
            }
        }
        match tokio::time::timeout(step_timeout, TcpStream::connect(("127.0.0.1", port))).await {
            Ok(Ok(mut s)) => match tokio::time::timeout(step_timeout, s.readable()).await {
                Ok(Ok(())) => {
                    let _ = s.set_nodelay(true);
                    let rem = deadline
                        .saturating_duration_since(tokio::time::Instant::now())
                        .min(Duration::from_millis(1500));
                    if rem.is_zero() {
                        last_err = "Timed out waiting for first H.264 camera frame".to_string();
                        break;
                    }
                    let mut peek = [0u8; 1];
                    match tokio::time::timeout(rem, s.peek(&mut peek)).await {
                        Ok(Ok(n)) if n > 0 => {
                            let pre_rem =
                                deadline.saturating_duration_since(tokio::time::Instant::now());
                            if pre_rem.is_zero() {
                                last_err = "Timed out waiting for scrcpy-server stream preamble"
                                    .to_string();
                                break;
                            }
                            let mut preamble = [0u8; 77];
                            match tokio::time::timeout(pre_rem, s.read_exact(&mut preamble)).await {
                                Ok(Ok(_)) => return Ok(s),
                                Ok(Err(e)) => {
                                    last_err =
                                        format!("scrcpy-server preamble read incomplete: {e}");
                                }
                                Err(_) => {
                                    last_err = "Timed out reading scrcpy-server stream preamble"
                                        .to_string();
                                }
                            }
                        }
                        Ok(Ok(_)) => {
                            // `adb forward` closes immediately with 0 bytes until scrcpy-server
                            // finishes binding LocalServerSocket and opening Camera2 on Android.
                            last_err =
                                "scrcpy-server closed video socket before sending data".to_string();
                        }
                        Ok(Err(e)) => {
                            last_err = format!("Photo video socket read error: {e}");
                        }
                        Err(_) => {
                            last_err = "Timed out waiting for first H.264 camera frame".to_string();
                        }
                    }
                }
                _ => {
                    last_err = "Timed out waiting for ADB video socket".to_string();
                }
            },
            Ok(Err(e)) => {
                last_err = format!("TCP connect wait: {e}");
            }
            Err(_) => {
                last_err = "Timed out connecting to ADB video socket".to_string();
            }
        }
        let sleep_dur = deadline
            .saturating_duration_since(tokio::time::Instant::now())
            .min(Duration::from_millis(80));
        if sleep_dur.is_zero() {
            break;
        }
        tokio::time::sleep(sleep_dur).await;
    }

    Err(last_err)
}

fn next_scid() -> u64 {
    SCID_COUNTER
        .fetch_add(1, Ordering::Relaxed)
        .wrapping_mul(0x9E37_79B1)
}

fn reserve_free_tcp_port() -> Result<u16, String> {
    let l = std::net::TcpListener::bind("127.0.0.1:0")
        .map_err(|e| format!("Could not reserve local ADB forward port: {e}"))?;
    let port = l
        .local_addr()
        .map_err(|e| format!("Could not read reserved port: {e}"))?
        .port();
    Ok(port)
}

fn resolve_adb_path(binaries: &ResolvedBinaries, scrcpy_dir: &Path) -> Option<String> {
    if !binaries.adb_path.trim().is_empty() && Path::new(binaries.adb_path.trim()).is_file() {
        return Some(binaries.adb_path.trim().to_string());
    }
    let exe_name = if cfg!(windows) { "adb.exe" } else { "adb" };
    let sibling: PathBuf = scrcpy_dir.join(exe_name);
    sibling
        .is_file()
        .then(|| sibling.to_string_lossy().into_owned())
}

fn build_adb_device_args(s: &StudioSettings) -> Vec<String> {
    if !s.serial.trim().is_empty() {
        vec!["-s".to_string(), s.serial.trim().to_string()]
    } else if s.connection_mode == "usb" {
        vec!["-d".to_string()]
    } else if s.connection_mode == "tcpip" {
        vec!["-e".to_string()]
    } else {
        Vec::new()
    }
}

fn sanitize_server_arg(arg: &str) -> Result<&str, String> {
    if arg.is_empty()
        || arg.chars().any(|c| {
            c.is_ascii_whitespace()
                || c == '\0'
                || matches!(
                    c,
                    ';' | '&' | '|' | '`' | '$' | '(' | ')' | '<' | '>' | '\'' | '"'
                )
        })
    {
        return Err(format!(
            "Refused unsafe character in scrcpy-server argument: {arg}"
        ));
    }
    Ok(arg)
}

async fn run_adb_simple(
    adb_path: &str,
    device_args: &[String],
    args: &[&str],
) -> Result<(), String> {
    let mut cmd = Command::new(adb_path);
    cmd.kill_on_drop(true);
    for a in device_args {
        cmd.arg(a);
    }
    for a in args {
        cmd.arg(a);
    }
    platform::configure_no_window(&mut cmd);
    let out = tokio::time::timeout(Duration::from_secs(12), cmd.output())
        .await
        .map_err(|_| "adb command timed out".to_string())?
        .map_err(|e| format!("adb failed: {e}"))?;

    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
        let stdout = String::from_utf8_lossy(&out.stdout).trim().to_string();
        let msg = if stderr.is_empty() { stdout } else { stderr };
        return Err(if msg.is_empty() {
            format!("adb exited with {}", out.status)
        } else {
            msg
        });
    }
    Ok(())
}

async fn remove_adb_forward(adb_path: &str, device_args: &[String], port: u16) {
    let arg = format!("tcp:{port}");
    let _ = run_adb_simple(adb_path, device_args, &["forward", "--remove", &arg]).await;
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::{CameraMode, SizingMode, TorchMode};

    #[test]
    fn annex_b_assembler_prepends_sps_pps_before_idr_and_splits_delta_frames() {
        let mut asm = AnnexBAssembler::new();

        // Feed SPS + PPS + IDR split across two TCP pushes, followed by P-frame start code + payload
        let mut chunk1 = Vec::new();
        chunk1.extend_from_slice(&[0, 0, 0, 1, 0x67, 0x64, 0x00, 0x2A, 0xAC]); // SPS
        chunk1.extend_from_slice(&[0, 0, 0, 1, 0x68, 0xEE, 0x0D, 0x8B]); // PPS
        chunk1.extend_from_slice(&[0, 0, 0, 1, 0x65, 0x88, 0x11, 0x22]); // IDR partial

        let pkts1 = asm.push(&chunk1);
        assert!(
            pkts1.is_empty(),
            "IDR waits for next start code to finish AU"
        );

        let mut chunk2 = Vec::new();
        chunk2.extend_from_slice(&[0x33, 0x44]); // rest of IDR
        chunk2.extend_from_slice(&[0, 0, 1, 0x41, 0x9A, 0x55]); // 3-byte start code + non-IDR P-slice
        chunk2.extend_from_slice(&[0, 0, 0, 1, 0x41, 0x9B, 0x66]); // next P-slice triggers flush of first P-slice

        let mut pkts2 = asm.push(&chunk2);
        pkts2.extend(asm.flush());

        assert_eq!(pkts2.len(), 3);

        // Packet 0: Keyframe with [1][64 00 2A][ts][SPS][PPS][IDR]
        assert_eq!(pkts2[0][0], 1);
        assert_eq!(&pkts2[0][1..4], &[0x64, 0x00, 0x2A]);
        assert_eq!(u64::from_le_bytes(pkts2[0][4..12].try_into().unwrap()), 0);
        let payload0 = &pkts2[0][12..];
        assert!(payload0.starts_with(&[0, 0, 0, 1, 0x67, 0x64, 0x00, 0x2A, 0xAC]));
        assert!(payload0
            .windows(8)
            .any(|w| w == [0, 0, 0, 1, 0x68, 0xEE, 0x0D, 0x8B]));
        assert!(payload0.windows(6).any(|w| w == [0, 0, 0, 1, 0x65, 0x88]));

        // Packet 1 & 2: Delta frames without SPS/PPS duplication
        assert_eq!(pkts2[1][0], 0);
        assert_eq!(
            u64::from_le_bytes(pkts2[1][4..12].try_into().unwrap()),
            16_666
        );
        assert_eq!(&pkts2[1][12..], &[0, 0, 0, 1, 0x41, 0x9A, 0x55]);

        assert_eq!(pkts2[2][0], 0);
        assert_eq!(
            u64::from_le_bytes(pkts2[2][4..12].try_into().unwrap()),
            33_332
        );
        assert_eq!(&pkts2[2][12..], &[0, 0, 0, 1, 0x41, 0x9B, 0x66]);
    }

    #[test]
    fn build_server_args_emits_raw_camera_options_and_strips_flip() {
        let s = StudioSettings {
            camera_mode: CameraMode::Photo,
            camera_facing: "back".to_string(),
            camera_sizing_mode: SizingMode::Ar,
            camera_ar: "9:16".to_string(),
            camera_fps: 60,
            camera_torch_mode: TorchMode::Always,
            capture_orientation: "flip90".to_string(),
            video_bitrate_mbps: 20,
            ..StudioSettings::default()
        };

        let (args, _) = build_server_args(&s, "5.1", "01020304", 5, None);
        assert_eq!(args[0], "5.1");
        assert!(args.contains(&"scid=01020304".to_string()));
        assert!(args.contains(&"video_source=camera".to_string()));
        assert!(args.contains(&"camera_torch=true".to_string()));
        assert!(args.contains(&"capture_orientation=90".to_string()));
        assert!(!args.iter().any(|a| a.contains("flip")));
        assert!(args.contains(&"tunnel_forward=true".to_string()));
        assert!(!args.iter().any(|a| a.starts_with("raw_stream=")));
        assert!(args.contains(&"audio=false".to_string()));
        assert!(args.contains(&"control=false".to_string()));
        assert!(
            estimate_server_cmdline_bytes(&args) <= 240,
            "server cmdline {} bytes exceeds Samsung 256B safety cap",
            estimate_server_cmdline_bytes(&args)
        );
    }

    #[test]
    fn framed_packet_decoder_caches_config_prepends_sps_pps_and_preserves_pts() {
        let mut dec = FramedPacketDecoder::new();
        let config_payload = [
            0, 0, 0, 1, 0x67, 0x64, 0x00, 0x2A, 0xAC, // SPS
            0, 0, 0, 1, 0x68, 0xEE, 0x0D, 0x8B, // PPS
        ];
        assert!(dec
            .push_packet(FramedPacketDecoder::FLAG_CONFIG, &config_payload)
            .is_none());

        let pts1: u64 = 123_456;
        let idr = [0, 0, 0, 1, 0x65, 0x88, 0xAA, 0xBB];
        let pkt1 = dec
            .push_packet(FramedPacketDecoder::FLAG_KEY_FRAME | pts1, &idr)
            .expect("keyframe packet");
        assert_eq!(pkt1[0], 1);
        assert_eq!(&pkt1[1..4], &[0x64, 0x00, 0x2A]);
        assert_eq!(u64::from_le_bytes(pkt1[4..12].try_into().unwrap()), pts1);
        assert!(pkt1[12..].starts_with(&[0, 0, 0, 1, 0x67, 0x64, 0x00, 0x2A, 0xAC]));
        assert!(pkt1[12..].ends_with(&idr));

        let pts2: u64 = 140_122;
        let delta = [0, 0, 0, 1, 0x41, 0x9A, 0x55];
        let pkt2 = dec.push_packet(pts2, &delta).expect("delta packet");
        assert_eq!(pkt2[0], 0);
        assert_eq!(u64::from_le_bytes(pkt2[4..12].try_into().unwrap()), pts2);
        assert_eq!(&pkt2[12..], &delta);
    }

    #[test]
    fn build_server_args_stays_under_samsung_256_byte_cmdline_limit() {
        let default_s = StudioSettings::default();
        let (args, _) = build_server_args(&default_s, "3.3.1", "10203041", 3, None);
        assert!(
            estimate_server_cmdline_bytes(&args) <= 220,
            "default server cmdline too long: {} bytes",
            estimate_server_cmdline_bytes(&args)
        );

        let safe = command_builder::build_safe_fallback_settings(&default_s, None);
        let (safe_args, _) = build_server_args(&safe, "3.3.1", "10203042", 3, None);
        assert!(
            estimate_server_cmdline_bytes(&safe_args) <= 190,
            "safe fallback server cmdline too long: {} bytes",
            estimate_server_cmdline_bytes(&safe_args)
        );

        let mut sw = safe;
        sw.video_encoder = "c2.android.avc.encoder".to_string();
        let (sw_args, _) = build_server_args(&sw, "5.2", "10203043", 5, None);
        assert!(sw_args.contains(&"video_encoder=c2.android.avc.encoder".to_string()));
        assert!(
            estimate_server_cmdline_bytes(&sw_args) <= 225,
            "software encoder fallback cmdline too long: {} bytes",
            estimate_server_cmdline_bytes(&sw_args)
        );
    }

    #[test]
    fn sanitize_server_arg_rejects_shell_metacharacters() {
        assert!(sanitize_server_arg("camera_size=1920x1080").is_ok());
        assert!(sanitize_server_arg("crop=1080:1080:0:0").is_ok());
        assert!(sanitize_server_arg("5.1;rm").is_err());
        assert!(sanitize_server_arg("$(id)").is_err());
        assert!(sanitize_server_arg("a b").is_err());
        assert!(sanitize_server_arg("a\nb").is_err());
        assert!(sanitize_server_arg("a|b").is_err());
    }

    #[test]
    fn find_start_code_handles_3byte_4byte_consecutive_zeros_and_skips() {
        assert_eq!(find_start_code(&[0, 0, 1, 0x65], 0), Some((0, 3)));
        assert_eq!(find_start_code(&[0, 0, 0, 1, 0x65], 0), Some((0, 4)));
        assert_eq!(find_start_code(&[0, 0, 0, 0, 1, 0x65], 0), Some((1, 4)));
        assert_eq!(find_start_code(&[0, 0, 0, 0, 0, 1, 0x65], 0), Some((2, 4)));
        assert_eq!(
            find_start_code(&[0x55, 0x01, 0x00, 0x00, 0x01, 0x41], 0),
            Some((2, 3))
        );
        assert_eq!(
            find_start_code(&[0x55, 0x01, 0x00, 0x00, 0x00, 0x01, 0x41], 0),
            Some((2, 4))
        );
        assert_eq!(
            find_start_code(&[0xFF, 0xFE, 0x01, 0x02, 0x00, 0x01, 0x00, 0x00, 0x01], 0),
            Some((6, 3))
        );
        assert_eq!(find_start_code(&[0x00, 0x00], 0), None);
        assert_eq!(find_start_code(&[0x00, 0x00, 0x00], 0), None);
        // Searching with offset right before a 4-byte start code must report (from, 4)
        assert_eq!(
            find_start_code(&[0x99, 0x00, 0x00, 0x00, 0x01, 0x65], 1),
            Some((1, 4))
        );
        // Searching starting inside trailing bytes of a previous NAL
        assert_eq!(
            find_start_code(&[0x00, 0x00, 0x01, 0x67, 0x00, 0x00, 0x00, 0x01, 0x68], 3),
            Some((4, 4))
        );
        // Every byte position with non-zero filler followed by 3-byte and 4-byte start codes
        for pad in 0..16usize {
            let mut v3 = vec![0x42u8; pad];
            v3.extend_from_slice(&[0, 0, 1, 0x41]);
            assert_eq!(find_start_code(&v3, 0), Some((pad, 3)));

            let mut v4 = vec![0x42u8; pad];
            v4.extend_from_slice(&[0, 0, 0, 1, 0x41]);
            assert_eq!(find_start_code(&v4, 0), Some((pad, 4)));
        }
        // Consecutive false 0x01 bytes and stray zeros before real start code
        let tricky = [
            0x01, 0x00, 0x01, 0x02, 0x01, 0x00, 0x02, 0x00, 0x00, 0x02, 0x00, 0x00, 0x00, 0x02,
            0x00, 0x00, 0x00, 0x00, 0x01, 0x65,
        ];
        assert_eq!(find_start_code(&tricky, 0), Some((15, 4)));
    }

    #[test]
    fn annex_b_assembler_chunk_split_equivalence() {
        let mut full = Vec::new();
        full.extend_from_slice(&[0xAA, 0xBB, 0x00]); // leading garbage + stray zero
        full.extend_from_slice(&[0, 0, 0, 1, 0x67, 0x64, 0x00, 0x2A, 0xAC, 0xD9]); // SPS (with internal zero)
        full.extend_from_slice(&[0, 0, 1, 0x68, 0xEE, 0x0D, 0x8B]); // PPS (3-byte sc)
        full.extend_from_slice(&[0, 0, 0, 0, 1, 0x65, 0x88, 0x00, 0x00, 0x02, 0x11]); // IDR with 5-byte leading zeros & false 00 00 02
        full.extend((0..5000usize).map(|i| {
            if i % 73 == 0 {
                0
            } else {
                ((i * 19) % 251 + 1) as u8
            }
        }));
        full.extend_from_slice(&[0, 0, 1, 0x41, 0x9A, 0x00, 0x00]); // P-frame ending with 00 00
        full.extend_from_slice(&[0, 0, 0, 1, 0x41, 0x9B, 0x55, 0x66]); // Next P-frame (4-byte sc after 00 00!)
        full.extend_from_slice(&[0, 0, 0, 1, 0x09, 0x10]); // AUD
        full.extend_from_slice(&[0, 0, 1, 0x41, 0x9C, 0x00, 0x00, 0x00]); // Trailing P-frame ending with 00 00 00

        let run_chunked = |chunk_size: usize| -> Vec<Vec<u8>> {
            let mut asm = AnnexBAssembler::new();
            let mut out = Vec::new();
            for chunk in full.chunks(chunk_size) {
                out.extend(asm.push(chunk));
            }
            out.extend(asm.flush());
            out
        };

        let expected = run_chunked(full.len());
        assert_eq!(expected.len(), 4);
        assert_eq!(run_chunked(1), expected);
        assert_eq!(run_chunked(2), expected);
        assert_eq!(run_chunked(3), expected);
        assert_eq!(run_chunked(7), expected);
        assert_eq!(run_chunked(4096), expected);
    }
}
