use super::helpers::{start_session_internal, stop_session_internal};
use super::state::BackendState;
use crate::models::HotkeyConfig;
use serde_json::json;
use tauri::{AppHandle, Emitter, Manager};
use tauri_plugin_global_shortcut::{GlobalShortcutExt, ShortcutState};

#[derive(Clone, Copy)]
enum HotkeyAction {
    StartStop,
    SnapPhoto,
    ToggleObsVcam,
    ToggleObsRecord,
    ApplyShot(usize),
}

fn dispatch_hotkey_action(app: &AppHandle, action: HotkeyAction) {
    match action {
        HotkeyAction::StartStop => {
            let h = app.clone();
            let st = app.state::<BackendState>().inner().clone();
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
        HotkeyAction::SnapPhoto => {
            let _ = app.emit("studio://hotkey-action", json!({ "action": "snap_photo" }));
        }
        HotkeyAction::ToggleObsVcam => {
            let h = app.clone();
            let st = app.state::<BackendState>().inner().clone();
            tauri::async_runtime::spawn(async move {
                if st.obs_ws.is_connected() {
                    let active = st.obs_ws.toggle_virtual_cam().await.ok();
                    let _ = h.emit(
                        "studio://hotkey-action",
                        json!({ "action": "toggle_obs_vcam", "active": active }),
                    );
                }
            });
        }
        HotkeyAction::ToggleObsRecord => {
            let h = app.clone();
            let st = app.state::<BackendState>().inner().clone();
            tauri::async_runtime::spawn(async move {
                if st.obs_ws.is_connected() {
                    let active = st.obs_ws.toggle_record().await.ok();
                    let _ = h.emit(
                        "studio://hotkey-action",
                        json!({ "action": "toggle_obs_record", "active": active }),
                    );
                }
            });
        }
        HotkeyAction::ApplyShot(index) => {
            let _ = app.emit(
                "studio://hotkey-action",
                json!({ "action": "apply_shot", "index": index }),
            );
        }
    }
}

/// Registers configured global hotkeys individually so one collision never blocks others or startup.
/// Returns a list of human-readable warnings for combos that failed to register.
pub fn register_all_hotkeys(app: &AppHandle, cfg: &HotkeyConfig) -> Vec<String> {
    let plugin_ready = app
        .try_state::<BackendState>()
        .map(|st| {
            st.global_shortcuts_ready
                .load(std::sync::atomic::Ordering::Acquire)
        })
        .unwrap_or(false);
    if !plugin_ready {
        return if cfg.enabled {
            vec!["Global shortcuts plugin is not active in this session.".to_string()]
        } else {
            Vec::new()
        };
    }
    let gs = app.global_shortcut();
    let _ = gs.unregister_all();
    if !cfg.enabled {
        return Vec::new();
    }

    let bindings: [(&str, &str, HotkeyAction); 8] = [
        (
            "Start / Stop Camera",
            &cfg.start_stop,
            HotkeyAction::StartStop,
        ),
        ("Snap Photo", &cfg.snap_photo, HotkeyAction::SnapPhoto),
        (
            "Toggle OBS Virtual Cam",
            &cfg.toggle_obs_vcam,
            HotkeyAction::ToggleObsVcam,
        ),
        (
            "Toggle OBS Record",
            &cfg.toggle_obs_record,
            HotkeyAction::ToggleObsRecord,
        ),
        ("Framing Shot 1", &cfg.shot_1, HotkeyAction::ApplyShot(0)),
        ("Framing Shot 2", &cfg.shot_2, HotkeyAction::ApplyShot(1)),
        ("Framing Shot 3", &cfg.shot_3, HotkeyAction::ApplyShot(2)),
        ("Framing Shot 4", &cfg.shot_4, HotkeyAction::ApplyShot(3)),
    ];

    let mut warnings = Vec::new();
    for (label, raw_combo, action) in bindings {
        let combo = raw_combo.trim();
        if combo.is_empty() {
            continue;
        }
        if let Err(err) = gs.on_shortcut(combo, move |app_h, _sc, ev| {
            if ev.state == ShortcutState::Pressed {
                dispatch_hotkey_action(app_h, action);
            }
        }) {
            warnings.push(format!("{label} ({combo}): {err}"));
        }
    }
    warnings
}
