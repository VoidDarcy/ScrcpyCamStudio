use crate::platform;
use futures_util::SinkExt;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{mpsc, watch, Mutex};
use tokio_tungstenite::tungstenite::handshake::server::{ErrorResponse, Request, Response};
use tokio_tungstenite::tungstenite::Message;

const PACKET_MAGIC_RGBA: u8 = 0x52; // 'R'
const MAX_MIRROR_WIDTH: u32 = 768;
const TARGET_FRAME_INTERVAL: Duration = Duration::from_millis(33); // ~30 fps

#[derive(Debug, Clone)]
pub enum WindowMirrorEvent {
    StateChanged { active: bool, ws_url: String },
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

struct MirrorSession {
    cam_hwnd: isize,
    running: Arc<AtomicBool>,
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
        let (frame_tx, frame_rx) = watch::channel::<Option<Arc<Vec<u8>>>>(None);

        // Dedicated capture thread owns GDI WindowFrameGrabber cleanly
        let run_cap = Arc::clone(&running);
        let events_cap = self.events_tx.clone();
        let _ = std::thread::Builder::new()
            .name("studio-window-mirror".to_string())
            .spawn(move || {
                let mut grabber = platform::WindowFrameGrabber::new();
                while run_cap.load(Ordering::SeqCst) {
                    let t0 = Instant::now();
                    if !platform::is_window_valid(cam_hwnd) {
                        run_cap.store(false, Ordering::SeqCst);
                        let _ = events_cap.send(WindowMirrorEvent::StateChanged {
                            active: false,
                            ws_url: String::new(),
                        });
                        break;
                    }
                    if !platform::is_host_minimized(host_hwnd) {
                        if let Some((w, h, rgba)) =
                            grabber.grab_rgba_scaled(cam_hwnd, MAX_MIRROR_WIDTH)
                        {
                            if let Some(pkt) = encode_rgba_mirror_packet(w, h, &rgba) {
                                let _ = frame_tx.send(Some(Arc::new(pkt)));
                            }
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

        // Loopback WebSocket accept task
        let run_ws = Arc::clone(&running);
        let expected_tok = auth_token;
        let ws_task = tokio::spawn(async move {
            while run_ws.load(Ordering::SeqCst) {
                let accept =
                    tokio::time::timeout(Duration::from_millis(250), listener.accept()).await;
                let Ok(Ok((stream, _))) = accept else {
                    continue;
                };
                let client_rx = frame_rx.clone();
                let client_run = Arc::clone(&run_ws);
                let tok = expected_tok.clone();
                tokio::spawn(async move {
                    serve_mirror_client(stream, client_rx, client_run, tok).await;
                });
            }
        });

        {
            let mut guard = self.inner.lock().await;
            *guard = Some(MirrorSession {
                cam_hwnd,
                running,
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
}
