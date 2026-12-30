use crate::process_controller;
use std::path::Path;
use std::time::Duration;

/// Validates a strict `host:port` (IPv4 or hostname) for `adb pair` / `adb connect` / `adb disconnect`.
pub fn validate_host_port(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("Enter the phone's IP:port (e.g. 192.168.1.42:5555).".to_string());
    }
    if trimmed.chars().any(|c| {
        c.is_whitespace()
            || c == '\0'
            || matches!(
                c,
                ';' | '&' | '|' | '`' | '$' | '(' | ')' | '<' | '>' | '\'' | '"' | '\\' | '/'
            )
    }) {
        return Err("Invalid characters in IP:port address.".to_string());
    }
    let Some((host, port_str)) = trimmed.rsplit_once(':') else {
        return Err("Address must include a port (e.g. 192.168.1.42:5555).".to_string());
    };
    if host.is_empty()
        || !host
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-')
    {
        return Err("Invalid hostname or IPv4 address.".to_string());
    }
    let port: u16 = port_str
        .parse()
        .map_err(|_| "Port must be a number between 1 and 65535.".to_string())?;
    if port == 0 {
        return Err("Port must be between 1 and 65535.".to_string());
    }
    Ok(format!("{host}:{port}"))
}

/// Validates Android 11+ wireless debugging's 6-digit pairing code.
pub fn validate_pairing_code(raw: &str) -> Result<String, String> {
    let digits: String = raw
        .trim()
        .chars()
        .filter(|c| !c.is_ascii_whitespace() && *c != '-')
        .collect();
    if digits.len() != 6 || !digits.chars().all(|c| c.is_ascii_digit()) {
        return Err("Pairing code must be exactly 6 digits.".to_string());
    }
    Ok(digits)
}

fn is_valid_ipv4(s: &str) -> bool {
    let parts: Vec<&str> = s.split('.').collect();
    if parts.len() != 4 {
        return false;
    }
    parts.iter().all(|p| p.parse::<u8>().is_ok()) && s != "0.0.0.0" && !s.starts_with("127.")
}

/// Extracts the phone's Wi-Fi IPv4 address following `src ` in `adb shell ip route`.
pub fn parse_wifi_ipv4_from_ip_route(output: &str) -> Option<String> {
    let mut fallback: Option<String> = None;
    for line in output.lines() {
        let tokens: Vec<&str> = line.split_whitespace().collect();
        let Some(src_pos) = tokens.iter().position(|&t| t == "src") else {
            continue;
        };
        let Some(&ip) = tokens.get(src_pos + 1) else {
            continue;
        };
        if !is_valid_ipv4(ip) {
            continue;
        }
        if line.contains("wlan") || line.contains("wifi") || line.contains("swlan") {
            return Some(ip.to_string());
        }
        if fallback.is_none() {
            fallback = Some(ip.to_string());
        }
    }
    fallback
}

fn ensure_adb_exists(adb_path: &str) -> Result<(), String> {
    if adb_path.trim().is_empty() || !Path::new(adb_path).is_file() {
        return Err("ADB binary not found. Install or download scrcpy first.".to_string());
    }
    Ok(())
}

pub async fn pair_device(adb_path: &str, host_port: &str, code: &str) -> Result<String, String> {
    ensure_adb_exists(adb_path)?;
    let addr = validate_host_port(host_port)?;
    let pin = validate_pairing_code(code)?;
    let out = process_controller::run_tool_async(adb_path, &["pair", &addr, &pin], 15_000).await;
    let combined = format!("{}\n{}", out.stdout.trim(), out.stderr.trim())
        .trim()
        .to_string();
    if out.exit_code == 0
        && combined
            .to_ascii_lowercase()
            .contains("successfully paired")
    {
        Ok(format!(
            "Paired with {addr}. Now enter the main IP:port and click Connect."
        ))
    } else {
        Err(if combined.is_empty() {
            format!("adb pair failed (exit code {}).", out.exit_code)
        } else {
            combined
        })
    }
}

/// Pairs an Android 11+ device via a QR-generated alphanumeric password (never logged or returned).
pub async fn pair_device_qr(
    adb_path: &str,
    host_port: &str,
    password: &str,
) -> Result<String, String> {
    ensure_adb_exists(adb_path)?;
    let addr = validate_host_port(host_port)?;
    let clean = password.trim();
    if clean.len() < 6
        || clean.len() > 64
        || !clean
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    {
        return Err("Invalid QR pairing password format.".to_string());
    }
    let out = process_controller::run_tool_async(adb_path, &["pair", &addr, clean], 15_000).await;
    let combined = format!("{}\n{}", out.stdout.trim(), out.stderr.trim())
        .trim()
        .replace(clean, "[redacted]");
    if out.exit_code == 0
        && combined
            .to_ascii_lowercase()
            .contains("successfully paired")
    {
        Ok(format!("Paired with {addr}."))
    } else {
        Err(if combined.is_empty() {
            format!("adb QR pair failed (exit code {}).", out.exit_code)
        } else {
            combined
        })
    }
}

pub async fn connect_device(adb_path: &str, host_port: &str) -> Result<String, String> {
    ensure_adb_exists(adb_path)?;
    let addr = validate_host_port(host_port)?;
    let out = process_controller::run_tool_async(adb_path, &["connect", &addr], 12_000).await;
    let combined = format!("{}\n{}", out.stdout.trim(), out.stderr.trim())
        .trim()
        .to_string();
    let lower = combined.to_ascii_lowercase();
    if out.exit_code == 0 && (lower.contains("connected to") || lower.contains("already connected"))
    {
        Ok(format!("Connected wirelessly to {addr}!"))
    } else {
        Err(if combined.is_empty() {
            format!("adb connect failed (exit code {}).", out.exit_code)
        } else {
            combined
        })
    }
}

pub async fn disconnect_device(adb_path: &str, host_port: &str) -> Result<String, String> {
    ensure_adb_exists(adb_path)?;
    let addr = validate_host_port(host_port)?;
    let out = process_controller::run_tool_async(adb_path, &["disconnect", &addr], 8_000).await;
    if out.exit_code == 0 {
        Ok(format!("Disconnected {addr}."))
    } else {
        let msg = out.stderr.trim();
        Err(if msg.is_empty() {
            format!("adb disconnect failed (exit code {}).", out.exit_code)
        } else {
            msg.to_string()
        })
    }
}

pub async fn enable_usb_to_wifi(adb_path: &str, serial: &str) -> Result<String, String> {
    ensure_adb_exists(adb_path)?;
    let clean_serial = serial.trim();
    if clean_serial.is_empty() {
        return Err("Connect a phone over USB first before enabling Wi-Fi mode.".to_string());
    }
    if clean_serial.contains(':') || clean_serial.contains("._adb-tls") {
        return Ok(format!("Already connected over Wi-Fi ({clean_serial})."));
    }

    let route_out = process_controller::run_tool_async(
        adb_path,
        &["-s", clean_serial, "shell", "ip", "route"],
        6_000,
    )
    .await;
    let ip = parse_wifi_ipv4_from_ip_route(&route_out.stdout).ok_or_else(|| {
        "Could not detect your phone's Wi-Fi IP. Confirm the phone is connected to the same Wi-Fi network as this PC."
            .to_string()
    })?;

    let tcpip_out =
        process_controller::run_tool_async(adb_path, &["-s", clean_serial, "tcpip", "5555"], 8_000)
            .await;
    if tcpip_out.exit_code != 0 {
        let msg = format!("{}\n{}", tcpip_out.stdout.trim(), tcpip_out.stderr.trim())
            .trim()
            .to_string();
        return Err(if msg.is_empty() {
            "Failed to switch phone ADB daemon to TCP/IP port 5555.".to_string()
        } else {
            msg
        });
    }

    tokio::time::sleep(Duration::from_millis(700)).await;
    let endpoint = format!("{ip}:5555");
    connect_device(adb_path, &endpoint).await.map(|_| {
        format!("Wireless ADB ready at {endpoint} — you can safely unplug the USB cable now!")
    })
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize, PartialEq, Eq)]
pub struct WifiCandidate {
    pub instance_name: String,
    pub host_port: String,
    pub kind: String, // "pairing" | "connect"
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct QrPairingSession {
    pub service_name: String,
    pub password: String,
    pub payload: String,
    pub svg: String,
    pub expires_in_sec: u64,
}

impl QrPairingSession {
    pub fn generate() -> Result<Self, String> {
        let mut raw = [0u8; 16];
        getrandom::getrandom(&mut raw)
            .map_err(|e| format!("CSPRNG failed while generating QR pairing credentials: {e}"))?;
        let mut svc_hex = String::with_capacity(12);
        for b in &raw[..6] {
            svc_hex.push_str(&format!("{b:02X}"));
        }
        let mut pass_hex = String::with_capacity(20);
        for b in &raw[6..16] {
            pass_hex.push_str(&format!("{b:02x}"));
        }
        let service_name = format!("SCS-{svc_hex}");
        let password = pass_hex;
        let payload = format!("WIFI:T:ADB;S:{service_name};P:{password};;");
        let svg = render_qr_svg(&payload)?;
        Ok(Self {
            service_name,
            password,
            payload,
            svg,
            expires_in_sec: 120,
        })
    }

    pub fn zeroize(&mut self) {
        self.password.clear();
        self.payload.clear();
        self.svg.clear();
    }
}

pub fn render_qr_svg(payload: &str) -> Result<String, String> {
    use qrcode::render::svg;
    use qrcode::QrCode;
    let code = QrCode::new(payload.as_bytes()).map_err(|e| format!("QR encode failed: {e}"))?;
    Ok(code
        .render::<svg::Color<'_>>()
        .min_dimensions(220, 220)
        .dark_color(svg::Color("#000000"))
        .light_color(svg::Color("#ffffff"))
        .build())
}

/// Exponential backoff sequence for Phase 4 Auto-Reconnect Supervisor:
/// `1s -> 2s -> 4s -> 8s -> 8s` (max 5 attempts).
pub fn next_reconnect_delay_ms(attempt_zero_based: u32) -> Option<u64> {
    match attempt_zero_based {
        0 => Some(1_000),
        1 => Some(2_000),
        2 => Some(4_000),
        3 | 4 => Some(8_000),
        _ => None,
    }
}

/// Phase 5 advisory/adaptive Wi-Fi bitrate ladder: `24 -> 16 -> 12 -> 8 Mbps`.
pub fn step_down_bitrate_mbps(current_mbps: i32) -> Option<i32> {
    if current_mbps > 24 {
        Some(24)
    } else if current_mbps > 16 {
        Some(16)
    } else if current_mbps > 12 {
        Some(12)
    } else if current_mbps > 8 {
        Some(8)
    } else {
        None
    }
}

fn shutdown_mdns_daemon(daemon: mdns_sd::ServiceDaemon) {
    for _ in 0..3 {
        match daemon.shutdown() {
            Ok(_) => return,
            Err(mdns_sd::Error::Again) => {
                std::thread::sleep(Duration::from_millis(10));
            }
            Err(_) => return,
        }
    }
}

pub struct MdnsBrowserHandle {
    stop: std::sync::Arc<std::sync::atomic::AtomicBool>,
    daemon: Option<mdns_sd::ServiceDaemon>,
}

impl MdnsBrowserHandle {
    pub fn stop(&mut self) {
        self.stop.store(true, std::sync::atomic::Ordering::SeqCst);
        if let Some(d) = self.daemon.take() {
            shutdown_mdns_daemon(d);
        }
    }
}

impl Drop for MdnsBrowserHandle {
    fn drop(&mut self) {
        self.stop();
    }
}

/// Starts browsing `_adb-tls-pairing._tcp.local.` and `_adb-tls-connect._tcp.local.`
/// only while the caller holds the returned handle (e.g. Settings/Pair dialog open).
pub fn start_mdns_browser<F>(on_candidate: F) -> Result<MdnsBrowserHandle, String>
where
    F: Fn(WifiCandidate) + Send + Sync + 'static,
{
    let daemon =
        mdns_sd::ServiceDaemon::new().map_err(|e| format!("Failed to start mDNS browser: {e}"))?;
    let pair_rx = match daemon.browse("_adb-tls-pairing._tcp.local.") {
        Ok(rx) => rx,
        Err(e) => {
            shutdown_mdns_daemon(daemon);
            return Err(format!("mDNS pairing browse failed: {e}"));
        }
    };
    let conn_rx = match daemon.browse("_adb-tls-connect._tcp.local.") {
        Ok(rx) => rx,
        Err(e) => {
            shutdown_mdns_daemon(daemon);
            return Err(format!("mDNS connect browse failed: {e}"));
        }
    };
    let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let cb = std::sync::Arc::new(on_candidate);

    for (kind, rx) in [("pairing", pair_rx), ("connect", conn_rx)] {
        let stop_flag = std::sync::Arc::clone(&stop);
        let cb_ref = std::sync::Arc::clone(&cb);
        let kind_str = kind.to_string();
        if let Err(e) = std::thread::Builder::new()
            .name(format!("scs-mdns-{kind}"))
            .spawn(move || {
                while !stop_flag.load(std::sync::atomic::Ordering::SeqCst) {
                    match rx.recv_timeout(Duration::from_millis(350)) {
                        Ok(mdns_sd::ServiceEvent::ServiceResolved(info)) => {
                            let port = info.get_port();
                            let ip = info
                                .get_addresses_v4()
                                .into_iter()
                                .find(|a| !a.is_loopback())
                                .map(|a| a.to_string());
                            if let Some(ip_str) = ip {
                                let raw = format!("{ip_str}:{port}");
                                if let Ok(valid) = validate_host_port(&raw) {
                                    cb_ref(WifiCandidate {
                                        instance_name: info.get_fullname().to_string(),
                                        host_port: valid,
                                        kind: kind_str.clone(),
                                    });
                                }
                            }
                        }
                        Ok(_) => {}
                        Err(err) if err.to_string().to_ascii_lowercase().contains("timed out") => {}
                        Err(_) => break,
                    }
                }
            })
        {
            stop.store(true, std::sync::atomic::Ordering::SeqCst);
            shutdown_mdns_daemon(daemon);
            return Err(format!("Failed spawning mDNS thread: {e}"));
        }
    }

    Ok(MdnsBrowserHandle {
        stop,
        daemon: Some(daemon),
    })
}

/// Extracts the exact host/IP portion from a `host:port` (or `[ipv6]:port`) string.
pub fn extract_host_from_host_port(host_port: &str) -> Option<&str> {
    let trimmed = host_port.trim();
    if trimmed.is_empty() {
        return None;
    }
    if let Some(rest) = trimmed.strip_prefix('[') {
        let (host, after) = rest.split_once(']')?;
        if host.is_empty() || (!after.is_empty() && !after.starts_with(':')) {
            return None;
        }
        return Some(host);
    }
    let (host, port) = trimmed.rsplit_once(':')?;
    if host.is_empty() || port.is_empty() || host.contains(':') {
        return None;
    }
    Some(host)
}

/// Compares a candidate `host:port` against an expected host/IP using exact host equality
/// (preventing prefix false positives such as `192.168.1.1` matching `192.168.1.10:5555`).
pub fn host_port_matches_host(candidate_host_port: &str, expected_host: &str) -> bool {
    let expected = expected_host
        .trim()
        .trim_start_matches('[')
        .trim_end_matches(']');
    if expected.is_empty() {
        return false;
    }
    extract_host_from_host_port(candidate_host_port)
        .map(|h| h.eq_ignore_ascii_case(expected))
        .unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validate_host_port_accepts_valid_and_rejects_injection() {
        assert_eq!(
            validate_host_port(" 192.168.1.42:5555 ").unwrap(),
            "192.168.1.42:5555"
        );
        assert_eq!(
            validate_host_port("phone.local:37123").unwrap(),
            "phone.local:37123"
        );
        assert!(validate_host_port("192.168.1.42").is_err());
        assert!(validate_host_port("192.168.1.42:0").is_err());
        assert!(validate_host_port("192.168.1.42:99999").is_err());
        assert!(validate_host_port("192.168.1.42:5555;id").is_err());
        assert!(validate_host_port("192.168.1.42:5555 && calc").is_err());
    }

    #[test]
    fn validate_pairing_code_requires_six_digits() {
        assert_eq!(validate_pairing_code("123 456").unwrap(), "123456");
        assert_eq!(validate_pairing_code("654-321").unwrap(), "654321");
        assert!(validate_pairing_code("12345").is_err());
        assert!(validate_pairing_code("1234567").is_err());
        assert!(validate_pairing_code("12ab56").is_err());
    }

    #[test]
    fn parse_wifi_ipv4_prefers_wlan_and_skips_loopback() {
        let sample = "\
127.0.0.0/8 dev lo proto kernel scope link src 127.0.0.1
10.20.0.0/16 dev rmnet_data0 proto kernel scope link src 10.20.3.4
192.168.1.0/24 dev wlan0 proto kernel scope link src 192.168.1.77
";
        assert_eq!(
            parse_wifi_ipv4_from_ip_route(sample).as_deref(),
            Some("192.168.1.77")
        );
        assert!(parse_wifi_ipv4_from_ip_route("127.0.0.0/8 dev lo src 127.0.0.1").is_none());
    }

    #[test]
    fn qr_pairing_session_generates_valid_adb_payload_svg_and_zeroizes() {
        let mut s = QrPairingSession::generate().unwrap();
        assert!(s.service_name.starts_with("SCS-"));
        assert!(s.payload.starts_with("WIFI:T:ADB;S:SCS-"));
        assert!(s.payload.ends_with(";;"));
        assert!(s.svg.contains("<svg") && s.svg.contains("</svg>"));
        assert_eq!(s.expires_in_sec, 120);
        s.zeroize();
        assert!(s.password.is_empty());
        assert!(s.payload.is_empty());
        assert!(s.svg.is_empty());
    }

    #[test]
    fn reconnect_backoff_and_bitrate_ladder_match_spec() {
        assert_eq!(next_reconnect_delay_ms(0), Some(1_000));
        assert_eq!(next_reconnect_delay_ms(1), Some(2_000));
        assert_eq!(next_reconnect_delay_ms(2), Some(4_000));
        assert_eq!(next_reconnect_delay_ms(3), Some(8_000));
        assert_eq!(next_reconnect_delay_ms(4), Some(8_000));
        assert_eq!(next_reconnect_delay_ms(5), None);

        assert_eq!(step_down_bitrate_mbps(32), Some(24));
        assert_eq!(step_down_bitrate_mbps(24), Some(16));
        assert_eq!(step_down_bitrate_mbps(16), Some(12));
        assert_eq!(step_down_bitrate_mbps(12), Some(8));
        assert_eq!(step_down_bitrate_mbps(8), None);
    }

    #[test]
    fn host_port_matches_host_prevents_ip_prefix_false_positives() {
        assert_eq!(
            extract_host_from_host_port("192.168.1.1:5555"),
            Some("192.168.1.1")
        );
        assert_eq!(
            extract_host_from_host_port("[fe80::1]:5555"),
            Some("fe80::1")
        );
        assert_eq!(extract_host_from_host_port("192.168.1.1"), None);

        assert!(host_port_matches_host("192.168.1.1:5555", "192.168.1.1"));
        assert!(!host_port_matches_host("192.168.1.10:5555", "192.168.1.1"));
        assert!(!host_port_matches_host("192.168.1.100:5555", "192.168.1.1"));
        assert!(host_port_matches_host("[fe80::1]:42311", "fe80::1"));
        assert!(!host_port_matches_host("[fe80::10]:42311", "fe80::1"));
        assert!(host_port_matches_host("Phone.Local:5555", "phone.local"));
        assert!(!host_port_matches_host("192.168.1.1:5555", ""));
    }
}
