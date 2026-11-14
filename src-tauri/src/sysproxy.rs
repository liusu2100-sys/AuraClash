//! 系统代理开关（Windows 注册表 / macOS networksetup / Linux gsettings）。

use crate::state::AppState;
#[cfg(not(any(target_os = "android", target_os = "ios")))]
use sysproxy::Sysproxy;

fn set(enable: bool, port: u16, bypass: &str) -> Result<(), String> {
    #[cfg(any(target_os = "android", target_os = "ios"))]
    {
        let _ = (enable, port, bypass);
        return Err("Android 不使用系统代理".into());
    }
    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    {
        let sp = Sysproxy { enable, host: "127.0.0.1".into(), port, bypass: bypass.into() };
        sp.set_system_proxy().map_err(|e| format!("设置系统代理失败: {e}"))
    }
}

/// 根据设置同步系统代理状态（普通代理或 PAC 自动代理）
pub fn apply(state: &AppState) -> Result<(), String> {
    if crate::proxy_lease::testing(state) { return Ok(()) }
    let s = state.settings();
    let mut owned = state.sysproxy_owned.lock().unwrap();
    let pac_url = format!("http://127.0.0.1:{}/pac", crate::system::pac_port(&s));
    if s.system_proxy {
        if s.pac_enabled {
            set(false, s.mixed_port, &s.proxy_bypass)?;
            crate::system::set_pac(true, &pac_url)?;
        } else {
            let _ = crate::system::set_pac(false, &pac_url);
            set(true, s.mixed_port, &s.proxy_bypass)?;
        }
        *owned = true;
    } else if *owned || points_to_us(s.mixed_port) {
        set(false, s.mixed_port, &s.proxy_bypass)?;
        let _ = crate::system::set_pac(false, &pac_url);
        *owned = false;
    }
    Ok(())
}

/// 系统代理守卫：每 5 秒检查一次，被其他程序改掉后自动恢复
pub fn spawn_guard(app: tauri::AppHandle) {
    use tauri::{Emitter, Manager};
    tauri::async_runtime::spawn(async move {
        loop {
            tokio::time::sleep(std::time::Duration::from_secs(5)).await;
            let state = app.state::<AppState>();
            // Verified sessions stop on lost ownership; never fight another proxy application's settings.
            if state.connection.lease.lock().unwrap().is_some() { continue; }
            let s = state.settings();
            if !(s.system_proxy && s.sysproxy_guard && !s.pac_enabled) || !crate::core::is_alive(&state) {
                continue;
            }
            if !points_to_us(s.mixed_port) {
                match apply(&state) {
                    Ok(()) => {
                        log::info!("系统代理被修改，已自动恢复");
                        let _ = app.emit("sysproxy-restored", ());
                    }
                    Err(e) => {
                        let _ = app.emit("core-error", format!("系统代理守卫恢复失败：{e}"));
                    }
                }
            }
        }
    });
}

fn points_to_us(port: u16) -> bool {
    #[cfg(any(target_os = "android", target_os = "ios"))]
    {
        let _ = port;
        false
    }
    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    {
        Sysproxy::get_system_proxy().map(|p| p.enable && p.port == port && (p.host == "127.0.0.1" || p.host == "localhost")).unwrap_or(false)
    }
}

/// 退出时清理本程序设置的系统代理
pub fn clear_if_owned(state: &AppState) {
    match crate::proxy_lease::restore(state) {
        Ok(true) => return,
        Err(e) => { log::error!("恢复系统代理快照失败: {e}"); return; }
        Ok(false) => {}
    }
    if crate::proxy_lease::testing(state) { return; }
    let s = state.settings();
    if *state.sysproxy_owned.lock().unwrap() || points_to_us(s.mixed_port) {
        let _ = set(false, s.mixed_port, &s.proxy_bypass);
    }
    if s.pac_enabled && *state.sysproxy_owned.lock().unwrap() {
        let _ = crate::system::set_pac(false, "");
    }
    // 清理后就不再归本程序管，之后用户自己设的代理不能被再次清掉
    *state.sysproxy_owned.lock().unwrap() = false;
}

/// 当前系统代理是否指向本程序（用于界面显示被其他软件篡改的情况）
pub fn status(state: &AppState) -> bool {
    if crate::proxy_lease::testing(state) { return state.settings().system_proxy }
    points_to_us(state.settings().mixed_port)
}
