use crate::platform;
use futures_util::SinkExt;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{mpsc, watch, Mutex, Notify};
use tokio_tungstenite::tungstenite::handshake::server::{ErrorResponse, Request, Response};
use tokio_tungstenite::tungstenite::Message;

const PACKET_MAGIC_RGBA: u8 = 0x52; // 'R'
const MAX_MIRROR_EDGE: u32 = 768;
const TARGET_FRAME_INTERVAL: Duration = Duration::from_millis(33); // ~30 fps

#[derive(Debug, Clone)]
pub enum WindowMirrorEvent {
    StateChanged { active: bool, ws_url: String },
}

/// Clamps the **longest edge** (`max(src_w, src_h) <= max_edge`) while preserving
/// aspect ratio so portrait 9:16 frames shrink to `432x768` (1.33 MB) instead of
/// `768x1365` (4.19 MB).
pub fn compute_mirror_dimensions(src_w: u32, src_h: u32, max_edge: u32) -> (u32, u32) {
    if src_w == 0 || src_h == 0 {
        return (0, 0);
    }
    let cap = max_edge.max(2);
    if src_w >= src_h {
        if src_w > cap {
            let dw = cap;
            let dh = (((u64::from(src_h) * u64::from(dw)) / u64::from(src_w)) as u32)
                .max(2)
                .min(src_h);
            (dw, dh)
        } else {
            (src_w, src_h)
        }
    } else if src_h > cap {
        let dh = cap;
        let dw = (((u64::from(src_w) * u64::from(dh)) / u64::from(src_h)) as u32)
            .max(2)
            .min(src_w);
        (dw, dh)
    } else {
        (src_w, src_h)
    }
}

/// Scales a BGRA frame (with arbitrary row stride), swizzles BGRA -> opaque RGBA,
/// and writes `[0x52, 0, w_le, h_le, rgba...]` directly into `out_pkt` in a single pass.
/// Reuses `x_lut` (source X byte offsets) so the inner pixel loop performs zero divisions.
pub fn scale_bgra_to_rgba_packet(
    src_bgra: &[u8],
    src_stride: usize,
    src_w: u32,
    src_h: u32,
    max_edge: u32,
    x_lut: &mut Vec<usize>,
    out_pkt: &mut Vec<u8>,
) -> Option<(u32, u32)> {
    if src_w == 0 || src_h == 0 {
        return None;
    }
    let src_w_us = usize::try_from(src_w).ok()?;
    let src_h_us = usize::try_from(src_h).ok()?;
    let src_row_bytes = src_w_us.checked_mul(4)?;
    if src_stride < src_row_bytes {
        return None;
    }
    let min_src_len = src_h_us
        .checked_sub(1)?
        .checked_mul(src_stride)?
        .checked_add(src_row_bytes)?;
    if src_bgra.len() < min_src_len {
        return None;
    }

    let (dst_w, dst_h) = compute_mirror_dimensions(src_w, src_h, max_edge);
    let w = u16::try_from(dst_w).ok()?;
    let h = u16::try_from(dst_h).ok()?;
    let dst_w_us = usize::from(w);
    let dst_h_us = usize::from(h);
    let dst_row_bytes = dst_w_us.checked_mul(4)?;
    let dst_len = dst_row_bytes.checked_mul(dst_h_us)?;
    if dst_len == 0 {
        return None;
    }

    out_pkt.resize(6 + dst_len, 0);
    out_pkt[0] = PACKET_MAGIC_RGBA;
    out_pkt[1] = 0;
    out_pkt[2..4].copy_from_slice(&w.to_le_bytes());
    out_pkt[4..6].copy_from_slice(&h.to_le_bytes());
    let dst_pixels = &mut out_pkt[6..6 + dst_len];

    // Tight 1:1 fast path when no scaling is needed
    if dst_w == src_w && dst_h == src_h {
        for (dy, dst_row) in dst_pixels.chunks_exact_mut(dst_row_bytes).enumerate() {
            let sy_off = dy * src_stride;
            let src_row = &src_bgra[sy_off..sy_off + src_row_bytes];
            for (src, dst) in src_row
                .as_chunks::<4>()
                .0
                .iter()
                .zip(dst_row.as_chunks_mut::<4>().0.iter_mut())
            {
                dst[0] = src[2];
                dst[1] = src[1];
                dst[2] = src[0];
                dst[3] = 255;
            }
        }
        return Some((dst_w, dst_h));
    }

    // Rebuild source X byte-offset LUT when dimensions change or buffer is uninitialized.
    let src_w_u64 = u64::from(src_w);
    let dst_w_u64 = u64::from(dst_w);
    let mid_dx = dst_w_us / 2;
    let last_dx = dst_w_us - 1;
    let expected_mid = (((mid_dx as u64) * src_w_u64 / dst_w_u64) as usize) * 4;
    let expected_last = (((last_dx as u64) * src_w_u64 / dst_w_u64) as usize) * 4;
    let lut_matches = x_lut.len() == dst_w_us
        && x_lut.first().copied() == Some(0)
        && x_lut.get(mid_dx).copied() == Some(expected_mid)
        && x_lut.get(last_dx).copied() == Some(expected_last);
    if !lut_matches {
        x_lut.clear();
        x_lut.reserve(dst_w_us);
        for dx in 0..dst_w_us {
            let sx = (((dx as u64) * src_w_u64) / dst_w_u64) as usize;
            x_lut.push(sx * 4);
        }
    }

    let src_h_u64 = u64::from(src_h);
    let dst_h_u64 = u64::from(dst_h);
    for (dy, dst_row) in dst_pixels.chunks_exact_mut(dst_row_bytes).enumerate() {
        let sy = (((dy as u64) * src_h_u64) / dst_h_u64) as usize;
        let sy_off = sy * src_stride;
        let src_row = &src_bgra[sy_off..sy_off + src_row_bytes];
        let src_pxs = src_row.as_chunks::<4>().0;
        for (dst, &si) in dst_row.as_chunks_mut::<4>().0.iter_mut().zip(x_lut.iter()) {
            let Some(src) = src_pxs.get(si >> 2) else {
                continue;
            };
            dst[0] = src[2];
            dst[1] = src[1];
            dst[2] = src[0];
            dst[3] = 255;
        }
    }
    Some((dst_w, dst_h))
}

pub fn encode_rgba_mirror_packet(width: u32, height: u32, rgba: &[u8]) -> Option<Vec<u8>> {
    let w = u16::try_from(width).ok()?;
    let h = u16::try_from(height).ok()?;
    let expected = usize::from(w).checked_mul(usize::from(h))?.checked_mul(4)?;
    if rgba.len() != expected || expected == 0 {
        return None;
    }
    let mut pkt = Vec::with_capacity(6 + expected);
    pkt.push(PACKET_MAGIC_RGBA);
    pkt.push(0);
    pkt.extend_from_slice(&w.to_le_bytes());
    pkt.extend_from_slice(&h.to_le_bytes());
    pkt.extend_from_slice(rgba);
    Some(pkt)
}

pub(crate) fn generate_ws_token() -> Result<String, String> {
    let mut bytes = [0u8; 16];
    getrandom::getrandom(&mut bytes)
        .map_err(|e| format!("Failed to generate secure WebSocket token: {e}"))?;
    let mut out = String::with_capacity(32);
    for b in bytes {
        use std::fmt::Write as _;
        let _ = write!(out, "{b:02x}");
    }
    Ok(out)
}

pub(crate) fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    a.iter()
        .zip(b.iter())
        .fold(0u8, |acc, (x, y)| acc | (x ^ y))
        == 0
}

pub(crate) fn is_allowed_ws_origin(origin: &str) -> bool {
    let lower = origin.trim().to_ascii_lowercase();
    if lower.is_empty() {
        return false;
    }
    matches!(
        lower.as_str(),
        "http://tauri.localhost" | "https://tauri.localhost" | "tauri://localhost"
    )
}

pub(crate) fn redact_ws_url(url: &str) -> String {
    if let Some((base, query)) = url.split_once('?') {
        let redacted: Vec<String> = query
            .split('&')
            .map(|pair| {
                if pair.starts_with("token=") {
                    "token=***".to_string()
                } else {
                    pair.to_string()
                }
            })
            .collect();
        format!("{base}?{}", redacted.join("&"))
    } else {
        url.to_string()
    }
}

pub(crate) fn query_token(query: Option<&str>) -> Option<&str> {
    query?.split('&').find_map(|p| p.strip_prefix("token="))
}

struct MirrorClientGuard {
    active_clients: Arc<AtomicUsize>,
}

impl MirrorClientGuard {
    fn acquire(active_clients: Arc<AtomicUsize>, client_notify: &Notify) -> Self {
        let prev = active_clients.fetch_add(1, Ordering::SeqCst);
        if prev == 0 {
            client_notify.notify_waiters();
        }
        Self { active_clients }
    }
}

impl Drop for MirrorClientGuard {
    fn drop(&mut self) {
        self.active_clients.fetch_sub(1, Ordering::SeqCst);
    }
}

struct ThreadWaker(std::thread::Thread);

impl std::task::Wake for ThreadWaker {
    fn wake(self: Arc<Self>) {
        self.0.unpark();
    }
}

fn wait_for_notify_blocking(notify: &Notify, running: &AtomicBool, active_clients: &AtomicUsize) {
    use std::future::Future;

    let notified = notify.notified();
    tokio::pin!(notified);
    notified.as_mut().enable();
    if !running.load(Ordering::SeqCst) || active_clients.load(Ordering::SeqCst) > 0 {
        return;
    }
    let waker = std::task::Waker::from(Arc::new(ThreadWaker(std::thread::current())));
    let mut cx = std::task::Context::from_waker(&waker);
    while notified.as_mut().poll(&mut cx).is_pending() {
        if !running.load(Ordering::SeqCst) || active_clients.load(Ordering::SeqCst) > 0 {
            return;
        }
        std::thread::park();
    }
}

struct MirrorSession {
    cam_hwnd: isize,
    running: Arc<AtomicBool>,
    client_notify: Arc<Notify>,
    ws_url: String,
    ws_task: tokio::task::JoinHandle<()>,
}

/// Streams client-area RGBA frames from a background `scrcpy` window over a
/// loopback-only WebSocket so Studio can render the live camera cleanly tiled
/// inside `#preview-tile` with full WebGL2 Pro Color Grading while OBS captures
/// the full-resolution native `ScrcpyCam-OBS` window behind it.
#[derive(Clone)]
pub struct WindowMirrorManager {
    inner: Arc<Mutex<Option<MirrorSession>>>,
    events_tx: mpsc::UnboundedSender<WindowMirrorEvent>,
}

impl WindowMirrorManager {
    pub fn new(events_tx: mpsc::UnboundedSender<WindowMirrorEvent>) -> Self {
        Self {
            inner: Arc::new(Mutex::new(None)),
            events_tx,
        }
    }

    pub async fn start(&self, cam_hwnd: isize, host_hwnd: isize) -> Result<String, String> {
        if cam_hwnd == 0 {
            return Err("Invalid camera window handle.".to_string());
        }
        {
            let guard = self.inner.lock().await;
            if let Some(sess) = guard.as_ref() {
                if sess.cam_hwnd == cam_hwnd && sess.running.load(Ordering::SeqCst) {
                    return Ok(sess.ws_url.clone());
                }
            }
        }

        self.stop().await;

        let listener = TcpListener::bind("127.0.0.1:0")
            .await
            .map_err(|e| format!("Could not bind live mirror WebSocket: {e}"))?;
        let port = listener
            .local_addr()
            .map_err(|e| format!("Could not read live mirror port: {e}"))?
            .port();
        let auth_token = generate_ws_token()?;
        let ws_url = format!("ws://127.0.0.1:{port}/?token={auth_token}");

        let running = Arc::new(AtomicBool::new(true));
        let active_clients = Arc::new(AtomicUsize::new(0));
        let client_notify = Arc::new(Notify::new());
        let (frame_tx, frame_rx) = watch::channel::<Option<Arc<Vec<u8>>>>(None);

        // Dedicated capture thread owns WindowFrameGrabber cleanly and sleeps when 0 clients watch
        let run_cap = Arc::clone(&running);
        let clients_cap = Arc::clone(&active_clients);
        let notify_cap = Arc::clone(&client_notify);
        let events_cap = self.events_tx.clone();
        let _ = std::thread::Builder::new()
            .name("studio-window-mirror".to_string())
            .spawn(move || {
                let mut grabber = platform::WindowFrameGrabber::new();
                while run_cap.load(Ordering::SeqCst) {
                    // Zero capture/swizzle work while no WebSocket viewer is connected
                    if clients_cap.load(Ordering::SeqCst) == 0 {
                        wait_for_notify_blocking(&notify_cap, &run_cap, &clients_cap);
                        continue;
                    }

                    let t0 = Instant::now();
                    if !platform::is_window_valid(cam_hwnd) {
                        run_cap.store(false, Ordering::SeqCst);
                        notify_cap.notify_waiters();
                        let _ = events_cap.send(WindowMirrorEvent::StateChanged {
                            active: false,
                            ws_url: String::new(),
                        });
                        break;
                    }
                    if !platform::is_host_minimized(host_hwnd) {
                        if let Some(pkt) =
                            grabber.grab_rgba_mirror_packet(cam_hwnd, MAX_MIRROR_EDGE)
                        {
                            let _ = frame_tx.send(Some(Arc::new(pkt)));
                        }
                    } else {
                        std::thread::sleep(Duration::from_millis(120));
                        continue;
                    }
                    let elapsed = t0.elapsed();
                    if elapsed < TARGET_FRAME_INTERVAL {
                        std::thread::sleep(TARGET_FRAME_INTERVAL - elapsed);
                    }
                }
            });

        // Loopback WebSocket accept task (also checks window validity while idle)
        let run_ws = Arc::clone(&running);
        let clients_ws = Arc::clone(&active_clients);
        let notify_ws = Arc::clone(&client_notify);
        let events_ws = self.events_tx.clone();
        let expected_tok = auth_token;
        let ws_task = tokio::spawn(async move {
            while run_ws.load(Ordering::SeqCst) {
                let accept =
                    tokio::time::timeout(Duration::from_millis(250), listener.accept()).await;
                let Ok(Ok((stream, _))) = accept else {
                    if !platform::is_window_valid(cam_hwnd) {
                        run_ws.store(false, Ordering::SeqCst);
                        notify_ws.notify_waiters();
                        let _ = events_ws.send(WindowMirrorEvent::StateChanged {
                            active: false,
                            ws_url: String::new(),
                        });
                        break;
                    }
                    continue;
                };
                let client_rx = frame_rx.clone();
                let client_run = Arc::clone(&run_ws);
                let client_count = Arc::clone(&clients_ws);
                let client_n = Arc::clone(&notify_ws);
                let tok = expected_tok.clone();
                tokio::spawn(async move {
                    serve_mirror_client(stream, client_rx, client_run, client_count, client_n, tok)
                        .await;
                });
            }
        });

        {
            let mut guard = self.inner.lock().await;
            *guard = Some(MirrorSession {
                cam_hwnd,
                running,
                client_notify,
                ws_url: ws_url.clone(),
                ws_task,
            });
        }

        let _ = self.events_tx.send(WindowMirrorEvent::StateChanged {
            active: true,
            ws_url: ws_url.clone(),
        });
        Ok(ws_url)
    }

    pub async fn stop(&self) {
        let prev = { self.inner.lock().await.take() };
        if let Some(sess) = prev {
            sess.running.store(false, Ordering::SeqCst);
            sess.client_notify.notify_waiters();
            sess.ws_task.abort();
            let _ = self.events_tx.send(WindowMirrorEvent::StateChanged {
                active: false,
                ws_url: String::new(),
            });
        }
    }
}

async fn serve_mirror_client(
    stream: TcpStream,
    mut rx: watch::Receiver<Option<Arc<Vec<u8>>>>,
    running: Arc<AtomicBool>,
    active_clients: Arc<AtomicUsize>,
    client_notify: Arc<Notify>,
    expected_token: String,
) {
    let _ = stream.set_nodelay(true);
    let callback = |req: &Request, resp: Response| -> Result<Response, ErrorResponse> {
        let origin = req
            .headers()
            .get("origin")
            .and_then(|v| v.to_str().ok())
            .unwrap_or("");
        let origin_ok = is_allowed_ws_origin(origin);
        let token_ok = query_token(req.uri().query())
            .is_some_and(|t| constant_time_eq(t.as_bytes(), expected_token.as_bytes()));
        if !origin_ok || !token_ok {
            let mut err = ErrorResponse::new(Some("Forbidden WebSocket request".to_string()));
            *err.status_mut() = tokio_tungstenite::tungstenite::http::StatusCode::FORBIDDEN;
            return Err(err);
        }
        Ok(resp)
    };
    let Ok(mut ws) = tokio_tungstenite::accept_hdr_async(stream, callback).await else {
        return;
    };

    let _client_guard = MirrorClientGuard::acquire(active_clients, &client_notify);

    // Push the latest frame immediately if one is already buffered
    let initial = rx.borrow().clone();
    if let Some(pkt) = initial {
        if ws.send(Message::Binary((*pkt).clone())).await.is_err() {
            return;
        }
    }

    while running.load(Ordering::SeqCst) {
        match tokio::time::timeout(Duration::from_millis(300), rx.changed()).await {
            Ok(Ok(())) => {
                let latest = rx.borrow().clone();
                if let Some(pkt) = latest {
                    if ws.send(Message::Binary((*pkt).clone())).await.is_err() {
                        break;
                    }
                }
            }
            Ok(Err(_)) => break,
            Err(_) => continue,
        }
    }
    let _ = ws.close(None).await;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encode_rgba_mirror_packet_packs_header_and_validates_len() {
        let rgba = vec![10u8, 20, 30, 255, 40, 50, 60, 255];
        let pkt = encode_rgba_mirror_packet(2, 1, &rgba).expect("valid 2x1 packet");
        assert_eq!(pkt.len(), 6 + 8);
        assert_eq!(pkt[0], PACKET_MAGIC_RGBA);
        assert_eq!(u16::from_le_bytes([pkt[2], pkt[3]]), 2);
        assert_eq!(u16::from_le_bytes([pkt[4], pkt[5]]), 1);
        assert_eq!(&pkt[6..], &rgba[..]);

        assert!(encode_rgba_mirror_packet(2, 2, &rgba).is_none());
        assert!(encode_rgba_mirror_packet(0, 1, &[]).is_none());
    }

    #[test]
    fn origin_check_allows_tauri_and_rejects_empty_and_external() {
        assert!(is_allowed_ws_origin("http://tauri.localhost"));
        assert!(is_allowed_ws_origin("https://tauri.localhost"));
        assert!(is_allowed_ws_origin("tauri://localhost"));
        assert!(!is_allowed_ws_origin(""));
        assert!(!is_allowed_ws_origin("   "));
        assert!(!is_allowed_ws_origin("http://127.0.0.1:1420"));
        assert!(!is_allowed_ws_origin("https://evil.example"));
    }

    #[test]
    fn ws_token_constant_time_and_redaction_behave_safely() {
        let t1 = generate_ws_token().expect("csprng token 1");
        let t2 = generate_ws_token().expect("csprng token 2");
        assert_eq!(t1.len(), 32);
        assert_ne!(t1, t2);
        assert!(constant_time_eq(t1.as_bytes(), t1.as_bytes()));
        assert!(!constant_time_eq(t1.as_bytes(), t2.as_bytes()));
        assert!(!constant_time_eq(b"abc", b"abcd"));
        assert_eq!(
            redact_ws_url("ws://127.0.0.1:54321/?token=deadbeef&v=1"),
            "ws://127.0.0.1:54321/?token=***&v=1"
        );
        assert_eq!(query_token(Some("v=1&token=secret123")), Some("secret123"));
    }

    #[test]
    fn compute_mirror_dimensions_clamps_longest_edge() {
        assert_eq!(compute_mirror_dimensions(1920, 1080, 768), (768, 432));
        assert_eq!(compute_mirror_dimensions(1080, 1920, 768), (432, 768));
        assert_eq!(compute_mirror_dimensions(1080, 1080, 768), (768, 768));
        assert_eq!(compute_mirror_dimensions(640, 480, 768), (640, 480));
        assert_eq!(compute_mirror_dimensions(480, 640, 768), (480, 640));
        assert_eq!(compute_mirror_dimensions(0, 100, 768), (0, 0));
        assert_eq!(compute_mirror_dimensions(4000, 1, 768), (768, 1));
    }

    #[test]
    fn scale_bgra_to_rgba_packet_handles_fast_path_scaling_and_stride() {
        // 1:1 fast path with padded row stride (4x2 image, stride = 24 bytes instead of 16)
        let mut src = vec![0xAAu8; 24 * 2];
        for y in 0..2usize {
            for x in 0..4usize {
                let off = y * 24 + x * 4;
                src[off] = (10 + x * 10 + y * 5) as u8; // B
                src[off + 1] = (20 + x * 10) as u8; // G
                src[off + 2] = (30 + x * 10 + y * 7) as u8; // R
                src[off + 3] = 123; // A (must become 255)
            }
        }
        let mut x_lut = Vec::new();
        let mut out = Vec::new();
        let (w, h) = scale_bgra_to_rgba_packet(&src, 24, 4, 2, 768, &mut x_lut, &mut out)
            .expect("1:1 packet");
        assert_eq!((w, h), (4, 2));
        assert_eq!(out[0], PACKET_MAGIC_RGBA);
        assert_eq!(out[1], 0);
        assert_eq!(u16::from_le_bytes([out[2], out[3]]), 4);
        assert_eq!(u16::from_le_bytes([out[4], out[5]]), 2);
        assert_eq!(out.len(), 6 + 4 * 2 * 4);
        for y in 0..2usize {
            for x in 0..4usize {
                let si = y * 24 + x * 4;
                let di = 6 + (y * 4 + x) * 4;
                assert_eq!(out[di], src[si + 2]);
                assert_eq!(out[di + 1], src[si + 1]);
                assert_eq!(out[di + 2], src[si]);
                assert_eq!(out[di + 3], 255);
            }
        }

        // Scaled path with padded stride (8x4 -> 4x2)
        let stride = 8 * 4 + 8;
        let mut big = vec![0x55u8; stride * 4];
        for y in 0..4usize {
            for x in 0..8usize {
                let off = y * stride + x * 4;
                big[off] = (x * 20) as u8; // B
                big[off + 1] = (y * 50) as u8; // G
                big[off + 2] = ((x + y) * 15) as u8; // R
                big[off + 3] = 0; // A
            }
        }
        let (sw, sh) = scale_bgra_to_rgba_packet(&big, stride, 8, 4, 4, &mut x_lut, &mut out)
            .expect("scaled packet");
        assert_eq!((sw, sh), (4, 2));
        assert_eq!(out.len(), 6 + 4 * 2 * 4);
        for dy in 0..2usize {
            let sy = (dy * 4) / 2;
            for dx in 0..4usize {
                let sx = (dx * 8) / 4;
                let si = sy * stride + sx * 4;
                let di = 6 + (dy * 4 + dx) * 4;
                assert_eq!(out[di], big[si + 2]);
                assert_eq!(out[di + 1], big[si + 1]);
                assert_eq!(out[di + 2], big[si]);
                assert_eq!(out[di + 3], 255);
            }
        }

        // Verify x_lut rebuilds cleanly when src_w changes while dst_w stays the same (12x6 -> 4x2)
        let stride2 = 12 * 4 + 4;
        let mut big2 = vec![0u8; stride2 * 6];
        for y in 0..6usize {
            for x in 0..12usize {
                let off = y * stride2 + x * 4;
                big2[off] = (x * 11) as u8;
                big2[off + 1] = (y * 33) as u8;
                big2[off + 2] = (255 - x * 10) as u8;
                big2[off + 3] = 17;
            }
        }
        let (sw2, sh2) = scale_bgra_to_rgba_packet(&big2, stride2, 12, 6, 4, &mut x_lut, &mut out)
            .expect("rebuilt lut packet");
        assert_eq!((sw2, sh2), (4, 2));
        for dy in 0..2usize {
            let sy = (dy * 6) / 2;
            for dx in 0..4usize {
                let sx = (dx * 12) / 4;
                let si = sy * stride2 + sx * 4;
                let di = 6 + (dy * 4 + dx) * 4;
                assert_eq!(out[di], big2[si + 2]);
                assert_eq!(out[di + 1], big2[si + 1]);
                assert_eq!(out[di + 2], big2[si]);
                assert_eq!(out[di + 3], 255);
            }
        }
    }
}
