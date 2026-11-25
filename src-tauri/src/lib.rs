//! AuraClash 桌面端后端入口。

pub mod account;
#[cfg(desktop)]
pub mod app_update;
#[cfg(not(desktop))]
#[path = "app_update_mobile.rs"]
pub mod app_update;
pub mod aurasub;
pub mod commands;
pub mod connection;
pub mod protection;
pub mod guard;
pub mod isolation;
pub mod endpoints;
pub mod lease;
pub mod proxy_lease;
pub mod config;
#[cfg(desktop)]
pub mod hotkeys;
#[cfg(not(desktop))]
#[path = "hotkeys_mobile.rs"]
pub mod hotkeys;
pub mod window;
pub mod extend;
pub mod core;
pub mod panel;
pub mod profiles;
pub mod secure_store;
pub mod settings;
pub mod state;
pub mod traffic;
pub mod sysproxy;
pub mod system;
#[cfg(desktop)]
pub mod tray;
#[cfg(not(desktop))]
#[path = "tray_mobile.rs"]
pub mod tray;

use state::{AppState, Dirs};
use std::time::Duration;
use tauri::{Emitter, Manager, RunEvent, WindowEvent};

/// 处理 clash://install-config?url=...&name=... 深链接：交给界面确认后导入
#[cfg(desktop)]
fn handle_deep_links(app: &tauri::AppHandle, urls: Vec<String>) {
    for raw in urls {
        let Ok(u) = url::Url::parse(&raw) else { continue };
        if !matches!(u.scheme(), "clash" | "clash-meta" | "mihomo" | "auraclash") || u.host_str() != Some("install-config") {
            continue;
        }
        let q: std::collections::HashMap<String, String> = u.query_pairs().into_owned().collect();
        if let Some(sub) = q.get("url") {
            tray::show_main(app);
            let _ = app.emit("deep-link-import", serde_json::json!({ "url": sub, "name": q.get("name") }));
        }
    }
}

/// 后台定时更新远程订阅
fn spawn_auto_update(app: tauri::AppHandle) {
    tauri::async_runtime::spawn(async move {
        loop {
            tokio::time::sleep(Duration::from_secs(300)).await;
            let state = app.state::<AppState>();
            let global = state.settings().profile_update_minutes as i64 * 60;
            let due: Vec<String> = state
                .profiles
                .lock()
                .unwrap()
                .items
                .iter()
                .filter(|p| {
                    let interval = if p.update_minutes > 0 { p.update_minutes as i64 * 60 } else { global };
                    p.kind != "local" && interval > 0 && profiles::now() - p.updated_at > interval
                })
                .map(|p| p.id.clone())
                .collect();
            for id in due {
                if let Err(e) = commands::update_profile_inner(&app, &id).await {
                    log::warn!("自动更新配置 {id} 失败: {e}");
                }
            }
        }
    });
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    #[cfg_attr(not(desktop), allow(unused_mut))]
    let mut builder = tauri::Builder::default();

    #[cfg(desktop)]
    {
        builder = builder
            .plugin(tauri_plugin_single_instance::init(|app, args, _cwd| {
                tray::show_main(app);
                handle_deep_links(app, args.into_iter().filter(|a| a.contains("://")).collect());
            }))
            .plugin(tauri_plugin_autostart::init(tauri_plugin_autostart::MacosLauncher::LaunchAgent, Some(vec!["--silent"])))
            .plugin(tauri_plugin_global_shortcut::Builder::new().with_handler(|app, shortcut, event| hotkeys::handle(app, shortcut, event.state())).build())
            .plugin(tauri_plugin_updater::Builder::new().build());
    }

    builder
        .plugin(tauri_plugin_deep_link::init())
        .plugin(tauri_plugin_process::init())
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .setup(|app| {
            let root = app.path().app_data_dir()?;
            let dirs = Dirs::new(root)?;
            app.manage(AppState::load(dirs));
            connection::init(app.handle());
            #[cfg(not(desktop))]
            {
                let state = app.state::<AppState>();
                state.status.lock().unwrap().error = Some("Android 版尚未接入虚拟网卡，内核先不启动".into());
            }
            #[cfg(desktop)]
            app.manage(hotkeys::Bindings::default());
            app.manage(app_update::UpdateState::default());
            #[cfg(desktop)]
            tray::create(app.handle())?;
            #[cfg(desktop)]
            {
                let failed = hotkeys::register_all(app.handle());
                if !failed.is_empty() {
                    log::warn!("快捷键注册失败: {failed:?}");
                }
                use tauri_plugin_deep_link::DeepLinkExt;
                #[cfg(any(windows, target_os = "linux"))]
                let _ = app.deep_link().register_all();
                let handle = app.handle().clone();
                app.deep_link().on_open_url(move |event| handle_deep_links(&handle, event.urls().iter().map(|u| u.to_string()).collect()));
                if let Ok(Some(urls)) = app.deep_link().get_current() {
                    handle_deep_links(app.handle(), urls.iter().map(|u| u.to_string()).collect());
                }
            }
            #[cfg(desktop)]
            {
                system::spawn_pac_server(app.handle().clone());
                sysproxy::spawn_guard(app.handle().clone());
                commands::spawn_core_monitor(app.handle().clone());
                protection::spawn_monitor(app.handle().clone());
                isolation::init(app.handle());
            }

            let state = app.state::<AppState>();
            let silent = state.settings().silent_start || std::env::args().any(|a| a == "--silent");
            if silent {
                window::hide(app.handle());
            }

            #[cfg(desktop)]
            {
                let handle = app.handle().clone();
                tauri::async_runtime::spawn(async move {
                    // 隔离开着：普通内核不启动，也不用报错，界面上有隔离的状态
                    if handle.state::<AppState>().isolation.active() {
                        return;
                    }
                    if let Err(e) = commands::restart_core_inner(&handle).await {
                        log::error!("内核启动失败: {e}");
                        let _ = handle.emit("core-error", e);
                    }
                });
            }
            spawn_auto_update(app.handle().clone());
            panel::spawn_reporter(app.handle().clone());
            account::init(app.handle());
            Ok(())
        })
        .on_window_event(|window, event| {
            if let WindowEvent::Focused(true) = event {
                account::refresh_on_focus(window.app_handle());
            }
            if let WindowEvent::CloseRequested { api, .. } = event {
                let s = window.app_handle().state::<AppState>().settings();
                if s.close_to_tray {
                    // 轻量模式让窗口真正关闭（销毁 WebView），其余情况仅隐藏
                    if !s.lightweight {
                        api.prevent_close();
                        let _ = window.hide();
                    }
                    window::apply_dock(window.app_handle(), false);
                }
            }
        })
        .invoke_handler(tauri::generate_handler![
            connection::connection_status,
            protection::protection_status,
            guard::guard_service_status,
            guard::install_guard_service,
            guard::recover_guard_service,
            guard::uninstall_guard_service,
            protection::protection_candidates,
            protection::enable_protection,
            protection::disable_protection,
            protection::strict::disable_strict_protection,
            isolation::isolation_status,
            isolation::isolation_candidates,
            isolation::isolation_enable,
            isolation::isolation_disable,
            isolation::isolation_retry,
            isolation::isolation_set_nodes,
            isolation::isolation_set_lan,
            isolation::isolation_authorize,
            isolation::isolation_recover,
            connection::connect_proxy,
            connection::disconnect_proxy,
            app_update::check_app_update,
            app_update::install_app_update,
            account::account_status,
            account::account_config,
            account::account_login,
            account::account_register,
            account::account_forgot,
            account::account_change_password,
            account::account_change_email,
            account::account_send_verify_mail,
            account::account_redeem,
            account::account_web_url,
            account::account_refresh,
            account::account_devices,
            account::account_activate,
            account::account_network_grant,
            account::account_revoke_device,
            account::account_logout,
            account::account_dismiss_notice,
            commands::set_panel_consent,
            commands::report_panel,
            commands::dismiss_panel_notice,
            commands::get_runtime_info,
            commands::get_settings,
            commands::patch_settings,
            commands::get_core_status,
            commands::restart_core,
            commands::stop_core,
            commands::get_core_log,
            commands::list_profiles,
            commands::import_profile,
            commands::create_local_profile,
            commands::update_profile,
            commands::delete_profile,
            commands::activate_profile,
            commands::read_profile,
            commands::save_profile,
            commands::update_profile_options,
            commands::reorder_profiles,
            commands::get_extend,
            commands::save_extend,
            commands::get_notices,
            commands::get_runtime_config,
            commands::profile_proxies,
            commands::profile_delay,
            commands::aurasub_get,
            commands::aurasub_save,
            commands::aurasub_preview,
            commands::aurasub_apply,
            commands::list_mixins,
            commands::get_rule_sources,
            commands::add_user_rule,
            commands::set_user_rules,
            commands::grant_tun_permission,
            commands::restart_as_admin,
            commands::select_proxy,
            commands::refresh_tray,
            commands::set_relay_chain,
            commands::network_interfaces,
            commands::env_command,
            commands::register_hotkeys,
            commands::hotkey_actions,
            commands::open_dir,
            commands::write_text_file,
            commands::read_text_file,
            commands::backup_local,
            commands::restore_local,
            commands::webdav_backup,
            commands::webdav_list,
            commands::webdav_restore,
            commands::webdav_delete,
            commands::open_data_dir,
        ])
        .build(tauri::generate_context!())
        .expect("AuraClash 启动失败")
        .run(|app, event| match event {
            // 所有窗口关闭（轻量模式）时保持托盘运行；主动退出时 code 不为空
            RunEvent::ExitRequested { code: None, api, .. } if app.state::<AppState>().settings().close_to_tray => {
                api.prevent_exit();
            }
            RunEvent::Exit => {
                let state = app.state::<AppState>();
                sysproxy::clear_if_owned(&state);
                core::stop(&state);
            }
            #[cfg(target_os = "macos")]
            RunEvent::Reopen { .. } => tray::show_main(app),
            _ => {}
        });
}
