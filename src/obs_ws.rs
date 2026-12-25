use base64::{engine::general_purpose::STANDARD, Engine as _};
use futures_util::{SinkExt, StreamExt};
use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tokio::net::TcpStream;
use tokio::sync::{mpsc, oneshot, Mutex};
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::{connect_async, MaybeTlsStream, WebSocketStream};

#[derive(Debug, Clone, Default)]
pub struct ObsWsLocalConfig {
    pub found: bool,
    pub server_enabled: bool,
    pub auth_required: bool,
    pub server_port: u16,
    pub server_password: String,
    pub config_path: String,
}

#[derive(Debug, Clone, Default)]
pub struct ObsWsResponse {
    pub ok: bool,
    pub status_code: i64,
    pub comment: String,
    pub data: Value,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct CropResult {
    pub left: i32,
    pub right: i32,
    pub top: i32,
    pub bottom: i32,
}

#[derive(Debug, Clone)]
pub enum ObsEvent {
    Log(String),
    ConnectionChanged { connected: bool, label: String },
    RawEvent { event_type: String, data: Value },
}

pub struct ObsCropMath;

impl ObsCropMath {
    #[allow(clippy::too_many_arguments)]
    pub fn compute_crop(
        source_width: i32,
        source_height: i32,
        zoom: f64,
        pan_x: f64,
        pan_y: f64,
        extra_left: i32,
        extra_right: i32,
        extra_top: i32,
        extra_bottom: i32,
    ) -> CropResult {
        let sw = if source_width < 128 {
            1920
        } else {
            source_width
        };
        let sh = if source_height < 128 {
            1200
        } else {
            source_height
        };

        let zoom = zoom.clamp(1.0, 3.0);
        let pan_x = pan_x.clamp(-1.0, 1.0);
        let pan_y = pan_y.clamp(-1.0, 1.0);

        let visible_w = (f64::from(sw) / zoom).round() as i32;
        let visible_h = (f64::from(sh) / zoom).round() as i32;
        let zoom_crop_x = (sw - visible_w).max(0);
        let zoom_crop_y = (sh - visible_h).max(0);

        let left_zoom = (f64::from(zoom_crop_x) * (0.5 + pan_x * 0.5)).round() as i32;
        let top_zoom = (f64::from(zoom_crop_y) * (0.5 + pan_y * 0.5)).round() as i32;

        let mut left = left_zoom + extra_left.max(0);
        let mut right = (zoom_crop_x - left_zoom) + extra_right.max(0);
        let mut top = top_zoom + extra_top.max(0);
        let mut bottom = (zoom_crop_y - top_zoom) + extra_bottom.max(0);

        let max_horiz = (sw - 64).max(0);
        if left + right > max_horiz && left + right > 0 {
            let scale = f64::from(max_horiz) / f64::from(left + right);
            left = (f64::from(left) * scale).floor() as i32;
            right = (f64::from(right) * scale).floor() as i32;
        }

        let max_vert = (sh - 64).max(0);
        if top + bottom > max_vert && top + bottom > 0 {
            let scale = f64::from(max_vert) / f64::from(top + bottom);
            top = (f64::from(top) * scale).floor() as i32;
            bottom = (f64::from(bottom) * scale).floor() as i32;
        }

        CropResult {
            left: left.max(0),
            right: right.max(0),
            top: top.max(0),
            bottom: bottom.max(0),
        }
    }

    pub fn compute_centered_aspect_extra_crop(
        source_width: i32,
        source_height: i32,
        target_aspect: f64,
    ) -> CropResult {
        if source_width < 128 || source_height < 128 || target_aspect <= 0.1 {
            return CropResult::default();
        }
        let current_aspect = f64::from(source_width) / f64::from(source_height);
        if (current_aspect - target_aspect).abs() < 0.01 {
            return CropResult::default();
        }

        let mut r = CropResult::default();
        if current_aspect > target_aspect {
            let desired_w = (f64::from(source_height) * target_aspect).round() as i32;
            let total_cut = (source_width - desired_w).max(0);
            r.left = total_cut / 2;
            r.right = total_cut - r.left;
        } else {
            let desired_h = (f64::from(source_width) / target_aspect).round() as i32;
            let total_cut = (source_height - desired_h).max(0);
            r.top = total_cut / 2;
            r.bottom = total_cut - r.top;
        }
        r
    }
}

fn parse_obs_ws_config_file(path: &Path) -> Option<ObsWsLocalConfig> {
    let raw = std::fs::read_to_string(path).ok()?;
    let val = serde_json::from_str::<Value>(&raw).ok()?;
    let mut cfg = ObsWsLocalConfig {
        found: true,
        server_port: 4455,
        config_path: path.to_string_lossy().into_owned(),
        server_enabled: val
            .get("server_enabled")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        auth_required: val
            .get("auth_required")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        ..ObsWsLocalConfig::default()
    };
    if let Some(p) = val.get("server_port").and_then(Value::as_u64) {
        if let Ok(port) = u16::try_from(p) {
            if port > 0 {
                cfg.server_port = port;
            }
        }
    }
    if let Some(pw) = val.get("server_password").and_then(Value::as_str) {
        cfg.server_password = pw.to_string();
    }
    Some(cfg)
}

pub fn read_local_obs_ws_config() -> ObsWsLocalConfig {
    read_local_obs_ws_config_with_exe(None)
}

pub fn read_local_obs_ws_config_with_exe(obs_exe_path: Option<&str>) -> ObsWsLocalConfig {
    let mut candidates: Vec<PathBuf> = Vec::new();
    let base: PathBuf = dirs::config_dir().unwrap_or_else(|| PathBuf::from("."));
    candidates.push(
        base.join("obs-studio")
            .join("plugin_config")
            .join("obs-websocket")
            .join("config.json"),
    );

    // Support OBS Portable installations (`<obs_root>/config/obs-studio/...`)
    if let Some(exe_str) = obs_exe_path.map(str::trim).filter(|s| !s.is_empty()) {
        let exe_path = Path::new(exe_str);
        for ancestor in exe_path.ancestors().skip(1).take(4) {
            candidates.push(
                ancestor
                    .join("config")
                    .join("obs-studio")
                    .join("plugin_config")
                    .join("obs-websocket")
                    .join("config.json"),
            );
        }
    }

    for candidate in &candidates {
        if let Some(cfg) = parse_obs_ws_config_file(candidate) {
            return cfg;
        }
    }

    ObsWsLocalConfig {
        server_port: 4455,
        config_path: candidates
            .first()
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_default(),
        ..ObsWsLocalConfig::default()
    }
}

pub fn build_obs_ws_url(host: &str, port: u16, use_wss: bool) -> String {
    let clean_host = if host.trim().is_empty() {
        "127.0.0.1"
    } else {
        host.trim()
    };
    let clean_port = if port > 0 { port } else { 4455 };
    let scheme = if use_wss { "wss" } else { "ws" };
    format!("{scheme}://{clean_host}:{clean_port}")
}

pub fn compute_auth_string(password: &str, salt: &str, challenge: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(format!("{password}{salt}").as_bytes());
    let secret_b64 = STANDARD.encode(hasher.finalize());

    let mut auth_hasher = Sha256::new();
    auth_hasher.update(format!("{secret_b64}{challenge}").as_bytes());
    STANDARD.encode(auth_hasher.finalize())
}

type WsSink = futures_util::stream::SplitSink<WebSocketStream<MaybeTlsStream<TcpStream>>, Message>;

#[derive(Clone)]
pub struct ObsWsClient {
    sink: Arc<Mutex<Option<WsSink>>>,
    reader_task: Arc<Mutex<Option<tokio::task::JoinHandle<()>>>>,
    pending: Arc<Mutex<HashMap<String, oneshot::Sender<ObsWsResponse>>>>,
    ensured_filters: Arc<Mutex<HashMap<String, bool>>>,
    connected: Arc<AtomicBool>,
    conn_gen: Arc<AtomicU64>,
    req_seq: Arc<AtomicU64>,
    obs_version: Arc<Mutex<String>>,
    events_tx: mpsc::UnboundedSender<ObsEvent>,
}

fn should_clear_connected(current_gen: u64, task_gen: u64) -> bool {
    current_gen == task_gen
}

impl ObsWsClient {
    pub fn new(events_tx: mpsc::UnboundedSender<ObsEvent>) -> Self {
        Self {
            sink: Arc::new(Mutex::new(None)),
            reader_task: Arc::new(Mutex::new(None)),
            pending: Arc::new(Mutex::new(HashMap::new())),
            ensured_filters: Arc::new(Mutex::new(HashMap::new())),
            connected: Arc::new(AtomicBool::new(false)),
            conn_gen: Arc::new(AtomicU64::new(0)),
            req_seq: Arc::new(AtomicU64::new(0)),
            obs_version: Arc::new(Mutex::new(String::new())),
            events_tx,
        }
    }

    pub fn is_connected(&self) -> bool {
        self.connected.load(Ordering::SeqCst)
    }

    fn emit_log(&self, msg: impl Into<String>) {
        let _ = self.events_tx.send(ObsEvent::Log(msg.into()));
    }

    fn notify_state(&self, connected: bool, label: impl Into<String>) {
        let _ = self.events_tx.send(ObsEvent::ConnectionChanged {
            connected,
            label: label.into(),
        });
    }

    pub async fn connect_auto(&self) -> bool {
        self.connect_auto_with_exe(None).await
    }

    pub async fn connect_auto_with_exe(&self, obs_exe_path: Option<&str>) -> bool {
        let cfg = read_local_obs_ws_config_with_exe(obs_exe_path);
        let port = if cfg.server_port > 0 {
            cfg.server_port
        } else {
            4455
        };
        let pw = if cfg.auth_required {
            cfg.server_password
        } else {
            String::new()
        };
        self.connect_with_tls("127.0.0.1", port, &pw, false).await
    }

    pub async fn connect(&self, host: &str, port: u16, password: &str) -> bool {
        self.connect_with_tls(host, port, password, false).await
    }

    pub async fn connect_with_tls(
        &self,
        host: &str,
        port: u16,
        password: &str,
        use_wss: bool,
    ) -> bool {
        self.disconnect().await;

        let clean_port = if port > 0 { port } else { 4455 };
        let url = build_obs_ws_url(host, clean_port, use_wss);

        let connect_res = tokio::time::timeout(Duration::from_secs(3), connect_async(&url)).await;
        let (ws_stream, _) = match connect_res {
            Ok(Ok(pair)) => pair,
            Ok(Err(e)) => {
                self.emit_log(format!("[obs] Connection failed: {e}"));
                self.notify_state(false, "OBS Offline");
                return false;
            }
            Err(_) => {
                self.emit_log("[obs] Connection timed out.");
                self.notify_state(false, "OBS Offline");
                return false;
            }
        };

        let (mut write, mut read) = ws_stream.split();

        let hello_raw = match tokio::time::timeout(Duration::from_secs(3), read.next()).await {
            Ok(Some(Ok(Message::Text(txt)))) => txt,
            _ => {
                self.emit_log("[obs] OBS closed connection before Hello.");
                self.notify_state(false, "OBS Offline");
                return false;
            }
        };

        let Ok(hello_doc) = serde_json::from_str::<Value>(&hello_raw) else {
            self.emit_log("[obs] Invalid OBS Hello payload.");
            self.notify_state(false, "OBS Offline");
            return false;
        };

        if hello_doc.get("op").and_then(Value::as_i64) != Some(0) {
            self.emit_log("[obs] Unexpected OBS WebSocket greeting.");
            self.notify_state(false, "OBS Offline");
            return false;
        }

        let mut identify_d = Map::new();
        identify_d.insert("rpcVersion".to_string(), json!(1));
        // General (1) | Scenes (4) | Outputs (64) | Inputs (128)
        identify_d.insert("eventSubscriptions".to_string(), json!(1 | 4 | 64 | 128));

        if let Some(auth_el) = hello_doc.get("d").and_then(|d| d.get("authentication")) {
            let challenge = auth_el
                .get("challenge")
                .and_then(Value::as_str)
                .unwrap_or_default();
            let salt = auth_el
                .get("salt")
                .and_then(Value::as_str)
                .unwrap_or_default();
            let auth_str = compute_auth_string(password, salt, challenge);
            identify_d.insert("authentication".to_string(), Value::String(auth_str));
        }

        let identify_payload = json!({ "op": 1, "d": Value::Object(identify_d) });
        if write
            .send(Message::Text(identify_payload.to_string()))
            .await
            .is_err()
        {
            self.emit_log("[obs] Failed to send OBS Identify message.");
            self.notify_state(false, "OBS Offline");
            return false;
        }

        let id_raw = match tokio::time::timeout(Duration::from_secs(3), read.next()).await {
            Ok(Some(Ok(Message::Text(txt)))) => txt,
            _ => {
                self.emit_log("[obs] OBS closed connection during auth.");
                self.notify_state(false, "OBS Offline");
                return false;
            }
        };

        let id_ok = serde_json::from_str::<Value>(&id_raw)
            .ok()
            .and_then(|v| v.get("op").and_then(Value::as_i64))
            == Some(2);
        if !id_ok {
            self.emit_log("[obs] OBS WebSocket authentication failed.");
            self.notify_state(false, "OBS Offline");
            return false;
        }

        let my_gen = self.conn_gen.fetch_add(1, Ordering::SeqCst) + 1;
        self.ensured_filters.lock().await.clear();
        *self.sink.lock().await = Some(write);
        self.connected.store(true, Ordering::SeqCst);

        let client_clone = self.clone();
        let handle = tokio::spawn(async move {
            while let Some(msg_res) = read.next().await {
                match msg_res {
                    Ok(Message::Text(raw)) => {
                        if let Ok(doc) = serde_json::from_str::<Value>(&raw) {
                            let op = doc.get("op").and_then(Value::as_i64);
                            if op == Some(5) {
                                if let Some(d) = doc.get("d") {
                                    let event_type = d
                                        .get("eventType")
                                        .and_then(Value::as_str)
                                        .unwrap_or_default()
                                        .to_string();
                                    let data = d.get("eventData").cloned().unwrap_or(Value::Null);
                                    if !event_type.is_empty() {
                                        let _ = client_clone
                                            .events_tx
                                            .send(ObsEvent::RawEvent { event_type, data });
                                    }
                                }
                                continue;
                            }
                            if op != Some(7) {
                                continue;
                            }
                            let Some(d) = doc.get("d") else { continue };
                            let Some(req_id) = d.get("requestId").and_then(Value::as_str) else {
                                continue;
                            };
                            if let Some(tx) = client_clone.pending.lock().await.remove(req_id) {
                                let st = d.get("requestStatus");
                                let ok = st
                                    .and_then(|s| s.get("result"))
                                    .and_then(Value::as_bool)
                                    .unwrap_or(false);
                                let status_code = st
                                    .and_then(|s| s.get("code"))
                                    .and_then(Value::as_i64)
                                    .unwrap_or(0);
                                let comment = st
                                    .and_then(|s| s.get("comment"))
                                    .and_then(Value::as_str)
                                    .unwrap_or_default()
                                    .to_string();
                                let data = d.get("responseData").cloned().unwrap_or(Value::Null);
                                let _ = tx.send(ObsWsResponse {
                                    ok,
                                    status_code,
                                    comment,
                                    data,
                                });
                            }
                        }
                    }
                    Ok(Message::Close(_)) | Err(_) => break,
                    _ => {}
                }
            }

            if should_clear_connected(client_clone.conn_gen.load(Ordering::SeqCst), my_gen)
                && client_clone.connected.swap(false, Ordering::SeqCst)
            {
                client_clone.emit_log("[obs] Disconnected from OBS Studio.");
                client_clone.notify_state(false, "OBS Offline");
            }
        });
        *self.reader_task.lock().await = Some(handle);

        let ver_resp = self.send_request("GetVersion", None, 3000).await;
        let ver = if ver_resp.ok {
            ver_resp
                .data
                .get("obsVersion")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string()
        } else {
            String::new()
        };
        *self.obs_version.lock().await = ver.clone();

        self.emit_log(format!(
            "[obs] Connected to OBS Studio {ver} (port {clean_port})."
        ));
        let badge = if ver.is_empty() {
            "OBS Connected".to_string()
        } else {
            format!("OBS {ver}")
        };
        self.notify_state(true, badge);
        true
    }

    pub async fn disconnect(&self) {
        self.conn_gen.fetch_add(1, Ordering::SeqCst);
        self.connected.store(false, Ordering::SeqCst);
        self.ensured_filters.lock().await.clear();

        if let Some(mut sink) = self.sink.lock().await.take() {
            let _ = tokio::time::timeout(Duration::from_millis(400), sink.close()).await;
        }
        if let Some(task) = self.reader_task.lock().await.take() {
            task.abort();
            let _ = task.await;
        }

        let mut pending = self.pending.lock().await;
        for (_, tx) in pending.drain() {
            let _ = tx.send(ObsWsResponse {
                ok: false,
                comment: "Disconnected".to_string(),
                ..ObsWsResponse::default()
            });
        }
    }

    pub async fn send_request(
        &self,
        request_type: &str,
        request_data: Option<Value>,
        timeout_ms: u64,
    ) -> ObsWsResponse {
        if !self.is_connected() {
            return ObsWsResponse {
                ok: false,
                comment: "Not connected to OBS Studio.".to_string(),
                ..ObsWsResponse::default()
            };
        }

        let req_id = format!("req_{}", self.req_seq.fetch_add(1, Ordering::SeqCst) + 1);
        let (tx, rx) = oneshot::channel();
        self.pending.lock().await.insert(req_id.clone(), tx);

        let d_obj = match request_data {
            Some(rd) => json!({
                "requestType": request_type,
                "requestId": req_id,
                "requestData": rd,
            }),
            None => json!({
                "requestType": request_type,
                "requestId": req_id,
            }),
        };
        let payload = json!({ "op": 6, "d": d_obj }).to_string();

        let send_ok = {
            let mut sink_guard = self.sink.lock().await;
            match sink_guard.as_mut() {
                Some(sink) => sink.send(Message::Text(payload)).await.is_ok(),
                None => false,
            }
        };

        if !send_ok {
            self.pending.lock().await.remove(&req_id);
            if self.connected.swap(false, Ordering::SeqCst) {
                self.emit_log("[obs] Write failed — marking OBS WebSocket disconnected.");
                self.notify_state(false, "OBS Offline");
            }
            return ObsWsResponse {
                ok: false,
                comment: "Failed to write to OBS WebSocket.".to_string(),
                ..ObsWsResponse::default()
            };
        }

        let dur = Duration::from_millis(if timeout_ms > 0 { timeout_ms } else { 3500 });
        match tokio::time::timeout(dur, rx).await {
            Ok(Ok(resp)) => resp,
            _ => {
                self.pending.lock().await.remove(&req_id);
                ObsWsResponse {
                    ok: false,
                    comment: format!("OBS request timed out: {request_type}"),
                    ..ObsWsResponse::default()
                }
            }
        }
    }

    pub async fn get_video_input_names(&self) -> Vec<String> {
        let mut names = Vec::new();
        let resp = self.send_request("GetInputList", None, 3000).await;
        if !resp.ok {
            return names;
        }
        let Some(inputs) = resp.data.get("inputs").and_then(Value::as_array) else {
            return names;
        };
        for item in inputs {
            let kind = item
                .get("inputKind")
                .and_then(Value::as_str)
                .unwrap_or_default();
            let name = item
                .get("inputName")
                .and_then(Value::as_str)
                .unwrap_or_default();
            if name.is_empty() || kind.to_lowercase().contains("wasapi") {
                continue;
            }
            names.push(name.to_string());
        }
        names
    }

    /// Inspects OBS inputs to find the Window Capture source targeting `window_title`
    /// (e.g. `ScrcpyCam-OBS`) or `scrcpy`, falling back to the first `window_capture` input.
    pub async fn find_scrcpy_window_capture_source(&self, window_title: &str) -> Option<String> {
        let resp = self.send_request("GetInputList", None, 3000).await;
        if !resp.ok {
            return None;
        }
        let inputs = resp.data.get("inputs").and_then(Value::as_array)?;
        let title_lower = window_title.trim().to_ascii_lowercase();
        let mut first_win_cap: Option<String> = None;

        for item in inputs {
            let kind = item
                .get("inputKind")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_ascii_lowercase();
            let name = item
                .get("inputName")
                .and_then(Value::as_str)
                .unwrap_or_default();
            if name.is_empty() {
                continue;
            }
            let name_lower = name.to_ascii_lowercase();
            if !title_lower.is_empty() && name_lower == title_lower {
                return Some(name.to_string());
            }
            if kind.contains("window_capture") {
                if first_win_cap.is_none() {
                    first_win_cap = Some(name.to_string());
                }
                let set_resp = self
                    .send_request("GetInputSettings", Some(json!({ "inputName": name })), 2000)
                    .await;
                if set_resp.ok {
                    let win_val = set_resp
                        .data
                        .get("inputSettings")
                        .and_then(|s| s.get("window"))
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_ascii_lowercase();
                    if (!title_lower.is_empty() && win_val.contains(&title_lower))
                        || win_val.contains("scrcpy")
                    {
                        return Some(name.to_string());
                    }
                }
            }
        }
        first_win_cap
    }

    pub async fn ensure_and_set_filter(
        &self,
        source_name: &str,
        filter_name: &str,
        filter_kind: &str,
        settings: Value,
        enabled: bool,
    ) -> ObsWsResponse {
        if source_name.trim().is_empty() || filter_name.trim().is_empty() {
            return ObsWsResponse {
                ok: false,
                comment: "Missing source or filter name.".to_string(),
                ..ObsWsResponse::default()
            };
        }

        let cache_key = format!(
            "{}::{}",
            source_name.to_lowercase(),
            filter_name.to_lowercase()
        );
        if let Some(&last_enabled) = self.ensured_filters.lock().await.get(&cache_key) {
            let fast = self
                .send_request(
                    "SetSourceFilterSettings",
                    Some(json!({
                        "sourceName": source_name,
                        "filterName": filter_name,
                        "filterSettings": settings,
                        "overlay": true,
                    })),
                    2500,
                )
                .await;
            if fast.ok {
                if last_enabled != enabled {
                    let _ = self
                        .send_request(
                            "SetSourceFilterEnabled",
                            Some(json!({
                                "sourceName": source_name,
                                "filterName": filter_name,
                                "filterEnabled": enabled,
                            })),
                            2500,
                        )
                        .await;
                    self.ensured_filters.lock().await.insert(cache_key, enabled);
                }
                return fast;
            }
            self.ensured_filters.lock().await.remove(&cache_key);
        }

        let list_resp = self
            .send_request(
                "GetSourceFilterList",
                Some(json!({ "sourceName": source_name })),
                3000,
            )
            .await;
        let exists = list_resp
            .ok
            .then(|| list_resp.data.get("filters").and_then(Value::as_array))
            .flatten()
            .is_some_and(|arr| {
                arr.iter().any(|f| {
                    f.get("filterName")
                        .and_then(Value::as_str)
                        .is_some_and(|n| n.eq_ignore_ascii_case(filter_name))
                })
            });

        if !exists {
            let cr = self
                .send_request(
                    "CreateSourceFilter",
                    Some(json!({
                        "sourceName": source_name,
                        "filterName": filter_name,
                        "filterKind": filter_kind,
                        "filterSettings": settings,
                    })),
                    3500,
                )
                .await;
            if !cr.ok {
                return cr;
            }
        } else {
            let sr = self
                .send_request(
                    "SetSourceFilterSettings",
                    Some(json!({
                        "sourceName": source_name,
                        "filterName": filter_name,
                        "filterSettings": settings,
                        "overlay": true,
                    })),
                    3000,
                )
                .await;
            if !sr.ok {
                return sr;
            }
        }

        let en = self
            .send_request(
                "SetSourceFilterEnabled",
                Some(json!({
                    "sourceName": source_name,
                    "filterName": filter_name,
                    "filterEnabled": enabled,
                })),
                3000,
            )
            .await;
        if en.ok {
            self.ensured_filters.lock().await.insert(cache_key, enabled);
        }
        en
    }

    pub async fn get_source_dimensions(&self, source_name: &str) -> (i32, i32) {
        let target_lower = source_name.trim().to_ascii_lowercase();
        if target_lower.is_empty() {
            return (1920, 1200);
        }

        let mut queue: Vec<(String, bool)> = Vec::new();
        let prog = self
            .send_request("GetCurrentProgramScene", None, 2500)
            .await;
        if prog.ok {
            if let Some(name) = prog
                .data
                .get("currentProgramSceneName")
                .and_then(Value::as_str)
            {
                queue.push((name.to_string(), false));
            }
        }
        let prev = self
            .send_request("GetCurrentPreviewScene", None, 1500)
            .await;
        if prev.ok {
            if let Some(name) = prev
                .data
                .get("currentPreviewSceneName")
                .and_then(Value::as_str)
            {
                if !queue.iter().any(|(n, _)| n == name) {
                    queue.push((name.to_string(), false));
                }
            }
        }

        let mut visited: HashSet<String> = HashSet::new();
        let mut inspections = 0usize;
        while let Some((container, is_group)) = queue.pop() {
            if inspections >= 24 {
                break;
            }
            let key = format!("{is_group}:{container}");
            if !visited.insert(key) {
                continue;
            }
            inspections += 1;

            let resp = if is_group {
                self.send_request(
                    "GetGroupSceneItemList",
                    Some(json!({ "sceneName": container })),
                    2500,
                )
                .await
            } else {
                self.send_request(
                    "GetSceneItemList",
                    Some(json!({ "sceneName": container })),
                    2500,
                )
                .await
            };
            if !resp.ok {
                continue;
            }
            let Some(items) = resp.data.get("sceneItems").and_then(Value::as_array) else {
                continue;
            };
            for item in items {
                let item_name = item
                    .get("sourceName")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                if item_name.to_ascii_lowercase() == target_lower {
                    if let Some(tr) = item.get("sceneItemTransform") {
                        let sw = tr
                            .get("sourceWidth")
                            .and_then(Value::as_f64)
                            .map(|v| v.round() as i32)
                            .unwrap_or(0);
                        let sh = tr
                            .get("sourceHeight")
                            .and_then(Value::as_f64)
                            .map(|v| v.round() as i32)
                            .unwrap_or(0);
                        if sw >= 128 && sh >= 128 {
                            return (sw, sh);
                        }
                    }
                    if let Some(item_id) = item.get("sceneItemId").and_then(Value::as_i64) {
                        let tr_resp = self
                            .send_request(
                                "GetSceneItemTransform",
                                Some(json!({ "sceneName": container, "sceneItemId": item_id })),
                                2000,
                            )
                            .await;
                        if let Some(tr) = tr_resp.data.get("sceneItemTransform") {
                            let sw = tr
                                .get("sourceWidth")
                                .and_then(Value::as_f64)
                                .map(|v| v.round() as i32)
                                .unwrap_or(0);
                            let sh = tr
                                .get("sourceHeight")
                                .and_then(Value::as_f64)
                                .map(|v| v.round() as i32)
                                .unwrap_or(0);
                            if sw >= 128 && sh >= 128 {
                                return (sw, sh);
                            }
                        }
                    }
                }
                let child_is_group = item
                    .get("isGroup")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                let src_type = item
                    .get("sourceType")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                if child_is_group && !item_name.is_empty() {
                    queue.push((item_name.to_string(), true));
                } else if src_type == "OBS_SOURCE_TYPE_SCENE" && !item_name.is_empty() {
                    queue.push((item_name.to_string(), false));
                }
            }
        }
        (1920, 1200)
    }

    pub async fn get_virtual_cam_active(&self) -> Option<bool> {
        let resp = self.send_request("GetVirtualCamStatus", None, 2000).await;
        resp.ok
            .then(|| resp.data.get("outputActive").and_then(Value::as_bool))
            .flatten()
    }

    pub async fn toggle_virtual_cam(&self) -> Result<bool, String> {
        let resp = self.send_request("ToggleVirtualCam", None, 3000).await;
        if resp.ok {
            Ok(resp
                .data
                .get("outputActive")
                .and_then(Value::as_bool)
                .unwrap_or(false))
        } else {
            Err(if resp.comment.is_empty() {
                "OBS Virtual Camera toggle failed.".to_string()
            } else {
                resp.comment
            })
        }
    }

    pub async fn get_record_active(&self) -> Option<bool> {
        let resp = self.send_request("GetRecordStatus", None, 2000).await;
        resp.ok
            .then(|| resp.data.get("outputActive").and_then(Value::as_bool))
            .flatten()
    }

    pub async fn toggle_record(&self) -> Result<bool, String> {
        let resp = self.send_request("ToggleRecord", None, 3000).await;
        if resp.ok {
            Ok(resp
                .data
                .get("outputActive")
                .and_then(Value::as_bool)
                .unwrap_or(false))
        } else {
            Err(if resp.comment.is_empty() {
                "OBS Recording toggle failed.".to_string()
            } else {
                resp.comment
            })
        }
    }

    pub async fn get_scene_list(&self) -> Result<(String, Vec<String>), String> {
        let resp = self.send_request("GetSceneList", None, 3000).await;
        if !resp.ok {
            return Err(if resp.comment.is_empty() {
                "Could not fetch OBS scene list.".to_string()
            } else {
                resp.comment
            });
        }
        let current = resp
            .data
            .get("currentProgramSceneName")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        let mut scenes = Vec::new();
        if let Some(arr) = resp.data.get("scenes").and_then(Value::as_array) {
            for s in arr {
                if let Some(name) = s.get("sceneName").and_then(Value::as_str) {
                    scenes.push(name.to_string());
                }
            }
        }
        scenes.reverse(); // OBS returns bottom-to-top; show top-to-bottom like the UI
        Ok((current, scenes))
    }

    pub async fn set_current_program_scene(&self, scene_name: &str) -> Result<(), String> {
        let mut d = Map::new();
        d.insert(
            "sceneName".to_string(),
            Value::String(scene_name.to_string()),
        );
        let resp = self
            .send_request("SetCurrentProgramScene", Some(Value::Object(d)), 3000)
            .await;
        if resp.ok {
            Ok(())
        } else {
            Err(if resp.comment.is_empty() {
                format!("Could not switch to OBS scene '{scene_name}'.")
            } else {
                resp.comment
            })
        }
    }

    /// Creates a Windows Graphics Capture `window_capture` source (`method: 2`) in the given
    /// (or current active) scene targeting `window_title` (e.g. `ScrcpyCam-OBS`).
    pub async fn create_camera_window_capture_source(
        &self,
        source_name: &str,
        window_title: &str,
        scene_name: Option<&str>,
    ) -> Result<String, String> {
        let target_scene = match scene_name.map(str::trim).filter(|s| !s.is_empty()) {
            Some(s) => s.to_string(),
            None => self.get_scene_list().await?.0,
        };
        if target_scene.is_empty() {
            return Err("No active OBS scene found.".to_string());
        }
        let obs_win = format!("{window_title}:SDL_app:scrcpy.exe");
        let mut d = Map::new();
        d.insert("sceneName".to_string(), Value::String(target_scene));
        d.insert(
            "inputName".to_string(),
            Value::String(source_name.to_string()),
        );
        d.insert(
            "inputKind".to_string(),
            Value::String("window_capture".to_string()),
        );
        d.insert(
            "inputSettings".to_string(),
            json!({
                "window": obs_win,
                "method": 2,
                "cursor": false,
                "client_area": true,
            }),
        );
        d.insert("sceneItemEnabled".to_string(), Value::Bool(true));

        let resp = self
            .send_request("CreateInput", Some(Value::Object(d)), 4000)
            .await;
        if resp.ok {
            Ok(source_name.to_string())
        } else {
            Err(if resp.comment.is_empty() {
                "Failed to add camera Window Capture source to OBS scene.".to_string()
            } else {
                resp.comment
            })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn obs_auth_and_crop_math_match_spec() {
        let auth = compute_auth_string("supersecretpassword", "lM1G5G12345=", "challenge12345");
        assert!(!auth.is_empty());

        let c_sq = ObsCropMath::compute_centered_aspect_extra_crop(1920, 1200, 1.0);
        assert_eq!(c_sq.left, 360);
        assert_eq!(c_sq.right, 360);
        assert_eq!(c_sq.top, 0);
        assert_eq!(c_sq.bottom, 0);

        let zoomed = ObsCropMath::compute_crop(1920, 1200, 2.0, 0.0, 0.0, 0, 0, 0, 0);
        assert_eq!(zoomed.left + zoomed.right, 960);
        assert_eq!(zoomed.top + zoomed.bottom, 600);
    }

    #[test]
    fn conn_gen_guard_prevents_stale_reader_disconnect() {
        assert!(!should_clear_connected(2, 1));
        assert!(should_clear_connected(2, 2));
    }

    #[test]
    fn build_obs_ws_url_supports_ws_and_wss_and_defaults() {
        assert_eq!(build_obs_ws_url("", 0, false), "ws://127.0.0.1:4455");
        assert_eq!(
            build_obs_ws_url("192.168.1.50", 4460, true),
            "wss://192.168.1.50:4460"
        );
    }

    #[test]
    fn read_local_obs_ws_config_with_exe_finds_portable_config() {
        let base = std::env::temp_dir().join(format!(
            "scrcpy_studio_obs_portable_test_{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&base);
        let exe_dir = base.join("bin").join("64bit");
        let cfg_dir = base
            .join("config")
            .join("obs-studio")
            .join("plugin_config")
            .join("obs-websocket");
        std::fs::create_dir_all(&exe_dir).unwrap();
        std::fs::create_dir_all(&cfg_dir).unwrap();
        let exe_path = exe_dir.join("obs64.exe");
        std::fs::write(&exe_path, b"").unwrap();
        std::fs::write(
            cfg_dir.join("config.json"),
            r#"{"server_enabled":true,"auth_required":true,"server_port":4477,"server_password":"secret"}"#,
        )
        .unwrap();

        let cfg = read_local_obs_ws_config_with_exe(Some(&exe_path.to_string_lossy()));
        let _ = std::fs::remove_dir_all(&base);
        assert!(cfg.found);
        assert!(cfg.server_enabled);
        assert_eq!(cfg.server_port, 4477);
        assert_eq!(cfg.server_password, "secret");
    }
}
