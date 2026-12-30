use crate::command_builder;
use crate::error::{AppError, AppResult};
use crate::platform::{parse_wh, DetectedWindowInfo, DockedGeometry};
use std::ffi::OsString;
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::path::Path;
use std::process::Command;
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
use std::sync::Mutex;
use windows::Win32::Foundation::{
    CloseHandle, BOOL, HANDLE, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM,
};
use windows::Win32::Graphics::Dwm::{
    DwmSetWindowAttribute, DWMWA_BORDER_COLOR, DWMWA_CAPTION_COLOR, DWMWA_USE_IMMERSIVE_DARK_MODE,
    DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND,
};
use windows::Win32::Graphics::Gdi::{
    BitBlt, ClientToScreen, CreateCompatibleBitmap, CreateCompatibleDC, DeleteDC, DeleteObject,
    GetDC, GetDIBits, ReleaseDC, SelectObject, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, CAPTUREBLT,
    DIB_RGB_COLORS, HBITMAP, HDC, HGDIOBJ, SRCCOPY,
};
use windows::Win32::Storage::Xps::{PrintWindow, PRINT_WINDOW_FLAGS};
use windows::Win32::System::Console::{
    AttachConsole, FreeConsole, GenerateConsoleCtrlEvent, SetConsoleCtrlHandler, CTRL_BREAK_EVENT,
};
use windows::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, JobObjectExtendedLimitInformation,
    SetInformationJobObject, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
    JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE, JOB_OBJECT_LIMIT_SILENT_BREAKAWAY_OK,
};
use windows::Win32::System::Threading::{OpenProcess, PROCESS_SET_QUOTA, PROCESS_TERMINATE};
use windows::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetClassNameW, GetClientRect, GetWindowLongPtrW, GetWindowRect, GetWindowTextW,
    GetWindowThreadProcessId, IsIconic, IsWindow, IsWindowVisible, PostMessageW,
    SetForegroundWindow, SetWindowLongPtrW, SetWindowPos, ShowWindow, GWL_EXSTYLE, GWL_STYLE,
    HWND_BOTTOM, HWND_TOP, SWP_ASYNCWINDOWPOS, SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOMOVE,
    SWP_NOSIZE, SWP_NOZORDER, SWP_SHOWWINDOW, SW_MINIMIZE, SW_RESTORE, SW_SHOWNOACTIVATE,
    WINDOWPOS, WM_ACTIVATE, WM_CLOSE, WM_NCDESTROY, WM_WINDOWPOSCHANGED, WS_CAPTION, WS_CHILD,
    WS_EX_APPWINDOW, WS_EX_TOOLWINDOW, WS_OVERLAPPEDWINDOW, WS_POPUP, WS_THICKFRAME, WS_VISIBLE,
};

const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
const WS_BORDER_FLAG: isize = 0x0080_0000;
static CONSOLE_CTRL_LOCK: Mutex<()> = Mutex::new(());

unsafe extern "system" fn ignore_ctrl_break(_: u32) -> BOOL {
    BOOL(1)
}

pub fn configure_no_window(cmd: &mut tokio::process::Command) {
    cmd.creation_flags(CREATE_NO_WINDOW);
}

pub fn configure_process_spawn(cmd: &mut tokio::process::Command, hide_window: bool) {
    let mut flags = CREATE_NEW_PROCESS_GROUP;
    if hide_window {
        flags |= CREATE_NO_WINDOW;
    }
    cmd.creation_flags(flags);
}

pub fn send_graceful_ctrl_break(pid: u32) -> bool {
    if pid == 0 {
        return false;
    }
    let _guard = match CONSOLE_CTRL_LOCK.lock() {
        Ok(g) => g,
        Err(poisoned) => poisoned.into_inner(),
    };
    unsafe {
        let _ = FreeConsole();
        if AttachConsole(pid).is_err() {
            return false;
        }
        let _ = SetConsoleCtrlHandler(Some(ignore_ctrl_break), true);
        let sent = GenerateConsoleCtrlEvent(CTRL_BREAK_EVENT, pid).is_ok()
            || GenerateConsoleCtrlEvent(CTRL_BREAK_EVENT, 0).is_ok();
        std::thread::sleep(std::time::Duration::from_millis(50));
        let _ = FreeConsole();
        let _ = SetConsoleCtrlHandler(Some(ignore_ctrl_break), false);
        sent
    }
}

pub fn reveal_in_explorer(path: &Path) -> Result<(), String> {
    let arg = format!("/select,{}", path.to_string_lossy());
    Command::new("explorer.exe")
        .arg(arg)
        .spawn()
        .map(|_| ())
        .map_err(|e| format!("Failed to reveal file in Explorer: {e}"))
}

pub fn configure_std_no_window(cmd: &mut Command) {
    use std::os::windows::process::CommandExt;
    cmd.creation_flags(CREATE_NO_WINDOW);
}

/// RAII handle wrapping a Win32 Job Object configured with
/// `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE` so no child `scrcpy` process
/// survives if Studio exits or crashes unexpectedly.
#[derive(Debug)]
pub struct OwnedJobObject {
    handle: HANDLE,
}

unsafe impl Send for OwnedJobObject {}
unsafe impl Sync for OwnedJobObject {}

impl OwnedJobObject {
    pub fn new() -> AppResult<Self> {
        let handle = unsafe { CreateJobObjectW(None, None) }
            .map_err(|e| AppError::Platform(format!("CreateJobObjectW failed: {e}")))?;

        let mut info = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        info.BasicLimitInformation.LimitFlags =
            JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE | JOB_OBJECT_LIMIT_SILENT_BREAKAWAY_OK;

        let res = unsafe {
            SetInformationJobObject(
                handle,
                JobObjectExtendedLimitInformation,
                (&raw const info).cast(),
                u32::try_from(std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>())
                    .unwrap_or(0),
            )
        };
        if let Err(err) = res {
            let _ = unsafe { CloseHandle(handle) };
            return Err(AppError::Platform(format!(
                "SetInformationJobObject failed: {err}"
            )));
        }

        Ok(Self { handle })
    }

    pub fn assign_pid(&self, pid: u32) -> AppResult<()> {
        let proc_handle = unsafe { OpenProcess(PROCESS_SET_QUOTA | PROCESS_TERMINATE, false, pid) }
            .map_err(|e| AppError::Platform(format!("OpenProcess({pid}) failed: {e}")))?;

        let assign_res = unsafe { AssignProcessToJobObject(self.handle, proc_handle) };
        let _ = unsafe { CloseHandle(proc_handle) };

        assign_res
            .map_err(|e| AppError::Platform(format!("AssignProcessToJobObject({pid}) failed: {e}")))
    }
}

impl Drop for OwnedJobObject {
    fn drop(&mut self) {
        if !self.handle.is_invalid() {
            let _ = unsafe { CloseHandle(self.handle) };
            self.handle = HANDLE::default();
        }
    }
}

struct FindWindowSearch {
    target_pid: u32,
    best: Option<DetectedWindowInfo>,
}

unsafe extern "system" fn enum_camera_window_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
    let search = &mut *(lparam.0 as *mut FindWindowSearch);
    let mut win_pid: u32 = 0;
    let _ = GetWindowThreadProcessId(hwnd, Some(&raw mut win_pid));
    if win_pid != search.target_pid {
        return BOOL(1);
    }
    if !IsWindowVisible(hwnd).as_bool() {
        return BOOL(1);
    }

    let cls = read_class_name(hwnd);
    if cls.eq_ignore_ascii_case("ConsoleWindowClass")
        || cls.eq_ignore_ascii_case("PseudoConsoleWindow")
    {
        return BOOL(1);
    }

    let title = read_window_text(hwnd);
    let candidate = DetectedWindowInfo {
        handle: hwnd.0 as isize,
        title: title.clone(),
        class_name: cls.clone(),
        is_visible: true,
    };

    if cls.eq_ignore_ascii_case("SDL_app") {
        search.best = Some(candidate);
        return BOOL(0);
    }

    if search.best.is_none() && !title.trim().is_empty() {
        search.best = Some(candidate);
    }
    BOOL(1)
}

pub fn find_camera_window_for_pid(pid: u32) -> Option<DetectedWindowInfo> {
    let mut search = FindWindowSearch {
        target_pid: pid,
        best: None,
    };
    let _ = unsafe {
        EnumWindows(
            Some(enum_camera_window_proc),
            LPARAM((&raw mut search) as isize),
        )
    };
    search.best
}

pub fn is_window_valid(hwnd: isize) -> bool {
    if hwnd == 0 {
        return false;
    }
    unsafe { IsWindow(HWND(hwnd as *mut _)).as_bool() }
}

pub fn is_host_minimized(hwnd: isize) -> bool {
    if hwnd == 0 {
        return false;
    }
    unsafe { IsIconic(HWND(hwnd as *mut _)).as_bool() }
}

/// Computes the screen-space bounding rectangle of the sticky left camera stage
/// inside the Studio host window so `scrcpy` docks cleanly without covering tabs or bars.
pub fn compute_stage_screen_rect(host_hwnd: isize) -> (i32, i32, i32, i32) {
    if host_hwnd == 0 {
        return (48, 220, 440, 290);
    }
    let hwnd = HWND(host_hwnd as *mut _);
    let mut cr = RECT::default();
    let mut pt = POINT { x: 0, y: 0 };
    if unsafe { GetClientRect(hwnd, &raw mut cr).is_err() }
        || !unsafe { ClientToScreen(hwnd, &raw mut pt).as_bool() }
    {
        return (48, 220, 440, 290);
    }

    let cli_w = (cr.right - cr.left).max(600);
    let cli_h = (cr.bottom - cr.top).max(400);

    // Match WPF MainWindow proportions (0.44* vs 1* ~= 31% left column): 24px outer padding, topbar+tabs ~120px
    let left_col_w = (((cli_w - 48 - 18) as f64) * 0.31).round() as i32;
    let stage_x = pt.x + 24;
    let stage_y = pt.y + 120 + 112;
    let stage_w = left_col_w.max(280);
    let stage_h = (cli_h - 120 - 112 - 154).max(180);
    (stage_x, stage_y, stage_w, stage_h)
}

/// Converts a client-relative physical pixel rectangle inside `host_hwnd`
/// into desktop screen coordinates for exact pixel-accurate camera docking.
pub fn client_rect_to_screen_rect(
    host_hwnd: isize,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
) -> (i32, i32, i32, i32) {
    if host_hwnd == 0 {
        return compute_stage_screen_rect(host_hwnd);
    }
    let hwnd = HWND(host_hwnd as *mut _);
    let mut pt = POINT { x, y };
    if unsafe { ClientToScreen(hwnd, &raw mut pt).as_bool() } {
        (pt.x, pt.y, w.max(120), h.max(90))
    } else {
        compute_stage_screen_rect(host_hwnd)
    }
}

pub fn ensure_obs_capturable_style(cam_hwnd: isize) {
    if cam_hwnd == 0 {
        return;
    }
    let hwnd = HWND(cam_hwnd as *mut _);
    let ex_style = unsafe { GetWindowLongPtrW(hwnd, GWL_EXSTYLE) };
    let desired = (ex_style & !(WS_EX_TOOLWINDOW.0 as isize)) | (WS_EX_APPWINDOW.0 as isize);
    if desired != ex_style {
        unsafe {
            SetWindowLongPtrW(hwnd, GWL_EXSTYLE, desired);
            let _ = SetWindowPos(
                hwnd,
                HWND::default(),
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_FRAMECHANGED,
            );
        }
    }
}

pub fn capture_native_geometry(
    cam_hwnd: isize,
    fallback_size: &str,
    capture_orientation: &str,
) -> DockedGeometry {
    if cam_hwnd != 0 {
        let hwnd = HWND(cam_hwnd as *mut _);
        if unsafe { IsIconic(hwnd).as_bool() } {
            let _ = unsafe { ShowWindow(hwnd, SW_RESTORE) };
            std::thread::sleep(std::time::Duration::from_millis(70));
        }

        let mut wr = RECT::default();
        let mut cr = RECT::default();
        let got_wr = unsafe { GetWindowRect(hwnd, &raw mut wr).is_ok() };
        let got_cr = unsafe { GetClientRect(hwnd, &raw mut cr).is_ok() };
        if got_wr && got_cr {
            let win_w = wr.right - wr.left;
            let win_h = wr.bottom - wr.top;
            let cli_w = cr.right - cr.left;
            let cli_h = cr.bottom - cr.top;
            if cli_w > 50 && cli_h > 50 {
                return DockedGeometry {
                    native_client_aspect: f64::from(cli_w) / f64::from(cli_h),
                    frame_overhead_w: (win_w - cli_w).max(0),
                    frame_overhead_h: (win_h - cli_h).max(0),
                };
            }
        }
    }

    let mut fallback_aspect = 16.0 / 9.0;
    if let Some((mut sw, mut sh)) = parse_wh(fallback_size) {
        if capture_orientation.ends_with("90") || capture_orientation.ends_with("270") {
            std::mem::swap(&mut sw, &mut sh);
        }
        fallback_aspect = f64::from(sw) / f64::from(sh);
    }

    DockedGeometry {
        native_client_aspect: fallback_aspect,
        frame_overhead_w: 0,
        frame_overhead_h: 0,
    }
}

pub fn compute_aspect_preserving_rect(
    host_x: i32,
    host_y: i32,
    host_w: i32,
    host_h: i32,
    geom: DockedGeometry,
) -> (i32, i32, i32, i32) {
    let aspect = if geom.native_client_aspect > 0.1 {
        geom.native_client_aspect
    } else {
        16.0 / 9.0
    };
    let fw = geom.frame_overhead_w;
    let fh = geom.frame_overhead_h;

    let avail_cli_w = f64::from((host_w - fw).max(160));
    let avail_cli_h = f64::from((host_h - fh).max(90));

    let mut fit_cli_w = avail_cli_w;
    let mut fit_cli_h = fit_cli_w / aspect;
    if fit_cli_h > avail_cli_h {
        fit_cli_h = avail_cli_h;
        fit_cli_w = fit_cli_h * aspect;
    }

    let out_w = ((fit_cli_w.round() as i32) + fw).max(160);
    let out_h = ((fit_cli_h.round() as i32) + fh).max(120);
    let out_x = host_x + (host_w - out_w) / 2;
    let out_y = host_y + (host_h - out_h) / 2;
    (out_x, out_y, out_w, out_h)
}

pub fn embed_camera_window(
    cam_hwnd: isize,
    host_hwnd: isize,
    screen_x: i32,
    screen_y: i32,
    width: i32,
    height: i32,
    geom: DockedGeometry,
) -> Option<isize> {
    if cam_hwnd == 0 || host_hwnd == 0 || !is_window_valid(cam_hwnd) {
        return None;
    }
    let hwnd = HWND(cam_hwnd as *mut _);
    if unsafe { IsIconic(hwnd).as_bool() } {
        let _ = unsafe { ShowWindow(hwnd, SW_RESTORE) };
        std::thread::sleep(std::time::Duration::from_millis(70));
    }
    let original_style = unsafe { GetWindowLongPtrW(hwnd, GWL_STYLE) };
    ensure_obs_capturable_style(cam_hwnd);
    let _ = unsafe { ShowWindow(hwnd, SW_SHOWNOACTIVATE) };
    align_docked_camera(
        cam_hwnd, host_hwnd, screen_x, screen_y, width, height, geom, true, false,
    );
    Some(original_style)
}

#[allow(clippy::too_many_arguments)]
pub fn align_docked_camera(
    cam_hwnd: isize,
    host_hwnd: isize,
    screen_x: i32,
    screen_y: i32,
    width: i32,
    height: i32,
    geom: DockedGeometry,
    show_on_top_of_host: bool,
    host_minimized: bool,
) {
    if cam_hwnd == 0 || host_hwnd == 0 || !is_window_valid(cam_hwnd) || !is_window_valid(host_hwnd)
    {
        return;
    }
    let cam = HWND(cam_hwnd as *mut _);
    let host = HWND(host_hwnd as *mut _);

    if !host_minimized && unsafe { IsIconic(cam).as_bool() } {
        let _ = unsafe { ShowWindow(cam, SW_RESTORE) };
    }

    let (tx, ty, tw, th) = compute_aspect_preserving_rect(screen_x, screen_y, width, height, geom);

    if host_minimized || !show_on_top_of_host {
        let after = if host_minimized { HWND_BOTTOM } else { host };
        let _ = unsafe {
            SetWindowPos(
                cam,
                after,
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_ASYNCWINDOWPOS,
            )
        };
        return;
    }

    // Embedded/tiled Studio mode: keep the native scrcpy window unminimized at full
    // resolution cleanly behind the Studio host window so OBS Window Capture grabs
    // crisp native frames while Studio tiles the live graded stream inside #preview-tile.
    let _ = (tx, ty, tw, th);
    let _ = unsafe {
        SetWindowPos(
            cam,
            host,
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_ASYNCWINDOWPOS,
        )
    };
}

const HOST_DOCK_SUBCLASS_ID: usize = 0x5343_5243; // "SCRC"

static DOCKED_CAM_HWND: AtomicIsize = AtomicIsize::new(0);
static DOCKED_CAM_SHOW: AtomicBool = AtomicBool::new(false);
static HOOKED_HOST_HWND: AtomicIsize = AtomicIsize::new(0);
static IN_WNDPROC_LOCK: AtomicBool = AtomicBool::new(false);

pub fn update_host_dock_lock(
    cam_hwnd: isize,
    _geom: DockedGeometry,
    _stage_rect: Option<(i32, i32, i32, i32)>,
    show: bool,
) {
    DOCKED_CAM_SHOW.store(show, Ordering::Release);
    DOCKED_CAM_HWND.store(cam_hwnd, Ordering::Release);
}

pub fn clear_host_dock_lock() {
    DOCKED_CAM_HWND.store(0, Ordering::Release);
    DOCKED_CAM_SHOW.store(false, Ordering::Release);
}

pub fn install_host_dock_hook(host_hwnd: isize) {
    if host_hwnd == 0 || !is_window_valid(host_hwnd) {
        return;
    }
    if HOOKED_HOST_HWND
        .compare_exchange(0, host_hwnd, Ordering::SeqCst, Ordering::SeqCst)
        .is_err()
    {
        return;
    }
    let hwnd = HWND(host_hwnd as *mut _);
    let ok = unsafe {
        SetWindowSubclass(
            hwnd,
            Some(host_dock_subclass_proc),
            HOST_DOCK_SUBCLASS_ID,
            0,
        )
    };
    if !ok.as_bool() {
        HOOKED_HOST_HWND.store(0, Ordering::SeqCst);
    }
}

fn align_docked_camera_async(cam_hwnd: isize, host_hwnd: isize, show_on_top_of_host: bool) {
    if cam_hwnd == 0 || host_hwnd == 0 || !is_window_valid(cam_hwnd) || !is_window_valid(host_hwnd)
    {
        return;
    }
    let cam = HWND(cam_hwnd as *mut _);
    let host = HWND(host_hwnd as *mut _);
    let host_minimized = is_host_minimized(host_hwnd);
    let after = if host_minimized { HWND_BOTTOM } else { host };
    let _ = show_on_top_of_host;
    let _ = unsafe {
        SetWindowPos(
            cam,
            after,
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_ASYNCWINDOWPOS,
        )
    };
}

unsafe extern "system" fn host_dock_subclass_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    uidsubclass: usize,
    _dwrefdata: usize,
) -> LRESULT {
    if msg == WM_NCDESTROY {
        let _ = RemoveWindowSubclass(hwnd, Some(host_dock_subclass_proc), uidsubclass);
        let _ = HOOKED_HOST_HWND.compare_exchange(
            hwnd.0 as isize,
            0,
            Ordering::SeqCst,
            Ordering::SeqCst,
        );
        return DefSubclassProc(hwnd, msg, wparam, lparam);
    }

    if msg == WM_WINDOWPOSCHANGED || msg == WM_ACTIVATE {
        let cam_hwnd = DOCKED_CAM_HWND.load(Ordering::Acquire);
        if cam_hwnd != 0 && !IN_WNDPROC_LOCK.swap(true, Ordering::AcqRel) {
            if !is_window_valid(cam_hwnd) {
                clear_host_dock_lock();
            } else {
                let should_align = match msg {
                    WM_WINDOWPOSCHANGED => {
                        if lparam.0 != 0 {
                            let wp = &*(lparam.0 as *const WINDOWPOS);
                            (wp.flags.0 & SWP_NOZORDER.0) == 0
                        } else {
                            false
                        }
                    }
                    WM_ACTIVATE => true,
                    _ => false,
                };
                if should_align {
                    let show = DOCKED_CAM_SHOW.load(Ordering::Acquire);
                    align_docked_camera_async(cam_hwnd, hwnd.0 as isize, show);
                }
            }
            IN_WNDPROC_LOCK.store(false, Ordering::Release);
        }
    }

    DefSubclassProc(hwnd, msg, wparam, lparam)
}

pub fn undock_camera_window(cam_hwnd: isize, original_style: isize) {
    if cam_hwnd == 0 || !is_window_valid(cam_hwnd) {
        return;
    }
    let cam = HWND(cam_hwnd as *mut _);
    let restore = if original_style != 0 {
        original_style
    } else {
        (WS_OVERLAPPEDWINDOW.0 | WS_VISIBLE.0) as isize
    };
    let clean_style = (restore & !(WS_CHILD.0 as isize))
        | ((WS_CAPTION.0 | WS_THICKFRAME.0 | WS_OVERLAPPEDWINDOW.0 | WS_VISIBLE.0) as isize);
    let _ = (clean_style, WS_POPUP, WS_BORDER_FLAG);
    unsafe {
        SetWindowLongPtrW(cam, GWL_STYLE, restore);
    }
    ensure_obs_capturable_style(cam_hwnd);
    let _ = unsafe {
        SetWindowPos(
            cam,
            HWND_TOP,
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_FRAMECHANGED | SWP_SHOWWINDOW,
        )
    };
    let _ = unsafe { ShowWindow(cam, SW_RESTORE) };
}

pub fn tuck_camera_behind(cam_hwnd: isize) {
    if cam_hwnd == 0 || !is_window_valid(cam_hwnd) {
        return;
    }
    let cam = HWND(cam_hwnd as *mut _);
    let _ = unsafe { ShowWindow(cam, SW_RESTORE) };
    let _ = unsafe {
        SetWindowPos(
            cam,
            HWND_BOTTOM,
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
        )
    };
}

pub fn apply_oled_black_titlebar(host_hwnd: isize) {
    if host_hwnd == 0 || !is_window_valid(host_hwnd) {
        return;
    }
    let hwnd = HWND(host_hwnd as *mut _);
    let dark: i32 = 1;
    let pure_black: u32 = 0x0000_0000;
    let _ = unsafe {
        DwmSetWindowAttribute(
            hwnd,
            DWMWA_USE_IMMERSIVE_DARK_MODE,
            (&raw const dark).cast(),
            u32::try_from(std::mem::size_of::<i32>()).unwrap_or(4),
        )
    };
    let _ = unsafe {
        DwmSetWindowAttribute(
            hwnd,
            DWMWA_CAPTION_COLOR,
            (&raw const pure_black).cast(),
            u32::try_from(std::mem::size_of::<u32>()).unwrap_or(4),
        )
    };
    let _ = unsafe {
        DwmSetWindowAttribute(
            hwnd,
            DWMWA_BORDER_COLOR,
            (&raw const pure_black).cast(),
            u32::try_from(std::mem::size_of::<u32>()).unwrap_or(4),
        )
    };
    let corner_pref = DWMWCP_ROUND.0;
    let _ = unsafe {
        DwmSetWindowAttribute(
            hwnd,
            DWMWA_WINDOW_CORNER_PREFERENCE,
            (&raw const corner_pref).cast(),
            u32::try_from(std::mem::size_of::<i32>()).unwrap_or(4),
        )
    };
}

pub fn send_window_to_background_no_activate(host_hwnd: isize) {
    if host_hwnd == 0 || !is_window_valid(host_hwnd) {
        return;
    }
    let _ = unsafe {
        SetWindowPos(
            HWND(host_hwnd as *mut _),
            HWND_BOTTOM,
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
        )
    };
}

pub fn minimize_camera_window(cam_hwnd: isize) {
    if cam_hwnd == 0 || !is_window_valid(cam_hwnd) {
        return;
    }
    let _ = unsafe { ShowWindow(HWND(cam_hwnd as *mut _), SW_MINIMIZE) };
}

pub fn focus_camera_window(cam_hwnd: isize) {
    if cam_hwnd == 0 || !is_window_valid(cam_hwnd) {
        return;
    }
    let cam = HWND(cam_hwnd as *mut _);
    let _ = unsafe { ShowWindow(cam, SW_RESTORE) };
    let _ = unsafe { SetForegroundWindow(cam) };
}

pub fn post_wm_close(cam_hwnd: isize) -> bool {
    if cam_hwnd == 0 || !is_window_valid(cam_hwnd) {
        return false;
    }
    unsafe { PostMessageW(HWND(cam_hwnd as *mut _), WM_CLOSE, WPARAM(0), LPARAM(0)).is_ok() }
}

unsafe extern "system" fn enum_obs_window_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
    let found = &mut *(lparam.0 as *mut isize);
    if !IsWindowVisible(hwnd).as_bool() {
        return BOOL(1);
    }
    let title = read_window_text(hwnd);
    if title.starts_with("OBS ") || title.contains("OBS Studio") {
        let cls = read_class_name(hwnd);
        if cls.contains("Qt") {
            *found = hwnd.0 as isize;
            return BOOL(0);
        }
    }
    BOOL(1)
}

pub fn launch_or_focus_obs(obs_path: &str, obs_args: &[String]) -> Result<String, String> {
    let mut existing_hwnd: isize = 0;
    let _ = unsafe {
        EnumWindows(
            Some(enum_obs_window_proc),
            LPARAM((&raw mut existing_hwnd) as isize),
        )
    };
    if existing_hwnd != 0 {
        let h = HWND(existing_hwnd as *mut _);
        let _ = unsafe { ShowWindow(h, SW_RESTORE) };
        let _ = unsafe { SetForegroundWindow(h) };
        return Ok("OBS Studio is already running — bringing OBS to front.".to_string());
    }

    if obs_path.trim().is_empty() || !Path::new(obs_path).exists() {
        return Err(
            "obs64.exe was not found. Locate OBS Studio in Settings -> Tool Paths.".to_string(),
        );
    }

    let mut cmd = Command::new(obs_path);
    cmd.args(obs_args);
    if let Some(parent) = Path::new(obs_path).parent() {
        cmd.current_dir(parent);
    }
    cmd.spawn()
        .map_err(|e| format!("Could not launch OBS Studio: {e}"))?;

    let args_note = if obs_args.is_empty() {
        ".".to_string()
    } else {
        format!(" ({}).", command_builder::join_arguments(obs_args))
    };
    Ok(format!("Launched OBS Studio automatically{args_note}"))
}

struct ComInitGuard {
    should_uninit: bool,
}

impl ComInitGuard {
    fn new() -> Self {
        use windows::Win32::System::Com::{CoInitializeEx, COINIT_APARTMENTTHREADED};
        let hr = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
        Self {
            should_uninit: hr.is_ok(),
        }
    }
}

impl Drop for ComInitGuard {
    fn drop(&mut self) {
        if self.should_uninit {
            unsafe {
                windows::Win32::System::Com::CoUninitialize();
            }
        }
    }
}

fn save_windows_shortcut(
    lnk_path: &Path,
    target_exe: &str,
    work_dir: &str,
    icon_path: &str,
    description: &str,
) -> Result<(), String> {
    use windows::core::{Interface, PCWSTR};
    use windows::Win32::System::Com::{CoCreateInstance, IPersistFile, CLSCTX_INPROC_SERVER};
    use windows::Win32::UI::Shell::{IShellLinkW, ShellLink};

    let _com = ComInitGuard::new();
    let link: IShellLinkW = unsafe { CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER) }
        .map_err(|e| format!("Could not create COM ShellLink: {e}"))?;

    let w_exe = to_wide_null(target_exe);
    let w_dir = to_wide_null(work_dir);
    let w_icon = to_wide_null(icon_path);
    let w_desc = to_wide_null(description);
    let w_lnk = to_wide_null(&lnk_path.to_string_lossy());

    unsafe {
        link.SetPath(PCWSTR::from_raw(w_exe.as_ptr()))
            .map_err(|e| format!("IShellLinkW::SetPath failed: {e}"))?;
        link.SetWorkingDirectory(PCWSTR::from_raw(w_dir.as_ptr()))
            .map_err(|e| format!("IShellLinkW::SetWorkingDirectory failed: {e}"))?;
        link.SetIconLocation(PCWSTR::from_raw(w_icon.as_ptr()), 0)
            .map_err(|e| format!("IShellLinkW::SetIconLocation failed: {e}"))?;
        link.SetDescription(PCWSTR::from_raw(w_desc.as_ptr()))
            .map_err(|e| format!("IShellLinkW::SetDescription failed: {e}"))?;
        let pf: IPersistFile = link
            .cast()
            .map_err(|e| format!("Could not query IPersistFile: {e}"))?;
        pf.Save(PCWSTR::from_raw(w_lnk.as_ptr()), true)
            .map_err(|e| format!("IPersistFile::Save failed: {e}"))?;
    }
    Ok(())
}

fn update_windows_shortcut_icon(lnk_path: &Path, icon_path: &str) -> Result<(), String> {
    use windows::core::{Interface, PCWSTR};
    use windows::Win32::System::Com::{CoCreateInstance, IPersistFile, CLSCTX_INPROC_SERVER, STGM};
    use windows::Win32::UI::Shell::{IShellLinkW, ShellLink};

    let _com = ComInitGuard::new();
    let link: IShellLinkW = unsafe { CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER) }
        .map_err(|e| format!("Could not create COM ShellLink: {e}"))?;
    let w_lnk = to_wide_null(&lnk_path.to_string_lossy());
    let w_icon = to_wide_null(icon_path);

    unsafe {
        let pf: IPersistFile = link
            .cast()
            .map_err(|e| format!("Could not query IPersistFile: {e}"))?;
        pf.Load(PCWSTR::from_raw(w_lnk.as_ptr()), STGM(2))
            .map_err(|e| format!("IPersistFile::Load failed: {e}"))?;
        link.SetIconLocation(PCWSTR::from_raw(w_icon.as_ptr()), 0)
            .map_err(|e| format!("IShellLinkW::SetIconLocation failed: {e}"))?;
        pf.Save(PCWSTR::from_raw(w_lnk.as_ptr()), true)
            .map_err(|e| format!("IPersistFile::Save failed: {e}"))?;
    }
    Ok(())
}

pub fn create_desktop_and_start_menu_shortcuts() -> Result<String, String> {
    let exe_path = std::env::current_exe()
        .map_err(|e| format!("Could not determine current executable path: {e}"))?;
    let exe_str = exe_path.to_string_lossy().into_owned();
    let work_dir = exe_path
        .parent()
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_else(|| ".".to_string());

    let desktop_dir =
        dirs::desktop_dir().ok_or_else(|| "Desktop folder could not be resolved.".to_string())?;
    let start_menu_dir = dirs::data_dir()
        .map(|d| {
            d.join("Microsoft")
                .join("Windows")
                .join("Start Menu")
                .join("Programs")
        })
        .ok_or_else(|| "Start Menu folder could not be resolved.".to_string())?;

    let _ = std::fs::create_dir_all(&desktop_dir);
    let _ = std::fs::create_dir_all(&start_menu_dir);

    let desktop_lnk = desktop_dir.join("Scrcpy Cam Studio.lnk");
    let start_lnk = start_menu_dir.join("Scrcpy Cam Studio.lnk");

    let icon_path = {
        let cfg = crate::storage::load_config();
        let custom_ico = crate::storage::custom_app_icon_ico_file();
        if cfg.use_preview_as_app_icon && custom_ico.exists() {
            custom_ico.to_string_lossy().into_owned()
        } else {
            exe_str.clone()
        }
    };

    let desc = "Scrcpy Cam Studio - Phone Camera for OBS & YouTube";
    save_windows_shortcut(&desktop_lnk, &exe_str, &work_dir, &icon_path, desc)?;
    save_windows_shortcut(&start_lnk, &exe_str, &work_dir, &icon_path, desc)?;

    Ok("Added to Desktop and Start Menu! Search \"Scrcpy Cam Studio\" in Windows Start, or right-click to Pin to Taskbar.".to_string())
}

fn is_valid_icon_file_path(p: &Path) -> bool {
    if !p.is_file() {
        return false;
    }
    let ext_ok = p
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("ico"));
    if !ext_ok {
        return false;
    }
    let s = p.to_string_lossy();
    !s.chars()
        .any(|c| c.is_control() || c == ',' || c == '\r' || c == '\n')
}

pub fn update_existing_shortcuts_icon(ico_path: Option<&Path>) -> Result<usize, String> {
    let exe_path = std::env::current_exe()
        .map_err(|e| format!("Could not determine current executable path: {e}"))?;
    let exe_str = exe_path.to_string_lossy().into_owned();
    let icon_path = match ico_path {
        Some(p) if !is_valid_icon_file_path(p) => {
            return Err("Invalid shortcut icon path (expected a regular .ico file).".to_string());
        }
        Some(p) => p.to_string_lossy().into_owned(),
        None => exe_str,
    };

    let mut existing: Vec<std::path::PathBuf> = Vec::new();
    if let Some(desktop) = dirs::desktop_dir() {
        let p = desktop.join("Scrcpy Cam Studio.lnk");
        if p.exists() {
            existing.push(p);
        }
    }
    if let Some(roaming) = dirs::data_dir() {
        let p = roaming
            .join("Microsoft")
            .join("Windows")
            .join("Start Menu")
            .join("Programs")
            .join("Scrcpy Cam Studio.lnk");
        if p.exists() {
            existing.push(p);
        }
    }

    let mut updated = 0usize;
    for lnk in &existing {
        if update_windows_shortcut_icon(lnk, &icon_path).is_ok() {
            updated += 1;
        }
    }
    Ok(updated)
}

struct CaptureDcGuard {
    screen_dc: HDC,
    mem_dc: HDC,
    bmp: HBITMAP,
    old_obj: HGDIOBJ,
}

impl Drop for CaptureDcGuard {
    fn drop(&mut self) {
        if !self.mem_dc.is_invalid() {
            if !self.old_obj.is_invalid() {
                let _ = unsafe { SelectObject(self.mem_dc, self.old_obj) };
            }
            if !self.bmp.is_invalid() {
                let _ = unsafe { DeleteObject(self.bmp) };
            }
            let _ = unsafe { DeleteDC(self.mem_dc) };
        }
        if !self.screen_dc.is_invalid() {
            let _ = unsafe { ReleaseDC(HWND::default(), self.screen_dc) };
        }
    }
}

pub fn capture_window_png(cam_hwnd: isize, out_path: &Path) -> Result<(u32, u32), String> {
    if cam_hwnd == 0 || !is_window_valid(cam_hwnd) {
        return Err("Camera preview window is not active yet.".to_string());
    }
    let hwnd = HWND(cam_hwnd as *mut _);
    if unsafe { IsIconic(hwnd).as_bool() } {
        return Err(
            "Camera window is minimized. Keep it docked or visible to click a photo.".to_string(),
        );
    }

    let mut client = RECT::default();
    if unsafe { GetClientRect(hwnd, &mut client) }.is_err() {
        return Err("Could not read camera preview dimensions.".to_string());
    }
    let width = client.right - client.left;
    let height = client.bottom - client.top;
    if width <= 8 || height <= 8 {
        return Err("Camera preview window is currently too small to capture.".to_string());
    }

    let w_u32 = u32::try_from(width).map_err(|_| "Invalid camera frame width.".to_string())?;
    let h_u32 = u32::try_from(height).map_err(|_| "Invalid camera frame height.".to_string())?;

    let screen_dc = unsafe { GetDC(HWND::default()) };
    if screen_dc.is_invalid() {
        return Err("Failed to acquire screen device context.".to_string());
    }
    let mem_dc = unsafe { CreateCompatibleDC(screen_dc) };
    if mem_dc.is_invalid() {
        let _ = unsafe { ReleaseDC(HWND::default(), screen_dc) };
        return Err("Failed to create memory bitmap context.".to_string());
    }
    let bmp = unsafe { CreateCompatibleBitmap(screen_dc, width, height) };
    if bmp.is_invalid() {
        let _ = unsafe { DeleteDC(mem_dc) };
        let _ = unsafe { ReleaseDC(HWND::default(), screen_dc) };
        return Err("Failed to allocate capture bitmap.".to_string());
    }
    let old_obj = unsafe { SelectObject(mem_dc, bmp) };
    let guard = CaptureDcGuard {
        screen_dc,
        mem_dc,
        bmp,
        old_obj,
    };

    let mut bmi = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: u32::try_from(std::mem::size_of::<BITMAPINFOHEADER>()).unwrap_or(40),
            biWidth: width,
            biHeight: -height, // top-down scanlines
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };

    let byte_len = (w_u32 as usize)
        .checked_mul(h_u32 as usize)
        .and_then(|px| px.checked_mul(4))
        .ok_or_else(|| "Capture buffer size overflow.".to_string())?;
    let mut pixels = vec![0u8; byte_len];

    // Prefer PW_CLIENTONLY (1) | PW_RENDERFULLCONTENT (2) so DWM/Direct3D content captures cleanly
    let printed = unsafe { PrintWindow(hwnd, guard.mem_dc, PRINT_WINDOW_FLAGS(3)) }.as_bool();
    let mut read_ok = if printed {
        let lines = unsafe {
            GetDIBits(
                guard.mem_dc,
                guard.bmp,
                0,
                h_u32,
                Some(pixels.as_mut_ptr().cast()),
                &raw mut bmi,
                DIB_RGB_COLORS,
            )
        };
        lines > 0
            && pixels
                .as_chunks::<4>()
                .0
                .iter()
                .step_by(23)
                .any(|px| px[0] > 2 || px[1] > 2 || px[2] > 2)
    } else {
        false
    };

    // Fallback to screen-rect BitBlt if hardware swapchain returned black under PrintWindow
    if !read_ok {
        let mut origin = POINT { x: 0, y: 0 };
        if unsafe { ClientToScreen(hwnd, &mut origin) }.as_bool() {
            let blt_ok = unsafe {
                BitBlt(
                    guard.mem_dc,
                    0,
                    0,
                    width,
                    height,
                    guard.screen_dc,
                    origin.x,
                    origin.y,
                    SRCCOPY | CAPTUREBLT,
                )
            }
            .is_ok();
            if blt_ok {
                let lines = unsafe {
                    GetDIBits(
                        guard.mem_dc,
                        guard.bmp,
                        0,
                        h_u32,
                        Some(pixels.as_mut_ptr().cast()),
                        &raw mut bmi,
                        DIB_RGB_COLORS,
                    )
                };
                read_ok = lines > 0;
            }
        }
    }

    drop(guard);

    if !read_ok {
        return Err("Failed to capture pixels from the camera window.".to_string());
    }

    // BGRA -> opaque RGBA
    for px in pixels.as_chunks_mut::<4>().0 {
        px.swap(0, 2);
        px[3] = 255;
    }

    if let Some(parent) = out_path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let file =
        std::fs::File::create(out_path).map_err(|e| format!("Could not save photo file: {e}"))?;
    let buf_writer = std::io::BufWriter::new(file);
    let mut encoder = png::Encoder::new(buf_writer, w_u32, h_u32);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    let mut writer = encoder
        .write_header()
        .map_err(|e| format!("PNG encoder header error: {e}"))?;
    writer
        .write_image_data(&pixels)
        .map_err(|e| format!("PNG encoder write error: {e}"))?;
    writer
        .finish()
        .map_err(|e| format!("PNG encoder finish error: {e}"))?;

    Ok((w_u32, h_u32))
}

struct WgcWindowCapture {
    hwnd: isize,
    device: windows::Win32::Graphics::Direct3D11::ID3D11Device,
    context: windows::Win32::Graphics::Direct3D11::ID3D11DeviceContext,
    frame_pool: windows::Graphics::Capture::Direct3D11CaptureFramePool,
    session: windows::Graphics::Capture::GraphicsCaptureSession,
    _item: windows::Graphics::Capture::GraphicsCaptureItem,
    staging: Option<windows::Win32::Graphics::Direct3D11::ID3D11Texture2D>,
    staging_w: u32,
    staging_h: u32,
    pool_w: i32,
    pool_h: i32,
    last_rgba: Vec<u8>,
    last_w: u32,
    last_h: u32,
    x_lut: Vec<usize>,
}

impl WgcWindowCapture {
    fn try_create(cam_hwnd: isize) -> Option<Self> {
        use windows::core::Interface;
        use windows::core::{factory, HSTRING};
        use windows::Foundation::Metadata::ApiInformation;
        use windows::Graphics::Capture::{
            Direct3D11CaptureFramePool, GraphicsCaptureItem, GraphicsCaptureSession,
        };
        use windows::Graphics::DirectX::Direct3D11::IDirect3DDevice;
        use windows::Graphics::DirectX::DirectXPixelFormat;
        use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_HARDWARE;
        use windows::Win32::Graphics::Direct3D11::{
            D3D11CreateDevice, ID3D11Device, ID3D11DeviceContext, D3D11_CREATE_DEVICE_BGRA_SUPPORT,
            D3D11_SDK_VERSION,
        };
        use windows::Win32::Graphics::Dxgi::IDXGIDevice;
        use windows::Win32::System::WinRT::Direct3D11::CreateDirect3D11DeviceFromDXGIDevice;
        use windows::Win32::System::WinRT::Graphics::Capture::IGraphicsCaptureItemInterop;
        use windows::Win32::System::WinRT::{RoInitialize, RO_INIT_MULTITHREADED};

        let _ = unsafe { RoInitialize(RO_INIT_MULTITHREADED) };
        if !GraphicsCaptureSession::IsSupported().ok()? {
            return None;
        }
        let border_supported = ApiInformation::IsPropertyPresent(
            &HSTRING::from("Windows.Graphics.Capture.GraphicsCaptureSession"),
            &HSTRING::from("IsBorderRequired"),
        )
        .unwrap_or(false);
        if !border_supported {
            // Keep GDI fallback on Windows 10 where yellow capture border cannot be suppressed.
            return None;
        }

        let mut d3d_dev: Option<ID3D11Device> = None;
        let mut d3d_ctx: Option<ID3D11DeviceContext> = None;
        unsafe {
            D3D11CreateDevice(
                None,
                D3D_DRIVER_TYPE_HARDWARE,
                windows::Win32::Foundation::HMODULE::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                None,
                D3D11_SDK_VERSION,
                Some(&mut d3d_dev),
                None,
                Some(&mut d3d_ctx),
            )
        }
        .ok()?;
        let device = d3d_dev?;
        let context = d3d_ctx?;

        let dxgi_dev: IDXGIDevice = device.cast().ok()?;
        let inspectable = unsafe { CreateDirect3D11DeviceFromDXGIDevice(&dxgi_dev) }.ok()?;
        let winrt_dev: IDirect3DDevice = inspectable.cast().ok()?;

        let interop = factory::<GraphicsCaptureItem, IGraphicsCaptureItemInterop>().ok()?;
        let item: GraphicsCaptureItem =
            unsafe { interop.CreateForWindow(HWND(cam_hwnd as *mut _)) }.ok()?;
        let size = item.Size().ok()?;
        if size.Width < 64 || size.Height < 64 {
            return None;
        }

        let frame_pool = Direct3D11CaptureFramePool::CreateFreeThreaded(
            &winrt_dev,
            DirectXPixelFormat::B8G8R8A8UIntNormalized,
            2,
            size,
        )
        .ok()?;
        let session = frame_pool.CreateCaptureSession(&item).ok()?;
        let _ = session.SetIsCursorCaptureEnabled(false);
        let _ = session.SetIsBorderRequired(false);
        session.StartCapture().ok()?;

        Some(Self {
            hwnd: cam_hwnd,
            device,
            context,
            frame_pool,
            session,
            _item: item,
            staging: None,
            staging_w: 0,
            staging_h: 0,
            pool_w: size.Width,
            pool_h: size.Height,
            last_rgba: Vec::new(),
            last_w: 0,
            last_h: 0,
            x_lut: Vec::new(),
        })
    }

    fn ensure_staging(
        &mut self,
        w: u32,
        h: u32,
    ) -> Option<windows::Win32::Graphics::Direct3D11::ID3D11Texture2D> {
        use windows::Win32::Graphics::Direct3D11::{
            ID3D11Texture2D, D3D11_BIND_FLAG, D3D11_CPU_ACCESS_READ, D3D11_TEXTURE2D_DESC,
            D3D11_USAGE_STAGING,
        };
        use windows::Win32::Graphics::Dxgi::Common::{
            DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC,
        };

        if self.staging_w == w && self.staging_h == h {
            if let Some(ref tex) = self.staging {
                return Some(tex.clone());
            }
        }
        let desc = D3D11_TEXTURE2D_DESC {
            Width: w,
            Height: h,
            MipLevels: 1,
            ArraySize: 1,
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Usage: D3D11_USAGE_STAGING,
            BindFlags: D3D11_BIND_FLAG(0).0 as u32,
            CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
            MiscFlags: 0,
        };
        let mut out: Option<ID3D11Texture2D> = None;
        unsafe { self.device.CreateTexture2D(&desc, None, Some(&mut out)) }.ok()?;
        let tex = out?;
        self.staging = Some(tex.clone());
        self.staging_w = w;
        self.staging_h = h;
        Some(tex)
    }

    fn grab_rgba_scaled(&mut self, max_width: u32) -> Option<(u32, u32, Vec<u8>)> {
        use windows::core::Interface;
        use windows::Graphics::DirectX::DirectXPixelFormat;
        use windows::Win32::Graphics::Direct3D11::{
            ID3D11Resource, ID3D11Texture2D, D3D11_MAPPED_SUBRESOURCE, D3D11_MAP_READ,
        };
        use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
        use windows::Win32::System::WinRT::Direct3D11::IDirect3DDxgiInterfaceAccess;

        let mut latest_frame = None;
        while let Ok(f) = self.frame_pool.TryGetNextFrame() {
            if let Some(prev) = latest_frame.replace(f) {
                let _ = prev.Close();
            }
        }

        if let Some(frame) = latest_frame {
            let content_sz = frame.ContentSize().ok()?;
            if content_sz.Width >= 64 && content_sz.Height >= 64 {
                if content_sz.Width != self.pool_w || content_sz.Height != self.pool_h {
                    if let Ok(dxgi_dev) = self
                        .device
                        .cast::<windows::Win32::Graphics::Dxgi::IDXGIDevice>()
                    {
                        if let Ok(insp) = unsafe {
                            windows::Win32::System::WinRT::Direct3D11::CreateDirect3D11DeviceFromDXGIDevice(&dxgi_dev)
                        } {
                            if let Ok(wdev) = insp.cast::<windows::Graphics::DirectX::Direct3D11::IDirect3DDevice>() {
                                let _ = self.frame_pool.Recreate(
                                    &wdev,
                                    DirectXPixelFormat::B8G8R8A8UIntNormalized,
                                    2,
                                    content_sz,
                                );
                                self.pool_w = content_sz.Width;
                                self.pool_h = content_sz.Height;
                            }
                        }
                    }
                }
                let surface = frame.Surface().ok()?;
                let access: IDirect3DDxgiInterfaceAccess = surface.cast().ok()?;
                let src_tex: ID3D11Texture2D = unsafe { access.GetInterface() }.ok()?;
                let mut desc =
                    windows::Win32::Graphics::Direct3D11::D3D11_TEXTURE2D_DESC::default();
                unsafe { src_tex.GetDesc(&mut desc) };
                if desc.Format == DXGI_FORMAT_B8G8R8A8_UNORM
                    && desc.Width >= 64
                    && desc.Height >= 64
                {
                    let src_w = desc
                        .Width
                        .min(u32::try_from(content_sz.Width).unwrap_or(desc.Width));
                    let src_h = desc
                        .Height
                        .min(u32::try_from(content_sz.Height).unwrap_or(desc.Height));
                    let staging = self.ensure_staging(desc.Width, desc.Height)?;
                    let dst_res: ID3D11Resource = staging.cast().ok()?;
                    let src_res: ID3D11Resource = src_tex.cast().ok()?;
                    unsafe { self.context.CopyResource(&dst_res, &src_res) };

                    let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
                    if unsafe {
                        self.context
                            .Map(&dst_res, 0, D3D11_MAP_READ, 0, Some(&mut mapped))
                    }
                    .is_ok()
                    {
                        let cap_max = max_width.max(160);
                        let (dst_w, dst_h) = if src_w > cap_max {
                            let dw = cap_max;
                            let dh = (((u64::from(src_h) * u64::from(dw)) / u64::from(src_w))
                                as u32)
                                .max(2);
                            (dw, dh)
                        } else {
                            (src_w, src_h)
                        };
                        let need = (dst_w as usize)
                            .saturating_mul(dst_h as usize)
                            .saturating_mul(4);
                        self.last_rgba.resize(need, 0);
                        let pitch = mapped.RowPitch as usize;
                        let base_ptr = mapped.pData.cast::<u8>();
                        if !base_ptr.is_null() && pitch >= (src_w as usize) * 4 {
                            for dy in 0..(dst_h as usize) {
                                let sy = (dy * (src_h as usize)) / (dst_h as usize);
                                let row_ptr = unsafe { base_ptr.add(sy * pitch) };
                                let row_slice = unsafe {
                                    std::slice::from_raw_parts(row_ptr, (src_w as usize) * 4)
                                };
                                let dst_row = dy * (dst_w as usize) * 4;
                                for dx in 0..(dst_w as usize) {
                                    let sx = (dx * (src_w as usize)) / (dst_w as usize);
                                    let si = sx * 4;
                                    let di = dst_row + dx * 4;
                                    self.last_rgba[di] = row_slice[si + 2];
                                    self.last_rgba[di + 1] = row_slice[si + 1];
                                    self.last_rgba[di + 2] = row_slice[si];
                                    self.last_rgba[di + 3] = 255;
                                }
                            }
                            self.last_w = dst_w;
                            self.last_h = dst_h;
                        }
                        unsafe { self.context.Unmap(&dst_res, 0) };
                    }
                }
            }
            let _ = frame.Close();
        }

        if self.last_w >= 64 && self.last_h >= 64 && !self.last_rgba.is_empty() {
            Some((self.last_w, self.last_h, self.last_rgba.clone()))
        } else {
            None
        }
    }

    fn grab_rgba_mirror_packet(&mut self, max_edge: u32) -> Option<Vec<u8>> {
        use windows::core::Interface;
        use windows::Graphics::DirectX::DirectXPixelFormat;
        use windows::Win32::Graphics::Direct3D11::{
            ID3D11Resource, ID3D11Texture2D, D3D11_MAPPED_SUBRESOURCE, D3D11_MAP_READ,
        };
        use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
        use windows::Win32::System::WinRT::Direct3D11::IDirect3DDxgiInterfaceAccess;

        let mut latest_frame = None;
        while let Ok(f) = self.frame_pool.TryGetNextFrame() {
            if let Some(prev) = latest_frame.replace(f) {
                let _ = prev.Close();
            }
        }

        // Return None immediately when no fresh frame arrived (do not re-encode/re-send stale frames).
        let frame = latest_frame?;
        let pkt = (|| -> Option<Vec<u8>> {
            let content_sz = frame.ContentSize().ok()?;
            if content_sz.Width < 64 || content_sz.Height < 64 {
                return None;
            }
            if content_sz.Width != self.pool_w || content_sz.Height != self.pool_h {
                if let Ok(dxgi_dev) = self
                    .device
                    .cast::<windows::Win32::Graphics::Dxgi::IDXGIDevice>()
                {
                    if let Ok(insp) = unsafe {
                        windows::Win32::System::WinRT::Direct3D11::CreateDirect3D11DeviceFromDXGIDevice(&dxgi_dev)
                    } {
                        if let Ok(wdev) =
                            insp.cast::<windows::Graphics::DirectX::Direct3D11::IDirect3DDevice>()
                        {
                            let _ = self.frame_pool.Recreate(
                                &wdev,
                                DirectXPixelFormat::B8G8R8A8UIntNormalized,
                                2,
                                content_sz,
                            );
                            self.pool_w = content_sz.Width;
                            self.pool_h = content_sz.Height;
                        }
                    }
                }
            }
            let surface = frame.Surface().ok()?;
            let access: IDirect3DDxgiInterfaceAccess = surface.cast().ok()?;
            let src_tex: ID3D11Texture2D = unsafe { access.GetInterface() }.ok()?;
            let mut desc = windows::Win32::Graphics::Direct3D11::D3D11_TEXTURE2D_DESC::default();
            unsafe { src_tex.GetDesc(&mut desc) };
            if desc.Format != DXGI_FORMAT_B8G8R8A8_UNORM || desc.Width < 64 || desc.Height < 64 {
                return None;
            }
            let src_w = desc
                .Width
                .min(u32::try_from(content_sz.Width).unwrap_or(desc.Width));
            let src_h = desc
                .Height
                .min(u32::try_from(content_sz.Height).unwrap_or(desc.Height));
            let staging = self.ensure_staging(desc.Width, desc.Height)?;
            let dst_res: ID3D11Resource = staging.cast().ok()?;
            let src_res: ID3D11Resource = src_tex.cast().ok()?;
            unsafe { self.context.CopyResource(&dst_res, &src_res) };

            let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
            if unsafe {
                self.context
                    .Map(&dst_res, 0, D3D11_MAP_READ, 0, Some(&mut mapped))
            }
            .is_err()
            {
                return None;
            }
            let pitch = mapped.RowPitch as usize;
            let base_ptr = mapped.pData.cast::<u8>();
            let row_bytes = (src_w as usize).checked_mul(4);
            let mut out_pkt = Vec::new();
            let encoded = if let Some(rb) = row_bytes {
                if !base_ptr.is_null() && pitch >= rb {
                    let src_len = (src_h as usize)
                        .checked_sub(1)
                        .and_then(|r| r.checked_mul(pitch))
                        .and_then(|off| off.checked_add(rb));
                    if let Some(len) = src_len {
                        let src_bgra = unsafe { std::slice::from_raw_parts(base_ptr, len) };
                        crate::window_mirror::scale_bgra_to_rgba_packet(
                            src_bgra,
                            pitch,
                            src_w,
                            src_h,
                            max_edge.max(160),
                            &mut self.x_lut,
                            &mut out_pkt,
                        )
                        .is_some()
                    } else {
                        false
                    }
                } else {
                    false
                }
            } else {
                false
            };
            unsafe { self.context.Unmap(&dst_res, 0) };
            encoded.then_some(out_pkt)
        })();
        let _ = frame.Close();
        pkt
    }
}

impl Drop for WgcWindowCapture {
    fn drop(&mut self) {
        let _ = self.session.Close();
        let _ = self.frame_pool.Close();
    }
}

struct GdiWindowCapture {
    screen_dc: HDC,
    mem_dc: HDC,
    bmp: HBITMAP,
    old_obj: HGDIOBJ,
    dst_dc: HDC,
    dst_bmp: HBITMAP,
    dst_old: HGDIOBJ,
    dst_bits: *mut u8,
    cap_w: i32,
    cap_h: i32,
    dst_w: i32,
    dst_h: i32,
    out_rgba: Vec<u8>,
}

impl GdiWindowCapture {
    fn new() -> Self {
        Self {
            screen_dc: HDC::default(),
            mem_dc: HDC::default(),
            bmp: HBITMAP::default(),
            old_obj: HGDIOBJ::default(),
            dst_dc: HDC::default(),
            dst_bmp: HBITMAP::default(),
            dst_old: HGDIOBJ::default(),
            dst_bits: std::ptr::null_mut(),
            cap_w: 0,
            cap_h: 0,
            dst_w: 0,
            dst_h: 0,
            out_rgba: Vec::new(),
        }
    }

    fn release_dst(&mut self) {
        if !self.dst_dc.0.is_null() {
            if !self.dst_old.0.is_null() {
                unsafe { SelectObject(self.dst_dc, self.dst_old) };
                self.dst_old = HGDIOBJ::default();
            }
            if !self.dst_bmp.0.is_null() {
                let _ = unsafe { DeleteObject(HGDIOBJ(self.dst_bmp.0)) };
                self.dst_bmp = HBITMAP::default();
            }
            let _ = unsafe { DeleteDC(self.dst_dc) };
            self.dst_dc = HDC::default();
        }
        self.dst_bits = std::ptr::null_mut();
        self.dst_w = 0;
        self.dst_h = 0;
    }

    fn release_surface(&mut self) {
        self.release_dst();
        if !self.mem_dc.0.is_null() {
            if !self.old_obj.0.is_null() {
                unsafe { SelectObject(self.mem_dc, self.old_obj) };
                self.old_obj = HGDIOBJ::default();
            }
            if !self.bmp.0.is_null() {
                let _ = unsafe { DeleteObject(HGDIOBJ(self.bmp.0)) };
                self.bmp = HBITMAP::default();
            }
            let _ = unsafe { DeleteDC(self.mem_dc) };
            self.mem_dc = HDC::default();
        }
        if !self.screen_dc.0.is_null() {
            let _ = unsafe { ReleaseDC(HWND::default(), self.screen_dc) };
            self.screen_dc = HDC::default();
        }
        self.cap_w = 0;
        self.cap_h = 0;
    }

    fn ensure_surfaces(&mut self, width: i32, height: i32, target_w: i32, target_h: i32) -> bool {
        use windows::Win32::Graphics::Gdi::CreateDIBSection;

        if self.cap_w != width || self.cap_h != height || self.mem_dc.0.is_null() {
            self.release_surface();
            let screen_dc = unsafe { GetDC(HWND::default()) };
            if screen_dc.is_invalid() {
                return false;
            }
            let mem_dc = unsafe { CreateCompatibleDC(screen_dc) };
            if mem_dc.is_invalid() {
                let _ = unsafe { ReleaseDC(HWND::default(), screen_dc) };
                return false;
            }
            let bmp = unsafe { CreateCompatibleBitmap(screen_dc, width, height) };
            if bmp.is_invalid() {
                let _ = unsafe { DeleteDC(mem_dc) };
                let _ = unsafe { ReleaseDC(HWND::default(), screen_dc) };
                return false;
            }
            let old_obj = unsafe { SelectObject(mem_dc, bmp) };
            self.screen_dc = screen_dc;
            self.mem_dc = mem_dc;
            self.bmp = bmp;
            self.old_obj = old_obj;
            self.cap_w = width;
            self.cap_h = height;
        }

        if self.dst_w != target_w || self.dst_h != target_h || self.dst_dc.0.is_null() {
            self.release_dst();
            let dst_dc = unsafe { CreateCompatibleDC(self.screen_dc) };
            if dst_dc.is_invalid() {
                return false;
            }
            let bmi = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: u32::try_from(std::mem::size_of::<BITMAPINFOHEADER>()).unwrap_or(40),
                    biWidth: target_w,
                    biHeight: -target_h,
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB.0,
                    ..Default::default()
                },
                ..Default::default()
            };
            let mut bits: *mut core::ffi::c_void = std::ptr::null_mut();
            let Ok(dst_bmp) =
                (unsafe { CreateDIBSection(dst_dc, &bmi, DIB_RGB_COLORS, &mut bits, None, 0) })
            else {
                let _ = unsafe { DeleteDC(dst_dc) };
                return false;
            };
            if dst_bmp.is_invalid() || bits.is_null() {
                let _ = unsafe { DeleteDC(dst_dc) };
                return false;
            }
            let dst_old = unsafe { SelectObject(dst_dc, dst_bmp) };
            self.dst_dc = dst_dc;
            self.dst_bmp = dst_bmp;
            self.dst_old = dst_old;
            self.dst_bits = bits.cast::<u8>();
            self.dst_w = target_w;
            self.dst_h = target_h;
            let len = usize::try_from(target_w)
                .ok()
                .and_then(|w| {
                    usize::try_from(target_h)
                        .ok()
                        .and_then(|h| w.checked_mul(h))
                })
                .and_then(|px| px.checked_mul(4))
                .unwrap_or(0);
            self.out_rgba.resize(len, 0);
        }
        true
    }

    fn grab_rgba_scaled(&mut self, hwnd: HWND, max_width: u32) -> Option<(u32, u32, Vec<u8>)> {
        use windows::Win32::Graphics::Gdi::{SetStretchBltMode, StretchBlt, HALFTONE};

        let mut cr = RECT::default();
        if unsafe { GetClientRect(hwnd, &raw mut cr) }.is_err() {
            return None;
        }
        let width = cr.right - cr.left;
        let height = cr.bottom - cr.top;
        if width < 64 || height < 64 || width > 8192 || height > 8192 {
            return None;
        }
        let w_u32 = u32::try_from(width).ok()?;
        let h_u32 = u32::try_from(height).ok()?;
        let cap_max = max_width.max(160);
        let (dst_w, dst_h) = if w_u32 > cap_max {
            let dw = cap_max;
            let dh = (((u64::from(h_u32) * u64::from(dw)) / u64::from(w_u32)) as u32).max(2);
            (dw, dh)
        } else {
            (w_u32, h_u32)
        };
        let dw_i32 = i32::try_from(dst_w).ok()?;
        let dh_i32 = i32::try_from(dst_h).ok()?;

        if !self.ensure_surfaces(width, height, dw_i32, dh_i32) {
            return None;
        }

        let printed = unsafe { PrintWindow(hwnd, self.mem_dc, PRINT_WINDOW_FLAGS(3)) }.as_bool();
        if !printed {
            return None;
        }

        unsafe {
            let _ = SetStretchBltMode(self.dst_dc, HALFTONE);
            if !StretchBlt(
                self.dst_dc,
                0,
                0,
                dw_i32,
                dh_i32,
                self.mem_dc,
                0,
                0,
                width,
                height,
                SRCCOPY,
            )
            .as_bool()
            {
                return None;
            }
        }

        let byte_len = (dst_w as usize)
            .checked_mul(dst_h as usize)?
            .checked_mul(4)?;
        if self.dst_bits.is_null() || self.out_rgba.len() < byte_len {
            return None;
        }
        let src_slice = unsafe { std::slice::from_raw_parts(self.dst_bits, byte_len) };
        for (src, dst) in src_slice
            .as_chunks::<4>()
            .0
            .iter()
            .zip(self.out_rgba.as_chunks_mut::<4>().0.iter_mut())
        {
            dst[0] = src[2];
            dst[1] = src[1];
            dst[2] = src[0];
            dst[3] = 255;
        }
        Some((dst_w, dst_h, self.out_rgba[..byte_len].to_vec()))
    }

    fn grab_rgba_mirror_packet(&mut self, hwnd: HWND, max_edge: u32) -> Option<Vec<u8>> {
        use windows::Win32::Graphics::Gdi::{SetStretchBltMode, StretchBlt, HALFTONE};

        let mut cr = RECT::default();
        if unsafe { GetClientRect(hwnd, &raw mut cr) }.is_err() {
            return None;
        }
        let width = cr.right - cr.left;
        let height = cr.bottom - cr.top;
        if width < 64 || height < 64 || width > 8192 || height > 8192 {
            return None;
        }
        let w_u32 = u32::try_from(width).ok()?;
        let h_u32 = u32::try_from(height).ok()?;
        let cap_max = max_edge.max(160);
        let (dst_w, dst_h) = crate::window_mirror::compute_mirror_dimensions(w_u32, h_u32, cap_max);
        let dw_i32 = i32::try_from(dst_w).ok()?;
        let dh_i32 = i32::try_from(dst_h).ok()?;

        if !self.ensure_surfaces(width, height, dw_i32, dh_i32) {
            return None;
        }

        let printed = unsafe { PrintWindow(hwnd, self.mem_dc, PRINT_WINDOW_FLAGS(3)) }.as_bool();
        if !printed {
            return None;
        }

        unsafe {
            let _ = SetStretchBltMode(self.dst_dc, HALFTONE);
            if !StretchBlt(
                self.dst_dc,
                0,
                0,
                dw_i32,
                dh_i32,
                self.mem_dc,
                0,
                0,
                width,
                height,
                SRCCOPY,
            )
            .as_bool()
            {
                return None;
            }
        }

        let row_bytes = (dst_w as usize).checked_mul(4)?;
        let byte_len = row_bytes.checked_mul(dst_h as usize)?;
        if self.dst_bits.is_null() {
            return None;
        }
        let src_slice = unsafe { std::slice::from_raw_parts(self.dst_bits, byte_len) };
        let mut x_lut = Vec::new();
        let mut out_pkt = Vec::new();
        crate::window_mirror::scale_bgra_to_rgba_packet(
            src_slice,
            row_bytes,
            dst_w,
            dst_h,
            cap_max,
            &mut x_lut,
            &mut out_pkt,
        )?;
        Some(out_pkt)
    }
}

impl Drop for GdiWindowCapture {
    fn drop(&mut self) {
        self.release_surface();
    }
}

/// Hybrid live window mirror grabber: prefers borderless Windows Graphics Capture (Win11+)
/// and falls back cleanly to `PrintWindow` + `StretchBlt(HALFTONE)` target-sized `CreateDIBSection`.
pub struct WindowFrameGrabber {
    wgc: Option<WgcWindowCapture>,
    wgc_failed_hwnd: isize,
    gdi: GdiWindowCapture,
    has_seen_signal: bool,
    startup_blank_count: u8,
}

impl Default for WindowFrameGrabber {
    fn default() -> Self {
        Self::new()
    }
}

impl WindowFrameGrabber {
    pub fn new() -> Self {
        Self {
            wgc: None,
            wgc_failed_hwnd: 0,
            gdi: GdiWindowCapture::new(),
            has_seen_signal: false,
            startup_blank_count: 0,
        }
    }

    pub fn grab_rgba_scaled(
        &mut self,
        cam_hwnd: isize,
        max_width: u32,
    ) -> Option<(u32, u32, Vec<u8>)> {
        if cam_hwnd == 0 || !is_window_valid(cam_hwnd) {
            return None;
        }
        let hwnd = HWND(cam_hwnd as *mut _);
        if unsafe { IsIconic(hwnd).as_bool() } {
            return None;
        }

        if self.wgc.as_ref().is_some_and(|w| w.hwnd != cam_hwnd) {
            self.wgc = None;
            self.has_seen_signal = false;
            self.startup_blank_count = 0;
        }
        if self.wgc.is_none() && self.wgc_failed_hwnd != cam_hwnd {
            match WgcWindowCapture::try_create(cam_hwnd) {
                Some(w) => self.wgc = Some(w),
                None => self.wgc_failed_hwnd = cam_hwnd,
            }
        }

        let frame = if let Some(ref mut wgc) = self.wgc {
            wgc.grab_rgba_scaled(max_width)
                .or_else(|| self.gdi.grab_rgba_scaled(hwnd, max_width))
        } else {
            self.gdi.grab_rgba_scaled(hwnd, max_width)
        }?;

        if !self.has_seen_signal {
            let has_lit = frame
                .2
                .as_chunks::<4>()
                .0
                .iter()
                .step_by(37)
                .any(|px| px[0] > 2 || px[1] > 2 || px[2] > 2);
            if has_lit {
                self.has_seen_signal = true;
            } else if self.startup_blank_count < 15 {
                self.startup_blank_count = self.startup_blank_count.saturating_add(1);
                return None;
            }
        }

        Some(frame)
    }

    pub fn grab_rgba_mirror_packet(&mut self, cam_hwnd: isize, max_edge: u32) -> Option<Vec<u8>> {
        if cam_hwnd == 0 || !is_window_valid(cam_hwnd) {
            return None;
        }
        let hwnd = HWND(cam_hwnd as *mut _);
        if unsafe { IsIconic(hwnd).as_bool() } {
            return None;
        }

        if self.wgc.as_ref().is_some_and(|w| w.hwnd != cam_hwnd) {
            self.wgc = None;
            self.has_seen_signal = false;
            self.startup_blank_count = 0;
        }
        if self.wgc.is_none() && self.wgc_failed_hwnd != cam_hwnd {
            match WgcWindowCapture::try_create(cam_hwnd) {
                Some(w) => self.wgc = Some(w),
                None => self.wgc_failed_hwnd = cam_hwnd,
            }
        }

        // When WGC is active, return None immediately when no new frame arrived instead of
        // re-encoding stale frames or invoking a redundant GDI PrintWindow capture.
        let pkt = if let Some(ref mut wgc) = self.wgc {
            wgc.grab_rgba_mirror_packet(max_edge)
        } else {
            self.gdi.grab_rgba_mirror_packet(hwnd, max_edge)
        }?;

        if !self.has_seen_signal {
            let has_lit = pkt
                .get(6..)
                .unwrap_or(&[])
                .as_chunks::<4>()
                .0
                .iter()
                .step_by(37)
                .any(|px| px[0] > 2 || px[1] > 2 || px[2] > 2);
            if has_lit {
                self.has_seen_signal = true;
            } else if self.startup_blank_count < 15 {
                self.startup_blank_count = self.startup_blank_count.saturating_add(1);
                return None;
            }
        }

        Some(pkt)
    }
}

fn read_window_text(hwnd: HWND) -> String {
    let mut buf = [0u16; 512];
    let len = unsafe { GetWindowTextW(hwnd, &mut buf) };
    if len <= 0 {
        return String::new();
    }
    let slice = &buf[..usize::try_from(len).unwrap_or(0)];
    OsString::from_wide(slice).to_string_lossy().into_owned()
}

fn read_class_name(hwnd: HWND) -> String {
    let mut buf = [0u16; 128];
    let len = unsafe { GetClassNameW(hwnd, &mut buf) };
    if len <= 0 {
        return String::new();
    }
    let slice = &buf[..usize::try_from(len).unwrap_or(0)];
    OsString::from_wide(slice).to_string_lossy().into_owned()
}

fn to_wide_null(s: &str) -> Vec<u16> {
    std::ffi::OsStr::new(s)
        .encode_wide()
        .chain(Some(0))
        .collect()
}

const RUN_REG_SUBKEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const RUN_REG_VALUE: &str = "ScrcpyCamStudio";

pub fn is_windows_autostart_enabled() -> bool {
    use windows::core::PCWSTR;
    use windows::Win32::System::Registry::{
        RegCloseKey, RegOpenKeyExW, RegQueryValueExW, HKEY, HKEY_CURRENT_USER, KEY_READ,
    };

    let subkey = to_wide_null(RUN_REG_SUBKEY);
    let value = to_wide_null(RUN_REG_VALUE);
    let mut hkey = HKEY::default();
    let opened = unsafe {
        RegOpenKeyExW(
            HKEY_CURRENT_USER,
            PCWSTR::from_raw(subkey.as_ptr()),
            0,
            KEY_READ,
            &mut hkey,
        )
    };
    if opened.is_err() {
        return false;
    }
    let mut data_len: u32 = 0;
    let res = unsafe {
        RegQueryValueExW(
            hkey,
            PCWSTR::from_raw(value.as_ptr()),
            None,
            None,
            None,
            Some(&mut data_len),
        )
    };
    let _ = unsafe { RegCloseKey(hkey) };
    res.is_ok() && data_len > 0
}

pub fn set_windows_autostart_enabled(enabled: bool) -> Result<(), String> {
    use windows::core::PCWSTR;
    use windows::Win32::Foundation::ERROR_FILE_NOT_FOUND;
    use windows::Win32::System::Registry::{
        RegCloseKey, RegDeleteValueW, RegOpenKeyExW, RegSetValueExW, HKEY, HKEY_CURRENT_USER,
        KEY_SET_VALUE, REG_SZ,
    };

    let subkey = to_wide_null(RUN_REG_SUBKEY);
    let value = to_wide_null(RUN_REG_VALUE);
    let mut hkey = HKEY::default();
    let opened = unsafe {
        RegOpenKeyExW(
            HKEY_CURRENT_USER,
            PCWSTR::from_raw(subkey.as_ptr()),
            0,
            KEY_SET_VALUE,
            &mut hkey,
        )
    };
    if opened.is_err() {
        return Err(format!("Could not open HKCU Run registry key: {opened:?}"));
    }

    let result = if enabled {
        let exe = std::env::current_exe()
            .map_err(|e| format!("Could not resolve current executable path: {e}"))?;
        let quoted = format!("\"{}\"", exe.to_string_lossy());
        let wide = to_wide_null(&quoted);
        let bytes: Vec<u8> = wide.iter().flat_map(|w| w.to_le_bytes()).collect();
        let st = unsafe {
            RegSetValueExW(
                hkey,
                PCWSTR::from_raw(value.as_ptr()),
                0,
                REG_SZ,
                Some(&bytes),
            )
        };
        if st.is_ok() {
            Ok(())
        } else {
            Err(format!("Failed writing startup registry value: {st:?}"))
        }
    } else {
        let st = unsafe { RegDeleteValueW(hkey, PCWSTR::from_raw(value.as_ptr())) };
        if st.is_ok() || st == ERROR_FILE_NOT_FOUND {
            Ok(())
        } else {
            Err(format!("Failed removing startup registry value: {st:?}"))
        }
    };
    let _ = unsafe { RegCloseKey(hkey) };
    result
}
