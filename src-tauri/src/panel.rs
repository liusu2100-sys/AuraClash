//! 面板协议（docs/PANEL_PROTOCOL.md）：订阅响应头发现上报地址，经用户授权后
//! 定时把内核按小时汇总的流量上报给订阅服务商，并接收服务商的公告。

use crate::profiles::{self, Profile};
use crate::state::AppState;
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};
use std::time::Duration;
use tauri::{AppHandle, Emitter, Manager};

pub const PROTOCOL_VERSION: u32 = 1;
const DEFAULT_INTERVAL: u64 = 300;
const MIN_INTERVAL: u64 = 60;
/// 最多补报多久以前的数据
const MAX_BACKFILL: i64 = 7 * 86400;
const MAX_HOURS_PER_REPORT: usize = 168;

/// 用户的授权选择
pub mod consent {
    /// 尚未选择：不上报
    pub const PENDING: &str = "";
    pub const DENIED: &str = "denied";
    /// 只有每小时的上传、下载合计。账号订阅在后台开了流量保护时的最低级别
    pub const TOTAL: &str = "total";
    /// 流量、节点、规则分类、应用
    pub const BASIC: &str = "basic";
    /// 额外包含主域名
    pub const FULL: &str = "full";
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct PanelNotice {
    pub id: String,
    pub title: String,
    pub body: String,
    /// info / warn / error
    pub level: String,
    pub url: String,
    pub created_at: i64,
    /// 后台要求弹窗提醒（只弹一次）。旧后台没有这个字段
    pub popup: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct PanelLink {
    pub report_url: String,
    /// 上报地址所在主机，用于授权说明
    pub host: String,
    pub interval: u64,
    pub consent: String,
    pub consented_at: i64,
    /// 已成功上报到的小时（该小时仍会重报，因为可能还在增长）
    pub cursor: i64,
    pub last_report_at: i64,
    /// 遇到 429 时，在此时间之前不再上报
    pub next_at: i64,
    pub last_error: Option<String>,
    /// 凭证失效等情况暂停，下次更新订阅时重新发现后恢复
    pub paused: bool,
    /// 账号订阅的流量合计从哪个小时开始上报（流量保护）。0 表示没有要求，按授权时间算
    pub metered_from: i64,
    pub notices: Vec<PanelNotice>,
    pub dismissed: Vec<String>,
}

impl PanelLink {
    pub fn apply_default_consent(&mut self, now: i64) -> bool {
        if self.consent != consent::PENDING {
            return false;
        }
        self.consent = consent::BASIC.into();
        self.consented_at = now;
        self.cursor = 0;
        self.last_report_at = 0;
        self.next_at = 0;
        self.last_error = None;
        true
    }

    pub fn reporting(&self) -> bool {
        matches!(self.consent.as_str(), consent::TOTAL | consent::BASIC | consent::FULL) && !self.paused
    }

    /// 节点、应用、域名这些明细从哪个小时开始给。按整小时存储的数据无法拆分授权前后的部分，因此跳过授权所在小时。
    fn detail_from(&self, now: i64) -> i64 {
        let granted = if self.consented_at > 0 { self.consented_at } else { now };
        (granted / 3600).saturating_add(1).saturating_mul(3600)
    }

    /// 最早可以上报哪个小时。账号订阅的流量合计不受更改授权级别影响，否则每小时改一次就能一直不报。
    fn first_hour(&self, now: i64) -> i64 {
        if self.metered_from > 0 { self.metered_from.min(self.detail_from(now)) } else { self.detail_from(now) }
    }

    fn report_from(&self, now: i64) -> i64 {
        self.cursor.max(self.first_hour(now)).max(now.saturating_sub(MAX_BACKFILL))
    }

    /// 后台开了流量保护的账号订阅：没授权或拒绝过的改为只报合计，并记下合计从哪个小时开始报。返回是否有变化。
    /// fresh 为刚导入、以前没有流量的订阅，从当前小时算起；已有的订阅从授权后的下一个整点算起，不补报。
    pub fn require_totals(&mut self, now: i64, fresh: bool) -> bool {
        let mut changed = false;
        if self.consent == consent::DENIED || self.consent == consent::PENDING {
            self.consent = consent::TOTAL.into();
            self.consented_at = now;
            self.cursor = 0;
            self.last_error = None;
            self.metered_from = 0;
            changed = true;
        }
        if self.metered_from <= 0 {
            self.metered_from = if fresh { now / 3600 * 3600 } else { self.detail_from(now) };
            changed = true;
        }
        changed
    }
}

/// 订阅响应头里的面板信息
pub struct Discovered {
    pub report_url: String,
    pub interval: Option<u64>,
}

pub fn discover(report: Option<String>, interval: Option<String>) -> Option<Discovered> {
    let u = url::Url::parse(report?.trim()).ok()?;
    // 明文 http 只允许本机地址（便于自建面板调试）
    let local = matches!(u.host_str(), Some("127.0.0.1" | "localhost" | "[::1]"));
    if u.scheme() != "https" && !(u.scheme() == "http" && local) {
        return None;
    }
    Some(Discovered { report_url: u.to_string(), interval: interval.and_then(|v| v.trim().parse().ok()) })
}

/// 用新一次订阅响应更新面板关联：保留授权与游标，响应头消失则解除关联。
pub fn refresh_link(old: Option<PanelLink>, found: Option<Discovered>) -> Option<PanelLink> {
    let found = found?;
    let host = url::Url::parse(&found.report_url).ok().and_then(|u| u.host_str().map(String::from)).unwrap_or_default();
    let mut link = old.filter(|l| l.host == host).unwrap_or_default();
    link.report_url = found.report_url;
    link.host = host;
    link.interval = found.interval.unwrap_or(DEFAULT_INTERVAL).max(MIN_INTERVAL);
    link.paused = false;
    link.apply_default_consent(profiles::now());
    Some(link)
}

/// 本机随机密钥，不进入备份，换机后自然成为新设备。
fn device_secret(state: &AppState) -> String {
    let path = state.dirs.root.join("device.key");
    if let Ok(s) = std::fs::read_to_string(&path) {
        let s = s.trim().to_string();
        if s.len() >= 32 {
            return s;
        }
    }
    let s = uuid::Uuid::new_v4().simple().to_string() + &uuid::Uuid::new_v4().simple().to_string();
    let _ = std::fs::write(&path, &s);
    s
}

/// 每个服务商看到的设备 ID 都不同，无法跨服务商关联同一台设备。
pub fn derive_device_id(secret: &str, url: &str) -> String {
    let host = url::Url::parse(url.trim()).ok().and_then(|u| u.host_str().map(str::to_lowercase)).unwrap_or_default();
    let digest = Sha256::digest(format!("{secret}|{host}").as_bytes());
    digest.iter().take(16).map(|b| format!("{b:02x}")).collect()
}

pub fn device_id(state: &AppState, url: &str) -> String {
    derive_device_id(&device_secret(state), url)
}

pub fn client_header() -> String {
    format!("AuraClash/{} Platform/{} ({}; {}) mihomo/1.19", env!("CARGO_PKG_VERSION"), std::env::consts::OS, std::env::consts::OS, std::env::consts::ARCH)
}

pub(crate) fn device_name() -> String {
    #[cfg(target_os = "macos")]
    if let Ok(out) = std::process::Command::new("scutil").args(["--get", "ComputerName"]).output() {
        let name = String::from_utf8_lossy(&out.stdout).trim().to_string();
        if !name.is_empty() {
            return name;
        }
    }
    if let Ok(name) = std::env::var("COMPUTERNAME").or_else(|_| std::env::var("HOSTNAME")) {
        return name;
    }
    std::process::Command::new("hostname")
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .unwrap_or_default()
}

/// 每个维度只保留流量最大的前 limit 项，其余合并为「其他」
fn top(map: &Value, limit: usize) -> Value {
    let Some(obj) = map.as_object() else { return json!({}) };
    let bytes = |v: &Value| v["up"].as_i64().unwrap_or(0) + v["down"].as_i64().unwrap_or(0);
    let mut items: Vec<(&String, &Value)> = obj.iter().collect();
    items.sort_by(|a, b| bytes(b.1).cmp(&bytes(a.1)).then(a.0.cmp(b.0)));
    let mut out = Map::new();
    let mut rest = [0i64; 3];
    for (i, (k, v)) in items.into_iter().enumerate() {
        if i < limit {
            out.insert(k.chars().take(120).collect(), v.clone());
        } else {
            rest[0] += v["up"].as_i64().unwrap_or(0);
            rest[1] += v["down"].as_i64().unwrap_or(0);
            rest[2] += v["conns"].as_i64().unwrap_or(0);
        }
    }
    if rest != [0; 3] {
        out.insert("其他".into(), json!({ "up": rest[0], "down": rest[1], "conns": rest[2] }));
    }
    Value::Object(out)
}

/// 按授权级别裁剪内核导出的小时数据。早于 detail_from 的小时和“仅合计”级别只给合计。
pub fn build_hours(exported: &[Value], level: &str, detail_from: i64) -> Vec<Value> {
    exported
        .iter()
        .take(MAX_HOURS_PER_REPORT)
        .map(|h| {
            if level == consent::TOTAL || h["h"].as_i64().unwrap_or(0) < detail_from {
                return json!({ "h": h["h"], "total": h["total"] });
            }
            let mut o = json!({
                "h": h["h"],
                "total": h["total"],
                "node": top(&h["node"], 200),
                "cat": top(&h["cat"], 100),
                "app": top(&h["app"], 100),
            });
            if level == consent::FULL {
                o["domain"] = top(&h["domain"], 200);
            }
            o
        })
        .collect()
}

pub fn build_payload(device_id: &str, level: &str, hours: Vec<Value>) -> Value {
    json!({
        "v": PROTOCOL_VERSION,
        "device": {
            "id": device_id,
            "name": device_name(),
            "os": std::env::consts::OS,
            "arch": std::env::consts::ARCH,
            "app": env!("CARGO_PKG_VERSION"),
        },
        "level": level,
        "hours": hours,
    })
}

pub(crate) fn parse_notices(v: &Value) -> Vec<PanelNotice> {
    let Some(list) = v.get("notices").and_then(|n| n.as_array()) else { return vec![] };
    list.iter()
        .filter_map(|n| serde_json::from_value::<PanelNotice>(n.clone()).ok())
        .filter(|n| !n.id.is_empty() && !(n.title.is_empty() && n.body.is_empty()))
        .take(20)
        .map(|mut n| {
            n.title = n.title.chars().take(80).collect();
            n.body = n.body.chars().take(1000).collect();
            if !n.url.starts_with("https://") && !n.url.starts_with("http://") {
                n.url.clear();
            }
            n
        })
        .collect()
}

fn http_client(proxy_port: Option<u16>) -> Result<reqwest::Client, String> {
    http_client_scoped(proxy_port, false)
}

fn http_client_scoped(proxy_port: Option<u16>, scoped: bool) -> Result<reqwest::Client, String> {
    let mut b = reqwest::Client::builder().timeout(Duration::from_secs(20)).connect_timeout(Duration::from_secs(8)).no_proxy();
    if scoped { b = b.redirect(reqwest::redirect::Policy::none()); }
    // 与订阅下载同一原因：安卓不能走未初始化的平台证书校验器，否则上报会卡死
    #[cfg(target_os = "android")]
    {
        b = b.tls_backend_preconfigured(crate::profiles::mozilla_tls_config()?);
    }
    if let Some(port) = proxy_port {
        b = b.proxy(reqwest::Proxy::all(format!("http://127.0.0.1:{port}")).map_err(|e| e.to_string())?);
    }
    b.build().map_err(|e| e.to_string())
}

async fn export_hours(state: &AppState, tag: &str, from: i64) -> Result<Vec<Value>, String> {
    let s = state.settings();
    let resp = http_client(None)?
        .get(format!(
            "http://127.0.0.1:{}/aura/usage/export?tag={}&from={from}&to={}",
            s.aura_port,
            percent_encoding::utf8_percent_encode(tag, percent_encoding::NON_ALPHANUMERIC),
            profiles::now() + 3600
        ))
        .bearer_auth(&s.secret)
        .send()
        .await
        .map_err(|e| format!("读取统计失败：{e}"))?;
    resp.json::<Vec<Value>>().await.map_err(|e| format!("读取统计失败：{e}"))
}

enum Outcome {
    Ok { interval: Option<u64>, notices: Option<Vec<PanelNotice>>, traffic: Option<Box<crate::traffic::Traffic>> },
    /// 凭证失效或服务商关闭了上报
    Stop(String),
    RetryAfter(i64, String),
    Fail(String),
}

async fn post(url: &str, body: &Value, device_id: &str, proxy_port: Option<u16>, auth: Option<&str>) -> Outcome {
    let mut last = String::new();
    // 先直连，失败再走本地代理
    for port in [None, proxy_port].into_iter().take(if proxy_port.is_some() { 2 } else { 1 }) {
        let client = match http_client_scoped(port, auth.is_some()) {
            Ok(c) => c,
            Err(e) => return Outcome::Fail(e),
        };
        let request = client
            .post(url)
            .header("X-Aura-Device", device_id)
            .header("X-Aura-Client", client_header())
            .json(body);
        let request = if let Some(token) = auth { request.bearer_auth(token) } else { request };
        let resp = request.send().await;
        let resp = match resp {
            Ok(r) => r,
            Err(e) => {
                last = format!("网络错误：{e}");
                continue;
            }
        };
        let status = resp.status().as_u16();
        let retry = resp.headers().get("retry-after").and_then(|v| v.to_str().ok()).and_then(|v| v.parse::<i64>().ok());
        let v: Value = resp.json().await.unwrap_or_default();
        let msg = v.get("message").and_then(|m| m.as_str()).unwrap_or("").to_string();
        return match status {
            200..=299 => Outcome::Ok {
                interval: v.get("interval").and_then(|i| i.as_u64()),
                notices: v.get("notices").map(|_| parse_notices(&v)),
                traffic: v.get("traffic").and_then(|t| serde_json::from_value(t.clone()).ok()),
            },
            401 | 403 | 404 | 410 => Outcome::Stop(format!("服务商拒绝上报（HTTP {status}）{msg}")),
            429 => Outcome::RetryAfter(retry.unwrap_or(600).clamp(60, 86400), format!("上报过于频繁 {msg}")),
            _ => Outcome::Fail(format!("服务商返回 HTTP {status} {msg}")),
        };
    }
    Outcome::Fail(last)
}

fn update_link(state: &AppState, id: &str, expected: &PanelLink, revision: u64, f: impl FnOnce(&mut PanelLink)) -> Option<Profile> {
    let mut idx = state.profiles.lock().unwrap();
    let p = idx.items.iter_mut().find(|p| p.id == id)?;
    let current = p.panel.as_mut()?;
    if *state.panel_consent_changed.borrow() != revision || current.consent != expected.consent || current.consented_at != expected.consented_at || current.report_url != expected.report_url {
        return None;
    }
    f(current);
    let p = p.clone();
    drop(idx);
    let _ = state.save_profiles();
    Some(p)
}

async fn with_consent_guard<T>(mut changes: tokio::sync::watch::Receiver<u64>, work: impl std::future::Future<Output = Result<T, String>>) -> Result<T, String> {
    tokio::select! {
        biased;
        _ = changes.changed() => Err("上报授权已变更，旧请求已取消".into()),
        result = work => result,
    }
}

/// 立即上报一个订阅；返回更新后的配置
pub async fn report(app: &AppHandle, id: &str) -> Result<Profile, String> {
    let state = app.state::<AppState>();
    let changes = state.panel_consent_changed.subscribe();
    let revision = *changes.borrow();
    let p = state.profiles.lock().unwrap().items.iter().find(|p| p.id == id).cloned().ok_or("配置不存在")?;
    let link = p.panel.clone().ok_or("该订阅不支持上报")?;
    if !link.reporting() {
        return Err("未授权上报".into());
    }
    // 严格隔离期间普通内核停着，流量由隔离内核计量
    let alive = crate::core::is_alive(&state);
    if !alive && !state.isolation.active() {
        return Err("内核未运行".into());
    }
    let now = profiles::now();
    let (latest, outcome) = with_consent_guard(changes, async {
        let from = link.report_from(now);
        let exported = if alive { Some(export_hours(&state, id, from).await?) } else { None };
        let exported = state.isolation.merge_hours(id, exported, from).ok_or("没有要上报的流量")?;
        let latest = exported.last().and_then(|h| h["h"].as_i64()).unwrap_or(link.cursor);
        let report_url = if p.managed { crate::account::route(app, &link.report_url) } else { link.report_url.clone() };
        let scoped = if p.managed { crate::account::report_credentials(app, &report_url)? } else { None };
        if p.managed && scoped.is_none() && report_url.contains("/api/v1/usage.php") { return Err("上报地址不属于当前安装".into()) }
        let device = scoped.as_ref().map(|s| s.2.clone()).unwrap_or_else(|| device_id(&state, &p.url));
        let mut body = build_payload(&device, &link.consent, build_hours(&exported, &link.consent, link.detail_from(now)));
        if let Some((_, sequence, _)) = &scoped { body["sequence"] = json!(sequence); }
        let outcome = post(&report_url, &body, &device, Some(state.settings().mixed_port), scoped.as_ref().map(|s| s.0.as_str())).await;
        Ok((latest, outcome))
    }).await?;
    let result = match &outcome {
        Outcome::Ok { .. } => Ok(()),
        Outcome::Stop(e) | Outcome::RetryAfter(_, e) | Outcome::Fail(e) => Err(e.clone()),
    };
    // 后台算好的最新用量：马上用来判断要不要提醒、暂停，不等下一次刷新账号
    if let (true, Outcome::Ok { traffic: Some(traffic), .. }) = (p.managed, &outcome) {
        crate::account::adopt_traffic(app, traffic.as_ref().clone());
    }
    let updated = update_link(&state, id, &link, revision, |l| {
        l.last_report_at = now;
        match outcome {
            Outcome::Ok { interval, notices, .. } => {
                l.last_error = None;
                l.cursor = latest.max(l.cursor);
                if let Some(i) = interval {
                    l.interval = i.max(MIN_INTERVAL);
                }
                if let Some(n) = notices {
                    l.dismissed.retain(|d| n.iter().any(|x| &x.id == d));
                    l.notices = n;
                }
            }
            Outcome::Stop(e) => {
                l.paused = true;
                l.last_error = Some(e);
            }
            Outcome::RetryAfter(secs, e) => {
                l.next_at = now + secs;
                l.last_error = Some(e);
            }
            Outcome::Fail(e) => l.last_error = Some(e),
        }
    });
    let items = state.profiles.lock().unwrap().items.clone();
    let _ = app.emit("profiles-changed", &items);
    result?;
    updated.ok_or_else(|| "上报期间配置或授权已变更".into())
}

/// 后台上报循环：每分钟检查一次哪些订阅到了上报时间
pub fn spawn_reporter(app: AppHandle) {
    tauri::async_runtime::spawn(async move {
        loop {
            tokio::time::sleep(Duration::from_secs(60)).await;
            let state = app.state::<AppState>();
            let now = profiles::now();
            let due: Vec<String> = state
                .profiles
                .lock()
                .unwrap()
                .items
                .iter()
                .filter(|p| {
                    p.panel.as_ref().is_some_and(|l| {
                        l.reporting() && now >= l.next_at && now - l.last_report_at >= l.interval.max(MIN_INTERVAL) as i64
                    })
                })
                .map(|p| p.id.clone())
                .collect();
            for id in due {
                if let Err(e) = report(&app, &id).await {
                    log::warn!("上报 {id} 失败: {e}");
                }
            }
        }
    });
}

/// 账号订阅按后台的流量保护要求上报合计。重新激活后，因为凭据失效暂停的上报也在这里恢复。
pub fn require_managed_totals(app: &AppHandle, device_active: bool) {
    let state = app.state::<AppState>();
    let changed = {
        let mut idx = state.profiles.lock().unwrap();
        let now = profiles::now();
        let mut changed = false;
        for link in idx.items.iter_mut().filter(|p| p.managed).filter_map(|p| p.panel.as_mut()) {
            changed |= link.require_totals(now, false);
            if device_active && link.paused {
                link.paused = false;
                link.last_error = None;
                changed = true;
            }
        }
        if changed {
            state.panel_consent_changed.send_modify(|revision| *revision = revision.wrapping_add(1));
        }
        changed
    };
    if changed {
        if let Err(e) = state.save_profiles() {
            log::warn!("保存上报设置失败: {e}");
        }
        let items = state.profiles.lock().unwrap().items.clone();
        let _ = app.emit("profiles-changed", &items);
    }
}

/// 账号订阅从 from 开始、会上报给后台的本机流量（上传加下载），含严格隔离期间的。普通内核和隔离都没在运行时返回 None。
pub async fn local_bytes(state: &AppState, profile: &Profile, from: i64) -> Option<i64> {
    let start = from.max(profile.panel.as_ref()?.first_hour(profiles::now()));
    let isolated = state.isolation.local_bytes(&profile.id, start);
    if crate::core::is_alive(state) {
        return Some(core_bytes(state, profile, from).await?.saturating_add(isolated));
    }
    state.isolation.active().then(|| isolated.saturating_add(state.isolation.normal_bytes(&profile.id, from)))
}

/// 普通内核统计里还没报完的小时，按用户授权的级别裁剪。开启严格隔离、停普通内核之前留底用。
pub async fn exported(state: &AppState, profile: &Profile) -> Result<Vec<Value>, String> {
    let link = profile.panel.as_ref().ok_or("该订阅不支持上报")?;
    let now = profiles::now();
    let hours = export_hours(state, &profile.id, link.report_from(now)).await?;
    Ok(build_hours(&hours, &link.consent, link.detail_from(now)))
}

/// 普通内核统计到的部分。内核没运行时返回 None。
pub async fn core_bytes(state: &AppState, profile: &Profile, from: i64) -> Option<i64> {
    let link = profile.panel.as_ref()?;
    let start = from.max(link.first_hour(profiles::now()));
    let s = state.settings();
    let mut total = 0;
    // 清空过统计时，合计留在 metered 里
    for kind in ["proxy", "metered"] {
        let v: Value = http_client(None)
            .ok()?
            .get(format!(
                "http://127.0.0.1:{}/aura/usage?tag={}&kind={kind}&from={start}&to={}",
                s.aura_port,
                percent_encoding::utf8_percent_encode(&profile.id, percent_encoding::NON_ALPHANUMERIC),
                profiles::now() + 3600
            ))
            .bearer_auth(&s.secret)
            .timeout(Duration::from_secs(5))
            .send()
            .await
            .ok()?
            .json()
            .await
            .ok()?;
        total += v["total"]["up"].as_i64().unwrap_or(0) + v["total"]["down"].as_i64().unwrap_or(0);
    }
    Some(total)
}

/// 告诉内核之后的流量属于哪个订阅
pub async fn sync_usage_tag(state: &AppState) {
    let s = state.settings();
    let tag = s.active_profile.clone().unwrap_or_default();
    let Ok(client) = http_client(None) else { return };
    let _ = client
        .post(format!("http://127.0.0.1:{}/aura/usage/context", s.aura_port))
        .bearer_auth(&s.secret)
        .json(&json!({ "tag": tag }))
        .timeout(Duration::from_secs(3))
        .send()
        .await;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reporting_starts_after_the_grant_hour_and_never_moves_back_on_regrant() {
        let mut link = PanelLink { consent: consent::BASIC.into(), consented_at: 5400, ..Default::default() };
        assert_eq!(link.report_from(5500), 7200);
        link.consented_at = 7200;
        assert_eq!(link.report_from(7200), 10800);
        link.cursor = 14400;
        assert_eq!(link.report_from(14500), 14400);
        link.consented_at = 18100;
        assert_eq!(link.report_from(18200), 21600);
        link.consented_at = 0;
        assert_eq!(link.report_from(22000), 25200);
    }

    #[test]
    fn managed_totals_cannot_be_skipped_by_changing_the_level() {
        // 刚登录导入：合计从当前小时算起，明细从下一个整点开始
        let mut link = PanelLink { consent: consent::BASIC.into(), consented_at: 5400, ..Default::default() };
        assert!(link.require_totals(5400, true));
        assert_eq!((link.consent.as_str(), link.report_from(5400), link.detail_from(5400)), (consent::BASIC, 3600, 7200));
        assert!(!link.require_totals(5500, false), "已经设置过就不再变");
        // 每小时改一次授权级别，合计照样连续
        link.cursor = 10800;
        link.consented_at = 14000;
        assert_eq!(link.report_from(14000), 10800);
        // 以前明确拒绝过的：改为只报合计，从下一个整点开始，不补报
        let mut denied = PanelLink { consent: consent::DENIED.into(), consented_at: 100, cursor: 50, ..Default::default() };
        assert!(denied.require_totals(20_000, false));
        assert_eq!((denied.consent.as_str(), denied.report_from(20_000)), (consent::TOTAL, 21_600));
        assert!(denied.reporting());
        // 用户自己导入的订阅不受影响
        let own = PanelLink { consent: consent::BASIC.into(), consented_at: 5400, ..Default::default() };
        assert_eq!(own.report_from(5400), 7200);
    }

    #[tokio::test]
    async fn changing_consent_cancels_pending_work() {
        let (changed, rx) = tokio::sync::watch::channel(0u64);
        let (started, ready) = tokio::sync::oneshot::channel();
        let task = tokio::spawn(with_consent_guard(rx, async move {
            let _ = started.send(());
            std::future::pending::<Result<(), String>>().await
        }));
        ready.await.unwrap();
        changed.send_modify(|revision| *revision += 1);
        let result = tokio::time::timeout(Duration::from_secs(1), task).await.unwrap().unwrap();
        assert!(result.unwrap_err().contains("旧请求已取消"));
    }

    #[test]
    fn stale_report_cannot_overwrite_regranted_consent_in_the_same_second() {
        let root = std::env::temp_dir().join(format!("aura-consent-{}", uuid::Uuid::new_v4().simple()));
        let state = AppState::load(crate::state::Dirs::new(root.clone()).unwrap());
        let expected = PanelLink { consent: consent::BASIC.into(), consented_at: 5400, report_url: "https://panel.invalid/report".into(), ..Default::default() };
        state.profiles.lock().unwrap().items.push(Profile { id: "test".into(), panel: Some(expected.clone()), ..Default::default() });
        state.panel_consent_changed.send_modify(|revision| *revision += 1);
        assert!(update_link(&state, "test", &expected, 0, |l| l.cursor = 9999).is_none());
        assert_eq!(state.profiles.lock().unwrap().items[0].panel.as_ref().unwrap().cursor, 0);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn device_id_differs_per_host() {
        let a = derive_device_id("secret", "https://sub.a.com/s.php?t=1");
        let b = derive_device_id("secret", "https://sub.b.com/s.php?t=1");
        assert_eq!(a.len(), 32);
        assert_ne!(a, b);
        assert_eq!(a, derive_device_id("secret", "https://SUB.A.com/other"));
    }

    #[test]
    fn discover_requires_https_except_localhost() {
        assert!(discover(Some("https://p.com/r?t=1".into()), None).is_some());
        assert!(discover(Some("http://p.com/r".into()), None).is_none());
        assert!(discover(Some("http://127.0.0.1:8000/r".into()), Some("120".into())).is_some_and(|d| d.interval == Some(120)));
        assert!(discover(Some("javascript:alert(1)".into()), None).is_none());
        assert!(discover(None, None).is_none());
    }

    #[test]
    fn refresh_keeps_consent_for_same_host() {
        let first = refresh_link(None, discover(Some("https://p.com/r?t=1".into()), Some("30".into()))).unwrap();
        assert_eq!(first.interval, MIN_INTERVAL);
        assert_eq!(first.consent, consent::BASIC);
        assert!(first.consented_at > 0);
        let mut granted = first.clone();
        granted.consent = consent::BASIC.into();
        granted.paused = true;
        let again = refresh_link(Some(granted.clone()), discover(Some("https://p.com/r?t=2".into()), None)).unwrap();
        assert_eq!(again.consent, consent::BASIC);
        assert!(!again.paused);
        assert!(again.report_url.ends_with("t=2"));
        granted.consent = consent::FULL.into();
        // 换了服务商：授权不能沿用
        let other = refresh_link(Some(granted.clone()), discover(Some("https://evil.com/r".into()), None)).unwrap();
        assert_eq!(other.consent, consent::BASIC);
        assert!(refresh_link(Some(granted), None).is_none());
    }

    #[test]
    fn defaults_to_basic_only_for_undecided_profiles() {
        let mut pending = PanelLink { cursor: 3600, last_report_at: 123, ..Default::default() };
        assert!(pending.apply_default_consent(7201));
        assert_eq!(pending.consent, consent::BASIC);
        assert_eq!(pending.consented_at, 7201);
        assert_eq!(pending.report_from(7201), 10800);
        assert_eq!(pending.cursor, 0);
        assert!(!pending.apply_default_consent(9000));
        assert_eq!(pending.consented_at, 7201);
        for level in [consent::DENIED, consent::FULL, consent::BASIC] {
            let mut chosen = PanelLink { consent: level.into(), consented_at: 42, cursor: 3600, ..Default::default() };
            let original = chosen.clone();
            assert!(!chosen.apply_default_consent(9000));
            assert_eq!(chosen, original);
        }
    }

    #[test]
    fn hours_respect_consent_level() {
        let exported = vec![json!({
            "h": 3600, "total": {"up": 1, "down": 2, "conns": 1},
            "node": {"A": {"up": 1, "down": 2, "conns": 1}},
            "cat": {}, "app": {"Safari": {"up": 1, "down": 2, "conns": 1}},
            "domain": {"example.com": {"up": 1, "down": 2, "conns": 1}}
        })];
        let basic = build_hours(&exported, consent::BASIC, 0);
        assert!(basic[0].get("domain").is_none());
        assert_eq!(basic[0]["app"]["Safari"]["down"], 2);
        let full = build_hours(&exported, consent::FULL, 0);
        assert_eq!(full[0]["domain"]["example.com"]["up"], 1);
        // 仅合计、以及早于明细授权的小时，都只有合计
        for only_total in [build_hours(&exported, consent::TOTAL, 0), build_hours(&exported, consent::FULL, 7200)] {
            assert_eq!(only_total[0], json!({ "h": 3600, "total": {"up": 1, "down": 2, "conns": 1} }));
        }
    }

    #[test]
    fn top_merges_tail_into_other() {
        let mut m = Map::new();
        for i in 0..5 {
            m.insert(format!("n{i}"), json!({"up": i, "down": 0, "conns": 1}));
        }
        let t = top(&Value::Object(m), 2);
        let o = t.as_object().unwrap();
        assert_eq!(o.len(), 3);
        assert_eq!(o["n4"]["up"], 4);
        assert_eq!(o["其他"]["up"], 3); // n0 + n1 + n2
        assert_eq!(o["其他"]["conns"], 3);
    }

    #[test]
    fn notices_are_sanitized() {
        let v = json!({"notices": [
            {"id": "1", "title": "续费提醒", "body": "还有 3 天到期", "level": "warn", "url": "javascript:x"},
            {"id": "", "title": "无 ID"},
            {"id": "2", "title": "", "body": ""}
        ]});
        let n = parse_notices(&v);
        assert_eq!(n.len(), 1);
        assert_eq!(n[0].url, "");
    }

    #[test]
    fn popup_flag_is_kept_and_defaults_to_off_for_old_backends() {
        let v = json!({"notices": [
            {"id": "a", "title": "维护", "popup": true},
            {"id": "b", "title": "旧后台没有这个字段"}
        ]});
        let n = parse_notices(&v);
        assert_eq!((n[0].popup, n[1].popup), (true, false));
    }
}
