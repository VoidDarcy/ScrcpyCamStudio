#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use scrcpy_cam_studio::app_updater;
use scrcpy_cam_studio::command_builder::{self, build_scrcpy_command};
use scrcpy_cam_studio::models::{
    builtin_presets, CameraInfo, CameraSizeEntry, SizingMode, StudioSettings, TorchMode,
};
use scrcpy_cam_studio::obs_ws::{self, ObsCropMath};
use scrcpy_cam_studio::parsers;
use scrcpy_cam_studio::platform;
use scrcpy_cam_studio::scrcpy_downloader::{self, GitHubAsset, GitHubRelease};
use scrcpy_cam_studio::storage;
#[cfg(feature = "tauri-app")]
use scrcpy_cam_studio::tauri_app;
use std::io::Write as _;
use std::process::ExitCode;

fn append_crash_log(kind: &str, details: &str) {
    let dir = storage::data_dir();
    let _ = std::fs::create_dir_all(&dir);
    let path = dir.join("crash.log");
    let ts = chrono::Local::now().format("%Y-%m-%d %H:%M:%S%.3f");
    if let Ok(mut file) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)
    {
        let _ = writeln!(file, "[{ts}] [{kind}] {details}");
    }
}

fn install_panic_hook() {
    let prev_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let payload = if let Some(s) = info.payload().downcast_ref::<&str>() {
            (*s).to_string()
        } else if let Some(s) = info.payload().downcast_ref::<String>() {
            s.clone()
        } else {
            "non-string panic payload".to_string()
        };
        let loc = info
            .location()
            .map(|l| format!("{}:{}:{}", l.file(), l.line(), l.column()))
            .unwrap_or_else(|| "unknown location".to_string());
        let msg = format!("{payload} at {loc}");
        append_crash_log("PANIC", &msg);
        prev_hook(info);
    }));
}

#[cfg(all(windows, feature = "tauri-app"))]
fn show_fatal_error_dialog(title: &str, message: &str) {
    use windows::core::PCWSTR;
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::WindowsAndMessaging::{MessageBoxW, MB_ICONERROR, MB_OK};

    let title_w: Vec<u16> = title.encode_utf16().chain(std::iter::once(0)).collect();
    let msg_w: Vec<u16> = message.encode_utf16().chain(std::iter::once(0)).collect();
    unsafe {
        let _ = MessageBoxW(
            HWND::default(),
            PCWSTR::from_raw(msg_w.as_ptr()),
            PCWSTR::from_raw(title_w.as_ptr()),
            MB_OK | MB_ICONERROR,
        );
    }
}

fn main() -> ExitCode {
    install_panic_hook();

    let args: Vec<String> = std::env::args().collect();

    if let Some(flag) = args.get(1).map(String::as_str) {
        if flag == "--apply-portable-update" && args.len() >= 4 {
            let Ok(pid) = args[2].parse::<u32>() else {
                return ExitCode::FAILURE;
            };
            let target = std::path::Path::new(&args[3]);
            return match app_updater::run_apply_portable_update(pid, target) {
                Ok(()) => ExitCode::SUCCESS,
                Err(err) => {
                    eprintln!("Portable update error: {err}");
                    ExitCode::FAILURE
                }
            };
        }
        if flag == "--apply-setup-update" && args.len() >= 5 {
            let Ok(pid) = args[2].parse::<u32>() else {
                return ExitCode::FAILURE;
            };
            let setup_exe = std::path::Path::new(&args[3]);
            let target = std::path::Path::new(&args[4]);
            return match app_updater::run_apply_setup_update(pid, setup_exe, target) {
                Ok(()) => ExitCode::SUCCESS,
                Err(err) => {
                    eprintln!("Setup update error: {err}");
                    ExitCode::FAILURE
                }
            };
        }
    }

    if args.iter().any(|a| a == "--self-test") {
        return match run_self_test() {
            Ok(()) => {
                let msg = "PASS: All native Rust Studio & CLI self-tests passed.";
                let _ = std::fs::write(storage::data_dir().join("selftest_result.txt"), msg);
                println!("{msg}");
                ExitCode::SUCCESS
            }
            Err(err) => {
                let msg = format!("FAIL: {err}");
                let _ = std::fs::write(storage::data_dir().join("selftest_result.txt"), &msg);
                eprintln!("{msg}");
                ExitCode::FAILURE
            }
        };
    }

    if args.iter().any(|a| a == "--install-shortcuts") {
        return match platform::create_desktop_and_start_menu_shortcuts() {
            Ok(summary) => {
                println!("{summary}");
                ExitCode::SUCCESS
            }
            Err(err) => {
                eprintln!("{err}");
                ExitCode::FAILURE
            }
        };
    }

    let tour_dir = args
        .windows(2)
        .find(|w| w[0] == "--verify-tour")
        .map(|w| std::path::PathBuf::from(&w[1]));

    #[cfg(feature = "tauri-app")]
    {
        let is_tour_mode = tour_dir.is_some();
        match tauri_app::run(tour_dir) {
            Ok(()) => ExitCode::SUCCESS,
            Err(err) => {
                append_crash_log("FATAL_STARTUP", &err);
                eprintln!("Application error: {err}");
                #[cfg(windows)]
                if !is_tour_mode {
                    let log_path = storage::data_dir().join("crash.log");
                    show_fatal_error_dialog(
                        "Scrcpy Cam Studio — Startup Error",
                        &format!(
                            "Scrcpy Cam Studio failed to start:\n\n{err}\n\nCrash details were appended to:\n{}",
                            log_path.display()
                        ),
                    );
                }
                #[cfg(not(windows))]
                let _ = is_tour_mode;
                ExitCode::FAILURE
            }
        }
    }
    #[cfg(not(feature = "tauri-app"))]
    {
        let _ = tour_dir;
        eprintln!(
            "This binary was built without the 'tauri-app' GUI feature. Run with --self-test."
        );
        ExitCode::FAILURE
    }
}

fn check(cond: bool, msg: &str) -> Result<(), String> {
    if cond {
        Ok(())
    } else {
        Err(msg.to_string())
    }
}

fn run_self_test() -> Result<(), String> {
    let presets = builtin_presets();
    check(presets.len() >= 7, "Expected at least 7 built-in presets.")?;
    check(
        presets[0].id == "studio-default",
        "Expected studio-default preset first.",
    )?;

    let b1 = build_scrcpy_command(
        &presets[0].settings,
        r"C:\scrcpy\scrcpy.exe",
        r"C:\Rec",
        4,
        None,
        None,
    );
    check(
        b1.args.contains(&"--video-source=camera".to_string())
            && b1.args.contains(&"--camera-ar=16:10".to_string())
            && b1.args.contains(&"--no-audio".to_string()),
        "Default preset CLI generation failed.",
    )?;

    let devs = parsers::parse_adb_devices(
        "List of devices attached\nDEVICE123456 device model:Android_Phone transport_id:2\n",
    );
    check(
        devs.len() == 1 && devs[0].model == "Android Phone",
        "ADB device parser failed.",
    )?;

    let mut cams = parsers::parse_cameras(
        "--camera-id=0 (back, 4000x3000, fps=[30, 60])\n--camera-id=1 (front, 3264x2448, fps=[30])",
    );
    parsers::attach_camera_sizes(
        &mut cams,
        "--camera-id=0 (back)\n  - 1920x1080\n  High speed capture:\n  - 1920x1080 (fps=[120, 240])",
    );
    check(
        cams.len() == 2 && cams[0].standard_sizes.len() == 1 && cams[0].high_speed_sizes.len() == 1,
        "Camera size parser failed.",
    )?;

    let auth = obs_ws::compute_auth_string("supersecretpassword", "lM1G5G12345=", "challenge12345");
    check(!auth.is_empty(), "OBS WebSocket auth hash failed.")?;

    let c_sq = ObsCropMath::compute_centered_aspect_extra_crop(1920, 1200, 1.0);
    check(
        c_sq.left == 360 && c_sq.right == 360 && c_sq.top == 0 && c_sq.bottom == 0,
        "OBS square crop mismatch.",
    )?;

    let torch_cmd = build_scrcpy_command(
        &StudioSettings {
            camera_facing: "back".to_string(),
            camera_torch_mode: TorchMode::Always,
            ..StudioSettings::default()
        },
        "scrcpy.exe",
        ".",
        4,
        None,
        None,
    );
    check(
        torch_cmd.args.contains(&"--camera-torch".to_string()),
        "Expected --camera-torch when CameraTorchMode=Always.",
    )?;

    let portrait = build_scrcpy_command(
        &StudioSettings {
            camera_sizing_mode: SizingMode::Ar,
            camera_ar: "9:16".to_string(),
            capture_orientation: "0".to_string(),
            ..StudioSettings::default()
        },
        "scrcpy.exe",
        ".",
        4,
        None,
        None,
    );
    check(
        portrait
            .args
            .contains(&"--camera-size=1920x1080".to_string())
            && portrait.args.contains(&"--crop=608:1080:656:0".to_string()),
        "Portrait auto-crop verification failed.",
    )?;

    let probed_sample = vec![CameraInfo {
        id: "0".to_string(),
        facing: "back".to_string(),
        sensor_size: "1920x1080".to_string(),
        fps: vec![15, 30],
        standard_sizes: vec![CameraSizeEntry {
            size: "1920x1080".to_string(),
            width: 1920,
            height: 1080,
            fps: vec![],
            is_high_speed: false,
        }],
        high_speed_sizes: vec![],
    }];
    let adapted = build_scrcpy_command(
        &StudioSettings {
            camera_facing: "back".to_string(),
            camera_sizing_mode: SizingMode::Ar,
            camera_ar: "16:10".to_string(),
            camera_fps: 60,
            ..StudioSettings::default()
        },
        "scrcpy.exe",
        ".",
        4,
        None,
        Some(&probed_sample),
    );
    check(
        adapted
            .args
            .contains(&"--camera-size=1920x1080".to_string())
            && adapted.args.contains(&"--crop=1728:1080:96:0".to_string())
            && adapted.args.contains(&"--camera-fps=30".to_string()),
        "Hardware-aware phone adaptation verification failed.",
    )?;

    let rel = GitHubRelease {
        tag_name: "v4.1".to_string(),
        assets: vec![GitHubAsset {
            name: "scrcpy-win64-v4.1.zip".to_string(),
            browser_download_url: "https://example.com/scrcpy.zip".to_string(),
            size: 100,
            digest: None,
        }],
    };
    check(
        scrcpy_downloader::select_windows_asset(&rel).is_some(),
        "scrcpy asset selector failed.",
    )?;
    check(
        command_builder::build_obs_arguments(&StudioSettings::default()).is_empty(),
        "OBS default arguments helper check failed.",
    )?;

    Ok(())
}
