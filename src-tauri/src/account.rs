//! 账号：在客户端内注册、登录，并自动导入账号的订阅。接口规范见 docs/ACCOUNT_API.md。
//!
//! 只有构建时设置了 AURA_API_BASE 才启用；没有设置时应用和以前一样，不需要登录。
//! AURA_API_BASE 可以写多个地址（逗号分开），域名被封时自动换用，见 endpoints.rs。
//! 密码只在这里经 HTTPS 发给后台，不保存也不写日志。令牌由 secure_store 保存，前端拿不到。

use crate::panel::{self, PanelNotice};
use crate::secure_store;
use crate::state::AppState;
use crate::traffic::{self, Live, Local, Traffic};
use base64::Engine as _;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::Sha256;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter, Manager};

const CACHE_FILE: &str = "account.json";
const REFRESH_INTERVAL: Duration = Duration::from_secs(300);
/// 多久看一次账号订阅的实时流量
const TRAFFIC_INTERVAL: Duration = Duration::from_secs(20);
/// 流量用完停代理前，最多等上报多久
const REPORT_BEFORE_STOP: Duration = Duration::from_secs(6);
/// 只接受这个算法，避免后台返回的参数让客户端做计划外的运算
const CHALLENGE_ALGORITHM: &str = "PBKDF2/SHA-256";
const MAX_CHALLENGE_COST: u32 = 100_000;
const MAX_CHALLENGE_KEY_LENGTH: usize = 64;
const CHALLENGE_TIMEOUT: Duration = Duration::from_secs(90);

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct MemberView {
    pub id: String,
    pub username: String,
    pub email: String,
    pub email_verified: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct PlanView {
    pub id: String,
    pub name: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct SubscriptionView {
    pub revision: String,
    /// none / active / expiring / expired / disabled
    pub status: String,
    pub url: Option<String>,
    pub expires_at: Option<i64>,
    pub plan: Option<PlanView>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct Entitlements {
    pub ads: bool,
    pub proxy_allowed: Option<bool>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct DeviceView {
    pub id: String,
    pub installation_id: Option<String>,
    pub status: String,
    pub used: u32,
    pub limit: u32,
    pub reserved: u32,
    pub credential_version: u32,
    pub credentials_refresh_required: bool,
}

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
struct ResourceCredentials {
    pull: String,
    report: String,
    sequence: u64,
    generation: u32,
}

impl ResourceCredentials {
    fn new() -> Self {
        let random = || format!("{}{}", uuid::Uuid::new_v4().simple(), uuid::Uuid::new_v4().simple());
        Self { pull: format!("nbp_{}", random()), report: format!("nbr_{}", random()), sequence: 0, generation: 1 }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct Links {
    pub member: String,
    pub shop: String,
    /// 网页公告页（全部历史公告）。旧后台没有这个字段时为空
    pub notices: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct Me {
    pub operator_id: String,
    pub device: Option<DeviceView>,
    pub member: MemberView,
    pub subscription: SubscriptionView,
    pub entitlements: Entitlements,
    pub links: Links,
    pub notices: Vec<PanelNotice>,
    /// 后台支持的功能（password、email、redeem、web_login、device_replace、traffic）。旧后台为空，界面不显示这些入口
    pub features: Vec<String>,
    /// 流量用量和限额，见 traffic.rs。旧后台没有
    pub traffic: Option<Traffic>,
    /// 后台签名的有效期凭证，见 lease.rs。旧后台没有
    pub lease: Option<String>,
    /// 后台签名的地址列表，见 endpoints.rs。旧后台没有
    pub endpoints: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct ServerConfig {
    pub version: u32,
    pub brand: String,
    pub registration_enabled: bool,
    pub invite_required: bool,
    /// 有效期凭证的验签公钥（标准 base64）。构建时没写死公钥的版本，首次登录时记下它
    pub lease_public_key: Option<String>,
    pub operator_id: String,
    /// 后台签名的地址列表
    pub endpoints: Option<String>,
    pub features: Vec<String>,
    /// 网站能不能发邮件：不能时找回密码、验证邮箱都用不了。旧后台没有这一项，按能发处理
    pub mail_enabled: Option<bool>,
    /// 开了流量保护：账号订阅会上报流量合计，登录页要说明
    pub traffic_guard: bool,
}

/// 给界面的账号状态。不含令牌。
#[derive(Debug, Clone, Default, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct AccountStatus {
    /// 这个版本是否需要登录
    pub enabled: bool,
    pub logged_in: bool,
    pub me: Option<Me>,
    pub dismissed: Vec<String>,
    /// 后台暂时连不上，显示的是上次的数据
    pub offline: bool,
    /// 登录失效或刷新失败的原因
    pub last_error: Option<String>,
    /// 账号的订阅导入失败的原因。不影响登录
    pub sync_error: Option<String>,
    /// 托管订阅现在不能用的原因（到期、停用、离线太久、时间被往回调）。为空表示可以用或没有托管订阅
    pub access_block: Option<String>,
    /// 凭有效期凭证，托管订阅最晚能用到什么时候（Unix 秒）。离线时显示给用户
    pub usable_until: Option<i64>,
    /// 现在连的账号服务地址
    pub endpoint: Option<String>,
    /// 流量用量和限额，已加上本机还没上报的部分
    pub traffic: Option<Live>,
    /// 上次登录的用户名，登录页预填。不含密码
    pub last_account: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct AccountCache {
    me: Option<Me>,
    dismissed: Vec<String>,
    /// 见过的最晚时间（本机时间或凭证签发时间）。系统时间比它早很多，说明被往回调了
    max_seen: i64,
    /// 后台签名的地址列表原文和版本。每次启动重新验签，改过就不认
    endpoints: Option<String>,
    endpoints_version: u64,
    /// 上次能连上的地址，下次先试它
    active_endpoint: String,
    /// 上次登录的用户名，退出后保留
    last_account: String,
}

#[derive(Default)]
struct Inner {
    token: Option<String>,
    resources: Option<ResourceCredentials>,
    cache: AccountCache,
    offline: bool,
    last_error: Option<String>,
    sync_error: Option<String>,
    access_block: Option<String>,
    /// 有效期凭证的验签公钥：构建时写死的，或首次登录时记下的。为空时按旧规则，只看后台返回的状态
    lease_key: Option<Vec<u8>>,
    /// 验签通过的地址列表（主域名在前）
    signed_endpoints: Vec<String>,
    /// 上次推进“见过的最晚时间”的时刻（单调时钟），用来累计运行时长
    last_tick: Option<Instant>,
    /// 已经写进缓存文件的 max_seen，控制每分钟最多写一次
    seen_saved: i64,
    /// 账号订阅今天在本机的实时用量
    local_traffic: Option<Local>,
    /// 上次检查时是不是因为流量用完停着
    traffic_blocked: bool,
}

/// 账号的运行状态，只有启用账号的版本才注册。
pub struct AccountState {
    /// 本机身份用的地址（第一个内置地址）：钥匙串条目和设备 ID 按它算，换域名也不变
    base: String,
    /// 构建时写入的全部地址
    built_in: Vec<String>,
    /// 现在用的地址，请求成功时更新
    active: Arc<Mutex<String>>,
    /// 上次是不是经本地代理才连上账号服务的
    via_proxy: Arc<AtomicBool>,
    key: String,
    inner: Mutex<Inner>,
    sync_lock: tokio::sync::Mutex<()>,
    last_focus_refresh: Mutex<Instant>,
}

impl AccountState {
    fn status(&self) -> AccountStatus {
        let inner = self.inner.lock().unwrap();
        AccountStatus {
            enabled: true,
            logged_in: inner.token.is_some(),
            me: inner.cache.me.clone(),
            dismissed: inner.cache.dismissed.clone(),
            offline: inner.offline,
            last_error: inner.last_error.clone(),
            sync_error: inner.sync_error.clone(),
            access_block: inner.access_block.clone(),
            usable_until: inner.lease_key.as_ref().and_then(|key| {
                let lease = inner.cache.me.as_ref()?.lease.as_deref()?;
                crate::lease::verify(lease, key).filter(|c| c.allow).map(|c| c.until)
            }),
            endpoint: Some(self.active.lock().unwrap().clone()),
            traffic: inner.cache.me.as_ref().and_then(|m| m.traffic.as_ref()).map(|t| traffic::live(t, inner.local_traffic, now_secs())),
            last_account: Some(inner.cache.last_account.clone()).filter(|a| !a.is_empty()),
        }
    }

    /// 可信地址：签名列表加内置地址
    fn trusted(&self) -> Vec<String> {
        crate::endpoints::trusted(&self.inner.lock().unwrap().signed_endpoints, &self.built_in)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum AccountError {
    /// 后台明确返回的错误。retry_after 为限流时要等的秒数
    Api { status: u16, code: String, message: String, retry_after: Option<u64> },
    /// 连不上后台，或返回的内容无法识别
    Network(String),
    Local(String),
}

impl AccountError {
    pub fn is_session_invalid(&self) -> bool {
        matches!(self, AccountError::Api { status: 401, code, .. } if code == "session_invalid")
    }

    pub fn code(&self) -> &str {
        match self {
            AccountError::Api { code, .. } => code,
            _ => "",
        }
    }
}

impl std::fmt::Display for AccountError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            AccountError::Api { message, .. } => f.write_str(message),
            AccountError::Network(e) => write!(f, "无法连接账号服务：{e}"),
            AccountError::Local(e) => f.write_str(e),
        }
    }
}

impl From<AccountError> for String {
    fn from(e: AccountError) -> String {
        e.to_string()
    }
}

/// 登录、注册和账号操作返回给界面的错误。界面按 code 区分情况，按 retry_after 倒计时。
#[derive(Debug, Clone, Default, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct CommandError {
    pub code: String,
    pub message: String,
    pub retry_after: Option<u64>,
}

impl From<AccountError> for CommandError {
    fn from(e: AccountError) -> Self {
        let message = e.to_string();
        match e {
            AccountError::Api { code, retry_after, .. } => CommandError { code, message, retry_after },
            AccountError::Network(_) => CommandError { code: "network".into(), message, retry_after: None },
            AccountError::Local(_) => CommandError { code: "local".into(), message, retry_after: None },
        }
    }
}

impl From<String> for CommandError {
    fn from(message: String) -> Self {
        CommandError { code: "local".into(), message, retry_after: None }
    }
}

impl From<&str> for CommandError {
    fn from(message: &str) -> Self {
        message.to_string().into()
    }
}

/// 只接受 HTTPS；明文只允许本机地址，便于调试。
pub fn normalize_base(raw: &str) -> Option<String> {
    let u = url::Url::parse(raw.trim()).ok()?;
    let local = matches!(u.host_str(), Some("127.0.0.1" | "localhost" | "[::1]"));
    if (u.scheme() != "https" && !(u.scheme() == "http" && local)) || u.query().is_some() || u.fragment().is_some() {
        return None;
    }
    Some(u.as_str().trim_end_matches('/').to_string())
}

/// 构建时用 AURA_API_BASE 指定的第一个后台地址（本机身份按它算）。调试构建也可以在运行时用同名环境变量覆盖。
pub fn configured_base() -> Option<String> {
    crate::endpoints::built_in().into_iter().next()
}

fn http(proxy_port: Option<u16>) -> Result<reqwest::Client, AccountError> {
    http_with(proxy_port, Duration::from_secs(20), Duration::from_secs(8))
}

fn http_with(proxy_port: Option<u16>, total: Duration, connect: Duration) -> Result<reqwest::Client, AccountError> {
    let mut b = reqwest::Client::builder()
        .user_agent(panel::client_header())
        .timeout(total)
        .connect_timeout(connect)
        .redirect(reqwest::redirect::Policy::none())
        .no_proxy();
    // 与订阅下载同一原因：安卓不能走未初始化的平台证书校验器
    #[cfg(target_os = "android")]
    {
        b = b.tls_backend_preconfigured(crate::profiles::mozilla_tls_config().map_err(AccountError::Local)?);
    }
    if let Some(port) = proxy_port {
        b = b.proxy(reqwest::Proxy::all(format!("http://127.0.0.1:{port}")).map_err(|e| AccountError::Local(e.to_string()))?);
    }
    b.build().map_err(|e| AccountError::Local(e.to_string()))
}

/// 一次请求的结果，决定能不能换个地址重发。
enum Attempt {
    /// 账号接口给了应答（成功或业务错误）
    Answer(u16, Value),
    /// 请求确定没到后台：连不上、证书不对、被拦截页或 CDN 挡回。换地址重发是安全的
    NotSent(String),
    /// 说不清到没到：连上以后超时或断开、网关报 5xx。读请求可以换地址，写请求不能重发
    Unknown(String),
}

fn classify(result: Result<(u16, Value), reqwest::Error>) -> Attempt {
    match result {
        // 返回了账号接口的 JSON 才算连上
        Ok((status, value)) if value.get("ok").is_some_and(Value::is_boolean) => Attempt::Answer(status, value),
        Ok((status, _)) if (500..600).contains(&status) => Attempt::Unknown(format!("服务暂时不可用（HTTP {status}）")),
        Ok((status, _)) => Attempt::NotSent(format!("服务返回了无法识别的内容（HTTP {status}）")),
        Err(e) if e.is_connect() => Attempt::NotSent(network_reason(e)),
        Err(e) => Attempt::Unknown(network_reason(e)),
    }
}

/// 探测地址时用的超时，比正式请求短：只是看谁能连上
const PROBE_TIMEOUT: Duration = Duration::from_secs(8);
const PROBE_CONNECT_TIMEOUT: Duration = Duration::from_secs(5);

/// 账号接口的客户端。
///
/// 先用上次能用的地址；连不上时同时探测其余地址（先直连，都不行且内核在运行时再经本地代理，
/// 节点还能用时国内对域名的封锁就影响不到），谁先应答用谁，再只向它发一次真正的请求。
/// 登录、注册这类写请求只有在确定没到后台时才换地址，不会重复提交。
pub struct AccountClient {
    bases: Vec<String>,
    proxy_port: Option<u16>,
    device_id: String,
    /// 请求成功时写入用的地址
    active: Option<Arc<Mutex<String>>>,
    /// 上次是不是经代理才连上的；是的话下次先走代理，省掉直连超时
    via_proxy: Option<Arc<AtomicBool>>,
}

pub struct LoginOutcome {
    pub token: String,
    pub me: Me,
}

impl AccountClient {
    pub fn new(base: &str, proxy_port: Option<u16>, device_id: &str) -> Self {
        Self::with_bases(vec![base.trim_end_matches('/').to_string()], proxy_port, device_id, None)
    }

    /// 按顺序尝试多个地址；成功时把用到的地址写进 active。
    pub fn with_bases(bases: Vec<String>, proxy_port: Option<u16>, device_id: &str, active: Option<Arc<Mutex<String>>>) -> Self {
        AccountClient { bases, proxy_port, device_id: device_id.to_string(), active, via_proxy: None }
    }

    /// 记住“上次经代理才连上”，下次先走代理。
    pub fn remember_route(mut self, via_proxy: Arc<AtomicBool>) -> Self {
        self.via_proxy = Some(via_proxy);
        self
    }

    async fn once(&self, client: &reqwest::Client, base: &str, path: &str, body: Option<&Value>, token: Option<&str>) -> Result<(u16, Value), reqwest::Error> {
        let url = format!("{base}/api/v1/{path}");
        let mut request = match body {
            Some(b) => client.post(&url).json(b),
            None => client.get(&url),
        };
        request = request.header("X-Aura-Device", &self.device_id).header("X-Aura-Client", panel::client_header());
        if let Some(token) = token {
            request = request.bearer_auth(token);
        }
        let response = request.send().await?;
        let status = response.status().as_u16();
        let retry_after = response.headers().get("retry-after").and_then(|v| v.to_str().ok()).and_then(|v| v.trim().parse::<u64>().ok());
        let mut value = response.json::<Value>().await.unwrap_or(Value::Null);
        if let (Some(secs), Some(object)) = (retry_after, value.as_object_mut()) {
            object.insert("retryAfter".into(), json!(secs));
        }
        Ok((status, value))
    }

    async fn call(&self, path: &str, body: Option<&Value>, token: Option<&str>) -> Result<Value, AccountError> {
        let Some(first) = self.bases.first() else { return Err(AccountError::Network("没有可用的服务地址".into())) };
        let write = body.is_some();

        // 1. 上次能用的地址。上次是经代理才连上的，这次也先走代理
        let first_proxy = self.proxy_port.filter(|_| self.via_proxy.as_ref().is_some_and(|f| f.load(Ordering::Relaxed)));
        let last = match classify(self.once(&http(first_proxy)?, first, path, body, token).await) {
            Attempt::Answer(status, value) => return self.finish(first, first_proxy, status, value),
            // 写请求可能已经被处理了，换地址重发会重复提交（验证题只能用一次），交给用户重试
            Attempt::Unknown(reason) if write => return Err(AccountError::Network(reason)),
            Attempt::NotSent(reason) | Attempt::Unknown(reason) => reason,
        };

        // 2. 找一个现在能连上的地址：同时探测，谁先应答用谁
        let Some((base, proxy)) = self.find_reachable(first, first_proxy).await else { return Err(AccountError::Network(last)) };

        // 3. 只向选中的地址发一次真正的请求
        match classify(self.once(&http(proxy)?, &base, path, body, token).await) {
            Attempt::Answer(status, value) => self.finish(&base, proxy, status, value),
            Attempt::NotSent(reason) | Attempt::Unknown(reason) => Err(AccountError::Network(reason)),
        }
    }

    /// 记下这次用的地址和走法，把应答转成结果。
    fn finish(&self, base: &str, proxy: Option<u16>, status: u16, value: Value) -> Result<Value, AccountError> {
        if let Some(active) = &self.active {
            *active.lock().unwrap() = base.to_string();
        }
        if let Some(flag) = &self.via_proxy {
            flag.store(proxy.is_some(), Ordering::Relaxed);
        }
        if status == 200 && value["ok"].as_bool() == Some(true) {
            return Ok(value);
        }
        match value["message"].as_str() {
            Some(message) if status >= 400 => {
                Err(AccountError::Api {
                    status,
                    code: value["code"].as_str().unwrap_or_default().to_string(),
                    message: message.to_string(),
                    retry_after: value["retryAfter"].as_u64().map(|s| s.clamp(1, 86_400)),
                })
            }
            _ => Err(AccountError::Network(format!("服务返回了无法识别的内容（HTTP {status}）"))),
        }
    }

    /// 同时探测还没试过的走法：先直连其余地址，都不通且有代理时再经代理探测全部地址。返回第一个应答的。
    async fn find_reachable(&self, tried: &str, tried_proxy: Option<u16>) -> Option<(String, Option<u16>)> {
        let rounds = std::iter::once(None).chain(self.proxy_port.map(Some));
        for proxy in rounds {
            let candidates: Vec<String> = self.bases.iter().filter(|b| !(proxy == tried_proxy && b.as_str() == tried)).cloned().collect();
            if let Some(base) = self.race(proxy, candidates).await {
                return Some((base, proxy));
            }
        }
        None
    }

    /// 向每个地址同时请求公开的配置接口，返回最先给出账号接口应答的地址；其余请求随之取消。
    async fn race(&self, proxy: Option<u16>, bases: Vec<String>) -> Option<String> {
        if bases.is_empty() {
            return None;
        }
        let client = http_with(proxy, PROBE_TIMEOUT, PROBE_CONNECT_TIMEOUT).ok()?;
        let mut probes = tokio::task::JoinSet::new();
        for base in bases {
            let client = client.clone();
            let device = self.device_id.clone();
            probes.spawn(async move {
                let response = client.get(format!("{base}/api/v1/config.php")).header("X-Aura-Device", device).header("X-Aura-Client", panel::client_header()).send().await.ok()?;
                let value = response.json::<Value>().await.ok()?;
                value.get("ok").is_some_and(Value::is_boolean).then_some(base)
            });
        }
        while let Some(done) = probes.join_next().await {
            if let Ok(Some(base)) = done {
                return Some(base);
            }
        }
        None
    }

    pub async fn config(&self) -> Result<ServerConfig, AccountError> {
        let v = self.call("config.php", None, None).await?;
        serde_json::from_value(v).map_err(|e| AccountError::Network(e.to_string()))
    }

    /// 取题并在后台线程算完，返回提交用的答案。
    async fn solved_challenge(&self) -> Result<String, AccountError> {
        let v = self.call("auth/challenge.php", None, None).await?;
        let challenge = v["challenge"].clone();
        tauri::async_runtime::spawn_blocking(move || solve_challenge(&challenge, CHALLENGE_TIMEOUT))
            .await
            .map_err(|e| AccountError::Local(e.to_string()))?
            .map_err(AccountError::Local)
    }

    fn device(&self) -> Value {
        json!({
            "id": self.device_id,
            "name": panel::device_name(),
            "os": std::env::consts::OS,
            "arch": std::env::consts::ARCH,
            "app": env!("CARGO_PKG_VERSION"),
        })
    }

    pub async fn login(&self, account: &str, password: &str) -> Result<LoginOutcome, AccountError> {
        let challenge = self.solved_challenge().await?;
        let body = json!({ "protocol": 2, "account": account, "password": password, "challenge": challenge, "device": self.device() });
        outcome(self.call("auth/login.php", Some(&body), None).await?)
    }

    pub async fn register(&self, username: &str, password: &str, email: &str, invite_code: &str) -> Result<LoginOutcome, AccountError> {
        let challenge = self.solved_challenge().await?;
        let body = json!({
            "protocol": 2,
            "username": username,
            "password": password,
            "email": email,
            "inviteCode": invite_code,
            "challenge": challenge,
            "device": self.device(),
        });
        outcome(self.call("auth/register.php", Some(&body), None).await?)
    }

    pub async fn forgot(&self, account: &str) -> Result<String, AccountError> {
        let challenge = self.solved_challenge().await?;
        let body = json!({ "account": account, "challenge": challenge });
        let v = self.call("auth/forgot.php", Some(&body), None).await?;
        Ok(v["message"].as_str().unwrap_or("如果账号存在且绑定了邮箱，我们已发送重置邮件。").to_string())
    }

    pub async fn me(&self, token: &str) -> Result<Me, AccountError> {
        parse_me(&self.call("me.php", None, Some(token)).await?)
    }

    pub async fn logout(&self, token: &str) -> Result<(), AccountError> {
        self.call("logout.php", Some(&json!({})), Some(token)).await.map(|_| ())
    }

    /// replace_link：名额满时让出名额的那条设备链接
    pub async fn activate(&self, token: &str, pull: &str, report: &str, reactivate: bool, replace_link: Option<&str>) -> Result<Me, AccountError> {
        let mut body = json!({"pullCredential": pull, "reportCredential": report, "reactivate": reactivate});
        if let Some(id) = replace_link {
            body["replaceLinkId"] = json!(id);
        }
        parse_me(&self.call("devices/activate.php", Some(&body), Some(token)).await?)
    }

    /// 改密码。其他设备的登录全部失效，本机拿到新令牌。
    pub async fn change_password(&self, token: &str, current: &str, new: &str) -> Result<LoginOutcome, AccountError> {
        outcome(self.call("account/password.php", Some(&json!({"currentPassword": current, "newPassword": new})), Some(token)).await?)
    }

    /// 绑定或更换邮箱，返回最新账号和有没有发出验证邮件。
    pub async fn change_email(&self, token: &str, email: &str, current: &str) -> Result<(Me, bool), AccountError> {
        let v = self.call("account/email.php", Some(&json!({"email": email, "currentPassword": current})), Some(token)).await?;
        Ok((parse_me(&v)?, v["mailSent"].as_bool().unwrap_or(false)))
    }

    pub async fn send_verify_mail(&self, token: &str) -> Result<String, AccountError> {
        let v = self.call("account/verify-mail.php", Some(&json!({})), Some(token)).await?;
        Ok(v["message"].as_str().unwrap_or("验证邮件已发送").to_string())
    }

    /// 兑换卡密，返回最新账号和结果说明。
    pub async fn redeem(&self, token: &str, code: &str) -> Result<(Me, String), AccountError> {
        let v = self.call("account/redeem.php", Some(&json!({"code": code})), Some(token)).await?;
        Ok((parse_me(&v)?, v["message"].as_str().unwrap_or("兑换成功").to_string()))
    }

    /// 一次性网页登录地址。
    pub async fn web_login(&self, token: &str, target: &str) -> Result<String, AccountError> {
        let v = self.call("account/web-login.php", Some(&json!({"target": target})), Some(token)).await?;
        v["url"].as_str().map(String::from).ok_or_else(|| AccountError::Network("服务没有返回登录地址".into()))
    }

    pub async fn devices(&self, token: &str) -> Result<Value, AccountError> {
        self.call("devices/index.php", None, Some(token)).await
    }

    pub async fn revoke_device(&self, token: &str, id: &str) -> Result<(), AccountError> {
        self.call("devices/revoke.php", Some(&json!({"id": id})), Some(token)).await.map(|_| ())
    }

    pub async fn network_grant(&self, token: &str) -> Result<(), AccountError> {
        self.call("devices/network-grant.php", Some(&json!({})), Some(token)).await.map(|_| ())
    }
}

/// 错误信息里不带请求内容和完整地址。
fn network_reason(e: reqwest::Error) -> String {
    if e.is_timeout() {
        "连接超时".into()
    } else if e.is_connect() {
        "连接失败".into()
    } else {
        e.without_url().to_string()
    }
}

fn outcome(v: Value) -> Result<LoginOutcome, AccountError> {
    let token = v["token"].as_str().filter(|t| !t.is_empty()).ok_or_else(|| AccountError::Network("服务没有返回登录凭证".into()))?.to_string();
    Ok(LoginOutcome { token, me: parse_me(&v)? })
}

/// 公告走面板协议同样的清理：截断长度，链接只接受 http(s)。
fn parse_me(v: &Value) -> Result<Me, AccountError> {
    let mut me: Me = serde_json::from_value(v.clone()).map_err(|e| AccountError::Network(e.to_string()))?;
    me.notices = panel::parse_notices(v);
    Ok(me)
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn unhex(s: &str) -> Option<Vec<u8>> {
    if s.len() % 2 != 0 || !s.is_ascii() {
        return None;
    }
    (0..s.len()).step_by(2).map(|i| u8::from_str_radix(&s[i..i + 2], 16).ok()).collect()
}

/// 解 Altcha 工作量证明：逐个尝试计数器，直到派生密钥以 keyPrefix 开头。
pub fn solve_challenge(challenge: &Value, timeout: Duration) -> Result<String, String> {
    const BAD: &str = "安全验证题格式不正确";
    let p = &challenge["parameters"];
    if p["algorithm"].as_str() != Some(CHALLENGE_ALGORITHM) {
        return Err("不支持的安全验证算法".into());
    }
    let cost = p["cost"].as_u64().filter(|c| (1..=MAX_CHALLENGE_COST as u64).contains(c)).ok_or(BAD)? as u32;
    let key_length = p["keyLength"].as_u64().filter(|k| (1..=MAX_CHALLENGE_KEY_LENGTH as u64).contains(k)).ok_or(BAD)? as usize;
    let prefix = p["keyPrefix"].as_str().filter(|s| !s.is_empty()).ok_or(BAD)?.to_ascii_lowercase();
    let nonce = p["nonce"].as_str().and_then(unhex).ok_or(BAD)?;
    let salt = p["salt"].as_str().and_then(unhex).ok_or(BAD)?;

    let deadline = Instant::now() + timeout;
    let mut key = vec![0u8; key_length];
    let mut password = Vec::with_capacity(nonce.len() + 4);
    for counter in 0..u32::MAX {
        if counter % 16 == 0 && Instant::now() > deadline {
            break;
        }
        password.clear();
        password.extend_from_slice(&nonce);
        password.extend_from_slice(&counter.to_be_bytes());
        pbkdf2::pbkdf2_hmac::<Sha256>(&password, &salt, cost, &mut key);
        let derived = hex(&key);
        if derived.starts_with(&prefix) {
            let payload = json!({ "challenge": challenge, "solution": { "counter": counter, "derivedKey": derived } });
            return Ok(base64::engine::general_purpose::STANDARD.encode(payload.to_string()));
        }
    }
    Err("安全验证超时，请重试".into())
}

// —— 应用内状态 ——

fn cache_path(state: &AppState) -> std::path::PathBuf {
    state.dirs.root.join(CACHE_FILE)
}

fn save_cache(app: &AppHandle) {
    let state = app.state::<AppState>();
    let account = app.state::<AccountState>();
    let cache = account.inner.lock().unwrap().cache.clone();
    if let Err(e) = crate::settings::save_json(&cache_path(&state), &cache) {
        log::warn!("保存账号缓存失败: {e}");
    }
}

fn emit(app: &AppHandle) {
    if let Some(account) = app.try_state::<AccountState>() {
        let _ = app.emit("account-changed", account.status());
    }
}

/// 应用启动时调用。没有配置后台地址时什么都不做。
pub fn init(app: &AppHandle) {
    let built_in = crate::endpoints::built_in();
    let Some(base) = built_in.first().cloned() else { return };
    let state = app.state::<AppState>();
    let host = url::Url::parse(&base).ok().and_then(|u| u.host_str().map(String::from)).unwrap_or_default();
    let key = format!("{}|{host}", app.config().identifier);
    let mut inner = Inner { cache: crate::settings::load_json(&cache_path(&state)), ..Default::default() };
    match secure_store::load(&state.dirs.root, &key) {
        Ok(token) => inner.token = token,
        Err(e) => inner.last_error = Some(e),
    }
    inner.lease_key = crate::lease::built_in_key().or_else(|| {
        secure_store::load_resources(&state.dirs.root, &lease_key_name(&key)).ok().flatten().and_then(|raw| crate::lease::decode_key(&raw))
    });
    // 上次存下的签名列表：重新验签，改过或换了公钥就不认
    if let (Some(doc), Some(key)) = (inner.cache.endpoints.clone(), inner.lease_key.clone()) {
        let operator = inner.cache.me.as_ref().map(|m| m.operator_id.clone()).unwrap_or_default();
        match crate::lease::verify_endpoints(&doc, &key).filter(|l| l.ver == inner.cache.endpoints_version).and_then(|l| crate::endpoints::accept(&l, 0, &operator)) {
            Some(list) => inner.signed_endpoints = list,
            None => { inner.cache.endpoints = None; inner.cache.endpoints_version = 0; }
        }
    }
    let trusted = crate::endpoints::trusted(&inner.signed_endpoints, &built_in);
    let active = if trusted.contains(&inner.cache.active_endpoint) { inner.cache.active_endpoint.clone() } else { trusted.first().cloned().unwrap_or_else(|| base.clone()) };
    app.manage(AccountState {
        base,
        built_in,
        active: Arc::new(Mutex::new(active)),
        via_proxy: Arc::new(AtomicBool::new(false)),
        key,
        inner: Mutex::new(inner),
        sync_lock: tokio::sync::Mutex::new(()),
        last_focus_refresh: Mutex::new(Instant::now()),
    });

    spawn_traffic_watch(app.clone());
    let handle = app.clone();
    tauri::async_runtime::spawn(async move {
        loop {
            let logged_in = handle.state::<AccountState>().inner.lock().unwrap().token.is_some();
            if logged_in {
                let _ = refresh(&handle).await;
            } else {
                // 登录失效后不再刷新，但已经下载的托管订阅照样要到点停用
                enforce_access(&handle).await;
            }
            let jitter = uuid::Uuid::new_v4().as_bytes()[0] as u64 % 31;
            tokio::time::sleep(REFRESH_INTERVAL + Duration::from_secs(jitter)).await;
        }
    });
}

pub fn refresh_on_focus(app: &AppHandle) {
    let Some(account) = app.try_state::<AccountState>() else { return };
    let mut last = account.last_focus_refresh.lock().unwrap();
    if last.elapsed() < Duration::from_secs(60) { return }
    *last = Instant::now();
    let handle = app.clone();
    tauri::async_runtime::spawn(async move { let _ = refresh(&handle).await; });
}

fn client(app: &AppHandle) -> Result<AccountClient, String> {
    let state = app.state::<AppState>();
    let account = app.try_state::<AccountState>().ok_or("这个版本没有启用账号")?;
    let device = panel::device_id(&state, &account.base);
    let proxy = crate::core::is_alive(&state).then(|| state.settings().mixed_port);
    let active = account.active.lock().unwrap().clone();
    let bases = crate::endpoints::candidates(&active, &account.inner.lock().unwrap().signed_endpoints, &account.built_in);
    Ok(AccountClient::with_bases(bases, proxy, &device, Some(account.active.clone())).remember_route(account.via_proxy.clone()))
}

/// 采用后台下发的签名地址列表：验签、版本不旧、属于这个后台才用。没有验签公钥时不用，只认内置地址。
fn adopt_endpoints(app: &AppHandle, doc: Option<&str>, operator: &str) {
    let Some(doc) = doc else { return };
    let account = app.state::<AccountState>();
    let changed = {
        let mut inner = account.inner.lock().unwrap();
        let Some(key) = inner.lease_key.clone() else { return };
        let Some(list) = crate::lease::verify_endpoints(doc, &key) else {
            log::warn!("账号服务的地址列表验签失败，忽略");
            return;
        };
        let Some(endpoints) = crate::endpoints::accept(&list, inner.cache.endpoints_version, operator) else { return };
        if inner.cache.endpoints.as_deref() == Some(doc) {
            false
        } else {
            inner.signed_endpoints = endpoints;
            inner.cache.endpoints = Some(doc.to_string());
            inner.cache.endpoints_version = list.ver;
            true
        }
    };
    // 现在用的地址被移出列表时，换成新的主地址
    let trusted = account.trusted();
    {
        let mut active = account.active.lock().unwrap();
        if !trusted.contains(&active) {
            if let Some(first) = trusted.first() {
                *active = first.clone();
            }
        }
    }
    if changed || remember_active(app) {
        save_cache(app);
    }
}

/// 把这次能连上的地址记进缓存，下次启动先试它。返回是否有变化（调用方负责保存）。
fn remember_active(app: &AppHandle) -> bool {
    let account = app.state::<AccountState>();
    let active = account.active.lock().unwrap().clone();
    let mut inner = account.inner.lock().unwrap();
    if inner.cache.active_endpoint == active {
        return false;
    }
    log::info!("账号服务改用 {active}");
    inner.cache.active_endpoint = active;
    true
}

/// 账号服务的地址（上次能用的在前），检查客户端更新时用。没有启用账号的版本返回 None。
pub fn service_bases(app: &AppHandle) -> Option<Vec<String>> {
    let account = app.try_state::<AccountState>()?;
    let active = account.active.lock().unwrap().clone();
    let signed = account.inner.lock().unwrap().signed_endpoints.clone();
    Some(crate::endpoints::candidates(&active, &signed, &account.built_in))
}

/// 托管订阅和上报地址换到现在能连上的地址。不属于账号服务的地址原样返回。
pub fn route(app: &AppHandle, url: &str) -> String {
    let Some(account) = app.try_state::<AccountState>() else { return url.to_string() };
    let active = account.active.lock().unwrap().clone();
    crate::endpoints::rebase(url, &account.trusted(), &active)
}

async fn adopt_login(app: &AppHandle, outcome: LoginOutcome) -> Result<AccountStatus, String> {
    let state = app.state::<AppState>();
    let account = app.state::<AccountState>();
    // 令牌存不下时不算登录成功，同时吊销它，免得后台留着一个没人持有的令牌
    if let Err(e) = secure_store::save(&state.dirs.root, &account.key, &outcome.token) {
        if let Ok(c) = client(app) {
            let _ = c.logout(&outcome.token).await;
        }
        return Err(e);
    }
    {
        let mut inner = account.inner.lock().unwrap();
        inner.token = Some(outcome.token);
        inner.resources = None;
        inner.cache.me = Some(outcome.me.clone());
        inner.cache.last_account = outcome.me.member.username.clone();
        inner.offline = false;
        inner.last_error = None;
        inner.sync_error = None;
    }
    save_cache(app);
    pin_lease_key(app).await;
    adopt_endpoints(app, outcome.me.endpoints.as_deref(), &outcome.me.operator_id);
    reconcile(app, &outcome.me).await;
    emit(app);
    Ok(app.state::<AccountState>().status())
}

/// 让账号的托管订阅和后台保持一致。失败只记录原因：登录已经成功，用户可以在订阅页重试。
async fn sync_subscription(app: &AppHandle, me: &Me) {
    let result = sync_managed(app, me, false, None).await;
    let account = app.state::<AccountState>();
    account.inner.lock().unwrap().sync_error = result.err();
}

async fn sync_managed(app: &AppHandle, me: &Me, reactivate: bool, replace_link: Option<&str>) -> Result<(), String> {
    let account_state = app.state::<AccountState>();
    let _guard = account_state.sync_lock.lock().await;
    if account_state.inner.lock().unwrap().cache.me.as_ref().map_or(true, |current| current.member.id != me.member.id) {
        return Err("账号已变更，请刷新后重试".into());
    }
    let mut me = me.clone();
    let unloaded = app.state::<AccountState>().inner.lock().unwrap().resources.is_none();
    if me.device.as_ref().is_some_and(|d| d.status == "activation_required" || (d.status == "active" && unloaded) || d.credentials_refresh_required || reactivate)
        && matches!(me.subscription.status.as_str(), "active" | "expiring") {
        let state = app.state::<AppState>();
        let account = app.state::<AccountState>();
        let key = format!("{}|{}", account.key, me.member.id);
        let mut resources = match secure_store::load_resources(&state.dirs.root, &key)? {
            Some(raw) => serde_json::from_str::<ResourceCredentials>(&raw).map_err(|_| "设备凭据损坏，请移除本设备后重新激活")?,
            None => {
                let r = ResourceCredentials::new();
                secure_store::save_resources(&state.dirs.root, &key, &serde_json::to_string(&r).map_err(|e| e.to_string())?)?;
                r
            }
        };
        let device = me.device.as_ref().ok_or("设备状态不可用")?;
        let desired_generation = device.credential_version.saturating_add(1);
        if (reactivate || device.credentials_refresh_required) && resources.generation != desired_generation {
            resources = ResourceCredentials { generation: desired_generation, ..ResourceCredentials::new() };
            secure_store::save_resources(&state.dirs.root, &key, &serde_json::to_string(&resources).map_err(|e| e.to_string())?)?;
        }
        let token = account.inner.lock().unwrap().token.clone().ok_or("请先登录")?;
        account.inner.lock().unwrap().resources = Some(resources.clone());
        me = client(app)?.activate(&token, &resources.pull, &resources.report, reactivate, replace_link).await?;
        if account.inner.lock().unwrap().token.as_deref() != Some(token.as_str()) { return Err("登录状态已变更".into()) }
        account.inner.lock().unwrap().cache.me = Some(me.clone());
        save_cache(app);
    }
    apply_subscription(app, &me).await
}

fn resource_endpoint(base: &str, raw: &str, endpoint: &str, installation: &str) -> bool {
    let Ok(url) = url::Url::parse(raw) else { return false };
    let Ok(expected) = url::Url::parse(&format!("{base}/api/v1/{endpoint}.php")) else { return false };
    url.origin() == expected.origin() && url.path() == expected.path()
        && url.username().is_empty() && url.password().is_none() && url.fragment().is_none()
        && url.query_pairs().collect::<Vec<_>>() == vec![("i".into(), installation.into())]
}

pub fn configure_fetch(app: &AppHandle, url: &str, opts: &mut crate::profiles::FetchOptions) -> Result<(), String> {
    let Some(account) = app.try_state::<AccountState>() else { return Err("未启用账号服务".into()) };
    // 先取出来：trusted() 自己要加锁，拿着 inner 再调会把自己锁死
    let trusted = account.trusted();
    let inner = account.inner.lock().unwrap();
    if inner.token.is_none() { return Err("请先登录".into()) }
    let me = inner.cache.me.as_ref().ok_or("请先刷新账号")?;
    // Older, non-managed API builds retain their original subscription behaviour.
    let Some(device) = &me.device else { return Ok(()) };
    let id = device.installation_id.as_deref().ok_or("本设备尚未激活")?;
    if !trusted.iter().any(|base| resource_endpoint(base, url, "subscription", id)) || device.status != "active" {
        return Err("托管订阅地址或设备授权无效".into());
    }
    opts.auth_token = Some(inner.resources.as_ref().ok_or("设备凭据不可用，请刷新账号")?.pull.clone());
    opts.user_agent = panel::client_header();
    opts.device_id = Some(panel::device_id(&app.state::<AppState>(), &account.base));
    Ok(())
}

pub fn report_credentials(app: &AppHandle, url: &str) -> Result<Option<(String, u64, String)>, String> {
    let Some(account) = app.try_state::<AccountState>() else { return Ok(None) };
    let trusted = account.trusted();
    let mut inner = account.inner.lock().unwrap();
    let Some(me) = inner.cache.me.as_ref() else { return Ok(None) };
    let Some(device) = &me.device else { return Ok(None) };
    let id = device.installation_id.as_deref().ok_or("本设备尚未激活")?;
    if !trusted.iter().any(|base| resource_endpoint(base, url, "usage", id)) { return Ok(None) }
    if device.status != "active" { return Err("本设备授权已失效".into()) }
    let key = format!("{}|{}", account.key, me.member.id);
    let r = inner.resources.as_mut().ok_or("上报凭据不可用")?;
    r.sequence = r.sequence.checked_add(1).filter(|s| *s <= 9_007_199_254_740_991).ok_or("上报序号已用尽，请重新激活设备")?;
    // Persist before sending: a restart or timeout must never reuse a sequence.
    secure_store::save_resources(&app.state::<AppState>().dirs.root, &key, &serde_json::to_string(r).map_err(|e| e.to_string())?)?;
    Ok(Some((r.report.clone(), r.sequence, panel::device_id(&app.state::<AppState>(), &account.base))))
}

pub fn assert_proxy_allowed(app: &AppHandle) -> Result<(), String> {
    let Some(account) = app.try_state::<AccountState>() else { return Ok(()) };
    let state = app.state::<AppState>();
    let active = state.settings().active_profile;
    if !state.profiles.lock().unwrap().items.iter().any(|p| p.managed && Some(&p.id) == active.as_ref()) { return Ok(()) }
    let inner = account.inner.lock().unwrap();
    if inner.cache.me.as_ref().is_some_and(|m| m.device.is_some() && (matches!(m.subscription.status.as_str(), "none" | "expired" | "disabled") || m.device.as_ref().is_some_and(|d| d.status == "revoked"))) {
        return Err("订阅或设备授权已失效，请刷新账号或续费".into());
    }
    let device = panel::device_id(&state, &account.base);
    let now = now_secs();
    if let Some(Err(reason)) = lease_verdict(&inner, &device, now) {
        return Err(reason);
    }
    match version_verdict(&inner, now).or_else(|| traffic_verdict(&inner, now)) {
        Some(reason) => Err(reason),
        None => Ok(()),
    }
}

/// 严格隔离里的账号节点现在能不能用、能用到什么时候。
#[derive(Debug, Clone, PartialEq)]
pub enum Terms {
    Allowed { until: Option<i64> },
    Stop(aura_guard::protocol::SuspendReason, String),
}

/// 和 [`assert_proxy_allowed`] 同样的判断，不看当前选的是哪个订阅：隔离开着时托管订阅可能已经删了。
pub fn isolation_terms(app: &AppHandle) -> Terms {
    use aura_guard::protocol::SuspendReason;
    let Some(account) = app.try_state::<AccountState>() else { return Terms::Stop(SuspendReason::Expired, "请先登录".into()) };
    let state = app.state::<AppState>();
    let inner = account.inner.lock().unwrap();
    let Some(me) = inner.cache.me.as_ref() else { return Terms::Stop(SuspendReason::Expired, "请先登录".into()) };
    if matches!(me.subscription.status.as_str(), "none" | "expired" | "disabled") || me.device.as_ref().is_some_and(|d| d.status == "revoked") {
        return Terms::Stop(SuspendReason::Expired, "订阅或设备授权已失效，请刷新账号或续费".into());
    }
    let now = now_secs();
    let until = match lease_verdict(&inner, &panel::device_id(&state, &account.base), now) {
        Some(Err(reason)) => return Terms::Stop(SuspendReason::Expired, reason),
        Some(Ok(until)) => Some(until),
        None => None,
    };
    if let Some(reason) = version_verdict(&inner, now) {
        return Terms::Stop(SuspendReason::Outdated, reason);
    }
    match traffic_verdict(&inner, now) {
        Some(reason) => Terms::Stop(SuspendReason::Traffic, reason),
        None => Terms::Allowed { until },
    }
}

/// 流量按天算的起点。没有限额时返回 None
pub fn traffic_day_start(app: &AppHandle) -> Option<i64> {
    let account = app.try_state::<AccountState>()?;
    let inner = account.inner.lock().unwrap();
    inner.cache.me.as_ref()?.traffic.as_ref().filter(|t| t.enabled).map(|t| traffic::day_start(t, now_secs()))
}

/// 流量用完、后台要求暂停：返回原因。签名凭证和实时用量任何一个说要停就停。
fn traffic_verdict(inner: &Inner, now: i64) -> Option<String> {
    let me = inner.cache.me.as_ref()?;
    let signed = inner.lease_key.as_ref().zip(me.lease.as_deref()).and_then(|(key, lease)| crate::lease::verify(lease, key)).and_then(|c| c.tpu);
    traffic::block(me.traffic.as_ref(), signed, inner.local_traffic, now)
}

/// 后台开了流量保护：账号订阅至少要上报流量合计。
pub fn totals_required(app: &AppHandle) -> bool {
    app.try_state::<AccountState>().is_some_and(|a| a.inner.lock().unwrap().cache.me.as_ref().and_then(|m| m.traffic.as_ref()).is_some_and(|t| t.enabled))
}

/// 上报后拿到的最新用量。状态有变化（超出、恢复）时马上刷新账号，换到新的签名凭证。
pub fn adopt_traffic(app: &AppHandle, latest: Traffic) {
    let Some(account) = app.try_state::<AccountState>() else { return };
    let changed = {
        let mut inner = account.inner.lock().unwrap();
        let Some(me) = inner.cache.me.as_mut() else { return };
        // 上报接口不管会员设置的开关，enabled 以账号接口为准
        let enabled = me.traffic.as_ref().is_some_and(|t| t.enabled);
        let before = me.traffic.as_ref().map(|t| (t.state.clone(), t.paused));
        let latest = Traffic { enabled, ..latest };
        let changed = before != Some((latest.state.clone(), latest.paused));
        me.traffic = Some(latest);
        changed
    };
    if changed {
        let handle = app.clone();
        tauri::async_runtime::spawn(async move { let _ = refresh(&handle).await; });
    } else {
        emit(app);
    }
}

/// 每 20 秒看一次账号订阅的实时用量：快用完、用完时提醒界面；用完且后台要求暂停时停代理，不等下一次上报。
fn spawn_traffic_watch(app: AppHandle) {
    tauri::async_runtime::spawn(async move {
        loop {
            tokio::time::sleep(TRAFFIC_INTERVAL).await;
            watch_traffic(&app).await;
        }
    });
}

async fn watch_traffic(app: &AppHandle) {
    let account = app.state::<AccountState>();
    let Some(current) = account.inner.lock().unwrap().cache.me.as_ref().and_then(|m| m.traffic.clone()).filter(|t| t.enabled) else { return };
    let state = app.state::<AppState>();
    let now = now_secs();
    let before = account.status();
    let start = traffic::day_start(&current, now);
    let managed = state.profiles.lock().unwrap().items.iter().find(|p| p.managed).cloned();
    // 没有限额时不用看实时用量
    let limited = current.day.limit > 0 || current.month.limit > 0;
    if let Some(profile) = managed.clone().filter(|_| limited && (crate::core::is_alive(&state) || state.isolation.active())) {
        if let Some(bytes) = panel::local_bytes(&state, &profile, start).await {
            let mut inner = account.inner.lock().unwrap();
            let floor = inner.local_traffic.filter(|l| l.from == start).map_or(0, |l| l.bytes);
            // 同一天只增不减，中途清空统计不影响
            inner.local_traffic = Some(Local { from: start, bytes: bytes.max(floor) });
        }
    }
    let blocked = traffic_verdict(&account.inner.lock().unwrap(), now).is_some();
    let was_blocked = account.inner.lock().unwrap().traffic_blocked;
    if blocked != was_blocked {
        account.inner.lock().unwrap().traffic_blocked = blocked;
        if blocked {
            // 停之前把刚用完的部分报上去，其他设备才能一起停。内核停了就读不到统计，所以先报；报不上也照样停
            if let Some(id) = managed.filter(|p| p.panel.as_ref().is_some_and(|l| l.reporting())).map(|p| p.id) {
                let _ = tokio::time::timeout(REPORT_BEFORE_STOP, panel::report(app, &id)).await;
            }
            enforce_access(app).await;
        } else {
            enforce_access(app).await;
            let _ = refresh(app).await;
        }
    }
    if account.status() != before {
        emit(app);
    }
}

// —— 有效期凭证 ——

fn lease_key_name(key: &str) -> String {
    format!("{key}|lease-public-key")
}

fn now_secs() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

/// 凭有效期凭证判断托管订阅现在能不能用。None 表示没有验签公钥，按旧规则（只看后台返回的状态）。
fn lease_verdict(inner: &Inner, device: &str, now: i64) -> Option<Result<i64, String>> {
    let key = inner.lease_key.as_ref()?;
    let Some(me) = inner.cache.me.as_ref() else { return Some(Err("请先登录".into())) };
    let Some(lease) = me.lease.as_deref() else {
        return Some(Err("账号服务没有返回有效期凭证，请刷新账号；仍然如此请联系客服".into()));
    };
    let Some(claims) = crate::lease::verify(lease, key) else {
        return Some(Err("有效期凭证无效，请联网刷新账号".into()));
    };
    Some(crate::lease::evaluate(&claims, &me.member.id, device, now, inner.cache.max_seen).map(|_| claims.until))
}

/// 凭证里写了最低版本、本机版本更旧、而且过了强制时间：返回原因。屏蔽更新接口绕不过去，因为要求写在签名的凭证里。
fn version_verdict(inner: &Inner, now: i64) -> Option<String> {
    let key = inner.lease_key.as_ref()?;
    let claims = crate::lease::verify(inner.cache.me.as_ref()?.lease.as_deref()?, key)?;
    crate::lease::version_block(&claims, env!("CARGO_PKG_VERSION"), now.max(inner.cache.max_seen))
}

/// 把“见过的最晚时间”往前推（本机时间、凭证签发时间、累计运行时长取最晚）。返回要不要写缓存文件。
fn tick_seen(inner: &mut Inner, now: i64) -> bool {
    let elapsed = inner.last_tick.map_or(0, |t| t.elapsed().as_secs());
    inner.last_tick = Some(Instant::now());
    let iat = inner.cache.me.as_ref().and_then(|m| m.lease.as_deref()).zip(inner.lease_key.as_ref())
        .and_then(|(lease, key)| crate::lease::verify(lease, key)).map_or(0, |c| c.iat);
    inner.cache.max_seen = crate::lease::advance_seen(inner.cache.max_seen, elapsed, now, iat);
    // 每分钟最多写一次文件
    if inner.cache.max_seen > inner.seen_saved + 60 {
        inner.seen_saved = inner.cache.max_seen;
        return true;
    }
    false
}

/// 构建时没写死公钥的版本：首次登录时从后台记下公钥，存进钥匙串，以后只认这一把。
async fn pin_lease_key(app: &AppHandle) {
    let account = app.state::<AccountState>();
    if account.inner.lock().unwrap().lease_key.is_some() { return }
    let Ok(c) = client(app) else { return };
    let Ok(config) = c.config().await else { return };
    let Some(key) = config.lease_public_key.as_deref().and_then(crate::lease::decode_key) else { return };
    let state = app.state::<AppState>();
    let raw = base64::engine::general_purpose::STANDARD.encode(&key);
    if let Err(e) = secure_store::save_resources(&state.dirs.root, &lease_key_name(&account.key), &raw) {
        log::warn!("保存有效期凭证公钥失败: {e}");
        return;
    }
    account.inner.lock().unwrap().lease_key = Some(key);
}

/// 套餐有效，只是本机还没激活，或者改过密码要换新凭据。这时的凭证不允许使用，激活后才拿得到允许的凭证。
fn needs_activation(me: &Me) -> bool {
    matches!(me.subscription.status.as_str(), "active" | "expiring")
        && me.device.as_ref().is_some_and(|d| d.status == "activation_required" || (d.status == "active" && d.credentials_refresh_required))
}

/// 刚从后台拿到新状态：凭证不允许就清空托管订阅，允许才去导入或更新。
/// 还没激活的先激活，再按新凭证判断：反过来的话，刚登录的设备永远激活不了，改密码也会先把代理停掉。
async fn reconcile(app: &AppHandle, me: &Me) {
    if needs_activation(me) {
        sync_subscription(app, me).await;
        enforce_access(app).await;
    } else if enforce_access(app).await {
        sync_subscription(app, me).await;
    }
    if totals_required(app) {
        panel::require_managed_totals(app, me.device.as_ref().is_some_and(|d| d.status == "active"));
    }
}

/// 按有效期凭证执行：到期、停用、离线太久时停代理并删托管订阅；版本太旧（过了强制更新时间）或流量用完时只停代理，
/// 订阅留着，更新后或到下一个周期直接能用。原因记下来给界面显示。返回托管订阅要不要继续同步。
/// 同时把“见过的最晚时间”往前推，用来发现系统时间被往回调或停住。
async fn enforce_access(app: &AppHandle) -> bool {
    let Some(account) = app.try_state::<AccountState>() else { return true };
    let device = panel::device_id(&app.state::<AppState>(), &account.base);
    let now = now_secs();
    let (verdict, stopped, save) = {
        let mut inner = account.inner.lock().unwrap();
        // 先判断再推进：刚拿到新凭证时 max_seen 取签发时间，不会把“本机时间比服务器慢一点”误判成回拨
        let verdict = lease_verdict(&inner, &device, now);
        let save = tick_seen(&mut inner, now);
        let outdated = version_verdict(&inner, now);
        let traffic = traffic_verdict(&inner, now);
        inner.traffic_blocked = traffic.is_some();
        (verdict, outdated.map(|r| (r, true)).or_else(|| traffic.map(|r| (r, false))), save)
    };
    if save {
        save_cache(app);
    }
    let expired = match verdict {
        Some(Err(reason)) => Some(reason),
        _ => None,
    };
    // 先记下原因再停：停的过程中界面就能看到为什么
    let sync = expired.is_none() && !stopped.as_ref().is_some_and(|(_, outdated)| *outdated);
    account.inner.lock().unwrap().access_block = expired.clone().or(stopped.as_ref().map(|(reason, _)| reason.clone()));
    if expired.is_some() {
        let has_managed = app.state::<AppState>().profiles.lock().unwrap().items.iter().any(|p| p.managed);
        if has_managed {
            if let Err(e) = clear_managed(app).await {
                log::warn!("停用托管订阅失败: {e}");
            }
        }
    } else if stopped.is_some() {
        if let Err(e) = stop_managed(app).await {
            log::warn!("停止代理失败: {e}");
        }
    }
    // 严格隔离里的账号节点跟着暂停或恢复；隔离本身不解除
    crate::isolation::sync_access_soon(app);
    // 流量用完只停代理：订阅内容、换凭据这些照常同步，恢复后直接能用
    sync
}

/// 正在用托管订阅时停掉代理，订阅本身不动。
async fn stop_managed(app: &AppHandle) -> Result<(), String> {
    let state = app.state::<AppState>();
    let active = state.settings().active_profile;
    let managed_active = state.profiles.lock().unwrap().items.iter().any(|p| p.managed && Some(&p.id) == active.as_ref());
    if managed_active && crate::core::is_alive(&state) {
        crate::commands::stop_core(app.clone()).await?;
    }
    Ok(())
}

/// 停掉正在用托管订阅的代理，删掉所有托管订阅。用户自己导入的配置不动。
async fn clear_managed(app: &AppHandle) -> Result<(), String> {
    let state = app.state::<AppState>();
    let active = state.settings().active_profile;
    let managed: Vec<String> = state.profiles.lock().unwrap().items.iter().filter(|p| p.managed).map(|p| p.id.clone()).collect();
    if managed.iter().any(|id| Some(id) == active.as_ref()) {
        crate::commands::stop_core(app.clone()).await?;
    }
    for id in managed {
        crate::commands::remove_profile(app, &id).await?;
    }
    Ok(())
}

async fn apply_subscription(app: &AppHandle, me: &Me) -> Result<(), String> {
    let state = app.state::<AppState>();
    let managed = state.profiles.lock().unwrap().items.iter().find(|p| p.managed).cloned();
    match (me.subscription.url.as_deref(), managed) {
        (Some(url), None) => {
            let name = me.subscription.plan.as_ref().map(|p| p.name.clone()).filter(|n| !n.is_empty()).unwrap_or_else(|| "我的订阅".to_string());
            crate::commands::import_managed_profile(app, url, &name).await.map(|_| ())
        }
        (Some(url), Some(p)) if p.url != url || p.account_revision != me.subscription.revision => {
            crate::commands::update_managed_url(app, &p.id, url).await.map(|_| ())
        }
        (None, Some(_)) if me.device.is_some() => {
            // 后台明确说到期、停用或设备被移除：停代理并删掉托管订阅，续费或重新激活后会自动重新导入。
            // 只是还没激活（例如需要换新凭据）时不删
            if assert_proxy_allowed(app).is_err() { clear_managed(app).await?; }
            Ok(())
        }
        (None, Some(p)) => crate::commands::remove_profile(app, &p.id).await,
        _ => Ok(()),
    }?;
    if me.subscription.url.is_some() {
        if let Some(p) = state.profiles.lock().unwrap().items.iter_mut().find(|p| p.managed) {
            p.account_revision = me.subscription.revision.clone();
        }
        state.save_profiles()?;
    }
    Ok(())
}

/// 向后台刷新账号。连不上时保留上次的数据和正在运行的代理；令牌失效时要求重新登录，同样不断开代理。
async fn refresh(app: &AppHandle) -> Result<AccountStatus, String> {
    let c = client(app)?;
    let account = app.state::<AccountState>();
    let Some(token) = account.inner.lock().unwrap().token.clone() else {
        return Ok(account.status());
    };
    match c.me(&token).await {
        Ok(me) => {
            if account.inner.lock().unwrap().token.as_deref() != Some(token.as_str()) { return Ok(account.status()) }
            {
                let mut inner = account.inner.lock().unwrap();
                inner.cache.me = Some(me.clone());
                inner.cache.last_account = me.member.username.clone();
                inner.offline = false;
                inner.last_error = None;
            }
            save_cache(app);
            pin_lease_key(app).await;
            adopt_endpoints(app, me.endpoints.as_deref(), &me.operator_id);
            if remember_active(app) {
                save_cache(app);
            }
            reconcile(app, &me).await;
        }
        Err(e) if e.is_session_invalid() => {
            let state = app.state::<AppState>();
            if let Err(err) = secure_store::delete(&state.dirs.root, &account.key) {
                log::warn!("{err}");
            }
            let mut inner = account.inner.lock().unwrap();
            inner.token = None;
            inner.offline = false;
            inner.last_error = Some(e.to_string());
        }
        Err(e) => {
            let mut inner = account.inner.lock().unwrap();
            inner.offline = true;
            inner.last_error = Some(e.to_string());
        }
    }
    // 连不上后台、登录失效时，凭上一次的有效期凭证判断：离线太久或已经到期就停用。
    // 拿到新状态的情况已经在 reconcile 里处理过
    let stale = { let inner = account.inner.lock().unwrap(); inner.offline || inner.token.is_none() };
    if stale {
        enforce_access(app).await;
    }
    emit(app);
    Ok(account.status())
}

// —— 界面调用的命令 ——

#[tauri::command]
pub fn account_status(app: AppHandle) -> AccountStatus {
    app.try_state::<AccountState>().map(|a| a.status()).unwrap_or_default()
}

#[tauri::command]
pub async fn account_config(app: AppHandle) -> Result<ServerConfig, String> {
    let config = client(&app)?.config().await?;
    adopt_endpoints(&app, config.endpoints.as_deref(), &config.operator_id);
    Ok(config)
}

#[tauri::command]
pub async fn account_login(app: AppHandle, account: String, password: String) -> Result<AccountStatus, CommandError> {
    let outcome = client(&app)?.login(account.trim(), &password).await?;
    Ok(adopt_login(&app, outcome).await?)
}

#[tauri::command]
pub async fn account_register(app: AppHandle, username: String, password: String, email: String, invite_code: String) -> Result<AccountStatus, CommandError> {
    let outcome = client(&app)?.register(username.trim(), &password, email.trim(), invite_code.trim()).await?;
    Ok(adopt_login(&app, outcome).await?)
}

#[tauri::command]
pub async fn account_forgot(app: AppHandle, account: String) -> Result<String, CommandError> {
    Ok(client(&app)?.forgot(account.trim()).await?)
}

#[tauri::command]
pub async fn account_refresh(app: AppHandle) -> Result<AccountStatus, String> {
    refresh(&app).await
}

#[tauri::command]
pub async fn account_devices(app: AppHandle) -> Result<Value, String> {
    let c = client(&app)?;
    let token = app.state::<AccountState>().inner.lock().unwrap().token.clone().ok_or("请先登录")?;
    Ok(c.devices(&token).await?)
}

/// 激活本设备。replace_link 为名额满时让出名额的设备链接。
#[tauri::command]
pub async fn account_activate(app: AppHandle, replace_link: Option<String>) -> Result<AccountStatus, String> {
    let account = app.try_state::<AccountState>().ok_or("这个版本没有启用账号")?;
    let me = account.inner.lock().unwrap().cache.me.clone().ok_or("请先登录")?;
    sync_managed(&app, &me, true, replace_link.as_deref()).await?;
    // 激活前的凭证不允许使用，换一份新的；顺便恢复因为设备失效暂停的上报
    refresh(&app).await?;
    app.state::<AccountState>().inner.lock().unwrap().sync_error = None;
    emit(&app);
    Ok(app.state::<AccountState>().status())
}

fn current_token(app: &AppHandle) -> Result<String, CommandError> {
    let account = app.try_state::<AccountState>().ok_or("这个版本没有启用账号")?;
    let token = account.inner.lock().unwrap().token.clone();
    token.ok_or_else(|| CommandError { code: "session_invalid".into(), message: "请先登录".into(), retry_after: None })
}

/// 账号操作返回的最新账号：写进缓存并按它同步订阅。操作期间换了账号就不采用。
async fn adopt_me(app: &AppHandle, token: &str, me: Me) -> AccountStatus {
    let account = app.state::<AccountState>();
    if account.inner.lock().unwrap().token.as_deref() == Some(token) {
        account.inner.lock().unwrap().cache.me = Some(me.clone());
        save_cache(app);
        reconcile(app, &me).await;
        emit(app);
    }
    account.status()
}

/// 改密码。其他设备和网页的登录全部失效；本机换上新令牌，并自动换新的拉取、上报凭据，代理不断。
#[tauri::command]
pub async fn account_change_password(app: AppHandle, current_password: String, new_password: String) -> Result<AccountStatus, CommandError> {
    let token = current_token(&app)?;
    let outcome = client(&app)?.change_password(&token, &current_password, &new_password).await?;
    Ok(adopt_login(&app, outcome).await?)
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AccountResult {
    pub status: AccountStatus,
    pub message: String,
}

#[tauri::command]
pub async fn account_change_email(app: AppHandle, email: String, current_password: String) -> Result<AccountResult, CommandError> {
    let token = current_token(&app)?;
    let (me, sent) = client(&app)?.change_email(&token, email.trim(), &current_password).await?;
    let message = match (me.member.email.is_empty(), sent) {
        (true, _) => "已解绑邮箱".to_string(),
        (false, true) => format!("邮箱已保存，验证邮件已发到 {}", me.member.email),
        (false, false) => "邮箱已保存".to_string(),
    };
    Ok(AccountResult { status: adopt_me(&app, &token, me).await, message })
}

#[tauri::command]
pub async fn account_send_verify_mail(app: AppHandle) -> Result<String, CommandError> {
    let token = current_token(&app)?;
    Ok(client(&app)?.send_verify_mail(&token).await?)
}

/// 兑换卡密。成功后自动激活本设备并导入订阅。
#[tauri::command]
pub async fn account_redeem(app: AppHandle, code: String) -> Result<AccountResult, CommandError> {
    let token = current_token(&app)?;
    let (me, message) = client(&app)?.redeem(&token, code.trim()).await?;
    Ok(AccountResult { status: adopt_me(&app, &token, me).await, message })
}

/// 用户中心、购买页等网页的地址。后台支持时是一次性登录地址，打开就是登录状态；不支持或失败时是普通地址。
/// 只返回账号服务自己的地址。
#[tauri::command]
pub async fn account_web_url(app: AppHandle, target: String) -> Result<String, CommandError> {
    let token = current_token(&app)?;
    let account = app.state::<AccountState>();
    let me = account.inner.lock().unwrap().cache.me.clone().ok_or("请先登录")?;
    let plain = match target.as_str() {
        "member" => me.links.member.clone(),
        "shop" => me.links.shop.clone(),
        "ticket" => me.links.member.replace("/member.php", "/ticket.php"),
        _ => return Err("不支持打开这个页面".into()),
    };
    if !me.features.iter().any(|f| f == "web_login") {
        return Ok(plain);
    }
    match client(&app)?.web_login(&token, &target).await {
        Ok(url) if account.trusted().iter().any(|base| crate::endpoints::same_origin(&url, base)) => Ok(url),
        Ok(_) => Err("账号服务返回了不认识的地址".into()),
        Err(e) => {
            log::warn!("获取网页登录地址失败: {e}");
            Ok(plain)
        }
    }
}

#[tauri::command]
pub async fn account_network_grant(app: AppHandle) -> Result<AccountStatus, String> {
    let c = client(&app)?;
    let token = app.state::<AccountState>().inner.lock().unwrap().token.clone().ok_or("请先登录")?;
    c.network_grant(&token).await?;
    let status = refresh(&app).await?;
    let id = app.state::<AppState>().profiles.lock().unwrap().items.iter().find(|p| p.managed).map(|p| p.id.clone());
    if let Some(id) = id { crate::commands::update_profile_inner(&app, &id).await?; }
    Ok(status)
}

#[tauri::command]
pub async fn account_revoke_device(app: AppHandle, id: String) -> Result<AccountStatus, String> {
    let account = app.try_state::<AccountState>().ok_or("这个版本没有启用账号")?;
    let token = account.inner.lock().unwrap().token.clone().ok_or("请先登录")?;
    let own = account.inner.lock().unwrap().cache.me.as_ref().and_then(|m| m.device.as_ref()).and_then(|d| d.installation_id.as_ref()).is_some_and(|i| i == &id);
    client(&app)?.revoke_device(&token, &id).await?;
    if own { return account_logout(app).await }
    refresh(&app).await
}

/// 主动退出：吊销令牌、停止内核并清掉系统代理、移除账号的订阅。后台连不上也要完成本机部分。
#[tauri::command]
pub async fn account_logout(app: AppHandle) -> Result<AccountStatus, String> {
    let c = client(&app)?;
    let state = app.state::<AppState>();
    let account = app.state::<AccountState>();
    let _guard = account.sync_lock.lock().await;
    let token = account.inner.lock().unwrap().token.take();
    if let Some(token) = token {
        if let Err(e) = c.logout(&token).await {
            log::warn!("吊销令牌失败: {e}");
        }
    }
    let store_result = secure_store::delete(&state.dirs.root, &account.key);
    crate::commands::stop_core(app.clone()).await?;
    let managed: Vec<String> = state.profiles.lock().unwrap().items.iter().filter(|p| p.managed).map(|p| p.id.clone()).collect();
    for id in managed {
        crate::commands::remove_profile(&app, &id).await?;
    }
    {
        let mut inner = account.inner.lock().unwrap();
        // 地址列表不是个人数据，退出后保留，换个账号登录照样用
        inner.cache = AccountCache {
            endpoints: inner.cache.endpoints.take(),
            endpoints_version: inner.cache.endpoints_version,
            active_endpoint: std::mem::take(&mut inner.cache.active_endpoint),
            last_account: std::mem::take(&mut inner.cache.last_account),
            ..AccountCache::default()
        };
        inner.local_traffic = None;
        inner.traffic_blocked = false;
        inner.access_block = None;
        inner.resources = None;
        inner.offline = false;
        inner.last_error = None;
        inner.sync_error = None;
    }
    save_cache(&app);
    crate::isolation::sync_access_soon(&app);
    emit(&app);
    store_result?;
    Ok(account.status())
}

#[tauri::command]
pub fn account_dismiss_notice(app: AppHandle, id: String) -> Result<AccountStatus, String> {
    let account = app.try_state::<AccountState>().ok_or("这个版本没有启用账号")?;
    {
        let mut inner = account.inner.lock().unwrap();
        if !inner.cache.dismissed.contains(&id) {
            inner.cache.dismissed.push(id);
        }
        let live: Vec<String> = inner.cache.me.as_ref().map(|m| m.notices.iter().map(|n| n.id.clone()).collect()).unwrap_or_default();
        inner.cache.dismissed.retain(|d| live.contains(d));
    }
    save_cache(&app);
    emit(&app);
    Ok(account.status())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base_must_be_https_except_local() {
        assert_eq!(normalize_base("https://sub.example.com/").as_deref(), Some("https://sub.example.com"));
        assert_eq!(normalize_base("https://sub.example.com/panel/").as_deref(), Some("https://sub.example.com/panel"));
        assert_eq!(normalize_base("http://127.0.0.1:8000").as_deref(), Some("http://127.0.0.1:8000"));
        assert_eq!(normalize_base("http://localhost:8000").as_deref(), Some("http://localhost:8000"));
        assert_eq!(normalize_base("http://sub.example.com"), None);
        assert_eq!(normalize_base("ftp://sub.example.com"), None);
        assert_eq!(normalize_base("https://sub.example.com/?x=1"), None);
        assert_eq!(normalize_base("not a url"), None);
    }

    fn challenge_for(counter: u32, cost: u32) -> Value {
        let nonce = "00112233445566778899aabbccddeeff";
        let salt = "ffeeddccbbaa99887766554433221100";
        let mut password = unhex(nonce).unwrap();
        password.extend_from_slice(&counter.to_be_bytes());
        let mut key = [0u8; 32];
        pbkdf2::pbkdf2_hmac::<Sha256>(&password, &unhex(salt).unwrap(), cost, &mut key);
        json!({
            "parameters": {
                "algorithm": CHALLENGE_ALGORITHM,
                "cost": cost,
                "keyLength": 32,
                "keyPrefix": hex(&key[..16]),
                "nonce": nonce,
                "salt": salt,
            },
            "signature": "abc",
        })
    }

    #[test]
    fn solves_and_keeps_challenge_untouched() {
        let challenge = challenge_for(7, 2);
        let payload = solve_challenge(&challenge, Duration::from_secs(30)).unwrap();
        let decoded: Value = serde_json::from_slice(&base64::engine::general_purpose::STANDARD.decode(payload).unwrap()).unwrap();
        assert_eq!(decoded["solution"]["counter"], 7);
        assert_eq!(decoded["challenge"], challenge, "题目要原样带回，否则服务端验签失败");
        assert_eq!(decoded["solution"]["derivedKey"].as_str().unwrap().len(), 64);
    }

    #[test]
    fn refuses_unexpected_challenges() {
        let mut other = challenge_for(1, 1);
        other["parameters"]["algorithm"] = json!("ARGON2ID");
        assert!(solve_challenge(&other, Duration::from_secs(1)).is_err());

        // 后台不能借题目让客户端无限计算
        let mut costly = challenge_for(1, 1);
        costly["parameters"]["cost"] = json!(MAX_CHALLENGE_COST as u64 + 1);
        assert!(solve_challenge(&costly, Duration::from_secs(1)).is_err());

        let mut unsolvable = challenge_for(1, 1);
        unsolvable["parameters"]["keyPrefix"] = json!("ffffffffffffffffffffffffffffffff");
        assert!(solve_challenge(&unsolvable, Duration::from_millis(30)).is_err());
    }

    #[test]
    fn status_never_contains_the_token() {
        let account = AccountState {
            base: "https://sub.example.com".into(),
            built_in: vec!["https://sub.example.com".into()],
            active: Arc::new(Mutex::new("https://sub.example.com".into())),
            via_proxy: Arc::new(AtomicBool::new(false)),
            key: "k".into(),
            inner: Mutex::new(Inner { token: Some("nbc_secret".into()), ..Default::default() }),
            sync_lock: tokio::sync::Mutex::new(()),
            last_focus_refresh: Mutex::new(Instant::now()),
        };
        let status = account.status();
        assert!(status.logged_in);
        assert!(!serde_json::to_string(&status).unwrap().contains("nbc_secret"));
    }

    #[test]
    fn notices_are_sanitized_like_the_panel_protocol() {
        let me = parse_me(&json!({
            "member": { "username": "alice" },
            "subscription": { "status": "active", "url": "https://x/s.php?t=a", "expiresAt": 100 },
            "entitlements": { "ads": false },
            "notices": [{ "id": "a", "title": "t", "url": "javascript:alert(1)" }, { "title": "没有 id" }],
        }))
        .unwrap();
        assert_eq!(me.member.username, "alice");
        assert_eq!(me.subscription.expires_at, Some(100));
        assert_eq!(me.notices.len(), 1);
        assert_eq!(me.notices[0].url, "");
    }

    #[test]
    fn resource_credentials_are_scoped_to_origin_path_and_installation() {
        let base = "https://sub.example.com/panel";
        assert!(resource_endpoint(base, "https://sub.example.com/panel/api/v1/subscription.php?i=abc", "subscription", "abc"));
        for invalid in [
            "https://evil.example/panel/api/v1/subscription.php?i=abc",
            "http://sub.example.com/panel/api/v1/subscription.php?i=abc",
            "https://sub.example.com/panel/api/v1/usage.php?i=abc",
            "https://sub.example.com/panel/api/v1/subscription.php?i=other",
            "https://sub.example.com/panel/api/v1/subscription.php?i=abc&i=other",
            "https://user@sub.example.com/panel/api/v1/subscription.php?i=abc",
        ] { assert!(!resource_endpoint(base, invalid, "subscription", "abc"), "{invalid}"); }
    }

    #[test]
    fn lease_verdict_needs_a_key_and_a_valid_lease_for_this_device() {
        use aws_lc_rs::signature::{Ed25519KeyPair, KeyPair};
        let pair = Ed25519KeyPair::from_seed_unchecked(&[9; 32]).unwrap();
        let b64 = base64::engine::general_purpose::URL_SAFE_NO_PAD;
        let sign = |until: i64, allow: bool| {
            let body = b64.encode(json!({ "v": 1, "op": "o", "mid": "m1", "dev": "dev1", "ins": "i", "st": if allow { "active" } else { "expired" }, "allow": allow, "exp": null, "iat": 1000, "until": until }).to_string());
            let signed = format!("v1.{body}");
            format!("{signed}.{}", b64.encode(pair.sign(signed.as_bytes()).as_ref()))
        };
        let me = |lease: Option<String>| Me { member: MemberView { id: "m1".into(), ..Default::default() }, lease, ..Default::default() };

        // 没有公钥：旧规则，不按凭证拦
        let mut inner = Inner { cache: AccountCache { me: Some(me(Some(sign(5000, true)))), ..Default::default() }, ..Default::default() };
        assert!(lease_verdict(&inner, "dev1", 2000).is_none());

        inner.lease_key = Some(pair.public_key().as_ref().to_vec());
        assert_eq!(lease_verdict(&inner, "dev1", 2000), Some(Ok(5000)));
        // 离线太久：凭证里的截止时间已过
        assert!(lease_verdict(&inner, "dev1", 5000).unwrap().unwrap_err().contains("联网"));
        // 别的设备、被改过的凭证、后台没给凭证、后台说已到期
        assert!(lease_verdict(&inner, "dev2", 2000).unwrap().is_err());
        inner.cache.me = Some(me(Some(sign(5000, true).replace("v1.", "v1.x"))));
        assert!(lease_verdict(&inner, "dev1", 2000).unwrap().unwrap_err().contains("无效"));
        inner.cache.me = Some(me(None));
        assert!(lease_verdict(&inner, "dev1", 2000).unwrap().is_err());
        inner.cache.me = Some(me(Some(sign(1000, false))));
        assert!(lease_verdict(&inner, "dev1", 2000).unwrap().unwrap_err().contains("到期"));
        // 时间被往回调到上次见过的时间之前
        inner.cache.me = Some(me(Some(sign(9000, true))));
        inner.cache.max_seen = 8000;
        assert!(lease_verdict(&inner, "dev1", 2000).unwrap().unwrap_err().contains("时间"));
    }

    #[test]
    fn only_a_valid_plan_on_an_unactivated_device_needs_activation() {
        let me = |status: &str, device: &str, refresh: bool| Me {
            subscription: SubscriptionView { status: status.into(), ..Default::default() },
            device: Some(DeviceView { status: device.into(), credentials_refresh_required: refresh, ..Default::default() }),
            ..Default::default()
        };
        // 刚登录或刚兑换、改过密码：凭证还不允许，要先激活
        assert!(needs_activation(&me("active", "activation_required", false)));
        assert!(needs_activation(&me("expiring", "activation_required", false)));
        assert!(needs_activation(&me("active", "active", true)));
        // 已经激活的按凭证判断；到期、停用、名额满、被移除的不自动激活
        for (status, device, refresh) in [("active", "active", false), ("expired", "activation_required", false), ("none", "activation_required", false), ("disabled", "active", true), ("active", "limit_reached", false), ("active", "revoked", true)] {
            assert!(!needs_activation(&me(status, device, refresh)), "{status} {device}");
        }
        // 旧后台没有设备信息
        assert!(!needs_activation(&Me { subscription: SubscriptionView { status: "active".into(), ..Default::default() }, ..Default::default() }));
    }

    #[test]
    fn status_exposes_how_long_a_lease_lasts_but_never_the_token() {
        use aws_lc_rs::signature::{Ed25519KeyPair, KeyPair};
        let pair = Ed25519KeyPair::from_seed_unchecked(&[3; 32]).unwrap();
        let b64 = base64::engine::general_purpose::URL_SAFE_NO_PAD;
        let body = b64.encode(json!({ "v": 1, "mid": "m", "dev": "d", "st": "active", "allow": true, "iat": 1, "until": 777 }).to_string());
        let signed = format!("v1.{body}");
        let lease = format!("{signed}.{}", b64.encode(pair.sign(signed.as_bytes()).as_ref()));
        let account = AccountState {
            base: "https://x".into(),
            built_in: vec!["https://x".into()],
            active: Arc::new(Mutex::new("https://x".into())),
            via_proxy: Arc::new(AtomicBool::new(false)),
            key: "k".into(),
            inner: Mutex::new(Inner {
                token: Some("nbc_secret".into()),
                lease_key: Some(pair.public_key().as_ref().to_vec()),
                cache: AccountCache { me: Some(Me { lease: Some(lease), ..Default::default() }), ..Default::default() },
                ..Default::default()
            }),
            sync_lock: tokio::sync::Mutex::new(()),
            last_focus_refresh: Mutex::new(Instant::now()),
        };
        let status = account.status();
        assert_eq!(status.usable_until, Some(777));
        assert!(!serde_json::to_string(&status).unwrap().contains("nbc_secret"));
    }

    #[test]
    fn only_session_invalid_forces_relogin() {
        assert!(AccountError::Api { status: 401, code: "session_invalid".into(), message: "".into(), retry_after: None }.is_session_invalid());
        assert!(!AccountError::Api { status: 401, code: "invalid_credentials".into(), message: "".into(), retry_after: None }.is_session_invalid());
        assert!(!AccountError::Api { status: 403, code: "device_revoked".into(), message: "".into(), retry_after: None }.is_session_invalid());
    }
}
