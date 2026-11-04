//! 主窗口：显示/隐藏、轻量模式（关闭时销毁界面以节省内存）、macOS 隐藏 Dock 图标。

use crate::state::AppState;
use tauri::{AppHandle, Manager, WebviewWindowBuilder};

pub fn show(app: &AppHandle) {
    apply_dock(app, true);
    if let Some(w) = app.get_webview_window("main") {
        #[cfg(desktop)]
        let _ = w.unminimize();
        let _ = w.show();
        let _ = w.set_focus();
        return;
    }
    // 轻量模式下窗口已被销毁，按配置重新创建
    if let Some(cfg) = app.config().app.windows.iter().find(|w| w.label == "main") {
        match WebviewWindowBuilder::from_config(app, cfg).and_then(|b| b.build()) {
            Ok(w) => {
                let _ = w.set_focus();
            }
            Err(e) => log::error!("重新创建主窗口失败: {e}"),
        }
    }
}

pub fn toggle(app: &AppHandle) {
    match app.get_webview_window("main") {
        Some(w) if w.is_visible().unwrap_or(false) && w.is_focused().unwrap_or(false) => hide(app),
        _ => show(app),
    }
}

/// 隐藏主窗口；轻量模式下直接销毁 WebView
pub fn hide(app: &AppHandle) {
    let lightweight = app.state::<AppState>().settings().lightweight;
    if let Some(w) = app.get_webview_window("main") {
        if lightweight {
            let _ = w.destroy();
        } else {
            let _ = w.hide();
        }
    }
    apply_dock(app, false);
}

/// macOS：开启“隐藏 Dock 图标”后，窗口隐藏时不占用 Dock
pub fn apply_dock(app: &AppHandle, visible: bool) {
    #[cfg(target_os = "macos")]
    {
        let hide_dock = app.state::<AppState>().settings().hide_dock;
        let policy = if hide_dock && !visible { tauri::ActivationPolicy::Accessory } else { tauri::ActivationPolicy::Regular };
        let _ = app.set_activation_policy(policy);
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (app, visible);
    }
}
