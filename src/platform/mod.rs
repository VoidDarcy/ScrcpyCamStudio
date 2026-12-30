#[cfg(windows)]
pub mod windows;

#[derive(Debug, Clone)]
pub struct DetectedWindowInfo {
    pub handle: isize,
    pub title: String,
    pub class_name: String,
    pub is_visible: bool,
}

impl DetectedWindowInfo {
    pub fn obs_display_target(&self) -> String {
        let title = if self.title.is_empty() {
            "(untitled)"
        } else {
            &self.title
        };
        format!("[scrcpy.exe]: {title}")
    }
}

#[derive(Debug, Clone, Copy, Default)]
pub struct DockedGeometry {
    pub native_client_aspect: f64,
    pub frame_overhead_w: i32,
    pub frame_overhead_h: i32,
}

#[cfg(windows)]
pub use windows::{
    align_docked_camera, apply_oled_black_titlebar, capture_native_geometry, capture_window_png,
    clear_host_dock_lock, client_rect_to_screen_rect, compute_aspect_preserving_rect,
    compute_stage_screen_rect, configure_no_window, configure_process_spawn,
    configure_std_no_window, create_desktop_and_start_menu_shortcuts, embed_camera_window,
    ensure_obs_capturable_style, find_camera_window_for_pid, focus_camera_window,
    install_host_dock_hook, is_host_minimized, is_window_valid, is_windows_autostart_enabled,
    launch_or_focus_obs, minimize_camera_window, post_wm_close, reveal_in_explorer,
    send_graceful_ctrl_break, send_window_to_background_no_activate, set_windows_autostart_enabled,
    tuck_camera_behind, undock_camera_window, update_existing_shortcuts_icon,
    update_host_dock_lock, OwnedJobObject, WindowFrameGrabber,
};

#[cfg(not(windows))]
pub fn is_windows_autostart_enabled() -> bool {
    false
}

#[cfg(not(windows))]
pub fn set_windows_autostart_enabled(_enabled: bool) -> Result<(), String> {
    Err("Launch at Windows startup is only supported on Windows.".to_string())
}

#[cfg(not(windows))]
pub fn configure_no_window(_cmd: &mut tokio::process::Command) {}

#[cfg(not(windows))]
pub fn configure_process_spawn(_cmd: &mut tokio::process::Command, _hide_window: bool) {}

#[cfg(not(windows))]
pub fn send_graceful_ctrl_break(pid: u32) -> bool {
    if pid == 0 {
        return false;
    }
    std::process::Command::new("kill")
        .args(["-INT", &pid.to_string()])
        .status()
        .is_ok_and(|s| s.success())
}

#[cfg(not(windows))]
pub fn reveal_in_explorer(path: &std::path::Path) -> Result<(), String> {
    let dir = if path.is_dir() {
        path
    } else {
        path.parent().unwrap_or(path)
    };
    std::process::Command::new("xdg-open")
        .arg(dir)
        .spawn()
        .map(|_| ())
        .map_err(|e| e.to_string())
}

#[cfg(not(windows))]
pub fn configure_std_no_window(_cmd: &mut std::process::Command) {}

#[cfg(not(windows))]
#[derive(Debug, Default)]
pub struct OwnedJobObject;

#[cfg(not(windows))]
impl OwnedJobObject {
    pub fn new() -> Result<Self, crate::error::AppError> {
        Ok(Self)
    }

    pub fn assign_pid(&self, _pid: u32) -> Result<(), crate::error::AppError> {
        Ok(())
    }
}

#[cfg(not(windows))]
pub fn find_camera_window_for_pid(_pid: u32) -> Option<DetectedWindowInfo> {
    None
}

#[cfg(not(windows))]
pub fn ensure_obs_capturable_style(_hwnd: isize) {}

#[cfg(not(windows))]
pub fn is_window_valid(_hwnd: isize) -> bool {
    false
}

#[cfg(not(windows))]
pub fn is_host_minimized(_hwnd: isize) -> bool {
    false
}

#[cfg(not(windows))]
pub fn compute_stage_screen_rect(_host_hwnd: isize) -> (i32, i32, i32, i32) {
    (48, 220, 440, 290)
}

#[cfg(not(windows))]
pub fn client_rect_to_screen_rect(
    _host_hwnd: isize,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
) -> (i32, i32, i32, i32) {
    (x, y, w.max(120), h.max(90))
}

#[cfg(not(windows))]
pub fn capture_native_geometry(
    _hwnd: isize,
    fallback_size: &str,
    capture_orientation: &str,
) -> DockedGeometry {
    let mut aspect = 16.0 / 9.0;
    if let Some((w, h)) = parse_wh(fallback_size) {
        let rotated = capture_orientation.ends_with("90") || capture_orientation.ends_with("270");
        let (sw, sh) = if rotated { (h, w) } else { (w, h) };
        aspect = f64::from(sw) / f64::from(sh);
    }
    DockedGeometry {
        native_client_aspect: aspect,
        frame_overhead_w: 0,
        frame_overhead_h: 0,
    }
}

#[cfg(not(windows))]
pub fn embed_camera_window(
    _cam_hwnd: isize,
    _host_hwnd: isize,
    _screen_x: i32,
    _screen_y: i32,
    _width: i32,
    _height: i32,
    _geom: DockedGeometry,
) -> Option<isize> {
    None
}

#[cfg(not(windows))]
#[allow(clippy::too_many_arguments)]
pub fn align_docked_camera(
    _cam_hwnd: isize,
    _host_hwnd: isize,
    _screen_x: i32,
    _screen_y: i32,
    _width: i32,
    _height: i32,
    _geom: DockedGeometry,
    _show_on_top_of_host: bool,
    _host_minimized: bool,
) {
}

#[cfg(not(windows))]
pub fn undock_camera_window(_cam_hwnd: isize, _original_style: isize) {}

#[cfg(not(windows))]
pub fn tuck_camera_behind(_cam_hwnd: isize) {}

#[cfg(not(windows))]
pub fn minimize_camera_window(_cam_hwnd: isize) {}

#[cfg(not(windows))]
pub fn focus_camera_window(_cam_hwnd: isize) {}

#[cfg(not(windows))]
pub fn post_wm_close(_cam_hwnd: isize) -> bool {
    false
}

#[cfg(not(windows))]
pub fn launch_or_focus_obs(obs_path: &str, obs_args: &[String]) -> Result<String, String> {
    let _ = (obs_path, obs_args);
    Err("OBS auto-launch helper is not configured on this OS yet.".to_string())
}

#[cfg(not(windows))]
pub fn create_desktop_and_start_menu_shortcuts() -> Result<String, String> {
    Err("Windows shortcuts are only available on Windows.".to_string())
}

#[cfg(not(windows))]
pub fn update_existing_shortcuts_icon(
    _ico_path: Option<&std::path::Path>,
) -> Result<usize, String> {
    Ok(0)
}

#[cfg(not(windows))]
pub fn capture_window_png(
    _cam_hwnd: isize,
    _out_path: &std::path::Path,
) -> Result<(u32, u32), String> {
    Err("Photo window capture is only supported on Windows.".to_string())
}

#[cfg(not(windows))]
pub fn install_host_dock_hook(_host_hwnd: isize) {}

#[cfg(not(windows))]
pub fn update_host_dock_lock(
    _cam_hwnd: isize,
    _geom: DockedGeometry,
    _stage_rect: Option<(i32, i32, i32, i32)>,
    _show: bool,
) {
}

#[cfg(not(windows))]
pub fn clear_host_dock_lock() {}

#[cfg(not(windows))]
pub fn apply_oled_black_titlebar(_host_hwnd: isize) {}

#[cfg(not(windows))]
pub fn send_window_to_background_no_activate(_host_hwnd: isize) {}

#[cfg(not(windows))]
#[derive(Debug, Default)]
pub struct WindowFrameGrabber;

#[cfg(not(windows))]
impl WindowFrameGrabber {
    pub fn new() -> Self {
        Self
    }

    pub fn grab_rgba_scaled(
        &mut self,
        _cam_hwnd: isize,
        _max_width: u32,
    ) -> Option<(u32, u32, Vec<u8>)> {
        None
    }

    pub fn grab_rgba_mirror_packet(&mut self, _cam_hwnd: isize, _max_edge: u32) -> Option<Vec<u8>> {
        None
    }
}

pub fn parse_wh(size: &str) -> Option<(i32, i32)> {
    let trimmed = size.trim();
    let (w, h) = trimmed
        .split_once('x')
        .or_else(|| trimmed.split_once('X'))?;
    let pw = w.trim().parse::<i32>().ok()?;
    let ph = h.trim().parse::<i32>().ok()?;
    if pw > 0 && ph > 0 {
        Some((pw, ph))
    } else {
        None
    }
}
