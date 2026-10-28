//! 全局快捷键：按设置注册，触发托盘同等操作。

use crate::state::AppState;
use std::str::FromStr;
use std::sync::Mutex;
use tauri::{AppHandle, Emitter, Manager};
use tauri_plugin_global_shortcut::{GlobalShortcutExt, Shortcut, ShortcutState};

#[derive(Default)]
pub struct Bindings(pub Mutex<Vec<(Shortcut, String)>>);

/// 按当前设置重新注册全部快捷键，返回无法注册的项
pub fn register_all(app: &AppHandle) -> Vec<String> {
    let gs = app.global_shortcut();
    let _ = gs.unregister_all();
    let mut bound = vec![];
    let mut failed = vec![];
    for (action, accel) in app.state::<AppState>().settings().hotkeys {
        if accel.trim().is_empty() {
            continue;
        }
        match Shortcut::from_str(&accel) {
            Ok(sc) => match gs.register(sc) {
                Ok(()) => bound.push((sc, action)),
                Err(e) => failed.push(format!("{accel}（{e}）")),
            },
            Err(_) => failed.push(format!("{accel}（格式无效）")),
        }
    }
    if let Some(b) = app.try_state::<Bindings>() {
        *b.0.lock().unwrap() = bound;
    }
    failed
}

pub fn handle(app: &AppHandle, shortcut: &Shortcut, state: ShortcutState) {
    if state != ShortcutState::Pressed {
        return;
    }
    let action = app.state::<Bindings>().0.lock().unwrap().iter().find(|(s, _)| s == shortcut).map(|(_, a)| a.clone());
    let Some(action) = action else { return };
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        let s = app.state::<AppState>().settings();
        let patch = match action.as_str() {
            "toggle_window" => {
                let handle = app.clone();
                let _ = app.run_on_main_thread(move || crate::window::toggle(&handle));
                return;
            }
            "toggle_system_proxy" => serde_json::json!({ "systemProxy": !s.system_proxy }),
            "toggle_tun" => serde_json::json!({ "tunEnabled": !s.tun_enabled }),
            "mode_rule" => serde_json::json!({ "mode": "rule" }),
            "mode_global" => serde_json::json!({ "mode": "global" }),
            "mode_direct" => serde_json::json!({ "mode": "direct" }),
            "test_latency" => {
                let _ = app.emit("hotkey-test-latency", ());
                return;
            }
            _ => return,
        };
        if let Err(e) = crate::commands::apply_patch(&app, patch).await {
            let _ = app.emit("core-error", format!("快捷键操作失败：{e}"));
        }
    });
}
