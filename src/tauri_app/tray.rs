use super::helpers::{start_session_internal, stop_session_internal};
use super::state::{persist_config_snapshot_blocking, BackendState};
use crate::platform;
use tauri::menu::{Menu, MenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Manager};

fn toggle_main_window(app: &AppHandle, force_show: bool) {
    if let Some(win) = app.get_webview_window("main") {
        let visible = win.is_visible().unwrap_or(true);
        let minimized = win.is_minimized().unwrap_or(false);
        if force_show || !visible || minimized {
            let _ = win.unminimize();
            let _ = win.show();
            let _ = win.set_focus();
        } else {
            let _ = win.hide();
        }
    }
}

pub fn init_tray(app: &tauri::App) -> Result<(), String> {
    let app_handle = app.handle();
    let item_show = MenuItem::with_id(
        app_handle,
        "tray_toggle_show",
        "Show / Hide Studio",
        true,
        None::<&str>,
    )
    .map_err(|e| format!("Tray menu item error: {e}"))?;
    let item_cam = MenuItem::with_id(
        app_handle,
        "tray_toggle_camera",
        "Start / Stop Camera",
        true,
        None::<&str>,
    )
    .map_err(|e| format!("Tray menu item error: {e}"))?;
    let item_vcam = MenuItem::with_id(
        app_handle,
        "tray_toggle_vcam",
        "Toggle OBS Virtual Cam",
        true,
        None::<&str>,
    )
    .map_err(|e| format!("Tray menu item error: {e}"))?;
    let item_quit = MenuItem::with_id(
        app_handle,
        "tray_quit",
        "Quit Scrcpy Cam Studio",
        true,
        None::<&str>,
    )
    .map_err(|e| format!("Tray menu item error: {e}"))?;

    let menu = Menu::with_items(app_handle, &[&item_show, &item_cam, &item_vcam, &item_quit])
        .map_err(|e| format!("Tray menu error: {e}"))?;

    let mut builder = TrayIconBuilder::with_id("main-tray")
        .menu(&menu)
        .tooltip("Scrcpy Cam Studio")
        .show_menu_on_left_click(false);

    if let Some(icon) = app_handle.default_window_icon().cloned() {
        builder = builder.icon(icon);
    }

    let app_tray_click = app_handle.clone();
    let tray = builder
        .on_menu_event(|app_h, ev| match ev.id.as_ref() {
            "tray_toggle_show" => toggle_main_window(app_h, false),
            "tray_toggle_camera" => {
                let h = app_h.clone();
                let st = app_h.state::<BackendState>().inner().clone();
                tauri::async_runtime::spawn(async move {
                    let (running, skip_obs) = {
                        let g = st.inner.lock().await;
                        (g.is_running, g.launched_without_obs)
                    };
                    if running {
                        stop_session_internal(&h, &st).await;
                    } else {
                        let _ = start_session_internal(&h, &st, skip_obs).await;
                    }
                });
            }
            "tray_toggle_vcam" => {
                let st = app_h.state::<BackendState>().inner().clone();
                tauri::async_runtime::spawn(async move {
                    if st.obs_ws.is_connected() {
                        let _ = st.obs_ws.toggle_virtual_cam().await;
                    }
                });
            }
            "tray_quit" => {
                let h = app_h.clone();
                let st = app_h.state::<BackendState>().inner().clone();
                st.tray_force_quit
                    .store(true, std::sync::atomic::Ordering::Release);
                if st
                    .closing_in_progress
                    .swap(true, std::sync::atomic::Ordering::AcqRel)
                {
                    return;
                }
                tauri::async_runtime::spawn(async move {
                    platform::clear_host_dock_lock();
                    let config_snap = {
                        let mut g = st.inner.lock().await;
                        g.tray_force_quit = true;
                        g.user_requested_stop = true;
                        if let Some(flag) = g.reconnect_cancel.take() {
                            flag.store(true, std::sync::atomic::Ordering::SeqCst);
                        }
                        if let Some(flag) = g.export_cancel.take() {
                            flag.store(true, std::sync::atomic::Ordering::SeqCst);
                        }
                        if let Some(flag) = g.qr_cancel.take() {
                            flag.store(true, std::sync::atomic::Ordering::SeqCst);
                        }
                        if let Some(mut handle) = g.mdns_handle.take() {
                            handle.stop();
                        }
                        if let Some(mut qr) = g.active_qr.take() {
                            qr.zeroize();
                        }
                        g.take_config_snapshot()
                    };
                    if let Some((cfg, gen)) = config_snap {
                        let _ = tokio::task::spawn_blocking(move || {
                            persist_config_snapshot_blocking(cfg, gen, true);
                        })
                        .await;
                    }
                    st.window_mirror_mgr.stop().await;
                    st.photo_stream_mgr.stop().await;
                    st.scrcpy_mgr.stop().await;
                    st.obs_ws.disconnect().await;
                    h.exit(0);
                });
            }
            _ => {}
        })
        .on_tray_icon_event(move |_tray, ev| match ev {
            TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            }
            | TrayIconEvent::DoubleClick {
                button: MouseButton::Left,
                ..
            } => toggle_main_window(&app_tray_click, true),
            _ => {}
        })
        .build(app_handle)
        .map_err(|e| format!("Failed building tray icon: {e}"))?;

    app.manage(tray);
    Ok(())
}
