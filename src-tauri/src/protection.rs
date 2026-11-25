//! Opt-in routing with a separately owned macOS system guard for strict mode.
use crate::{config::{BuildOutput, RuleSource}, core, profiles, state::AppState};
use serde::{Deserialize, Serialize};
use serde_yaml::{Mapping, Value};
use sha2::{Digest, Sha256};
use std::{fs, io::Write, path::{Path, PathBuf}, sync::{Mutex, atomic::{AtomicBool, Ordering}}, time::{Duration, Instant}};
use tauri::{AppHandle, Emitter, Manager, State};
pub mod strict;

pub const GROUP: &str = "__AURA_CLAUDE_US";
const NODE: &str = "__AURA_CLAUDE_NODE";
const DOMAINS: &[&str] = &["claude.ai", "anthropic.com", "claude.com", "claudeusercontent.com"];
const TTL: i64 = 3600;

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Approval {
    pub name: String,
    fingerprint: String,
    pub ip: String,
    pub country: String,
    pub sources: Vec<String>,
    pub verified_at: i64,
    pub expires_at: i64,
    #[serde(default)]
    endpoint: Option<String>,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Record {
    schema_version: u8,
    pub enabled: bool,
    phase: String,
    profile_id: Option<String>,
    network: String,
    approval: Option<Approval>,
    previous_mode: Option<String>,
    owned_connection: Option<u64>,
    #[serde(default)]
    owned_core_pid: Option<u32>,
    #[serde(default)]
    previous_user_stopped: bool,
    error: Option<String>,
    #[serde(default)]
    strict: bool,
    #[serde(default)]
    strict_consent: bool,
    #[serde(default)]
    guard_transaction: Option<String>,
}
impl Default for Record {
    fn default() -> Self {
        Self { schema_version: 1, enabled: false, phase: "disabled".into(), profile_id: None,
            network: String::new(), approval: None, previous_mode: None, owned_connection: None, owned_core_pid: None, previous_user_stopped: false, error: None,
            strict: false, strict_consent: false, guard_transaction: None }
    }
}
pub struct ProtectionRuntime {
    record: Mutex<Record>,
    pub(crate) gate: tokio::sync::Mutex<()>,
    path: PathBuf,
    pub runtime_verified: AtomicBool,
}
impl ProtectionRuntime {
    pub fn load(root: &Path) -> Self {
        let path = root.join("claude-routing.json");
        let record = if fs::symlink_metadata(&path).is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound) { Record::default() } else {
            let valid = fs::symlink_metadata(&path).ok().filter(|m| !m.file_type().is_symlink());
            let parsed = valid.and_then(|_| fs::read(&path).ok()).and_then(|b| serde_json::from_slice::<Record>(&b).ok())
                .filter(|r| r.schema_version == 1);
            match parsed {
                Some(mut r) => {
                    if r.enabled {
                        if let Some(a) = r.approval.as_mut() { a.expires_at = 0; }
                        r.phase = "blocked".into();
                        r.error = Some("REVERIFY_REQUIRED: 程序重启后需重新核验出口".into());
                    }
                    r
                },
                None => Record { enabled: true, phase: "blocked".into(),
                    error: Some("STATE_UNREADABLE: 恢复记录无法读取，未自动取消规则阻断".into()), ..Record::default() },
            }
        };
        Self { record: Mutex::new(record), gate: tokio::sync::Mutex::new(()), path, runtime_verified: AtomicBool::new(false) }
    }
    pub fn record(&self) -> Record { self.record.lock().unwrap().clone() }
    fn save(&self, record: Record) -> Result<(), String> {
        write_private(&self.path, &record)?;
        *self.record.lock().unwrap() = record;
        Ok(())
    }
    pub fn enabled(&self) -> bool { self.record.lock().unwrap().enabled }
}
fn write_private(path: &Path, record: &Record) -> Result<(), String> {
    let tmp = path.with_extension(format!("{}.tmp", uuid::Uuid::new_v4().simple()));
    let result = (|| {
        let mut opts = fs::OpenOptions::new();
        opts.create_new(true).write(true);
        #[cfg(unix)] { use std::os::unix::fs::OpenOptionsExt; opts.mode(0o600); }
        let mut file = opts.open(&tmp).map_err(|_| "BACKUP_FAILED: 无法创建私有恢复记录")?;
        let bytes = serde_json::to_vec_pretty(record).map_err(|_| "BACKUP_FAILED: 恢复记录编码失败")?;
        file.write_all(&bytes).and_then(|_| file.sync_all()).map_err(|_| "BACKUP_FAILED: 无法写入恢复记录")?;
        fs::rename(&tmp, path).map_err(|_| "BACKUP_FAILED: 无法提交恢复记录")?;
        Ok(())
    })();
    if result.is_err() { let _ = fs::remove_file(tmp); }
    result
}
pub fn network_identity() -> String {
    let mut interfaces = if_addrs::get_if_addrs().unwrap_or_default().into_iter()
        .filter(|a| !a.is_loopback() && !["utun", "tun", "wg", "tap"].iter().any(|p| a.name.starts_with(p)))
        .filter(|a| !matches!(a.ip(), std::net::IpAddr::V4(ip) if ip.octets()[0] == 198 && [18, 19].contains(&ip.octets()[1])))
        .map(|a| format!("{}:{}", a.name, a.ip())).collect::<Vec<_>>();
    interfaces.sort();
    format!("{:x}", Sha256::digest(interfaces.join("\n").as_bytes()))
}
fn eligible(node: &Value) -> bool {
    let kind = node.get("type").and_then(Value::as_str).unwrap_or("");
    matches!(kind, "ss" | "ssr" | "vmess" | "vless" | "trojan" | "socks5" | "http" | "hysteria" | "hysteria2" | "tuic" | "anytls" | "snell" | "mieru")
        && node.get("dialer-proxy").and_then(Value::as_str).unwrap_or("").is_empty()
        && !node.get("name").and_then(Value::as_str).unwrap_or("").starts_with("__AURA_CLAUDE_")
}
fn fingerprint(node: &Value) -> String {
    let canonical = serde_json::to_value(node).unwrap_or_default();
    format!("{:x}", Sha256::digest(serde_json::to_vec(&canonical).unwrap_or_default()))
}
fn approved_node(cfg: &Mapping, record: &Record, profile: &Option<String>, network: &str, now: i64) -> Option<Value> {
    let approval = record.approval.as_ref()?;
    if &record.profile_id != profile || record.network != network || approval.expires_at <= now
        || approval.verified_at > now || now - approval.verified_at > TTL
        || approval.country != "US" || approval.sources != ["cloudflare", "ipapi"] { return None; }
    let nodes = cfg.get("proxies")?.as_sequence()?;
    let mut found = nodes.iter().filter(|n| n.get("name").and_then(Value::as_str) == Some(&approval.name));
    let node = found.next()?;
    if found.next().is_some() || !eligible(node) || fingerprint(node) != approval.fingerprint { return None; }
    Some(node.clone())
}
pub fn strict_enabled(state: &AppState) -> bool { state.protection.record().strict }
pub fn display_node(state: &AppState, name: &str) -> String {
    if name == NODE { return state.protection.record().approval.map(|a| a.name).unwrap_or_else(|| name.into()); }
    name.into()
}
fn pin_node(mut node: Mapping, approval: &Approval) -> Result<Mapping, String> {
    let endpoint = approval.endpoint.as_ref().ok_or("ENDPOINT_REQUIRED")?.parse::<std::net::SocketAddr>().map_err(|_| "ENDPOINT_INVALID")?;
    if !public_address(&endpoint.ip().to_string()) { return Err("ENDPOINT_INVALID".into()); }
    let server = node.get("server").and_then(Value::as_str).unwrap_or("").to_owned();
    let kind = node.get("type").and_then(Value::as_str).unwrap_or("");
    if server.parse::<std::net::IpAddr>().is_err() {
        let key = if ["vmess", "vless"].contains(&kind) { "servername" } else { "sni" };
        if node.get(key).and_then(Value::as_str).unwrap_or("").is_empty() { node.insert(key.into(), server.into()); }
    }
    if node.contains_key("ports") || node.contains_key("plugin") { return Err("NODE_NOT_PINNABLE: 严格模式暂不支持跳端口或插件节点".into()); }
    node.insert("server".into(), endpoint.ip().to_string().into());
    node.insert("port".into(), endpoint.port().into());
    Ok(node)
}
pub fn overlay(out: &mut BuildOutput, record: &Record, profile: &Option<String>, network: &str, now: i64) -> Result<bool, String> {
    if !record.enabled { return Ok(false); }
    for key in ["proxies", "proxy-groups"] {
        if out.config.get(key).and_then(Value::as_sequence).is_some_and(|items| items.iter().any(|n|
            n.get("name").and_then(Value::as_str).is_some_and(|n| n.starts_with("__AURA_CLAUDE_")))) {
            return Err("POLICY_CONFLICT: 配置占用了受保护的名称".into());
        }
    }
    let approved = approved_node(&out.config, record, profile, network, now);
    let allowed = approved.is_some();
    let probe_node = if record.strict {
        record.approval.as_ref().and_then(|a| out.config.get("proxies")?.as_sequence()?.iter().find(|n|
            n.get("name").and_then(Value::as_str) == Some(&a.name) && fingerprint(n) == a.fingerprint && eligible(n)).cloned())
    } else { approved };
    if record.strict { out.config.insert("proxies".into(), Value::Sequence(vec![])); }
    if let Some(Value::Mapping(mut node)) = probe_node {
        if record.strict { node = pin_node(node, record.approval.as_ref().ok_or("APPROVAL_MISSING")?)?; }
        node.insert("name".into(), NODE.into());
        let nodes = out.config.entry(Value::from("proxies")).or_insert_with(|| Value::Sequence(vec![]));
        nodes.as_sequence_mut().ok_or("POLICY_CONFLICT: 节点列表格式无效")?.push(Value::Mapping(node));
    }
    let group: Value = serde_yaml::from_str(&format!("name: {GROUP}\ntype: select\nproxies: [{member}]\nempty-fallback: REJECT\nhidden: true\n", member = if allowed { NODE } else { "REJECT" })).map_err(|_| "POLICY_INVALID")?;
    if record.strict {
        out.config.remove("proxy-providers");
        out.config.remove("rule-providers");
        out.config.insert("proxy-groups".into(), Value::Sequence(vec![]));
        out.config.insert("rules".into(), Value::Sequence(vec![format!("MATCH,{GROUP}").into()]));
        out.rule_sources = vec![RuleSource { origin: "protection".into(), label: "全机公网保护".into(), line: None, user_index: None }];
        let dns: Value = serde_yaml::from_str(&format!("enable: true\nenhanced-mode: fake-ip\nfake-ip-range: 198.18.0.1/16\ndefault-nameserver: [1.1.1.1]\nnameserver: ['https://1.1.1.1/dns-query#{GROUP}']\nproxy-server-nameserver: ['https://1.1.1.1/dns-query#{GROUP}']\nrespect-rules: true\nipv6: false\n")).map_err(|_| "DNS_POLICY_INVALID")?;
        out.config.insert("dns".into(), dns);
        out.config.insert("allow-lan".into(), false.into());
        out.config.insert("bind-address".into(), "127.0.0.1".into());
        if let Some(Value::Mapping(tun)) = out.config.get_mut("tun") {
            for key in ["route-exclude-address", "route-exclude-address-set", "include-interface", "exclude-interface", "route-address"] { tun.remove(key); }
            tun.insert("auto-route".into(), true.into());
            tun.insert("strict-route".into(), true.into());
            tun.insert("dns-mode".into(), "native".into());
            tun.insert("auto-detect-interface".into(), true.into());
            tun.insert("dns-hijack".into(), Value::Sequence(vec!["any:53".into(), "tcp://any:53".into()]));
        }
    }
    let groups = out.config.entry(Value::from("proxy-groups")).or_insert_with(|| Value::Sequence(vec![]));
    groups.as_sequence_mut().ok_or("POLICY_CONFLICT: 策略组格式无效")?.push(group);
    let rules = out.config.entry(Value::from("rules")).or_insert_with(|| Value::Sequence(vec![]));
    let rules = rules.as_sequence_mut().ok_or("POLICY_CONFLICT: 规则格式无效")?;
    for domain in DOMAINS.iter().rev() {
        rules.insert(0, format!("DOMAIN-SUFFIX,{domain},{GROUP}").into());
        out.rule_sources.insert(0, RuleSource { origin: "protection".into(), label: "Claude 专用线路".into(), line: None, user_index: None });
    }
    out.config.insert("mode".into(), "rule".into());
    Ok(allowed)
}
pub fn validate_mode(record: &Record, new_mode: &str) -> Result<(), String> {
    if record.enabled && new_mode != "rule" { return Err("PROTECTION_ACTIVE: 请先关闭并恢复 Claude 专用线路，再切换模式".into()); }
    Ok(())
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProtectionStatus {
    enabled: bool,
    phase: String,
    node: Option<String>,
    ip: Option<String>,
    verified_at: Option<i64>,
    expires_at: Option<i64>,
    rules_loaded: bool,
    proxy_connected: bool,
    strict_available: bool,
    strict_enabled: bool,
    system_guard_verified: bool,
    strict_reason: String,
    error: Option<String>,
}
pub fn status(state: &AppState) -> ProtectionStatus {
    let guard = crate::guard::cached(state);
    let r = state.protection.record();
    let mut loaded = false;
    let mut valid = false;
    if r.enabled {
        if let Ok(mut out) = base_build(state) {
            valid = overlay(&mut out, &r, &state.settings().active_profile, &network_identity(), profiles::now()).unwrap_or(false);
            loaded = core::is_alive(state) && state.protection.runtime_verified.load(Ordering::SeqCst);
        }
    }
    let phase = if !r.enabled { "disabled" } else if r.phase == "restoring" { "recovery-needed" }
        else if !valid || (r.strict && (!guard.armed || guard.blocked || guard.phase != "armed")) { "blocked" }
        else if !loaded || !state.connection.connected() { "configured" } else { "active" };
    ProtectionStatus { enabled: r.enabled, phase: phase.into(), node: r.approval.as_ref().map(|a| a.name.clone()),
        ip: r.approval.as_ref().map(|a| a.ip.clone()), verified_at: r.approval.as_ref().map(|a| a.verified_at),
        expires_at: r.approval.as_ref().map(|a| a.expires_at), rules_loaded: loaded,
        proxy_connected: state.connection.connected(), strict_available: guard.available,
        strict_enabled: r.strict || guard.armed, system_guard_verified: guard.armed && !guard.blocked && guard.phase == "armed",
        strict_reason: if guard.available { "系统助手就绪；严格模式影响全机公网，退出程序仍保持阻断".into() }
            else if cfg!(target_os = "macos") { "需要安装带 Developer ID 签名的系统助手".into() } else { "当前平台尚未提供系统防直连".into() },
        error: r.error.or_else(|| (r.enabled && !valid).then(|| "REVERIFY_REQUIRED: 核验证据失效，内核规则保持拒绝".into())) }
}
fn base_build(state: &AppState) -> Result<BuildOutput, String> { core::build_unprotected(state, None) }
fn core_pid(state: &AppState) -> Option<u32> { state.core.lock().unwrap().as_ref().map(|c| c.id()) }
fn public_address(value: &str) -> bool {
    match value.parse::<std::net::IpAddr>() {
        Ok(std::net::IpAddr::V4(ip)) => {
            let b = ip.octets();
            !(ip.is_private() || ip.is_loopback() || ip.is_link_local() || ip.is_broadcast() || ip.is_documentation()
                || ip.is_unspecified() || ip.is_multicast() || b[0] == 0 || b[0] >= 240
                || (b[0] == 100 && (64..=127).contains(&b[1])) || (b[0] == 198 && [18, 19].contains(&b[1]))
                || (b[0] == 192 && b[1] == 0 && b[2] == 0))
        },
        Ok(std::net::IpAddr::V6(ip)) => {
            if let Some(ip) = ip.to_ipv4_mapped() { return public_address(&ip.to_string()); }
            let first = ip.segments()[0];
            !(ip.is_loopback() || ip.is_unspecified() || ip.is_multicast() || (first & 0xfe00 == 0xfc00)
                || (first & 0xffc0 == 0xfe80) || (first == 0x2001 && ip.segments()[1] == 0xdb8))
        },
        _ => false,
    }
}

#[tauri::command]
pub async fn protection_status(state: State<'_, AppState>) -> Result<ProtectionStatus, String> { crate::guard::inspect(&state).await; Ok(status(&state)) }

#[tauri::command]
pub fn protection_candidates(state: State<'_, AppState>) -> Result<Vec<String>, String> {
    let out = base_build(&state)?;
    let nodes = out.config.get("proxies").and_then(Value::as_sequence).ok_or("当前配置没有独立节点；动态 provider 和链式节点暂不支持")?;
    let mut names = nodes.iter().filter(|n| eligible(n)).filter_map(|n| n.get("name").and_then(Value::as_str).map(String::from)).collect::<Vec<_>>();
    names.sort(); names.dedup();
    Ok(names)
}
#[derive(Deserialize)]
struct Proof { ip: String, country: String, sources: Vec<String>, chain: Vec<String>, #[serde(default)] endpoint: Option<String> }

async fn verify(state: &AppState, name: &str) -> Result<Proof, String> {
    let s = state.settings();
    let response = reqwest::Client::builder().no_proxy().timeout(Duration::from_secs(22)).build().map_err(|_| "VERIFY_UNAVAILABLE")?
        .post(format!("http://127.0.0.1:{}/aura/protection/verify", s.aura_port)).bearer_auth(&s.secret)
        .json(&serde_json::json!({ "proxy": name })).send().await.map_err(|_| "VERIFY_UNAVAILABLE: 无法访问新版内核核验接口")?;
    if !response.status().is_success() { return Err("VERIFY_FAILED: 出口核验失败，请检查节点、地区、查询限额及内核版本".into()); }
    let proof: Proof = response.json().await.map_err(|_| "VERIFY_INVALID: 内核核验结果无效")?;
    if proof.country != "US" || proof.sources != ["cloudflare", "ipapi"] || !proof.chain.iter().any(|n| n == name)
        || !public_address(&proof.ip) {
        return Err("NO_VERIFIED_US_NODE: 未获得一致的美国出口证据".into());
    }
    Ok(proof)
}
pub fn validate_config(state: &AppState) -> Result<(), String> {
    let out = core::build(state, None)?;
    let dir = state.dirs.root.join(format!("protection-check-{}", uuid::Uuid::new_v4().simple()));
    fs::create_dir(&dir).map_err(|_| "BACKUP_FAILED: 无法创建隔离语法检查目录")?;
    let result = (|| {
        let path = dir.join("config.yaml");
        fs::write(&path, serde_yaml::to_string(&out.config).map_err(|_| "POLICY_INVALID")?).map_err(|_| "POLICY_INVALID")?;
        let mut child = std::process::Command::new(core::core_binary()).args(["-t", "-d"]).arg(&state.dirs.core_home).arg("-f").arg(&path)
            .stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null())
            .spawn().map_err(|_| "CORE_SCHEMA_UNSUPPORTED: 无法执行内核语法检查")?;
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            match child.try_wait() {
                Ok(Some(result)) if result.success() => break,
                Ok(Some(_)) => return Err("CORE_SCHEMA_UNSUPPORTED: 内核拒绝受保护配置".into()),
                _ if Instant::now() >= deadline => { let _ = child.kill(); let _ = child.wait(); return Err("CORE_SCHEMA_UNSUPPORTED: 语法检查超时".into()); },
                _ => std::thread::sleep(Duration::from_millis(50)),
            }
        }
        Ok(())
    })();
    let _ = fs::remove_dir_all(dir);
    result
}
fn publish(app: &AppHandle) {
    let state = app.state::<AppState>();
    let _ = app.emit("protection-changed", status(&state));
    let _ = app.emit("settings-changed", state.settings());
    let _ = app.emit("core-config-changed", ());
    let _ = app.emit("core-status", state.status.lock().unwrap().clone());
}
#[tauri::command]
pub async fn enable_protection(app: AppHandle, node: String, strict: bool, reset_connections: Option<bool>) -> Result<ProtectionStatus, String> {
    if strict || strict_enabled(&app.state::<AppState>()) { return self::strict::enable(app, node, reset_connections.unwrap_or(false)).await; }
    let state = app.state::<AppState>();
    crate::isolation::assert_normal_allowed(&state)?;
    let _operation = state.protection.gate.lock().await;
    let initial_revision = state.connection.status().revision;
    crate::account::assert_proxy_allowed(&app)?;
    if matches!(state.connection.status().phase.as_str(), "connecting" | "disconnecting") { return Err("CONNECTION_BUSY: 请等待连接操作结束".into()); }
    if state.settings().connection_mode == "tun" && !core::tun_permission() { return Err("GUARD_UNAVAILABLE: 请先完成 TUN 授权，未修改网络".into()); }
    let result = enable_inner(&state, &node).await;
    publish(&app);
    result?;
    if state.connection.connected() { crate::connection::recheck(&app).await; }
    if !state.connection.connected() {
        if state.connection.status().revision != initial_revision { return Err("CONNECTION_CANCELLED: 连接状态已由其他操作改变，规则保留但不自动连接".into()); }
        let mut pending = state.protection.record();
        pending.owned_connection = Some(initial_revision.wrapping_add(1));
        state.protection.save(pending)?;
        let connected = crate::connection::connect_proxy(app.clone()).await?;
        if connected.phase != "connected" { return Err("CONNECTION_FAILED: 规则已保存，但代理尚未连接；可重试或关闭并恢复".into()); }
        publish(&app);
    }
    Ok(status(&state))
}
async fn enable_inner(state: &AppState, node: &str) -> Result<(), String> {
    let running = core::is_alive(state);
    let stopped = core::user_stopped(state);
    let result = enable_with_validation(state, node, validate_config).await;
    if result.is_err() && !running && !state.protection.enabled() {
        core::stop(state);
        state.user_stopped.store(stopped, Ordering::SeqCst);
    }
    result
}
async fn enable_with_validation(state: &AppState, node: &str, validate: fn(&AppState) -> Result<(), String>) -> Result<(), String> {
    let _core = state.op_lock.lock().await;
    let before = state.protection.record();
    let settings = state.settings();
    let core_was_running = core::is_alive(state);
    let previous_user_stopped = core::user_stopped(state);
    if settings.active_profile.is_none() { return Err("PROFILE_REQUIRED: 请先选择订阅".into()); }
    if !core::is_alive(state) { core::start(state).await?; }
    let out = base_build(state)?;
    let nodes = out.config.get("proxies").and_then(Value::as_sequence).ok_or("NODE_UNSUPPORTED")?;
    let matches = nodes.iter().filter(|n| n.get("name").and_then(Value::as_str) == Some(node)).collect::<Vec<_>>();
    if matches.len() != 1 || !eligible(matches[0]) { return Err("NODE_UNSUPPORTED: 请使用独立、非链式的具体代理节点".into()); }
    let fingerprint = fingerprint(matches[0]);
    let network = network_identity();
    let proof = verify(state, node).await?;
    if network_identity() != network { return Err("NETWORK_CHANGED: 网络已变化，请重新核验".into()); }
    let now = profiles::now();
    let mut record = Record { enabled: true, phase: "enabling".into(), profile_id: settings.active_profile.clone(), network,
        previous_mode: before.previous_mode.clone().or_else(|| Some(settings.mode.clone())), owned_connection: before.owned_connection,
        owned_core_pid: if before.enabled { before.owned_core_pid } else if !core_was_running { core_pid(state) } else { None },
        previous_user_stopped: if before.enabled { before.previous_user_stopped } else { previous_user_stopped },
        approval: Some(Approval { name: node.into(), fingerprint, ip: proof.ip, country: proof.country, sources: proof.sources,
            verified_at: now, expires_at: now + TTL, endpoint: proof.endpoint }), error: None, ..Record::default() };
    state.protection.save(record.clone())?;
    let mut current = state.settings(); current.mode = "rule".into();
    let result = async {
        state.save_settings(current)?;
        validate(state)?;
        core::reload(state).await?;
        confirm_runtime(state).await?;
        close_protected_connections(state).await?;
        Ok::<(), String>(())
    }.await;
    match result {
        Ok(()) => { record.phase = "active".into(); state.protection.save(record)?; Ok(()) },
        Err(e) => {
            record.phase = "blocked".into(); record.error = Some(e.clone());
            if let Some(a) = record.approval.as_mut() { a.expires_at = 0; }
            state.protection.save(record)?;
            if core::reload(state).await.is_err() { core::stop(state); }
            Err(e)
        }
    }
}
pub async fn confirm_runtime(state: &AppState) -> Result<(), String> {
    state.protection.runtime_verified.store(false, Ordering::SeqCst);
    if !state.protection.enabled() { return Ok(()); }
    let valid = base_build(state).ok().and_then(|mut out| overlay(&mut out, &state.protection.record(), &state.settings().active_profile, &network_identity(), profiles::now()).ok()).unwrap_or(false);
    let expected = if valid { NODE } else { "REJECT" };
    let s = state.settings();
    let client = reqwest::Client::builder().no_proxy().timeout(Duration::from_secs(5)).build().map_err(|_| "CORE_UNAVAILABLE")?;
    let config: serde_json::Value = client.get(format!("{}/configs", core::controller_url(state))).bearer_auth(&s.secret)
        .send().await.map_err(|_| "READBACK_FAILED")?.error_for_status().map_err(|_| "READBACK_FAILED")?.json().await.map_err(|_| "READBACK_FAILED")?;
    let proxies: serde_json::Value = client.get(format!("{}/proxies", core::controller_url(state))).bearer_auth(&s.secret)
        .send().await.map_err(|_| "READBACK_FAILED")?.error_for_status().map_err(|_| "READBACK_FAILED")?.json().await.map_err(|_| "READBACK_FAILED")?;
    let rules: serde_json::Value = client.get(format!("{}/rules", core::controller_url(state))).bearer_auth(&s.secret)
        .send().await.map_err(|_| "READBACK_FAILED")?.error_for_status().map_err(|_| "READBACK_FAILED")?.json().await.map_err(|_| "READBACK_FAILED")?;
    if !runtime_matches(&config, &proxies, &rules, expected, strict_enabled(state)) {
        return Err("READBACK_FAILED: 内核未确认专用线路策略".into());
    }
    state.protection.runtime_verified.store(true, Ordering::SeqCst);
    Ok(())
}
fn runtime_matches(config: &serde_json::Value, proxies: &serde_json::Value, rules: &serde_json::Value, expected: &str, strict: bool) -> bool {
    let rules_match = rules["rules"].as_array().is_some_and(|rules| {
        DOMAINS.iter().enumerate().all(|(i, domain)| rules.get(i).is_some_and(|r|
            r["type"] == "DomainSuffix" && r["payload"] == *domain && r["proxy"] == GROUP))
            && (!strict || (rules.len() == DOMAINS.len() + 1 && rules.last().is_some_and(|r|
                r["type"] == "Match" && r["proxy"] == GROUP)))
    });
    config["mode"] == "rule" && proxies["proxies"][GROUP]["all"] == serde_json::json!([expected]) && rules_match
        && (!strict || (config["tun"]["dns-mode"] == "native" && config["tun"]["auto-route"] == true
            && config["tun"]["strict-route"] == true && config["allow-lan"] == false))
}
async fn close_protected_connections(state: &AppState) -> Result<(), String> {
    let s = state.settings();
    let client = reqwest::Client::builder().no_proxy().timeout(Duration::from_secs(5)).build().map_err(|_| "CORE_UNAVAILABLE")?;
    let response = client.get(format!("{}/connections", core::controller_url(state))).bearer_auth(&s.secret).send().await.map_err(|_| "CONNECTION_CLEANUP_FAILED")?;
    if !response.status().is_success() { return Err("CONNECTION_CLEANUP_FAILED".into()); }
    let connections: serde_json::Value = response.json().await.map_err(|_| "CONNECTION_CLEANUP_FAILED")?;
    for connection in connections["connections"].as_array().into_iter().flatten() {
        let host = connection["metadata"]["host"].as_str().unwrap_or("").to_ascii_lowercase();
        let protected = DOMAINS.iter().any(|d| host == *d || host.ends_with(&format!(".{d}")))
            || connection["chains"].as_array().is_some_and(|c| c.iter().any(|n| n == GROUP || n == NODE));
        if !protected { continue; }
        let id = connection["id"].as_str().ok_or("CONNECTION_CLEANUP_FAILED")?;
        if id.is_empty() || !id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-') { return Err("CONNECTION_CLEANUP_FAILED".into()); }
        if !client.delete(format!("{}/connections/{id}", core::controller_url(state))).bearer_auth(&s.secret)
            .send().await.map_err(|_| "CONNECTION_CLEANUP_FAILED")?.status().is_success() { return Err("CONNECTION_CLEANUP_FAILED".into()); }
    }
    Ok(())
}
#[tauri::command]
pub async fn disable_protection(app: AppHandle) -> Result<ProtectionStatus, String> {
    let state = app.state::<AppState>();
    let _operation = state.protection.gate.lock().await;
    disable_inner(app.clone()).await
}
// Caller holds the protection gate, including across privileged emergency recovery.
pub(crate) async fn disable_inner(app: AppHandle) -> Result<ProtectionStatus, String> {
    let state = app.state::<AppState>();
    if strict_enabled(&state) { strict::disable_inner(&app).await?; }
    let before = state.protection.record();
    if !before.enabled { return Ok(status(&state)); }
    if before.previous_mode.is_none() { return Err("SNAPSHOT_UNAVAILABLE: 恢复记录损坏，不能假装已恢复原网络".into()); }
    let mut restoring = before.clone(); restoring.phase = "restoring".into();
    state.protection.save(restoring)?;
    publish(&app);
    if before.owned_connection == Some(state.connection.status().revision) && state.connection.status().phase != "disconnected" {
        let result = crate::connection::disconnect_proxy(app.clone()).await?;
        if result.phase != "disconnected" {
            let mut failed = state.protection.record();
            failed.owned_connection = Some(result.revision);
            failed.error = Some("PARTIAL_RESTORE: 代理恢复失败，请重试".into());
            state.protection.save(failed)?;
            publish(&app);
            return Err("PARTIAL_RESTORE: 代理恢复失败，请重试".into());
        }
    }
    let result = restore_inner(&state, before).await;
    publish(&app);
    result?;
    crate::connection::recheck(&app).await;
    Ok(status(&state))
}
async fn restore_inner(state: &AppState, before: Record) -> Result<(), String> {
    let _core = state.op_lock.lock().await;
    let old_settings = state.settings();
    let mut restored = old_settings.clone();
    if restored.mode == "rule" { if let Some(mode) = &before.previous_mode { restored.mode = mode.clone(); } }
    *state.protection.record.lock().unwrap() = Record::default();
    let result = async {
        state.save_settings(restored)?;
        if core::is_alive(state) {
            core::reload(state).await?;
            close_protected_connections(state).await?;
        }
        state.protection.save(Record::default())?;
        if before.owned_core_pid.is_some() && before.owned_core_pid == core_pid(state) && !state.connection.connected() {
            core::stop(state);
            state.user_stopped.store(before.previous_user_stopped, Ordering::SeqCst);
        }
        Ok::<(), String>(())
    }.await;
    if let Err(e) = result {
        *state.protection.record.lock().unwrap() = before.clone();
        let _ = state.save_settings(old_settings);
        let mut failed = before;
        failed.phase = "restoring".into(); failed.error = Some("PARTIAL_RESTORE: 恢复失败，保留记录以便重试".into());
        let _ = state.protection.save(failed);
        if core::reload(state).await.is_err() { core::stop(state); }
        return Err(e);
    }
    Ok(())
}
pub fn spawn_monitor(app: AppHandle) {
    strict::spawn_heartbeat(app.clone());
    tauri::async_runtime::spawn(async move {
        loop {
            tokio::time::sleep(Duration::from_secs(10)).await;
            let state = app.state::<AppState>();
            if !state.protection.enabled() || !core::is_alive(&state) { continue; }
            let Ok(_operation) = state.protection.gate.try_lock() else { continue; };
            let _core = state.op_lock.lock().await;
            let r = state.protection.record();
            if confirm_runtime(&state).await.is_err() {
                if core::reload(&state).await.is_err() { core::stop(&state); }
                let _ = close_protected_connections(&state).await;
            }
            let valid = base_build(&state).ok().and_then(|mut out| overlay(&mut out, &r, &state.settings().active_profile, &network_identity(), profiles::now()).ok()).unwrap_or(false);
            if !valid && r.phase != "blocked" {
                let mut blocked = r; blocked.phase = "blocked".into();
                blocked.error = Some("REVERIFY_REQUIRED: 出口证据已失效，等待重新核验".into());
                let _ = state.protection.save(blocked);
                if core::reload(&state).await.is_err() { core::stop(&state); }
                let _ = close_protected_connections(&state).await;
                publish(&app);
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::Settings;
    #[cfg(unix)]
    use crate::state::Dirs;
    #[cfg(unix)]
    use std::sync::{Arc, atomic::AtomicU8};
    #[cfg(unix)]
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    fn fixture() -> (BuildOutput, Record) {
        let text = "proxies:\n- {name: A, type: ss, server: node.invalid, port: 443, cipher: aes-128-gcm, password: private}\nproxy-groups:\n- {name: Proxy, type: select, proxies: [A]}\nrules:\n- DOMAIN-SUFFIX,claude.ai,DIRECT\n- MATCH,Proxy\n";
        let out = crate::config::build_runtime(Some((text, "Original")), &Settings { mixins: vec![], ..Default::default() }).unwrap();
        let a = &out.config["proxies"].as_sequence().unwrap()[0];
        let r = Record { enabled: true, phase: "active".into(), profile_id: Some("p".into()), network: "network".into(),
            previous_mode: Some("global".into()), approval: Some(Approval { name: "A".into(), fingerprint: fingerprint(a),
                ip: "8.8.8.8".into(), country: "US".into(), sources: vec!["cloudflare".into(), "ipapi".into()],
                verified_at: 100, expires_at: 3700, endpoint: Some("8.8.8.8:443".into()) }), ..Record::default() };
        (out, r)
    }
    fn apply(out: &mut BuildOutput, r: &Record) -> Result<bool, String> {
        overlay(out, r, &Some("p".into()), "network", 101)
    }
    #[test]
    fn default_off_is_an_exact_no_op() {
        let (mut out, _) = fixture();
        let before = serde_yaml::to_string(&out.config).unwrap();
        assert!(!apply(&mut out, &Record::default()).unwrap());
        assert_eq!(before, serde_yaml::to_string(&out.config).unwrap());
    }
    #[test]
    fn strict_readback_requires_catch_all_native_dns_and_no_lan_listener() {
        let config = serde_json::json!({"mode":"rule", "allow-lan":false, "tun":{"dns-mode":"native", "auto-route":true, "strict-route":true}});
        let proxies = serde_json::json!({"proxies":{GROUP:{"all":[NODE]}}});
        let mut entries = DOMAINS.iter().map(|d| serde_json::json!({"type":"DomainSuffix", "payload":d, "proxy":GROUP})).collect::<Vec<_>>();
        entries.push(serde_json::json!({"type":"Match", "proxy":GROUP}));
        let rules = serde_json::json!({"rules":entries});
        assert!(runtime_matches(&config, &proxies, &rules, NODE, true));
        for key in ["dns-mode", "auto-route", "strict-route"] {
            let mut bad = config.clone(); bad["tun"].as_object_mut().unwrap().remove(key);
            assert!(!runtime_matches(&bad, &proxies, &rules, NODE, true));
        }
        let mut bad = config.clone(); bad["allow-lan"] = true.into();
        assert!(!runtime_matches(&bad, &proxies, &rules, NODE, true));
        let mut bad = rules.clone(); bad["rules"][4]["proxy"] = "DIRECT".into();
        assert!(!runtime_matches(&config, &proxies, &bad, NODE, true));
        assert!(runtime_matches(&config, &proxies, &bad, NODE, false));
        bad["rules"].as_array_mut().unwrap().pop();
        assert!(!runtime_matches(&config, &proxies, &bad, NODE, true));
    }
    #[test]
    fn strict_overlay_pins_the_endpoint_and_routes_everything_through_the_verified_group() {
        let (mut out, mut r) = fixture(); r.strict = true;
        assert!(apply(&mut out, &r).unwrap());
        assert_eq!(out.config["proxies"][0]["server"], "8.8.8.8");
        assert_eq!(out.config["proxies"][0]["port"], 443);
        assert_eq!(out.config["rules"][4], format!("MATCH,{GROUP}"));
        assert_eq!(out.config["rules"].as_sequence().unwrap().len(), 5);
        assert_eq!(out.config["tun"]["dns-mode"], "native");
        assert_eq!(out.config["dns"]["nameserver"][0], format!("https://1.1.1.1/dns-query#{GROUP}"));
        assert_eq!(out.config["dns"]["proxy-server-nameserver"][0], format!("https://1.1.1.1/dns-query#{GROUP}"));
        assert_eq!(out.config["allow-lan"], false);
        assert_eq!(out.config["proxy-groups"].as_sequence().unwrap().len(), 1);
    }
    #[test]
    #[ignore = "requires AURA_TEST_CORE; parser only, does not start TUN or change host networking"]
    fn strict_generated_config_passes_the_real_mihomo_parser() {
        let binary = std::env::var_os("AURA_TEST_CORE").expect("set AURA_TEST_CORE to the test core binary");
        let (mut out, mut r) = fixture(); r.strict = true;
        assert!(apply(&mut out, &r).unwrap());
        out.config.get_mut("tun").unwrap().as_mapping_mut().unwrap().insert("enable".into(), false.into());
        let root = home();
        let path = root.join("config.yaml");
        fs::write(&path, serde_yaml::to_string(&out.config).unwrap()).unwrap();
        let checked = std::process::Command::new(binary).arg("-d").arg(&root).arg("-f").arg(&path).arg("-t").output().unwrap();
        fs::remove_dir_all(root).unwrap();
        assert!(checked.status.success(), "{}{}", String::from_utf8_lossy(&checked.stdout), String::from_utf8_lossy(&checked.stderr));
    }
    #[test]
    fn strict_expiry_keeps_only_a_pinned_probe_alias_and_business_rejects() {
        let (mut out, mut r) = fixture(); r.strict = true;
        r.approval.as_mut().unwrap().expires_at = 0;
        assert!(!apply(&mut out, &r).unwrap());
        assert_eq!(out.config["proxies"][0]["name"], NODE);
        assert_eq!(out.config["proxy-groups"][0]["proxies"][0], "REJECT");
    }
    #[test]
    fn endpoint_pinning_preserves_explicit_tls_names_and_supplies_implicit_names() {
        let mut node: Mapping = serde_yaml::from_str("name: A\ntype: vless\nserver: original.invalid\nport: 443\ntls: true\n").unwrap();
        let (_, r) = fixture();
        let a = r.approval.as_ref().unwrap();
        assert_eq!(pin_node(node.clone(), a).unwrap()["servername"], "original.invalid");
        node.insert("servername".into(), "explicit.invalid".into());
        assert_eq!(pin_node(node.clone(), a).unwrap()["servername"], "explicit.invalid");
        node.insert("ports".into(), "1000-2000".into());
        assert!(pin_node(node, a).is_err());
    }
    #[test]
    fn protected_rules_precede_user_direct_without_mutating_original_node() {
        let (mut out, r) = fixture();
        let original = out.config["proxies"][0].clone();
        assert!(apply(&mut out, &r).unwrap());
        assert_eq!(out.config["rules"][0], format!("DOMAIN-SUFFIX,claude.ai,{GROUP}"));
        assert_eq!(out.config["rules"][4], "DOMAIN-SUFFIX,claude.ai,DIRECT");
        assert_eq!(out.config["proxies"][0], original);
        assert_eq!(out.config["proxies"][1]["name"], NODE);
        assert_eq!(out.rule_sources[0].origin, "protection");
        assert_eq!(out.config["mode"], "rule");
    }
    #[test]
    fn expired_profile_network_and_password_changes_block_instead_of_direct() {
        for case in 0..5 {
            let (mut out, mut r) = fixture();
            match case {
                0 => r.approval.as_mut().unwrap().expires_at = 100,
                1 => r.profile_id = Some("another".into()),
                2 => r.network = "changed".into(),
                3 => out.config.get_mut("proxies").unwrap().as_sequence_mut().unwrap()[0]["password"] = "changed".into(),
                _ => r.approval.as_mut().unwrap().country = "".into(),
            }
            assert!(!apply(&mut out, &r).unwrap());
            assert_eq!(out.config["proxy-groups"][1]["proxies"][0], "REJECT");
            assert_eq!(out.config["proxy-groups"][1]["empty-fallback"], "REJECT");
        }
    }
    #[test]
    fn a_duplicate_or_chained_node_cannot_reuse_an_approval() {
        let (mut out, r) = fixture();
        let duplicate = out.config["proxies"][0].clone();
        out.config.get_mut("proxies").unwrap().as_sequence_mut().unwrap().push(duplicate);
        assert!(!apply(&mut out, &r).unwrap());
        let (mut out, r) = fixture();
        out.config.get_mut("proxies").unwrap().as_sequence_mut().unwrap()[0]["dialer-proxy"] = "Proxy".into();
        assert!(!apply(&mut out, &r).unwrap());
    }
    #[test]
    fn reserved_names_and_mode_bypass_are_rejected() {
        let (mut out, r) = fixture();
        out.config.get_mut("proxy-groups").unwrap().as_sequence_mut().unwrap()[0]["name"] = GROUP.into();
        assert!(apply(&mut out, &r).is_err());
        assert!(validate_mode(&r, "direct").is_err());
        assert!(validate_mode(&r, "global").is_err());
        assert!(validate_mode(&r, "rule").is_ok());
        assert!(validate_mode(&Record::default(), "direct").is_ok());
    }
    #[test]
    fn public_address_validation_rejects_reserved_and_mapped_ranges() {
        for ip in ["127.0.0.1", "198.18.0.1", "192.0.2.1", "100.64.0.1", "::ffff:127.0.0.1", "2001:db8::1", "fc00::1", "invalid"] {
            assert!(!public_address(ip), "accepted {ip}");
        }
        assert!(public_address("8.8.8.8"));
        assert!(public_address("2606:4700:4700::1111"));
    }
    fn home() -> PathBuf {
        let root = std::env::temp_dir().join(format!("aura-protection-{}", uuid::Uuid::new_v4().simple()));
        fs::create_dir(&root).unwrap();
        root
    }
    #[test]
    fn recovery_record_is_private_has_no_credentials_and_restarts_blocked() {
        let root = home();
        let runtime = ProtectionRuntime::load(&root);
        let (_, record) = fixture();
        runtime.save(record).unwrap();
        let bytes = fs::read_to_string(&runtime.path).unwrap();
        assert!(!bytes.contains("password"));
        assert!(!bytes.contains("private"));
        #[cfg(unix)] {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(fs::metadata(&runtime.path).unwrap().permissions().mode() & 0o777, 0o600);
        }
        let resumed = ProtectionRuntime::load(&root);
        assert!(resumed.enabled());
        assert_eq!(resumed.record().approval.unwrap().expires_at, 0);
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn damaged_and_unknown_schema_records_never_silently_disable_routing() {
        for body in ["bad json", r#"{"schemaVersion":999}"#] {
            let root = home();
            let path = root.join("claude-routing.json");
            fs::write(&path, body).unwrap();
            let runtime = ProtectionRuntime::load(&root);
            assert!(runtime.enabled());
            assert_eq!(runtime.record().phase, "blocked");
            assert_eq!(fs::read_to_string(path).unwrap(), body);
            fs::remove_dir_all(root).unwrap();
        }
    }
    #[test]
    #[cfg(unix)]
    fn broken_symlinks_are_not_treated_as_missing_records() {
        let root = home();
        std::os::unix::fs::symlink(root.join("missing"), root.join("claude-routing.json")).unwrap();
        assert!(ProtectionRuntime::load(&root).enabled());
        fs::remove_dir_all(root).unwrap();
    }
    #[cfg(unix)]
    fn validate_without_process(state: &AppState) -> Result<(), String> { core::build(state, None).map(|_| ()) }

    // The local server stands in for the core. No proxy, route, TUN or firewall APIs are used.
    #[cfg(unix)]
    async fn mock_core(root: PathBuf, failure: Arc<AtomicU8>) -> u16 {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        tokio::spawn(async move {
            loop {
                let Ok((mut socket, _)) = listener.accept().await else { break };
                let root = root.clone(); let failure = failure.clone();
                tokio::spawn(async move {
                    let mut data = vec![0; 65536];
                    let n = socket.read(&mut data).await.unwrap_or(0);
                    let request = String::from_utf8_lossy(&data[..n]);
                    let first = request.lines().next().unwrap_or("");
                    let body = if first.starts_with("POST /aura/protection/verify") {
                        if failure.load(Ordering::SeqCst) == 1 { r#"{"ip":"8.8.8.8","country":"JP","sources":["cloudflare","ipapi"],"chain":["A"]}"#.to_string() }
                        else { r#"{"ip":"8.8.8.8","country":"US","sources":["cloudflare","ipapi"],"chain":["A"]}"#.to_string() }
                    } else if first.starts_with("GET /configs") {
                        if failure.load(Ordering::SeqCst) == 2 { r#"{"mode":"direct"}"#.into() } else { r#"{"mode":"rule"}"#.into() }
                    } else if first.starts_with("GET /proxies") {
                        let cfg: Value = serde_yaml::from_str(&fs::read_to_string(root.join("core/config.yaml")).unwrap()).unwrap();
                        let member = cfg["proxy-groups"].as_sequence().unwrap().iter().find(|g| g["name"] == GROUP)
                            .and_then(|g| g["proxies"][0].as_str()).unwrap_or("REJECT");
                        serde_json::json!({"proxies":{GROUP:{"all":[member]}}}).to_string()
                    } else if first.starts_with("GET /rules") {
                        serde_json::json!({"rules": DOMAINS.iter().map(|d| serde_json::json!({"type":"DomainSuffix","payload":d,"proxy":GROUP})).collect::<Vec<_>>()}).to_string()
                    } else { r#"{"connections":[]}"#.into() };
                    let code = if failure.load(Ordering::SeqCst) == 3 && first.starts_with("PUT /configs") { "500 Error" } else { "200 OK" };
                    let head = format!("HTTP/1.1 {code}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len());
                    let _ = socket.write_all(format!("{head}{body}").as_bytes()).await;
                });
            }
        });
        port
    }
    #[cfg(unix)]
    async fn state_with_fake_core(failure: Arc<AtomicU8>) -> (AppState, PathBuf) {
        let root = home();
        let port = mock_core(root.clone(), failure).await;
        let state = AppState::load(Dirs::new(root.clone()).unwrap());
        let text = "proxies:\n- {name: A, type: ss, server: node.invalid, port: 443, cipher: aes-128-gcm, password: private}\nproxy-groups:\n- {name: Proxy, type: select, proxies: [A]}\nrules:\n- MATCH,Proxy\n";
        fs::write(state.dirs.profile_file("p"), text).unwrap();
        state.save_settings(Settings { active_profile: Some("p".into()), mixins: vec![], mode: "global".into(), controller_port: port, aura_port: port, ..state.settings() }).unwrap();
        let child = std::process::Command::new("sleep").arg("60").spawn().unwrap();
        *state.core.lock().unwrap() = Some(child);
        (state, root)
    }
    #[tokio::test]
    #[cfg(unix)]
    async fn enabling_and_restoring_preserves_subscription_updates_and_other_settings() {
        let (state, root) = state_with_fake_core(Arc::new(AtomicU8::new(0))).await;
        enable_with_validation(&state, "A", validate_without_process).await.unwrap();
        assert!(state.protection.enabled());
        assert!(state.protection.runtime_verified.load(Ordering::SeqCst));
        assert_eq!(state.settings().mode, "rule");
        let mut edited = state.settings(); edited.theme = "dark".into(); state.save_settings(edited).unwrap();
        let updated = fs::read_to_string(state.dirs.profile_file("p")).unwrap() + "# subscription updated\n";
        fs::write(state.dirs.profile_file("p"), &updated).unwrap();
        restore_inner(&state, state.protection.record()).await.unwrap();
        assert!(!state.protection.enabled());
        assert_eq!(state.settings().mode, "global");
        assert_eq!(state.settings().theme, "dark");
        assert_eq!(fs::read_to_string(state.dirs.profile_file("p")).unwrap(), updated);
        core::stop(&state); fs::remove_dir_all(root).unwrap();
    }
    #[tokio::test]
    #[cfg(unix)]
    async fn verification_failure_leaves_the_original_settings_untouched() {
        let (state, root) = state_with_fake_core(Arc::new(AtomicU8::new(1))).await;
        assert!(enable_with_validation(&state, "A", validate_without_process).await.is_err());
        assert!(!state.protection.enabled());
        assert_eq!(state.settings().mode, "global");
        core::stop(&state); fs::remove_dir_all(root).unwrap();
    }
    #[tokio::test]
    #[cfg(unix)]
    async fn restore_failure_keeps_a_retryable_record_and_protected_mode() {
        let failure = Arc::new(AtomicU8::new(0));
        let (state, root) = state_with_fake_core(failure.clone()).await;
        enable_with_validation(&state, "A", validate_without_process).await.unwrap();
        failure.store(3, Ordering::SeqCst);
        assert!(restore_inner(&state, state.protection.record()).await.is_err());
        assert!(state.protection.enabled());
        assert_eq!(state.protection.record().phase, "restoring");
        assert_eq!(state.settings().mode, "rule");
        failure.store(0, Ordering::SeqCst);
        restore_inner(&state, state.protection.record()).await.unwrap();
        assert!(!state.protection.enabled());
        core::stop(&state); fs::remove_dir_all(root).unwrap();
    }
}
