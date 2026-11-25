//! 前端可调用的 IPC 命令。

use crate::aurasub::{AuraSubConfig, PipelineReport};
use crate::config::{self, MixinInfo, RuleSource};
use crate::profiles::{self, Profile, AURA_PROFILE_ID};
use crate::settings::{merge_patch, Settings};
use crate::state::{AppState, CoreStatus};
use crate::{core, panel, sysproxy, tray};
use serde::Serialize;
use std::fs;
use tauri::{AppHandle, Emitter, Manager, State};

type R<T> = Result<T, String>;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RuntimeInfo {
    pub controller: String,
    pub aura: String,
    pub secret: String,
    pub status: CoreStatus,
    pub platform: &'static str,
    pub data_dir: String,
    pub core_binary: String,
    pub tun_permission: bool,
    pub system_proxy_active: bool,
    pub app_version: &'static str,
}

fn emit_settings(app: &AppHandle) {
    let s = app.state::<AppState>().settings();
    let _ = app.emit("settings-changed", &s);
}

fn emit_status(app: &AppHandle) {
    let st = app.state::<AppState>().status.lock().unwrap().clone();
    let _ = app.emit("core-status", &st);
    let _ = app.emit("connection-changed", app.state::<AppState>().connection.status());
    let _ = app.emit("core-config-changed", ());
}

fn emit_profiles(app: &AppHandle) {
    let items = app.state::<AppState>().profiles.lock().unwrap().items.clone();
    let _ = app.emit("profiles-changed", &items);
    let _ = app.emit("core-config-changed", ());
}

#[tauri::command]
pub fn get_runtime_info(state: State<'_, AppState>) -> RuntimeInfo {
    let s = state.settings();
    RuntimeInfo {
        controller: format!("http://127.0.0.1:{}", s.controller_port),
        aura: format!("http://127.0.0.1:{}", s.aura_port),
        secret: s.secret.clone(),
        status: state.status.lock().unwrap().clone(),
        platform: std::env::consts::OS,
        data_dir: state.dirs.root.to_string_lossy().to_string(),
        core_binary: core::core_binary().to_string_lossy().to_string(),
        tun_permission: core::tun_permission(),
        system_proxy_active: sysproxy::status(&state),
        app_version: env!("CARGO_PKG_VERSION"),
    }
}

#[tauri::command]
pub fn get_settings(state: State<'_, AppState>) -> Settings {
    state.settings()
}

/// 保存前的校验。这些错误内核要么不报，要么要等到下次启动才暴露。
fn validate_settings(state: &AppState, old: &Settings, new: &Settings) -> R<()> {
    crate::protection::validate_mode(&state.protection.record(), &new.mode)?;
    if !["rule", "global", "direct"].contains(&new.mode.as_str()) {
        return Err(format!("无效的代理模式：{}", new.mode));
    }
    if !["debug", "info", "warning", "error", "silent"].contains(&new.log_level.as_str()) {
        return Err(format!("无效的日志级别：{}", new.log_level));
    }
    if new.active_profile != old.active_profile {
        if let Some(id) = &new.active_profile {
            if !state.profiles.lock().unwrap().items.iter().any(|p| &p.id == id) {
                return Err("配置不存在".into());
            }
        }
    }
    // macOS / Linux 没授权时内核不报错，只是 TUN 不生效，开关却显示已开启
    #[cfg(all(desktop, unix))]
    if new.tun_enabled && !old.tun_enabled && !core::tun_permission() {
        return Err("虚拟网卡需要先授权：请到「设置 → 虚拟网卡」点「授权」".into());
    }
    crate::system::check_port_change(old, new)
}

/// 应用设置补丁并处理副作用（重载内核、系统代理、开机自启等）。
pub async fn apply_patch(app: &AppHandle, mut patch: serde_json::Value) -> R<Settings> {
    if let Some(mode) = patch.get("mode").and_then(serde_json::Value::as_str) {
        crate::protection::validate_mode(&app.state::<AppState>().protection.record(), mode)?;
    }
    let system = patch.get("systemProxy").and_then(serde_json::Value::as_bool);
    let tun = patch.get("tunEnabled").and_then(serde_json::Value::as_bool);
    let state = app.state::<AppState>();
    let network_change = ["mixedPort", "controllerPort", "auraPort", "secret", "activeProfile", "pacEnabled", "pacScript", "proxyBypass", "tun", "tunStack"].iter().any(|key| patch.get(*key).is_some());
    if network_change && matches!(state.connection.status().phase.as_str(), "connected" | "connecting") { crate::connection::disconnect_proxy(app.clone()).await?; }
    if let Some(mode) = patch.get("connectionMode").and_then(serde_json::Value::as_str) {
        if !["system", "tun"].contains(&mode) { return Err("接管方式无效".into()) }
        if matches!(state.connection.status().phase.as_str(), "connected" | "connecting" | "disconnecting") && mode != state.settings().connection_mode { return Err("请先断开，再切换接管方式".into()) }
    }
    if let Some(object) = patch.as_object_mut() { object.remove("systemProxy"); object.remove("tunEnabled"); }
    if system.is_some() || tun.is_some() {
        let enable = system == Some(true) || tun == Some(true);
        if state.connection.connected() || matches!(state.connection.status().phase.as_str(), "connecting" | "disconnecting") {
            crate::connection::disconnect_proxy(app.clone()).await?;
        }
        if enable {
            let mode = if tun == Some(true) { "tun" } else { "system" };
            patch["connectionMode"] = serde_json::Value::from(mode);
        }
        apply_settings_inner(app, patch).await?;
        if enable {
            let result = crate::connection::connect_proxy(app.clone()).await?;
            if result.phase != "connected" { return Err(result.error.unwrap_or("连接已取消".into())) }
        } else {
            crate::connection::disconnect_proxy(app.clone()).await?;
        }
        return Ok(state.settings());
    }
    if patch.get("mode").and_then(serde_json::Value::as_str) == Some("direct") && matches!(state.connection.status().phase.as_str(), "connected" | "connecting") {
        crate::connection::disconnect_proxy(app.clone()).await?;
    }
    let requires_check = ["mode", "activeProfile", "mixedPort", "controllerPort", "auraPort", "secret", "mixins", "userRules", "chains", "dns", "tun", "pacEnabled", "proxyBypass"].iter().any(|key| patch.get(*key).is_some());
    let result = apply_settings_inner(app, patch).await?;
    if requires_check { crate::connection::recheck(app).await; }
    Ok(result)
}

async fn apply_settings_inner(app: &AppHandle, patch: serde_json::Value) -> R<Settings> {
    let state = app.state::<AppState>();
    let _guard = state.op_lock.lock().await;
    let old = state.settings();
    let new = merge_patch(&old, patch)?;
    if new == old {
        return Ok(new);
    }
    validate_settings(&state, &old, &new)?;
    state.save_settings(new.clone())?;

    // 未提权时不要让内核带着 TUN 启动失败。先记下开关，退出后再以管理员身份打开。
    #[cfg(windows)]
    if new.tun_enabled && !old.tun_enabled && !core::tun_permission() {
        if let Err(e) = core::spawn_elevated_restarter() {
            state.save_settings(old)?;
            return Err(e);
        }
        let _ = app.emit("admin-restart", "虚拟网卡需要管理员权限，正在请求系统授权并重启");
        let app = app.clone();
        tauri::async_runtime::spawn(async move {
            tokio::time::sleep(std::time::Duration::from_millis(600)).await;
            app.exit(0);
        });
        return Ok(new);
    }

    let needs_restart = new.controller_port != old.controller_port || new.aura_port != old.aura_port || new.secret != old.secret;
    let needs_reload = new.mixed_port != old.mixed_port
        || new.allow_lan != old.allow_lan
        || new.ipv6 != old.ipv6
        || new.log_level != old.log_level
        || new.process_lookup != old.process_lookup
        || new.tun_enabled != old.tun_enabled
        || new.tun_stack != old.tun_stack
        || new.mixins != old.mixins
        || new.user_rules != old.user_rules
        || new.active_profile != old.active_profile
        || new.chains != old.chains
        || new.socks_port != old.socks_port
        || new.http_port != old.http_port
        || new.redir_port != old.redir_port
        || new.tproxy_port != old.tproxy_port
        || new.unified_delay != old.unified_delay
        || new.tcp_concurrent != old.tcp_concurrent
        || new.tun != old.tun
        || new.dns != old.dns;

    let was_alive = core::is_alive(&state);
    let mut result = Ok(());
    if let Err(e) = crate::account::assert_proxy_allowed(app) {
        state.save_settings(old)?;
        return Err(e);
    }
    if needs_restart {
        if !core::user_stopped(&state) && !state.isolation.active() {
            result = core::start(&state).await.map(|_| ());
        }
    } else if needs_reload {
        result = core::reload(&state).await.map(|_| ());
    } else if new.mode != old.mode && was_alive {
        result = core::patch_configs(&state, serde_json::json!({ "mode": new.mode })).await;
    }
    // 内核正常运行时拒绝了新配置：撤销保存，否则下次启动就起不来。
    // 内核本来就没在运行时不撤销，用户可能正靠这次修改让它恢复
    if let (Err(e), true) = (&result, was_alive) {
        let e = e.clone();
        state.save_settings(old)?;
        if needs_restart {
            let _ = core::start(&state).await;
        } else {
            core::restore_runtime(&state);
        }
        emit_settings(app);
        emit_status(app);
        return Err(format!("{e}（改动未保存）"));
    }
    // 内核没运行时不能把系统代理指过去，否则整机断网；启动内核时会补上
    let proxy_changed = new.system_proxy != old.system_proxy
        || (new.system_proxy && (new.mixed_port != old.mixed_port || new.proxy_bypass != old.proxy_bypass));
    if proxy_changed && (core::is_alive(&state) || !new.system_proxy) {
        if let Err(e) = sysproxy::apply(&state) {
            result = result.and(Err(e));
        }
    }
    #[cfg(desktop)]
    if new.auto_launch != old.auto_launch {
        use tauri_plugin_autostart::ManagerExt;
        let al = app.autolaunch();
        let r = if new.auto_launch { al.enable() } else { al.disable() };
        if let Err(e) = r {
            result = result.and(Err(format!("设置开机自启失败: {e}")));
        }
    }
    if new.hotkeys != old.hotkeys {
        let failed = crate::hotkeys::register_all(app);
        if !failed.is_empty() {
            result = result.and(Err(format!("以下快捷键无法注册：{}", failed.join("、"))));
        }
    }
    if new.hide_dock != old.hide_dock {
        let visible = app.get_webview_window("main").map(|w| w.is_visible().unwrap_or(false)).unwrap_or(false);
        crate::window::apply_dock(app, visible);
    }
    if (new.pac_enabled != old.pac_enabled || new.pac_script != old.pac_script) && new.system_proxy && core::is_alive(&state) {
        if let Err(e) = sysproxy::apply(&state) {
            result = result.and(Err(e));
        }
    }
    emit_settings(app);
    emit_status(app);
    if needs_reload || needs_restart || new.mode != old.mode || new.tray_proxy_groups != old.tray_proxy_groups || new.tray_icon != old.tray_icon {
        tray::refresh(app);
    }
    result.map(|_| new)
}

#[tauri::command]
pub async fn patch_settings(app: AppHandle, patch: serde_json::Value) -> R<Settings> {
    apply_patch(&app, patch).await
}

#[tauri::command]
pub fn get_core_status(state: State<'_, AppState>) -> CoreStatus {
    let alive = core::is_alive(&state);
    // 只反映现状，不改存的状态：崩溃监视要靠「运行中但进程没了」来发现异常
    let mut st = state.status.lock().unwrap().clone();
    if st.running && !alive {
        st.running = false;
        st.error.get_or_insert_with(|| "内核已退出".into());
    }
    st
}

/// 内核意外退出时通知界面并自动重启。反复退出就停手，并把系统代理还回去，否则整机断网
#[cfg(desktop)]
pub fn spawn_core_monitor(app: AppHandle) {
    const MAX_RESTARTS: usize = 3;
    const WINDOW: std::time::Duration = std::time::Duration::from_secs(300);
    tauri::async_runtime::spawn(async move {
        let mut restarts: Vec<std::time::Instant> = vec![];
        loop {
            tokio::time::sleep(std::time::Duration::from_secs(2)).await;
            let state = app.state::<AppState>();
            let (running, starting) = {
                let st = state.status.lock().unwrap();
                (st.running, st.starting)
            };
            if !running || starting || core::is_alive(&state) {
                continue;
            }
            let reason = core::exit_reason(&state);
            state.connection.invalidate(&reason);
            log::error!("内核意外退出: {reason}");
            {
                let mut st = state.status.lock().unwrap();
                st.running = false;
                st.error = Some(reason.clone());
            }
            emit_status(&app);
            restarts.retain(|t| t.elapsed() < WINDOW);
            if restarts.len() >= MAX_RESTARTS {
                sysproxy::clear_if_owned(&state);
                tray::refresh(&app);
                let _ = app.emit("core-error", format!("内核反复退出，已停止自动重启并关闭系统代理：{reason}"));
                continue;
            }
            restarts.push(std::time::Instant::now());
            match restart_core_inner(&app).await {
                Ok(_) => {
                    let _ = app.emit("core-notice", "内核意外退出，已自动重启");
                }
                Err(e) => {
                    sysproxy::clear_if_owned(&state);
                    tray::refresh(&app);
                    let _ = app.emit("core-error", format!("内核意外退出且无法重启，已关闭系统代理：{e}"));
                }
            }
        }
    });
}

pub async fn restart_core_inner(app: &AppHandle) -> R<CoreStatus> {
    crate::isolation::assert_normal_allowed(&app.state::<AppState>())?;
    crate::account::assert_proxy_allowed(app)?;
    #[cfg(not(desktop))]
    {
        let state = app.state::<AppState>();
        let mut st = state.status.lock().unwrap();
        st.running = false;
        st.error = Some("Android 版尚未接入虚拟网卡，内核先不启动".into());
        let out = st.clone();
        drop(st);
        emit_status(app);
        return Ok(out);
    }
    #[cfg(desktop)]
    {
    let state = app.state::<AppState>();
    state.connection.invalidate("内核正在重启，请重新连接");
    let _guard = state.op_lock.lock().await;
    crate::connection::prepare_core_stop(&state)?;
    let r = core::start(&state).await;
    if r.is_ok() {
        let _ = sysproxy::apply(&state);
    }
    emit_status(app);
    emit_settings(app);
    tray::refresh(app);
    r
    }
}

#[tauri::command]
pub async fn restart_core(app: AppHandle) -> R<CoreStatus> {
    restart_core_inner(&app).await
}

#[tauri::command]
pub async fn stop_core(app: AppHandle) -> R<CoreStatus> {
    let state = app.state::<AppState>();
    state.connection.invalidate("内核已停止，代理连接中断");
    let _guard = state.op_lock.lock().await;
    crate::connection::prepare_core_stop(&state)?;
    core::stop_by_user(&state);
    #[cfg(desktop)]
    {
        crate::sysproxy::clear_if_owned(&state);
        crate::tray::refresh(&app);
    }
    let out = {
        let mut st = state.status.lock().unwrap();
        st.running = false;
        st.starting = false;
        st.error = None;
        st.clone()
    };
    emit_status(&app);
    Ok(out)
}

#[tauri::command]
pub fn get_core_log(state: State<'_, AppState>) -> String {
    core::log_tail(&state, 64 * 1024)
}

// ===== 配置文件 =====

#[tauri::command]
pub fn list_profiles(state: State<'_, AppState>) -> Vec<Profile> {
    state.profiles.lock().unwrap().items.clone()
}

fn upsert_profile(state: &AppState, profile: Profile, text: &str) -> R<Profile> {
    fs::write(state.dirs.profile_file(&profile.id), text).map_err(|e| format!("保存配置失败: {e}"))?;
    {
        let mut idx = state.profiles.lock().unwrap();
        match idx.items.iter_mut().find(|p| p.id == profile.id) {
            Some(p) => *p = profile.clone(),
            None => idx.items.push(profile.clone()),
        }
    }
    state.save_profiles()?;
    Ok(profile)
}

fn fill_stats(p: &mut Profile, text: &str) {
    let (nodes, groups, rules) = profiles::stats(text);
    p.node_count = nodes;
    p.group_count = groups;
    p.rule_count = rules;
}

fn proxy_port(state: &AppState) -> Option<u16> {
    core::is_alive(state).then(|| state.settings().mixed_port)
}

/// 首个配置导入后自动激活
async fn activate_if_first(app: &AppHandle, id: &str) -> R<()> {
    let state = app.state::<AppState>();
    let active = state.settings().active_profile;
    let exists = active.as_ref().is_some_and(|a| state.profiles.lock().unwrap().items.iter().any(|p| &p.id == a));
    if !exists {
        apply_patch(app, serde_json::json!({ "activeProfile": id })).await.map_err(|e| format!("订阅已保存，但未能启用：{e}"))?;
    }
    Ok(())
}

#[tauri::command]
pub async fn import_profile(app: AppHandle, url: String, name: Option<String>, allow_insecure: Option<bool>) -> R<Profile> {
    import_remote_profile(&app, url, name, allow_insecure, false).await
}

/// 导入账号的订阅
pub(crate) async fn import_managed_profile(app: &AppHandle, url: &str, name: &str) -> R<Profile> {
    import_remote_profile(app, url.to_string(), Some(name.to_string()), None, true).await
}

async fn import_remote_profile(app: &AppHandle, url: String, name: Option<String>, allow_insecure: Option<bool>, managed: bool) -> R<Profile> {
    let state = app.state::<AppState>();
    let mut opts = profiles::FetchOptions {
        user_agent: state.settings().sub_user_agent,
        allow_insecure: allow_insecure.unwrap_or(false),
        via: String::new(),
        device_id: Some(panel::device_id(&state, &url)),
        ..Default::default()
    };
    if managed {
        crate::account::configure_fetch(app, &url, &mut opts)?;
    }
    let f = profiles::fetch_opts(&url, proxy_port(&state), &opts).await?;
    let text = profiles::normalize_profile(&f.body)?;
    let mut link = panel::refresh_link(None, f.panel);
    if managed && crate::account::totals_required(app) {
        if let Some(link) = link.as_mut() {
            link.require_totals(profiles::now(), true);
        }
    }
    let fallback = url::Url::parse(url.trim()).ok().and_then(|u| u.host_str().map(String::from)).unwrap_or_else(|| "远程订阅".into());
    let mut p = Profile {
        id: profiles::new_id(),
        name: name.filter(|n| !n.trim().is_empty()).or(f.filename).unwrap_or(fallback),
        kind: "remote".into(),
        url: url.trim().to_string(),
        updated_at: profiles::now(),
        userinfo: f.userinfo,
        update_minutes: f.update_hours.map(|h| h * 60).unwrap_or(0),
        allow_insecure: allow_insecure.unwrap_or(false),
        home_url: f.home_url.unwrap_or_default(),
        panel: link,
        managed,
        etag: f.etag.unwrap_or_default(),
        ..Default::default()
    };
    fill_stats(&mut p, &text);
    let p = upsert_profile(&state, p, &text)?;
    emit_profiles(app);
    activate_if_first(app, &p.id).await?;
    Ok(p)
}

#[tauri::command]
pub async fn create_local_profile(app: AppHandle, name: String, content: String) -> R<Profile> {
    let state = app.state::<AppState>();
    let text = profiles::normalize_profile(&content)?;
    let mut p = Profile {
        id: profiles::new_id(),
        name: if name.trim().is_empty() { "本地配置".into() } else { name },
        kind: "local".into(),
        updated_at: profiles::now(),
        ..Default::default()
    };
    fill_stats(&mut p, &text);
    let p = upsert_profile(&state, p, &text)?;
    emit_profiles(&app);
    activate_if_first(&app, &p.id).await?;
    Ok(p)
}

/// 重载正在使用的配置。内核拒绝时恢复旧内容，否则下次启动就起不来
async fn reload_or_restore(state: &AppState, previous: Profile, previous_text: &str) -> R<()> {
    let _g = state.op_lock.lock().await;
    if let Err(e) = core::reload(state).await {
        upsert_profile(state, previous, previous_text)?;
        core::restore_runtime(state);
        return Err(e);
    }
    Ok(())
}

pub async fn update_profile_inner(app: &AppHandle, id: &str) -> R<Profile> {
    update_profile_from(app, id, None).await
}

pub(crate) async fn update_managed_url(app: &AppHandle, id: &str, url: &str) -> R<Profile> {
    update_profile_from(app, id, Some(url)).await
}

async fn update_profile_from(app: &AppHandle, id: &str, replacement: Option<&str>) -> R<Profile> {
    let state = app.state::<AppState>();
    let mut p = state.profiles.lock().unwrap().items.iter().find(|p| p.id == id).cloned().ok_or("配置不存在")?;
    let mut previous = p.clone();
    if let Some(url) = replacement {
        p.url = url.to_string();
        p.etag.clear();
    }
    let result = if p.kind == "aura" {
        let mut cfg = state.aurasub.lock().unwrap().clone();
        build_aurasub_profile(&state, &mut cfg).await.map(|(text, _)| text)
    } else if p.kind == "remote" {
        let mut opts = profiles::FetchOptions::for_profile(&p, &state.settings().sub_user_agent);
        opts.device_id = Some(panel::device_id(&state, &p.url));
        // 托管订阅走现在能连上的账号服务地址：原来的域名被封了也照样能更新
        let fetch_url = if p.managed { crate::account::route(app, &p.url) } else { p.url.clone() };
        if p.managed {
            crate::account::configure_fetch(app, &fetch_url, &mut opts)?;
        }
        match profiles::fetch_opts(&fetch_url, proxy_port(&state), &opts).await {
            Ok(f) => {
                if let Some(etag) = f.etag {
                    p.etag = etag;
                }
                if f.userinfo.is_some() {
                    p.userinfo = f.userinfo;
                }
                if let Some(u) = f.home_url {
                    p.home_url = u;
                }
                p.panel = panel::refresh_link(p.panel.take(), f.panel);
                if f.not_modified {
                    fs::read_to_string(state.dirs.profile_file(id)).map_err(|e| e.to_string())
                } else {
                    profiles::normalize_profile(&f.body)
                }
            }
            Err(e) => Err(e),
        }
    } else {
        return Ok(p);
    };
    match result {
        Ok(text) => {
            p.updated_at = profiles::now();
            p.last_error = None;
            fill_stats(&mut p, &text);
            let previous_text = fs::read_to_string(state.dirs.profile_file(id)).unwrap_or_default();
            let p = upsert_profile(&state, p, &text)?;
            if state.settings().active_profile.as_deref() == Some(id) {
                // 服务商推来的内容内核不接受：继续用旧配置，把原因显示在卡片上
                if let Err(e) = reload_or_restore(&state, previous.clone(), &previous_text).await {
                    previous.last_error = Some(e.clone());
                    upsert_profile(&state, previous, &previous_text)?;
                    emit_profiles(app);
                    return Err(e);
                }
            }
            emit_profiles(app);
            Ok(p)
        }
        Err(e) => {
            p.last_error = Some(e.clone());
            let text = fs::read_to_string(state.dirs.profile_file(id)).unwrap_or_default();
            let _ = upsert_profile(&state, p, &text);
            emit_profiles(app);
            Err(e)
        }
    }
}

#[tauri::command]
pub async fn update_profile(app: AppHandle, id: String) -> R<Profile> {
    update_profile_inner(&app, &id).await
}

#[tauri::command]
pub async fn delete_profile(app: AppHandle, id: String) -> R<()> {
    let state = app.state::<AppState>();
    if state.profiles.lock().unwrap().items.iter().any(|p| p.id == id && p.managed) {
        return Err("这是账号的订阅，退出登录时会自动移除".into());
    }
    remove_profile(&app, &id).await
}

pub(crate) async fn remove_profile(app: &AppHandle, id: &str) -> R<()> {
    let state = app.state::<AppState>();
    state.profiles.lock().unwrap().items.retain(|p| p.id != id);
    state.save_profiles()?;
    let _ = fs::remove_file(state.dirs.profile_file(id));
    for kind in ["merge", "script"] {
        let _ = fs::remove_file(state.dirs.extend_file(id, kind));
    }
    emit_profiles(app);
    if state.settings().active_profile.as_deref() == Some(id) {
        let next = state.profiles.lock().unwrap().items.first().map(|p| p.id.clone());
        // 下一个配置内核不接受时，退回没有配置的状态，不能留着指向已删除的配置
        if let Err(e) = apply_patch(app, serde_json::json!({ "activeProfile": next })).await {
            apply_patch(app, serde_json::json!({ "activeProfile": null })).await?;
            return Err(format!("已删除，但无法切换到下一个配置：{e}"));
        }
    }
    Ok(())
}

#[tauri::command]
pub async fn activate_profile(app: AppHandle, id: String) -> R<Settings> {
    apply_patch(&app, serde_json::json!({ "activeProfile": id })).await
}

#[tauri::command]
pub fn read_profile(state: State<'_, AppState>, id: String) -> R<String> {
    if !state.profiles.lock().unwrap().items.iter().any(|p| p.id == id) {
        return Err("配置不存在".into());
    }
    fs::read_to_string(state.dirs.profile_file(&id)).map_err(|e| format!("读取配置失败: {e}"))
}

#[tauri::command]
pub async fn save_profile(app: AppHandle, id: String, content: String, name: Option<String>) -> R<Profile> {
    let state = app.state::<AppState>();
    serde_yaml::from_str::<serde_yaml::Value>(&content).map_err(|e| format!("YAML 语法错误：{e}"))?;
    let mut p = state.profiles.lock().unwrap().items.iter().find(|p| p.id == id).cloned().ok_or("配置不存在")?;
    let previous = p.clone();
    let previous_text = fs::read_to_string(state.dirs.profile_file(&id)).unwrap_or_default();
    if let Some(n) = name.filter(|n| !n.trim().is_empty()) {
        p.name = n;
    }
    fill_stats(&mut p, &content);
    let p = upsert_profile(&state, p, &content)?;
    if state.settings().active_profile.as_deref() == Some(id.as_str()) {
        reload_or_restore(&state, previous, &previous_text).await?;
    }
    emit_profiles(&app);
    Ok(p)
}

#[tauri::command]
pub fn update_profile_options(app: AppHandle, id: String, patch: serde_json::Value) -> R<Profile> {
    let state = app.state::<AppState>();
    let updated = {
        let mut idx = state.profiles.lock().unwrap();
        let p = idx.items.iter_mut().find(|p| p.id == id).ok_or("配置不存在")?;
        let mut v = serde_json::to_value(&*p).map_err(|e| e.to_string())?;
        if let (Some(obj), Some(pt)) = (v.as_object_mut(), patch.as_object()) {
            for k in ["name", "url", "updateMinutes", "updateVia", "allowInsecure", "userAgent"] {
                if let Some(val) = pt.get(k) {
                    obj.insert(k.into(), val.clone());
                }
            }
        }
        *p = serde_json::from_value(v).map_err(|e| format!("选项格式错误：{e}"))?;
        p.clone()
    };
    state.save_profiles()?;
    emit_profiles(&app);
    Ok(updated)
}

#[tauri::command]
pub fn reorder_profiles(app: AppHandle, ids: Vec<String>) -> R<()> {
    let state = app.state::<AppState>();
    {
        let mut idx = state.profiles.lock().unwrap();
        idx.items.sort_by_key(|p| ids.iter().position(|i| i == &p.id).unwrap_or(usize::MAX));
    }
    state.save_profiles()?;
    emit_profiles(&app);
    Ok(())
}

// ===== 扩展配置 / 扩展脚本 =====

fn check_scope(scope: &str, kind: &str) -> R<()> {
    let ok_scope = scope == "global" || (!scope.is_empty() && scope.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_'));
    if !ok_scope || !(kind == "merge" || kind == "script") {
        return Err("无效的扩展范围".into());
    }
    Ok(())
}

#[tauri::command]
pub fn get_extend(state: State<'_, AppState>, scope: String, kind: String) -> R<String> {
    check_scope(&scope, &kind)?;
    let text = state.read_extend(&scope, &kind);
    Ok(if text.is_empty() {
        if kind == "script" { crate::extend::SCRIPT_TEMPLATE.into() } else { crate::extend::MERGE_TEMPLATE.into() }
    } else {
        text
    })
}

/// 保存扩展：先用新内容预演一次完整构建，失败则不保存
#[tauri::command]
pub async fn save_extend(app: AppHandle, scope: String, kind: String, content: String) -> R<Vec<crate::extend::Notice>> {
    check_scope(&scope, &kind)?;
    let state = app.state::<AppState>();
    let preview = core::build(&state, Some((&scope, &kind, &content)))?;
    let path = state.dirs.extend_file(&scope, &kind);
    let previous = state.read_extend(&scope, &kind);
    fs::write(&path, &content).map_err(|e| format!("保存失败：{e}"))?;
    let affects_active = scope == "global" || state.settings().active_profile.as_deref() == Some(scope.as_str());
    if affects_active {
        let _g = state.op_lock.lock().await;
        if let Err(e) = core::reload(&state).await {
            fs::write(&path, previous).map_err(|e| format!("恢复失败：{e}"))?;
            core::restore_runtime(&state);
            return Err(e);
        }
        let _ = app.emit("core-config-changed", ());
        let _ = app.emit("proxies-changed", ());
    }
    Ok(preview.notices)
}

#[tauri::command]
pub fn get_notices(state: State<'_, AppState>) -> Vec<crate::extend::Notice> {
    state.notices.lock().unwrap().clone()
}

/// 查看最终运行配置（与 Verge 的“查看运行时配置”一致）
#[tauri::command]
pub fn get_runtime_config(state: State<'_, AppState>) -> R<String> {
    let out = core::build(&state, None)?;
    serde_yaml::to_string(&serde_yaml::Value::Mapping(out.config)).map_err(|e| e.to_string())
}

fn provider_node_cache() -> &'static std::sync::Mutex<std::collections::HashMap<String, Vec<serde_yaml::Value>>> {
    static CACHE: std::sync::OnceLock<std::sync::Mutex<std::collections::HashMap<String, Vec<serde_yaml::Value>>>> = std::sync::OnceLock::new();
    CACHE.get_or_init(|| std::sync::Mutex::new(std::collections::HashMap::new()))
}

fn nodes_from_provider_body(body: &str) -> Vec<serde_yaml::Value> {
    crate::aurasub::parse_subscription(body).unwrap_or_default().into_iter().map(serde_yaml::Value::Mapping).collect()
}

async fn load_provider_nodes(url: &str, proxy_port: Option<u16>, user_agent: &str) -> Vec<serde_yaml::Value> {
    if let Some(hit) = provider_node_cache().lock().unwrap().get(url).cloned() {
        return hit;
    }
    let opts = profiles::FetchOptions { user_agent: user_agent.to_string(), ..Default::default() };
    let nodes = match profiles::fetch_opts(url, proxy_port, &opts).await {
        Ok(fetched) => nodes_from_provider_body(&fetched.body),
        Err(_) => Vec::new(),
    };
    provider_node_cache().lock().unwrap().insert(url.to_string(), nodes.clone());
    nodes
}

async fn expand_proxy_providers(cfg: &mut serde_yaml::Mapping, proxy_port: Option<u16>, user_agent: &str) {
    let Some(providers) = cfg.get("proxy-providers").and_then(|v| v.as_mapping()).cloned() else { return };
    // 配置里已经有节点时不再现场下载集合，避免打开界面干等网络。
    let inline = cfg.get("proxies").and_then(|v| v.as_sequence()).is_some_and(|s| !s.is_empty());
    let mut named = vec![];
    for (name, spec) in providers {
        let Some(name) = name.as_str() else { continue };
        let Some(spec) = spec.as_mapping() else { continue };
        if spec.get("type").and_then(|v| v.as_str()) != Some("http") {
            continue;
        }
        let Some(url) = spec.get("url").and_then(|v| v.as_str()) else { continue };
        let nodes = if inline {
            provider_node_cache().lock().unwrap().get(url).cloned().unwrap_or_default()
        } else {
            load_provider_nodes(url, proxy_port, user_agent).await
        };
        if !nodes.is_empty() {
            named.push((name.to_string(), nodes));
        }
    }
    crate::config::attach_provider_nodes(cfg, &named);
}

async fn active_profile_config(state: &AppState) -> serde_yaml::Mapping {
    let mut cfg = match core::build(state, None) {
        Ok(out) => out.config,
        Err(_) => {
            let text = state
                .settings()
                .active_profile
                .as_ref()
                .and_then(|id| fs::read_to_string(state.dirs.profile_file(id)).ok())
                .unwrap_or_default();
            match serde_yaml::from_str::<serde_yaml::Value>(&text) {
                Ok(serde_yaml::Value::Mapping(m)) => m,
                _ => serde_yaml::Mapping::new(),
            }
        }
    };
    let ua = state.settings().sub_user_agent;
    expand_proxy_providers(&mut cfg, proxy_port(state), &ua).await;
    cfg
}

/// 连上节点地址即返回耗时。连不上返回 0。这是内核未启动时的测速，不经过代理协议。
fn tcp_connect_delay(server: &str, port: u16, timeout: std::time::Duration) -> u32 {
    use std::net::ToSocketAddrs;
    let start = std::time::Instant::now();
    let Ok(addrs) = (server, port).to_socket_addrs() else { return 0 };
    for addr in addrs.take(4) {
        if start.elapsed() >= timeout {
            break;
        }
        let remain = timeout.saturating_sub(start.elapsed());
        if std::net::TcpStream::connect_timeout(&addr, remain).is_ok() {
            return start.elapsed().as_millis().clamp(1, u128::from(u32::MAX)) as u32;
        }
    }
    0
}

/// 内核未运行时，从当前订阅配置直接列出节点和策略组。
#[tauri::command]
pub async fn profile_proxies(state: State<'_, AppState>) -> Result<std::collections::BTreeMap<String, crate::config::ProxyView>, String> {
    let cfg = active_profile_config(&state).await;
    Ok(crate::config::proxy_view(&cfg))
}

/// 内核未运行时，测量到节点服务器的 TCP 连接耗时。
#[tauri::command]
pub async fn profile_delay(state: State<'_, AppState>, name: String, timeout_ms: Option<u64>) -> Result<u32, String> {
    let cfg = active_profile_config(&state).await;
    let Some((server, port)) = crate::config::node_endpoint(&cfg, &name) else { return Ok(0) };
    let timeout = std::time::Duration::from_millis(timeout_ms.unwrap_or(5000).clamp(300, 20_000));
    let ms = tokio::task::spawn_blocking(move || tcp_connect_delay(&server, port, timeout)).await.unwrap_or(0);
    Ok(ms)
}

// ===== AuraSub =====

#[tauri::command]
pub fn aurasub_get(state: State<'_, AppState>) -> AuraSubConfig {
    state.aurasub.lock().unwrap().clone()
}

#[tauri::command]
pub fn aurasub_save(state: State<'_, AppState>, config: AuraSubConfig) -> R<()> {
    *state.aurasub.lock().unwrap() = config;
    state.save_aurasub()
}

async fn build_aurasub_profile(state: &AppState, cfg: &mut AuraSubConfig) -> R<(String, PipelineReport)> {
    if !cfg.sources.iter().any(|s| s.enabled) {
        return Err("没有启用的订阅来源".into());
    }
    if !cfg.options.exclude.trim().is_empty() {
        regex::Regex::new(&cfg.options.exclude).map_err(|e| format!("过滤正则无效：{e}"))?;
    }
    let (proxies, report) = profiles::run_aurasub(cfg, proxy_port(state), &state.settings().sub_user_agent).await;
    *state.aurasub.lock().unwrap() = cfg.clone();
    state.save_aurasub()?;
    if proxies.is_empty() {
        let errs: Vec<String> = report.sources.iter().filter_map(|s| s.error.as_ref().map(|e| format!("{}：{e}", s.name))).collect();
        return Err(if errs.is_empty() { "清洗后没有剩余节点".into() } else { errs.join("；") });
    }
    Ok((profiles::render_profile(&proxies, &report, &cfg.options), report))
}

#[tauri::command]
pub async fn aurasub_preview(app: AppHandle, config: AuraSubConfig) -> R<PipelineReport> {
    let state = app.state::<AppState>();
    let mut cfg = config;
    let (proxies, report) = profiles::run_aurasub(&mut cfg, proxy_port(&state), &state.settings().sub_user_agent).await;
    let _ = proxies;
    *state.aurasub.lock().unwrap() = cfg;
    state.save_aurasub()?;
    Ok(report)
}

#[tauri::command]
pub async fn aurasub_apply(app: AppHandle, config: AuraSubConfig) -> R<(Profile, PipelineReport)> {
    let state = app.state::<AppState>();
    let mut cfg = config;
    let (text, report) = build_aurasub_profile(&state, &mut cfg).await?;
    let existing = state.profiles.lock().unwrap().items.iter().find(|p| p.id == AURA_PROFILE_ID).cloned();
    let mut p = existing.unwrap_or(Profile { id: AURA_PROFILE_ID.into(), name: "AuraSub 聚合".into(), kind: "aura".into(), ..Default::default() });
    p.updated_at = profiles::now();
    p.last_error = None;
    // 聚合配置的流量信息取各来源之和
    let infos: Vec<_> = cfg.sources.iter().filter(|s| s.enabled).filter_map(|s| s.userinfo.clone()).collect();
    if !infos.is_empty() {
        let mut sum = crate::aurasub::UserInfo::default();
        for i in &infos {
            sum.upload += i.upload;
            sum.download += i.download;
            sum.total += i.total;
            if i.expire > 0 && (sum.expire == 0 || i.expire < sum.expire) {
                sum.expire = i.expire;
            }
        }
        p.userinfo = Some(sum);
    }
    fill_stats(&mut p, &text);
    let previous = state.profiles.lock().unwrap().items.iter().find(|x| x.id == AURA_PROFILE_ID).cloned();
    let previous_text = fs::read_to_string(state.dirs.profile_file(AURA_PROFILE_ID)).unwrap_or_default();
    let p = upsert_profile(&state, p, &text)?;
    emit_profiles(&app);
    match previous {
        Some(prev) if state.settings().active_profile.as_deref() == Some(AURA_PROFILE_ID) => {
            reload_or_restore(&state, prev, &previous_text).await?;
            emit_profiles(&app);
        }
        _ => {
            apply_patch(&app, serde_json::json!({ "activeProfile": AURA_PROFILE_ID })).await?;
        }
    }
    Ok((p, report))
}

// ===== 规则 =====

#[tauri::command]
pub fn list_mixins() -> Vec<MixinInfo> {
    config::MIXINS.to_vec()
}

#[tauri::command]
pub fn get_rule_sources(state: State<'_, AppState>) -> Vec<RuleSource> {
    state.rule_sources.lock().unwrap().clone()
}

#[tauri::command]
pub async fn add_user_rule(app: AppHandle, rule: String) -> R<Settings> {
    let rule = config::validate_rule(&rule)?;
    let mut rules = app.state::<AppState>().settings().user_rules;
    rules.retain(|r| r != &rule);
    rules.insert(0, rule);
    apply_patch(&app, serde_json::json!({ "userRules": rules })).await
}

#[tauri::command]
pub async fn set_user_rules(app: AppHandle, rules: Vec<String>) -> R<Settings> {
    let rules = rules.iter().map(|r| config::validate_rule(r)).collect::<R<Vec<_>>>()?;
    apply_patch(&app, serde_json::json!({ "userRules": rules })).await
}

// ===== 系统 =====

#[tauri::command]
pub async fn grant_tun_permission(app: AppHandle) -> R<bool> {
    core::grant_tun_permission()?;
    let ok = core::tun_permission();
    if ok && app.state::<AppState>().settings().tun_enabled {
        restart_core_inner(&app).await?;
    }
    Ok(ok)
}

/// Windows：弹出 UAC，退出当前进程后以管理员身份重新打开。
#[tauri::command]
pub fn restart_as_admin(app: AppHandle) -> R<()> {
    #[cfg(windows)]
    {
        if core::tun_permission() {
            return Ok(());
        }
        core::spawn_elevated_restarter()?;
        let _ = app.emit("admin-restart", "正在请求管理员权限，程序即将重启");
        tauri::async_runtime::spawn(async move {
            tokio::time::sleep(std::time::Duration::from_millis(600)).await;
            app.exit(0);
        });
        Ok(())
    }
    #[cfg(not(windows))]
    {
        let _ = app;
        Err("当前系统不用这种方式提权".into())
    }
}

#[tauri::command]
pub fn open_data_dir(state: State<'_, AppState>) -> R<()> {
    let dir = state.dirs.root.clone();
    let cmd = if cfg!(target_os = "macos") {
        "open"
    } else if cfg!(windows) {
        "explorer"
    } else {
        "xdg-open"
    };
    std::process::Command::new(cmd).arg(dir).spawn().map(|_| ()).map_err(|e| e.to_string())
}

// ===== 代理切换（自动断开旧连接）=====

/// 切换策略组节点；开启“切换后断开连接”时，关闭仍经过该策略组的连接
pub async fn select_proxy_inner(app: &AppHandle, group: &str, node: &str) -> R<()> {
    crate::connection::select(app, group, node).await?;
    let state = app.state::<AppState>();
    let s = state.settings();
    let base = format!("http://127.0.0.1:{}", s.controller_port);
    let client = reqwest::Client::builder().no_proxy().timeout(std::time::Duration::from_secs(10)).build().map_err(|e| e.to_string())?;
    if s.auto_close_connections {
        let snap: serde_json::Value = client.get(format!("{base}/connections")).bearer_auth(&s.secret).send().await.map_err(|e| e.to_string())?.json().await.unwrap_or_default();
        for c in snap["connections"].as_array().into_iter().flatten() {
            let through = c["chains"].as_array().is_some_and(|ch| ch.iter().any(|x| x.as_str() == Some(group)));
            if through {
                if let Some(id) = c["id"].as_str() {
                    let _ = client.delete(format!("{base}/connections/{id}")).bearer_auth(&s.secret).send().await;
                }
            }
        }
    }
    let _ = app.emit("proxies-changed", ());
    Ok(())
}

#[tauri::command]
pub async fn select_proxy(app: AppHandle, group: String, node: String) -> R<()> {
    select_proxy_inner(&app, &group, &node).await?;
    tray::refresh(&app);
    Ok(())
}

#[tauri::command]
pub fn refresh_tray(app: AppHandle) {
    tray::refresh(&app);
}

// ===== 系统工具 =====

#[tauri::command]
pub fn network_interfaces() -> Vec<crate::system::NetInterface> {
    crate::system::interfaces()
}

#[tauri::command]
pub fn env_command(state: State<'_, AppState>, shell: String) -> String {
    crate::system::env_command(&state.settings(), &shell)
}

#[tauri::command]
pub fn register_hotkeys(app: AppHandle) -> Vec<String> {
    crate::hotkeys::register_all(&app)
}

#[tauri::command]
pub fn hotkey_actions() -> Vec<(&'static str, &'static str)> {
    crate::settings::HOTKEY_ACTIONS.to_vec()
}

#[tauri::command]
pub fn open_dir(state: State<'_, AppState>, which: String) -> R<()> {
    let dir = match which.as_str() {
        "core" => state.dirs.core_home.clone(),
        "logs" => state.dirs.logs.clone(),
        "profiles" => state.dirs.profiles.clone(),
        _ => state.dirs.root.clone(),
    };
    let cmd = if cfg!(target_os = "macos") {
        "open"
    } else if cfg!(windows) {
        "explorer"
    } else {
        "xdg-open"
    };
    std::process::Command::new(cmd).arg(dir).spawn().map(|_| ()).map_err(|e| e.to_string())
}

/// 将文本写入用户在保存对话框中选择的文件（仅允许日志/文本/配置类扩展名）
#[tauri::command]
pub fn write_text_file(path: String, content: String) -> R<()> {
    let lower = path.to_lowercase();
    if ![".log", ".txt", ".yaml", ".yml", ".json", ".js"].iter().any(|e| lower.ends_with(e)) {
        return Err("只能保存为 .log/.txt/.yaml/.json/.js 文件".into());
    }
    fs::write(&path, content).map_err(|e| format!("保存失败：{e}"))
}

#[tauri::command]
pub fn read_text_file(path: String) -> R<String> {
    let meta = fs::metadata(&path).map_err(|e| e.to_string())?;
    if meta.len() > 20 * 1024 * 1024 {
        return Err("文件过大".into());
    }
    fs::read_to_string(&path).map_err(|e| format!("读取失败：{e}"))
}

// ===== 备份与恢复 =====

/// 恢复后重新加载内存中的设置与配置列表，并重启内核
async fn reload_after_restore(app: &AppHandle) -> R<()> {
    crate::connection::disconnect_proxy(app.clone()).await?;
    let state = app.state::<AppState>();
    {
        let mut s: Settings = crate::settings::load_json(&state.dirs.settings_file());
        if s.secret.is_empty() {
            s.secret = crate::settings::random_secret();
        }
        s.system_proxy = false;
        s.tun_enabled = false;
        *state.settings.lock().unwrap() = s;
        *state.profiles.lock().unwrap() = crate::settings::load_json(&state.dirs.profiles_file());
        *state.aurasub.lock().unwrap() = crate::settings::load_json(&state.dirs.aurasub_file());
    }
    // 严格隔离开着时只恢复设置，普通内核等隔离关闭后再启动
    if !state.isolation.active() {
        restart_core_inner(app).await?;
        let _ = sysproxy::apply(&state);
    }
    crate::hotkeys::register_all(app);
    emit_settings(app);
    emit_profiles(app);
    Ok(())
}

#[tauri::command]
pub fn backup_local(state: State<'_, AppState>, path: String) -> R<()> {
    if !path.to_lowercase().ends_with(".zip") {
        return Err("备份文件必须是 .zip".into());
    }
    let data = crate::system::create_backup(&state.dirs.root)?;
    fs::write(&path, data).map_err(|e| format!("保存备份失败：{e}"))
}

#[tauri::command]
pub async fn restore_local(app: AppHandle, path: String) -> R<usize> {
    let data = fs::read(&path).map_err(|e| format!("读取备份失败：{e}"))?;
    let n = crate::system::restore_backup(&app.state::<AppState>().dirs.root, &data)?;
    reload_after_restore(&app).await?;
    Ok(n)
}

#[tauri::command]
pub async fn webdav_backup(app: AppHandle) -> R<String> {
    let state = app.state::<AppState>();
    let data = crate::system::create_backup(&state.dirs.root)?;
    let name = crate::system::backup_name();
    crate::system::webdav_upload(&state.settings(), &name, data).await?;
    Ok(name)
}

#[tauri::command]
pub async fn webdav_list(app: AppHandle) -> R<Vec<String>> {
    crate::system::webdav_list(&app.state::<AppState>().settings()).await
}

#[tauri::command]
pub async fn webdav_restore(app: AppHandle, name: String) -> R<usize> {
    let state = app.state::<AppState>();
    let data = crate::system::webdav_download(&state.settings(), &name).await?;
    let n = crate::system::restore_backup(&state.dirs.root, &data)?;
    reload_after_restore(&app).await?;
    Ok(n)
}

#[tauri::command]
pub async fn webdav_delete(app: AppHandle, name: String) -> R<()> {
    crate::system::webdav_delete(&app.state::<AppState>().settings(), &name).await
}

// ===== 链式代理 =====

/// 新增/更新/删除一条自定义链路（proxies 为空表示删除）
#[tauri::command]
pub async fn set_relay_chain(app: AppHandle, name: String, proxies: Vec<String>) -> R<()> {
    let name = name.trim().to_string();
    if name.is_empty() {
        return Err("链路名称不能为空".into());
    }
    if proxies.len() == 1 {
        return Err("链式代理至少需要两个节点".into());
    }
    let mut chains = app.state::<AppState>().settings().chains;
    chains.retain(|c| c.name != name);
    if !proxies.is_empty() {
        chains.push(crate::settings::ProxyChain { name, proxies });
    }
    let value = serde_json::to_value(&chains).map_err(|e| e.to_string())?;
    apply_patch(&app, serde_json::json!({ "chains": value })).await.map(|_| ())
}

/// 设置面板上报授权：basic / full / denied
#[tauri::command]
pub async fn set_panel_consent(app: AppHandle, id: String, level: String) -> R<Profile> {
    if ![panel::consent::TOTAL, panel::consent::BASIC, panel::consent::FULL, panel::consent::DENIED].contains(&level.as_str()) {
        return Err("无效的授权级别".into());
    }
    let required = crate::account::totals_required(&app);
    let state = app.state::<AppState>();
    let p = {
        let mut idx = state.profiles.lock().unwrap();
        let p = idx.items.iter_mut().find(|p| p.id == id).ok_or("配置不存在")?;
        if level == panel::consent::DENIED && p.managed && required {
            return Err("账号订阅要统计流量合计，用来防止大量下载和上传；可以选“仅流量合计”，不含节点、应用和域名".into());
        }
        // 自己导入的订阅，对方的面板不一定认识“仅合计”
        if level == panel::consent::TOTAL && !p.managed {
            return Err("无效的授权级别".into());
        }
        let link = p.panel.as_mut().ok_or("该订阅不支持上报")?;
        if link.consent != level || (level != panel::consent::DENIED && link.consented_at <= 0) {
            link.consent = level.clone();
            link.consented_at = profiles::now();
            // 账号订阅的合计要连续，改级别不从头再来
            if link.metered_from <= 0 {
                link.cursor = 0;
            }
            link.last_report_at = 0;
            link.last_error = None;
            // 在配置锁内更新版本，同一秒内撤回再授权也不能复用旧请求。
            state.panel_consent_changed.send_modify(|revision| *revision = revision.wrapping_add(1));
        }
        p.clone()
    };
    state.save_profiles()?;
    emit_profiles(&app);
    // 授权后立即上报一次，确认通道可用并取回公告
    if p.panel.as_ref().is_some_and(|l| l.reporting()) && core::is_alive(&state) {
        // 上报失败不算授权失败，但要返回带错误信息的最新状态，界面才能提示出来
        let _ = panel::report(&app, &id).await;
        return state.profiles.lock().unwrap().items.iter().find(|x| x.id == id).cloned().ok_or_else(|| "配置不存在".into());
    }
    Ok(p)
}

#[tauri::command]
pub async fn report_panel(app: AppHandle, id: String) -> R<Profile> {
    panel::report(&app, &id).await
}

#[tauri::command]
pub fn dismiss_panel_notice(app: AppHandle, id: String, notice_id: String) -> R<()> {
    let state = app.state::<AppState>();
    {
        let mut idx = state.profiles.lock().unwrap();
        let link = idx.items.iter_mut().find(|p| p.id == id).and_then(|p| p.panel.as_mut()).ok_or("配置不存在")?;
        if !link.dismissed.contains(&notice_id) {
            link.dismissed.push(notice_id);
        }
    }
    state.save_profiles()?;
    emit_profiles(&app);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::Dirs;
    use std::sync::atomic::{AtomicU32, Ordering};

    struct TempState {
        state: AppState,
        root: std::path::PathBuf,
    }

    impl Drop for TempState {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.root);
        }
    }

    fn temp_state() -> TempState {
        static SEQ: AtomicU32 = AtomicU32::new(0);
        let root = std::env::temp_dir().join(format!("aura-commands-{}-{}", std::process::id(), SEQ.fetch_add(1, Ordering::Relaxed)));
        let state = AppState::load(Dirs::new(root.clone()).unwrap());
        TempState { state, root }
    }

    fn profile(id: &str) -> Profile {
        Profile { id: id.into(), name: id.into(), ..Default::default() }
    }

    #[test]
    fn rejects_invalid_mode_and_log_level() {
        let t = temp_state();
        let old = Settings::default();
        let bad_mode = Settings { mode: "turbo".into(), ..old.clone() };
        assert!(validate_settings(&t.state, &old, &bad_mode).unwrap_err().contains("代理模式"));
        let bad_level = Settings { log_level: "verbose".into(), ..old.clone() };
        assert!(validate_settings(&t.state, &old, &bad_level).unwrap_err().contains("日志级别"));
        assert!(validate_settings(&t.state, &old, &old).is_ok());
    }

    #[test]
    fn active_profile_must_exist() {
        let t = temp_state();
        let old = Settings::default();
        let missing = Settings { active_profile: Some("gone".into()), ..old.clone() };
        assert_eq!(validate_settings(&t.state, &old, &missing).unwrap_err(), "配置不存在");

        t.state.profiles.lock().unwrap().items.push(profile("p1"));
        let found = Settings { active_profile: Some("p1".into()), ..old.clone() };
        assert!(validate_settings(&t.state, &old, &found).is_ok());
        // 切回「没有启用的配置」总是允许的
        assert!(validate_settings(&t.state, &found, &old).is_ok());
    }

    #[test]
    fn rejects_bad_ports_before_saving() {
        let t = temp_state();
        let old = Settings::default();
        let zero = Settings { mixed_port: 0, ..old.clone() };
        assert!(validate_settings(&t.state, &old, &zero).is_err());
        let duplicate = Settings { aura_port: old.controller_port, ..old.clone() };
        assert!(validate_settings(&t.state, &old, &duplicate).is_err());
    }

    #[cfg(all(desktop, unix))]
    #[test]
    fn tun_requires_permission_only_when_turning_on() {
        if core::tun_permission() {
            return; // 以 root 运行或已授权时没有这条分支
        }
        let t = temp_state();
        let off = Settings::default();
        let on = Settings { tun_enabled: true, ..off.clone() };
        assert!(validate_settings(&t.state, &off, &on).unwrap_err().contains("授权"));
        // 已经是开启状态的旧配置不应该让所有设置都改不了
        assert!(validate_settings(&t.state, &on, &on).is_ok());
    }

    #[test]
    fn merge_patch_ignores_unknown_fields_and_rejects_wrong_types() {
        let old = Settings::default();
        let merged = merge_patch(&old, serde_json::json!({ "mode": "global", "notARealField": 1 })).unwrap();
        assert_eq!(merged.mode, "global");
        assert_eq!(merged.mixed_port, old.mixed_port);
        assert!(merge_patch(&old, serde_json::json!({ "mixedPort": "abc" })).unwrap_err().contains("设置格式错误"));
        assert!(merge_patch(&old, serde_json::json!({ "mixedPort": 70000 })).is_err());
    }

    #[test]
    fn upsert_replaces_same_id_and_persists() {
        let t = temp_state();
        upsert_profile(&t.state, profile("p1"), "a: 1").unwrap();
        let renamed = Profile { name: "新名字".into(), ..profile("p1") };
        upsert_profile(&t.state, renamed, "a: 2").unwrap();
        upsert_profile(&t.state, profile("p2"), "b: 1").unwrap();

        let items = t.state.profiles.lock().unwrap().items.clone();
        assert_eq!(items.iter().map(|p| p.id.as_str()).collect::<Vec<_>>(), ["p1", "p2"]);
        assert_eq!(items[0].name, "新名字");
        assert_eq!(fs::read_to_string(t.state.dirs.profile_file("p1")).unwrap(), "a: 2");
        // 重新加载后数据还在
        let reloaded = AppState::load(Dirs::new(t.root.clone()).unwrap());
        assert_eq!(reloaded.profiles.lock().unwrap().items.len(), 2);
    }

    #[test]
    fn fill_stats_counts_nodes_groups_and_rules() {
        let mut p = profile("p1");
        fill_stats(&mut p, "proxies:\n  - {name: A, type: direct}\nproxy-groups:\n  - {name: G, type: select, proxies: [A]}\nrules:\n  - MATCH,G\n");
        assert_eq!((p.node_count, p.group_count, p.rule_count), (1, 1, 1));
    }
}
