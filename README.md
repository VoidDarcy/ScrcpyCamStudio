# Scrcpy Cam Studio

A standalone, zero-install-overhead desktop studio app built with a shared **Rust core (`tokio`) + Tauri v2** frontend for turning any Android phone into a high-clarity **OBS Studio** camera or standalone photo viewfinder via **scrcpy**.

## Highlights

- **Material 3 Expressive Pure OLED UI**: Frameless OLED-black interface with centered Videos / Photos mode notch, smooth spring transitions, and responsive layouts across desktop window sizes.
- **Standalone Photos Mode (No OBS Required)**: Fullscreen WebCodecs camera viewfinder with grid overlay, mirror toggle, timer, torch control, aspect presets, and direct PNG snapshot capture.
- **Pro Color Grade & Isometric 3D Layer Stack**: Real-time WebGL2 GPU grading with 3-way color wheels, tone/exposure sliders, `.cube` 3D LUT import/export, OBS 3D LUT sync, split wipe compare, and an interactive isometric 3D layer stack with press-and-hold inspection.
- **Customizable Preview Canvas & App Icon Sync**: Keep the built-in vector mascot or upload your own `.svg` preview, pick a backdrop color, and optionally sync the preview directly as the Windows app, taskbar, and shortcut icon.
- **Lightweight Single-File App & 1-Click Installer (Zero `.NET` or Node.js Runtime Needed)**: Available as a 1-click Windows installer (`ScrcpyCamStudio-*-Setup.exe` with Start Menu & Desktop icon) or a single portable `.exe` (`ScrcpyCamStudio-*-Portable.exe`), powered by Windows' built-in Edge WebView2 runtime with zero idle CPU polling.
- **Zero-Setup `scrcpy` Provisioning**: Detects existing `scrcpy` / `adb` installations automatically, or downloads the official `Genymobile/scrcpy` release into `%LOCALAPPDATA%\ScrcpyCamStudio\tools\scrcpy` automatically on first run or when launching the camera (settings persist cleanly in `%LOCALAPPDATA%\ScrcpyCamStudio\data`, and recordings default to `Videos\ScrcpyCamStudio`).
- **Universal Any-Phone Camera Compatibility**: Auto-probes plugged-in phones via ADB/`scrcpy`, adapts unsupported aspect ratios (`9:16` Shorts, `16:10`, `1:1`, `4:5`, `21:9`) with centered 8px-aligned `--crop`, steps down unsupported resolutions (`4K` -> `1080p`), clamps FPS cleanly (e.g. `60` -> `30` on front cameras), falls back on missing camera IDs, and includes automatic safe-mode launch recovery.
- **Standalone Camera or Paired OBS Launch**: Start the camera directly with **Start Camera** or launch **Start Camera & OBS** with Z-order locked Windows docking and OBS WebSocket v5 live Zoom, Pan, Crop, and Color controls.
- **8-bit SDR Enforced & Crash-Safe Recording**: Locks H.264 (`profile=8`) / H.265 (`profile=1`) to 8-bit SDR, plus optional simultaneous MKV/MP4 capture and lossless FFmpeg YouTube `+faststart` optimization.
- **Drop-In Branding**: Swap `assets/mascot/default.svg` or `assets/app.ico` / `assets/app_icon_512.png` directly without touching UI code.

## Prerequisites

- **Windows 10 / 11 (64-bit)** with the built-in **Microsoft Edge WebView2 Runtime** (preinstalled on Windows 11 and modern Windows 10).
- **Android 12 or newer** on your phone (required by `scrcpy` camera mode / `--video-source=camera`).
- **USB Debugging enabled** on your phone (*Settings → Developer options → USB debugging*), connected via a data-capable USB cable (or ADB over Wi-Fi).
- **OBS Studio (optional, for OBS pairing)** with **OBS WebSocket v5** enabled (*Tools → WebSocket Server Settings → Enable WebSocket server*, default host `127.0.0.1` and port `4455`).

## Install Options, Storage & First-Run Security

- **`ScrcpyCamStudio-*-Setup.exe` (Recommended):** 1-click per-user installer that installs to `%LOCALAPPDATA%\Programs\Scrcpy Cam Studio`, adds Start Menu and Desktop shortcuts, and can be cleanly removed via **Windows Settings → Apps → Installed apps**.
- **`ScrcpyCamStudio-*-Portable.exe`:** Single standalone executable with zero extraction folders; delete the `.exe` whenever you want to remove it.
- **Shared Storage Paths:** Both builds store settings and assets under `%LOCALAPPDATA%\ScrcpyCamStudio\` (`data\config.json`, `data\presets.json`, `tools\scrcpy\`, `luts\`, `preview\`). Recordings default to `Videos\ScrcpyCamStudio` and captured photos to `Pictures\ScrcpyCamStudio`.
- **Automatic `scrcpy` Provisioning:** On first launch (when `scrcpy` is not already installed), the app makes an HTTPS request to the official `Genymobile/scrcpy` GitHub release endpoint, verifies the archive size and SHA-256 checksum (when published), and extracts it safely into `%LOCALAPPDATA%\ScrcpyCamStudio\tools\scrcpy`. If GitHub's unauthenticated API rate limit (60 req/hr) is hit, it automatically falls back to a direct HTTPS release redirect.
- **Windows SmartScreen Notice:** Because community builds are unsigned, Windows Defender SmartScreen may display *"Windows protected your PC"* on first run. After confirming you downloaded the binary from the official GitHub Releases page, click **More info → Run anyway**.

## Troubleshooting FAQ

- **`device unauthorized`:** Unlock your phone screen, disconnect/reconnect USB, and tap **Allow** on the *"Allow USB debugging?"* prompt (optionally check *Always allow from this computer*).
- **Camera busy or locked by another app:** Close the phone's Camera app, video call apps, or any previous `scrcpy` window so Android releases the camera sensor, then relaunch.
- **Unsupported camera resolution or FPS:** Use **Probe Phone** in Studio to read exact lens resolutions and FPS ranges; Studio automatically steps down unsupported sizes (e.g., `4K` → `1080p`), clamps FPS, applies 8px-aligned `--crop`, and falls back to safe mode if a lens rejects launch flags.
- **OBS WebSocket connection refused:** Confirm OBS Studio is running, **Enable WebSocket server** is checked in *Tools → WebSocket Server Settings*, the port matches (default `4455`), and localhost (`127.0.0.1`) is not blocked by a firewall.
- **Windows SmartScreen warning:** Unsigned `.exe` releases trigger SmartScreen until trusted locally. Click **More info → Run anyway** or build from source below.

## Building from Source

Requires the **Rust toolchain** (`1.80+`, `stable-x86_64-pc-windows-msvc` or GNU toolchain on Windows):

```powershell
$cargoHome = if ($env:CARGO_HOME) { $env:CARGO_HOME } else { Join-Path $env:USERPROFILE ".cargo" }
$env:CARGO_ENCODED_RUSTFLAGS = @(
  "--remap-path-prefix=$env:USERPROFILE=/home",
  "--remap-path-prefix=$cargoHome=/cargo",
  "--remap-path-prefix=$PWD=/workspace"
) -join [char]0x1f
cargo build --release
```

Run quality checks & unit tests:

```powershell
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test
```

## Disclaimer & Third-Party Notices

- **Unofficial Third-Party Tool**: Scrcpy Cam Studio is an independent companion GUI and is **not** affiliated with, endorsed by, or maintained by **Genymobile** (`scrcpy`) or the **OBS Project** (`OBS Studio`).
- **External Dependencies Not Bundled**: Neither `scrcpy`, `adb`, `OBS Studio`, nor `ffmpeg` are baked into the binary; the built-in downloader fetches official `Genymobile/scrcpy` releases on user request under their respective licenses.
- **Bundled Fonts**: `ui/assets/fonts/` includes **Inter**, **Bricolage Grotesque**, and **Instrument Serif**, redistributed under the **SIL Open Font License 1.1** — see [`ui/assets/fonts/OFL.txt`](ui/assets/fonts/OFL.txt).
- **Icons**: UI vector geometry follows **Google Material Symbols**, licensed under the **Apache License 2.0**.
