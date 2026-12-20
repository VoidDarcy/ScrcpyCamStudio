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
}
