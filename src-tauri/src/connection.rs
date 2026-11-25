//! Verified proxy service sessions, independent of the core process lifetime.

use crate::{core, proxy_lease, settings::Settings, state::AppState};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    sync::Mutex,
    time::{Duration, Instant},
};
use tauri::{AppHandle, Emitter, Manager, State};

#[derive(Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ConnectionStatus {
    pub phase: String,
    pub revision: u64,
    pub node: String,
    pub group: String,
    pub transport: String,
    pub elapsed_seconds: u64,
    pub latency_ms: u64,
    pub error: Option<String>,
}

struct Session {
    view: ConnectionStatus,
    started: Option<Instant>,
    interfaces: Vec<String>,
}

impl Default for Session {
    fn default() -> Self {
        Self {
            view: ConnectionStatus {
                phase: "disconnected".into(),
                transport: "system".into(),
                ..Default::default()
            },
            started: None,
            interfaces: vec![],
        }
    }
}

pub struct ConnectionRuntime {
    inner: Mutex<Session>,
    gate: tokio::sync::Mutex<()>,
    cancel: tokio::sync::watch::Sender<u64>,
    pub lease: Mutex<Option<proxy_lease::Lease>>,
}

impl Default for ConnectionRuntime {
    fn default() -> Self {
        Self {
            inner: Mutex::new(Session::default()),
            gate: tokio::sync::Mutex::new(()),
            cancel: tokio::sync::watch::channel(0).0,
            lease: Mutex::new(None),
        }
    }
}

impl ConnectionRuntime {
    pub fn status(&self) -> ConnectionStatus {
        let inner = self.inner.lock().unwrap();
        let mut view = inner.view.clone();
        if let Some(started) = inner.started {
            view.elapsed_seconds = started.elapsed().as_secs();
        }
        view
    }

    pub fn connected(&self) -> bool {
        self.inner.lock().unwrap().view.phase == "connected"
    }

    pub fn invalidate(&self, message: &str) {
        let mut inner = self.inner.lock().unwrap();
        if !matches!(inner.view.phase.as_str(), "connected" | "connecting") {
            return;
        }
        if let Some(started) = inner.started.take() {
            inner.view.elapsed_seconds = started.elapsed().as_secs();
        }
        inner.view.phase = "error".into();
        inner.view.error = Some(message.into());
        self.cancel.send_modify(|v| *v = v.wrapping_add(1));
        inner.view.revision = *self.cancel.borrow();
    }

    fn finish(&self, phase: &str, error: Option<String>) {
        let mut inner = self.inner.lock().unwrap();
        if let Some(started) = inner.started.take() {
            inner.view.elapsed_seconds = started.elapsed().as_secs();
        }
        inner.view.phase = phase.into();
        inner.view.error = error;
        inner.view.revision = *self.cancel.borrow();
        if phase == "disconnected" {
            inner.view.elapsed_seconds = 0;
        }
    }
}

fn emit(app: &AppHandle) {
    let state = app.state::<AppState>();
    let _ = app.emit("connection-changed", state.connection.status());
    let _ = app.emit("settings-changed", state.settings());
    let _ = app.emit("core-status", state.status.lock().unwrap().clone());
}

fn client() -> Result<reqwest::Client, String> {
    reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(9))
        .build()
        .map_err(|_| "无法初始化连接检测".into())
}

async fn api(state: &AppState, path: &str, body: Option<Value>) -> Result<Value, String> {
    let s = state.settings();
    let url = format!(
        "http://127.0.0.1:{}{path}",
        if path.starts_with("/aura/") {
            s.aura_port
        } else {
            s.controller_port
        }
    );
    let req = if let Some(body) = body {
        client()?.post(url).json(&body)
    } else {
        client()?.get(url)
    };
    let response = req.bearer_auth(&s.secret).send().await.map_err(|e| {
        if e.is_timeout() {
            "连接检测超时".to_string()
        } else {
            "无法访问本机内核".to_string()
        }
    })?;
    let status = response.status();
    let value: Value = response
        .json()
        .await
        .map_err(|_| "内核未提供有效连接检测响应，请更新 AuraCore")?;
    if !status.is_success() {
        return Err(value["message"]
            .as_str()
            .unwrap_or("连接检测失败")
            .to_string());
    }
    Ok(value)
}

fn primary_group(proxies: &Value, mode: &str) -> Result<String, String> {
    if mode == "direct" {
        return Err("当前为直连模式，请先切换为规则或全局模式".into());
    }
    let map = proxies["proxies"].as_object().ok_or("内核没有返回节点")?;
    if mode == "global" {
        return map
            .contains_key("GLOBAL")
            .then(|| "GLOBAL".to_string())
            .ok_or("没有全局策略组".into());
    }
    let order: Vec<&str> = map
        .get("GLOBAL")
        .and_then(|p| p["all"].as_array())
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect();
    let mut groups: Vec<&str> = order
        .into_iter()
        .filter(|name| map.get(*name).is_some_and(|p| p["type"] == "Selector"))
        .collect();
    if groups.is_empty() {
        groups = map
            .iter()
            .filter(|(name, p)| *name != "GLOBAL" && p["type"] == "Selector")
            .map(|(name, _)| name.as_str())
            .collect();
    }
    groups
        .iter()
        .find(|name| {
            ["节点选择", "Proxy", "PROXY", "代理"]
                .iter()
                .any(|hint| name.contains(hint))
        })
        .copied()
        .or_else(|| groups.first().copied())
        .or_else(|| {
            map.iter()
                .find(|(name, p)| *name != "GLOBAL" && p["all"].is_array())
                .map(|(name, _)| name.as_str())
        })
        .map(String::from)
        .ok_or("未找到可用策略组，请先选择配置和节点".into())
}
pub fn owned_tun_interfaces(state: &AppState) -> Vec<String> { state.connection.inner.lock().unwrap().interfaces.clone() }
fn session_group(state: &AppState, proxies: &Value) -> Result<String, String> {
    if crate::protection::strict_enabled(state) { return Ok("__AURA_CLAUDE_NODE".into()); }
    primary_group(proxies, &state.settings().mode)
}

pub(crate) fn targets(settings: &Settings) -> Vec<String> {
    if cfg!(debug_assertions) {
        if let Ok(url) = std::env::var("AURA_CONNECTION_TEST_URL") {
            return vec![url];
        }
    }
    let mut urls = vec![
        settings.test_url.clone(),
        "https://cp.cloudflare.com/generate_204".into(),
        "https://www.gstatic.com/generate_204".into(),
    ];
    urls.retain(|s| !s.is_empty());
    urls.dedup();
    urls.truncate(2);
    urls
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Proof {
    node: String,
    chain: Vec<String>,
    latency_ms: u64,
}

async fn prove(state: &AppState, group: &str) -> Result<Proof, String> {
    let mut last = "没有可用代理链路".to_string();
    for url in targets(&state.settings()) {
        match api(
            state,
            "/aura/connection-check",
            Some(json!({"proxy": group, "url": url, "timeoutMs": 4000})),
        )
        .await
        {
            Ok(value) => {
                let proof: Proof =
                    serde_json::from_value(value).map_err(|_| "内核连接检测数据不完整")?;
                if proof.node.is_empty() || proof.chain.is_empty() || proof.latency_ms == 0 {
                    return Err("未验证到实际代理节点".into());
                }
                return Ok(proof);
            }
            Err(e) => last = e,
        }
    }
    Err(last)
}

fn interface_names() -> Vec<String> {
    if_addrs::get_if_addrs()
        .unwrap_or_default()
        .into_iter()
        .map(|i| i.name)
        .collect()
}

fn tun_present(state: &AppState) -> bool {
    let live = interface_names();
    state
        .connection
        .inner
        .lock()
        .unwrap()
        .interfaces
        .iter()
        .any(|name| live.contains(name))
}

async fn cleanup(state: &AppState) -> Result<(), String> {
    let mut errors = vec![];
    let old = state.settings();
    let ours =
        old.system_proxy || old.tun_enabled || state.connection.lease.lock().unwrap().is_some();
    let mut s = old.clone();
    s.system_proxy = false;
    s.tun_enabled = false;
    if let Err(e) = state.save_settings(s) {
        errors.push(e);
    }
    if let Err(e) = proxy_lease::restore(state) {
        errors.push(e);
    }
    if old.tun_enabled && core::is_alive(state) {
        if let Err(e) = core::reload(state).await {
            errors.push(e);
        }
    }
    if ours && core::is_alive(state) {
        let s = state.settings();
        let response = client()?
            .delete(format!("{}/connections", core::controller_url(state)))
            .bearer_auth(&s.secret)
            .send()
            .await;
        if !response.is_ok_and(|r| r.status().is_success()) {
            errors.push("关闭活动代理连接失败，请检查内核".into());
        }
    }
    if errors.is_empty() {
        Ok(())
    } else {
        Err(errors.join("；"))
    }
}

pub fn init(app: &AppHandle) {
    let state = app.state::<AppState>();
    if let Err(e) = proxy_lease::restore(&state) {
        state.connection.finish("error", Some(e));
    }
    let mut s = state.settings();
    if s.tun_enabled {
        s.connection_mode = "tun".into();
    }
    // A fresh application session does not silently take over the network.
    s.system_proxy = false;
    s.tun_enabled = false;
    if let Err(e) = state.save_settings(s) {
        state.connection.finish("error", Some(e));
    }
    spawn_monitor(app.clone());
}

pub fn prepare_core_stop(state: &AppState) -> Result<(), String> {
    state
        .connection
        .invalidate("内核已停止或正在重启，请重新连接");
    proxy_lease::restore(state)?;
    let mut settings = state.settings();
    settings.system_proxy = false;
    settings.tun_enabled = false;
    state.save_settings(settings)
}

#[tauri::command]
pub fn connection_status(state: State<'_, AppState>) -> ConnectionStatus {
    state.connection.status()
}

#[tauri::command]
pub async fn connect_proxy(app: AppHandle) -> Result<ConnectionStatus, String> {
    let state = app.state::<AppState>();
    let epoch = {
        let mut inner = state.connection.inner.lock().unwrap();
        if matches!(inner.view.phase.as_str(), "connected" | "connecting" | "disconnecting") {
            drop(inner);
            return Ok(state.connection.status());
        }
        state
            .connection
            .cancel
            .send_modify(|v| *v = v.wrapping_add(1));
        let epoch = *state.connection.cancel.borrow();
        inner.view = ConnectionStatus {
            phase: "connecting".into(),
            revision: epoch,
            transport: state.settings().connection_mode,
            ..Default::default()
        };
        inner.started = None;
        epoch
    };
    let mut cancelled = state.connection.cancel.subscribe();
    emit(&app);
    let _session = state.connection.gate.lock().await;
    let _core = state.op_lock.lock().await;
    if *cancelled.borrow() != epoch {
        return Ok(state.connection.status());
    }
    let result: Result<Proof, String> = async {
        crate::isolation::assert_normal_allowed(&state)?;
        crate::account::assert_proxy_allowed(&app)?;
        if state.settings().active_profile.is_none() {
            return Err("请先导入并选择订阅配置".into());
        }
        if !["system", "tun"].contains(&state.settings().connection_mode.as_str()) {
            return Err("接管方式无效".into());
        }
        if state.settings().connection_mode == "tun" && !core::tun_permission() {
            return Err("TUN 尚未授权，请到设置中授权后重试".into());
        }
        cleanup(&state).await?;
        if !core::is_alive(&state) {
            tokio::select! {
                biased;
                _ = cancelled.changed() => { core::stop(&state); return Err("连接已取消".into()) },
                result = core::start(&state) => { result?; }
            }
        }
        if *cancelled.borrow() != epoch {
            return Err("连接已取消".into());
        }
        let proxies = api(&state, "/proxies", None).await?;
        let group = session_group(&state, &proxies)?;
        state.connection.inner.lock().unwrap().view.group = group.clone();
        let mut proof = tokio::select! {
            biased;
            _ = cancelled.changed() => return Err("连接已取消".into()),
            result = prove(&state, &group) => result?,
        };
        if *cancelled.borrow() != epoch {
            return Err("连接已取消".into());
        }
        let mut settings = state.settings();
        if settings.connection_mode == "system" {
            settings.system_proxy = true;
            state.save_settings(settings)?;
            proxy_lease::acquire(&state)?;
        } else {
            let before = interface_names();
            settings.tun_enabled = true;
            state.save_settings(settings)?;
            core::reload(&state).await?;
            let after = interface_names();
            let created: Vec<String> = after
                .into_iter()
                .filter(|name| !before.contains(name))
                .collect();
            if created.is_empty() {
                return Err("TUN 接口未创建，网络尚未接管".into());
            }
            state.connection.inner.lock().unwrap().interfaces = created;
            let cfg = api(&state, "/configs", None).await?;
            if cfg["tun"]["enable"] != true {
                return Err("内核未确认 TUN 已启用".into());
            }
            proof = tokio::select! {
                biased;
                _ = cancelled.changed() => return Err("连接已取消".into()),
                result = prove(&state, &group) => result?,
            };
        }
        if *cancelled.borrow() != epoch {
            return Err("连接已取消".into());
        }
        crate::account::assert_proxy_allowed(&app)?;
        Ok(proof)
    }
    .await;
    let result = result.and_then(|proof| {
        let mut inner = state.connection.inner.lock().unwrap();
        if *state.connection.cancel.borrow() != epoch || inner.view.phase != "connecting" {
            return Err("连接已取消".into());
        }
        inner.view.node = crate::protection::display_node(&state, &proof.node);
        inner.view.latency_ms = proof.latency_ms;
        inner.view.phase = "connected".into();
        inner.started = Some(Instant::now());
        Ok(())
    });
    match result {
        Ok(()) => {}
        Err(e) => {
            let rollback = cleanup(&state).await.err();
            let was_cancelled = *state.connection.cancel.borrow() != epoch;
            if was_cancelled
                && rollback.is_none()
                && state.connection.status().phase == "disconnecting"
            {
                state.connection.finish("disconnected", None);
            } else {
                state.connection.finish(
                    "error",
                    Some(format!(
                        "{e}{}",
                        rollback
                            .map(|s| format!("；回滚失败：{s}"))
                            .unwrap_or_default()
                    )),
                );
            }
        }
    }
    emit(&app);
    Ok(state.connection.status())
}

#[tauri::command]
pub async fn disconnect_proxy(app: AppHandle) -> Result<ConnectionStatus, String> {
    let state = app.state::<AppState>();
    {
        let mut inner = state.connection.inner.lock().unwrap();
        state
            .connection
            .cancel
            .send_modify(|v| *v = v.wrapping_add(1));
        if let Some(started) = inner.started.take() {
            inner.view.elapsed_seconds = started.elapsed().as_secs();
        }
        inner.view.phase = "disconnecting".into();
        inner.view.error = None;
        inner.view.revision = *state.connection.cancel.borrow();
    }
    emit(&app);
    let _session = state.connection.gate.lock().await;
    let _core = state.op_lock.lock().await;
    match cleanup(&state).await {
        Ok(()) => state.connection.finish("disconnected", None),
        Err(e) => state.connection.finish("error", Some(e)),
    }
    emit(&app);
    Ok(state.connection.status())
}

fn on_active_path(proxies: &Value, root: &str, target: &str) -> bool {
    let mut name = root;
    let mut seen = std::collections::HashSet::new();
    while seen.insert(name) {
        if name == target {
            return true;
        }
        match proxies["proxies"][name]["now"].as_str() {
            Some(next) => name = next,
            None => break,
        }
    }
    false
}

async fn put_selection(state: &AppState, group: &str, candidate: &str) -> Result<(), String> {
    let s = state.settings();
    let response = client()?
        .put(format!(
            "{}/proxies/{}",
            core::controller_url(state),
            crate::tray::urlencode(group)
        ))
        .bearer_auth(&s.secret)
        .json(&json!({"name": candidate}))
        .send()
        .await
        .map_err(|_| "切换节点失败".to_string())?;
    if !response.status().is_success() {
        return Err(format!("切换失败：HTTP {}", response.status().as_u16()));
    }
    Ok(())
}

pub async fn select(app: &AppHandle, group: &str, candidate: &str) -> Result<(), String> {
    let state = app.state::<AppState>();
    let _session = state.connection.gate.lock().await;
    let _core = state.op_lock.lock().await;
    let view = state.connection.status();
    let proxies = api(&state, "/proxies", None).await?;
    let affects_session = view.phase == "connected" && on_active_path(&proxies, &view.group, group);
    let previous = proxies["proxies"][group]["now"].as_str().unwrap_or("");
    if affects_session {
        if previous.is_empty() {
            return Err("无法保存当前节点，取消切换".into());
        }
        prove(&state, candidate)
            .await
            .map_err(|e| format!("新节点不可用，已保留原连接：{e}"))?;
    }
    if *state.connection.cancel.borrow() != view.revision && affects_session {
        return Err("连接状态已改变，请重试".into());
    }
    put_selection(&state, group, candidate).await?;
    if affects_session {
        match prove(&state, &view.group).await {
            Ok(proof) => {
                let mut inner = state.connection.inner.lock().unwrap();
                if inner.view.phase == "connected" && inner.view.revision == view.revision {
                    inner.view.node = crate::protection::display_node(&state, &proof.node);
                    inner.view.latency_ms = proof.latency_ms;
                }
            }
            Err(error) => {
                let restored = match put_selection(&state, group, previous).await {
                    Ok(()) => prove(&state, &view.group).await.map(|_| ()),
                    Err(e) => Err(e),
                };
                if let Err(rollback) = restored {
                    state
                        .connection
                        .invalidate("切换失败且原节点已不可用，请重新连接");
                    let cleanup_error = cleanup(&state).await.err().unwrap_or_default();
                    state.connection.finish(
                        "error",
                        Some(format!("{error}；恢复失败：{rollback} {cleanup_error}")),
                    );
                    emit(app);
                }
                return Err(format!("新节点检测失败：{error}"));
            }
        }
        emit(app);
    }
    Ok(())
}

pub async fn recheck(app: &AppHandle) {
    let state = app.state::<AppState>();
    let Ok(_session) = state.connection.gate.try_lock() else {
        return;
    };
    if !state.connection.connected() {
        return;
    }
    let _core = state.op_lock.lock().await;
    let result = async {
        crate::account::assert_proxy_allowed(app)?;
        if !core::is_alive(&state) {
            return Err("内核已停止，代理连接中断".to_string());
        }
        let s = state.settings();
        if s.connection_mode == "system" && (!s.system_proxy || !proxy_lease::active(&state)) {
            return Err("系统代理接管已失效".into());
        }
        if s.connection_mode == "tun" && (!s.tun_enabled || !tun_present(&state)) {
            return Err("TUN 接口已失效".into());
        }
        let group = session_group(&state, &api(&state, "/proxies", None).await?)?;
        prove(&state, &group).await.map(|p| (group, p))
    }
    .await;
    match result {
        Ok((group, proof)) => {
            let mut inner = state.connection.inner.lock().unwrap();
            inner.view.group = group;
            inner.view.node = crate::protection::display_node(&state, &proof.node);
            inner.view.latency_ms = proof.latency_ms;
        }
        Err(e) => {
            state.connection.invalidate(&e);
            if let Err(error) = cleanup(&state).await {
                state
                    .connection
                    .finish("error", Some(format!("{e}；{error}")));
            }
        }
    }
    emit(app);
}

fn spawn_monitor(app: AppHandle) {
    tauri::async_runtime::spawn(async move {
        let mut last_check = Instant::now();
        loop {
            tokio::time::sleep(Duration::from_secs(1)).await;
            let state = app.state::<AppState>();
            if state.connection.connected() {
                let s = state.settings();
                let healthy = core::is_alive(&state)
                    && crate::account::assert_proxy_allowed(&app).is_ok()
                    && if s.connection_mode == "tun" {
                        s.tun_enabled && tun_present(&state)
                    } else {
                        s.system_proxy && proxy_lease::active(&state)
                    };
                if !healthy {
                    state
                        .connection
                        .invalidate("代理接管或内核已失效，请重新连接");
                    let invalidated = state.connection.status().revision;
                    emit(&app);
                    let _session = state.connection.gate.lock().await;
                    let _core = state.op_lock.lock().await;
                    let current = state.connection.status();
                    if current.revision != invalidated || current.phase != "error" {
                        continue;
                    }
                    if let Err(e) = cleanup(&state).await {
                        state.connection.finish("error", Some(e));
                    }
                } else if last_check.elapsed() >= Duration::from_secs(30) {
                    last_check = Instant::now();
                    recheck(&app).await;
                }
                let _ = app.emit("connection-changed", state.connection.status());
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn timer_only_runs_for_a_verified_session_and_freezes_on_error() {
        let runtime = ConnectionRuntime::default();
        assert_eq!(runtime.status().elapsed_seconds, 0);
        {
            let mut inner = runtime.inner.lock().unwrap();
            inner.view.phase = "connected".into();
            inner.started = Some(Instant::now() - Duration::from_secs(12));
        }
        assert!(runtime.status().elapsed_seconds >= 12);
        runtime.invalidate("lost");
        let elapsed = runtime.status().elapsed_seconds;
        assert_eq!(runtime.status().phase, "error");
        assert_eq!(runtime.status().elapsed_seconds, elapsed);
        runtime.finish("disconnected", None);
        assert_eq!(runtime.status().elapsed_seconds, 0);
    }
    #[test]
    fn direct_mode_is_not_a_proxy_connection() {
        let proxies =
            json!({"proxies": {"GLOBAL": {"all": ["Main"]}, "Main": {"type": "Selector"}}});
        assert!(primary_group(&proxies, "direct").is_err());
        assert_eq!(primary_group(&proxies, "global").unwrap(), "GLOBAL");
        assert_eq!(primary_group(&proxies, "rule").unwrap(), "Main");
    }
    #[test]
    fn nested_selection_is_part_of_the_active_path_but_cycles_are_bounded() {
        let proxies = json!({"proxies": {"Main": {"now": "Auto"}, "Auto": {"now": "HK"}, "Cycle": {"now": "Cycle"}}});
        assert!(on_active_path(&proxies, "Main", "Auto"));
        assert!(on_active_path(&proxies, "Main", "HK"));
        assert!(!on_active_path(&proxies, "Main", "Other"));
        assert!(!on_active_path(&proxies, "Cycle", "Other"));
    }
}
