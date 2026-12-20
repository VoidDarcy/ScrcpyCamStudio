# Untethered Studio: Wireless ADB + Seamless Auto-Reconnect Roadmap

This blueprint breaks down the highest-impact complex feature for **Scrcpy Cam Studio**—going completely cable-free with Android 11+ wireless debugging, QR pairing, and automatic mid-stream recovery without dropping OBS sources or the live WebCodecs canvas.

## Architecture Overview

```mermaid
flowchart LR
    UI["Studio UI (Settings / Top Bar)"] -->|"invoke wireless_adb_*"| Tauri["Rust Core (tauri_app.rs)"]
    Tauri --> Wireless["src/wireless_adb.rs"]
    Wireless -->|"validated discrete args"| ADB["adb pair / connect / tcpip"]
    ADB -->|"event-driven host:track-devices"| Watcher["Device Watcher"]
    Watcher -->|"reconnect signal"| Supervisor["Reconnect Supervisor (Phase 4)"]
    Supervisor -->|"rebind same OBS title"| Scrcpy["ScrcpyManager / PhotoStreamManager"]
```

## Phased Execution Plan

### Phase 1 — ADB Pair, Connect & 1-Click USB → Wi-Fi Foundation `[DONE]`
- **Goal:** Let users untether an Android phone in one click over USB or manually via Android's 6-digit Wireless Debugging pairing code.
- **Files:** `src/wireless_adb.rs`, `src/lib.rs`, `src/tauri_app.rs`, `ui/index.html`, `ui/app.js`.
- **Deliverables:**
  - Strict input validation: `validate_host_port` (`IPv4:port` / `host:port`, ports `1..=65535`, zero whitespace or shell metacharacters) and `validate_pairing_code` (exactly 6 ASCII digits).
  - Private Wi-Fi IPv4 extraction from `adb shell ip route` (`parse_wifi_ipv4_from_ip_route`).
  - Discrete `.args()` calls with `.kill_on_drop(true)` and timeouts: `pair_device`, `connect_device`, `disconnect_device`, and `enable_usb_to_wifi` (switches to `tcpip 5555`, waits 700ms, connects `<ip>:5555`).
  - Settings UI card (**Wireless ADB — Untethered Studio Phase 1**) with `1-Click USB → Wi-Fi`, `IP:Port`, `6-digit Pair Code`, `Pair`, and `Connect` controls plus live status feedback.
- **Security Gate:** Zero shell concatenation, no hardcoded LAN IPs, no credentials persisted on disk.

### Phase 2 — Zero-Typing mDNS Auto-Discovery `[NEXT]`
- **Goal:** Automatically detect Android 11+ phones broadcasting Wireless Debugging on the local LAN so users never type an IP address or port.
- **Planned Files:** `src/wireless_adb.rs`, `Cargo.toml` (lightweight mDNS crate such as `mdns-sd`), `src/tauri_app.rs`.
- **Steps:**
  1. Browse `_adb-tls-pairing._tcp.local.` and `_adb-tls-connect._tcp.local.` only while Settings or the Pair dialog is open (zero idle background broadcasts/polling).
  2. Emit `studio://wifi-candidates` with service instance name, resolved IPv4, port, and pairing vs. ready state.
  3. Let the user click a discovered phone to prefill `#input-wifi-addr` and jump directly to the 6-digit code prompt.
- **Verification:** Confirm zero outbound/multicast traffic when Settings is closed, and confirm discovered endpoints pass `validate_host_port`.

### Phase 3 — Native SVG QR Code Pairing `[PLANNED]`
- **Goal:** Match Android Studio's scan-to-pair flow: user scans a crisp OLED QR code from *Developer options → Wireless debugging → Pair device with QR code*.
- **Planned Files:** `src/wireless_adb.rs`, `ui/index.html`, `ui/styles.css`, `ui/app.js`.
- **Steps:**
  1. Generate a cryptographically random service name (`SCS-<rand>`) and pairing password per session (`WIFI:T:ADB;S:<service>;P:<pass>;;`).
  2. Render the QR matrix directly to an inline vector `<svg>` (crisp at any DPI, zero external network calls, CSP-safe).
  3. Listen for the matching `_adb-tls-pairing._tcp.local.` announcement from Phase 2, automatically run `adb pair <ip>:<port> <pass>`, then wait for `_adb-tls-connect._tcp.local.` and run `adb connect`.
  4. Expire QR sessions after 120s and clear pairing tokens from memory immediately on success, cancel, or close.

### Phase 4 — Seamless Auto-Reconnect Supervisor `[PLANNED]`
- **Goal:** Survive brief USB bumps or Wi-Fi roaming without forcing manual relaunch, losing OBS window capture lock, or blanking the Photo viewfinder.
- **Planned Files:** `src/process_controller.rs`, `src/photo_stream.rs`, `src/tauri_app.rs`, `ui/app.js`.
- **Steps:**
  1. Track intended session state (`SessionIntent`: active video/photo mode, device serial, fallback LAN IP).
  2. On unexpected disconnect (non-user stop), enter exponential backoff (`1s → 2s → 4s → 8s`, max 5 retries) instead of tearing down UI mode.
  3. Re-establish `adb connect` (if wireless), restart `scrcpy` with the **exact locked OBS window title** (so OBS keeps capturing seamlessly) or restart `photo_stream_mgr` WebSocket.
  4. Surface a subtle amber `"Reconnecting..."` pill in the top bar with a `Cancel` button; preserve last frame in Photo Mode until the first new IDR keyframe arrives.

### Phase 5 — Adaptive Wi-Fi Bitrate & Latency Telemetry `[PLANNED]`
- **Goal:** Keep wireless streams rock-solid on congested 2.4/5 GHz routers.
- **Planned Files:** `src/photo_stream.rs`, `src/command_builder.rs`, `ui/app.js`.
- **Steps:**
  1. Track packet inter-arrival jitter and decoder queue depth in `photo_stream.rs` / WebCodecs decoder.
  2. Recommend or step down bitrate (`24 → 16 → 12 → 8 Mbps`) and buffer (`0 → 33ms`) when sustained jitter spikes over 2 seconds, with a manual lock toggle.
  3. Surface live FPS, bitrate, link type (`USB` / `Wi-Fi`), and phone battery/temperature in the compact top-bar telemetry pill.
