//! 系统托盘：模式切换、系统代理、TUN、策略组节点子菜单、延迟测试、终端代理命令、实时网速。

use crate::commands;
use crate::state::AppState;
use serde_json::Value;
use std::time::Duration;
use tauri::menu::{CheckMenuItem, IsMenuItem, Menu, MenuItem, PredefinedMenuItem, Submenu};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Emitter, Manager, Wry};

const SEP: char = '\u{1}';

pub fn show_main(app: &AppHandle) {
    crate::window::show(app);
}

fn http() -> reqwest::Client {
    reqwest::Client::builder().no_proxy().timeout(Duration::from_secs(8)).build().expect("HTTP 客户端")
}

/// 读取策略组（按配置顺序，只取手动选择组）
async fn selector_groups(state: &AppState) -> Vec<(String, String, Vec<String>)> {
    if !crate::core::is_alive(state) {
        return vec![];
    }
    let s = state.settings();
    let Ok(resp) = http().get(format!("http://127.0.0.1:{}/proxies", s.controller_port)).bearer_auth(&s.secret).send().await else {
        return vec![];
    };
    let v: Value = resp.json().await.unwrap_or_default();
    let proxies = &v["proxies"];
    let order: Vec<String> = proxies["GLOBAL"]["all"].as_array().map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect()).unwrap_or_default();
    order
        .into_iter()
        .filter(|n| proxies[n]["type"] == "Selector" && !proxies[n]["hidden"].as_bool().unwrap_or(false))
        .map(|n| {
            let now = proxies[&n]["now"].as_str().unwrap_or_default().to_string();
            let all = proxies[&n]["all"].as_array().map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect()).unwrap_or_default();
            (n, now, all)
        })
        .collect()
}

fn build_menu(app: &AppHandle, groups: &[(String, String, Vec<String>)]) -> tauri::Result<Menu<Wry>> {
    let s = app.state::<AppState>().settings();
    let show = MenuItem::with_id(app, "show", "打开主界面", true, None::<&str>)?;
    let rule = CheckMenuItem::with_id(app, "mode:rule", "规则模式", true, s.mode == "rule", None::<&str>)?;
    let global = CheckMenuItem::with_id(app, "mode:global", "全局模式", true, s.mode == "global", None::<&str>)?;
    let direct = CheckMenuItem::with_id(app, "mode:direct", "直连模式", true, s.mode == "direct", None::<&str>)?;
    let sysproxy = CheckMenuItem::with_id(app, "sysproxy", "系统代理", true, s.system_proxy, None::<&str>)?;
    let tun = CheckMenuItem::with_id(app, "tun", "虚拟网卡 (TUN)", true, s.tun_enabled, None::<&str>)?;
    let copy_env = MenuItem::with_id(app, "copy-env", "复制终端代理命令", true, None::<&str>)?;
    let restart = MenuItem::with_id(app, "restart", "重启内核", true, None::<&str>)?;
    let quit = MenuItem::with_id(app, "quit", "退出 AuraClash", true, Some("CmdOrCtrl+Q"))?;

    let mut group_menus: Vec<Submenu<Wry>> = vec![];
    if s.tray_proxy_groups {
        for (name, now, all) in groups.iter().take(12) {
            let sub = Submenu::with_id(app, format!("group:{name}"), format!("{name}  ·  {now}"), true)?;
            for node in all.iter().take(80) {
                sub.append(&CheckMenuItem::with_id(app, format!("proxy:{name}{SEP}{node}"), node, true, node == now, None::<&str>)?)?;
            }
            sub.append(&PredefinedMenuItem::separator(app)?)?;
            sub.append(&MenuItem::with_id(app, format!("delay:{name}"), "测试延迟", true, None::<&str>)?)?;
            group_menus.push(sub);
        }
    }

    let sep1 = PredefinedMenuItem::separator(app)?;
    let sep2 = PredefinedMenuItem::separator(app)?;
    let sep3 = PredefinedMenuItem::separator(app)?;
    let sep4 = PredefinedMenuItem::separator(app)?;
    let mut items: Vec<&dyn IsMenuItem<Wry>> = vec![&show, &sep1, &rule, &global, &direct, &sep2];
    for g in &group_menus {
        items.push(g);
    }
    if !group_menus.is_empty() {
        items.push(&sep3);
    }
    items.extend([&sysproxy as &dyn IsMenuItem<Wry>, &tun, &copy_env, &sep4, &restart, &quit]);
    Menu::with_items(app, &items)
}

fn tray_icon(app: &AppHandle) -> tauri::image::Image<'static> {
    let path = app.state::<AppState>().settings().tray_icon;
    if !path.is_empty() {
        if let Ok(img) = tauri::image::Image::from_path(&path) {
            return img.to_owned();
        }
    }
    tauri::image::Image::from_bytes(include_bytes!("../icons/tray.png")).expect("内置托盘图标").to_owned()
}

pub fn create(app: &AppHandle) -> tauri::Result<()> {
    let menu = build_menu(app, &[])?;
    let custom = !app.state::<AppState>().settings().tray_icon.is_empty();
    TrayIconBuilder::with_id("main")
        .icon(tray_icon(app))
        .icon_as_template(cfg!(target_os = "macos") && !custom)
        .tooltip("AuraClash")
        .menu(&menu)
        .show_menu_on_left_click(cfg!(target_os = "macos"))
        .on_menu_event(|app, event| on_menu(app.clone(), event.id().as_ref().to_string()))
        .on_tray_icon_event(|tray, event| {
            if cfg!(not(target_os = "macos")) {
                if let TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. } = event {
                    show_main(tray.app_handle());
                }
            }
        })
        .build(app)?;
    spawn_speed_task(app.clone());
    Ok(())
}

fn on_menu(app: AppHandle, id: String) {
    match id.as_str() {
        "show" => show_main(&app),
        "quit" => app.exit(0),
        "copy-env" => {
            let s = app.state::<AppState>().settings();
            let shell = if cfg!(windows) { "powershell" } else { "bash" };
            let _ = app.emit("copy-text", crate::system::env_command(&s, shell));
            show_main(&app);
        }
        _ => {
            tauri::async_runtime::spawn(async move {
                let state = app.state::<AppState>();
                let s = state.settings();
                if let Some(rest) = id.strip_prefix("proxy:") {
                    if let Some((group, node)) = rest.split_once(SEP) {
                        if let Err(e) = commands::select_proxy_inner(&app, group, node).await {
                            let _ = app.emit("core-error", e);
                        }
                    }
                    refresh(&app);
                    return;
                }
                if let Some(group) = id.strip_prefix("delay:") {
                    let url = format!("http://127.0.0.1:{}/group/{}/delay?url={}&timeout={}", s.controller_port, urlencode(group), urlencode(&s.test_url), s.test_timeout_ms);
                    let _ = http().get(url).bearer_auth(&s.secret).timeout(Duration::from_secs(30)).send().await;
                    let _ = app.emit("proxies-changed", ());
                    refresh(&app);
                    return;
                }
                let patch = match id.as_str() {
                    "mode:rule" | "mode:global" | "mode:direct" => serde_json::json!({ "mode": &id[5..] }),
                    "sysproxy" => serde_json::json!({ "systemProxy": !s.system_proxy }),
                    "tun" => serde_json::json!({ "tunEnabled": !s.tun_enabled }),
                    "restart" => {
                        let _ = commands::restart_core_inner(&app).await;
                        refresh(&app);
                        return;
                    }
                    _ => return,
                };
                if let Err(e) = commands::apply_patch(&app, patch).await {
                    let _ = app.emit("core-error", format!("托盘操作失败：{e}"));
                }
                refresh(&app);
            });
        }
    }
}

pub fn urlencode(s: &str) -> String {
    percent_encoding::utf8_percent_encode(s, percent_encoding::NON_ALPHANUMERIC).to_string()
}

/// 重新生成托盘菜单（包含最新的策略组与节点）
pub fn refresh(app: &AppHandle) {
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        let groups = selector_groups(&app.state::<AppState>()).await;
        let handle = app.clone();
        let _ = app.run_on_main_thread(move || {
            if let (Some(tray), Ok(menu)) = (handle.tray_by_id("main"), build_menu(&handle, &groups)) {
                let _ = tray.set_menu(Some(menu));
                let custom = !handle.state::<AppState>().settings().tray_icon.is_empty();
                let _ = tray.set_icon(Some(tray_icon(&handle)));
                let _ = tray.set_icon_as_template(cfg!(target_os = "macos") && !custom);
            }
        });
    });
}

pub fn format_rate(n: f64) -> String {
    const U: [&str; 4] = ["B", "K", "M", "G"];
    let mut v = n;
    let mut i = 0;
    while v >= 1000.0 && i < 3 {
        v /= 1024.0;
        i += 1;
    }
    if i == 0 {
        format!("{v:.0}{}", U[i])
    } else if v < 10.0 {
        format!("{v:.1}{}", U[i])
    } else {
        format!("{v:.0}{}", U[i])
    }
}

/// 在菜单栏/托盘提示中显示实时网速（读取控制器 /traffic 流）
fn spawn_speed_task(app: AppHandle) {
    tauri::async_runtime::spawn(async move {
        loop {
            tokio::time::sleep(Duration::from_secs(1)).await;
            let state = app.state::<AppState>();
            let s = state.settings();
            let Some(tray) = app.tray_by_id("main") else { continue };
            if !s.tray_speed || !crate::core::is_alive(&state) {
                let _ = tray.set_title(None::<&str>);
                continue;
            }
            let client = reqwest::Client::builder().no_proxy().build().expect("HTTP 客户端");
            let Ok(mut resp) = client.get(format!("http://127.0.0.1:{}/traffic", s.controller_port)).bearer_auth(&s.secret).send().await else { continue };
            let mut buf = String::new();
            while let Ok(Some(chunk)) = resp.chunk().await {
                buf.push_str(&String::from_utf8_lossy(&chunk));
                while let Some(pos) = buf.find('\n') {
                    let line: String = buf.drain(..=pos).collect();
                    if let Ok(v) = serde_json::from_str::<Value>(line.trim()) {
                        let up = v["up"].as_f64().unwrap_or(0.0);
                        let down = v["down"].as_f64().unwrap_or(0.0);
                        let text = format!("↓{} ↑{}", format_rate(down), format_rate(up));
                        let _ = tray.set_tooltip(Some(format!("AuraClash  {text}")));
                        if cfg!(target_os = "macos") {
                            let _ = tray.set_title(Some(text));
                        }
                    }
                }
                if !app.state::<AppState>().settings().tray_speed {
                    let _ = tray.set_title(None::<&str>);
                    break;
                }
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rates() {
        assert_eq!(format_rate(0.0), "0B");
        assert_eq!(format_rate(1536.0), "1.5K");
        assert_eq!(format_rate(25.0 * 1024.0 * 1024.0), "25M");
    }
}
