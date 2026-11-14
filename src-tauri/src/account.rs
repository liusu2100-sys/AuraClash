//! 账号：在客户端内注册、登录，并自动导入账号的订阅。接口规范见 docs/ACCOUNT_API.md。
//!
//! 只有构建时设置了 AURA_API_BASE 才启用；没有设置时应用和以前一样，不需要登录。
//! 密码只在这里经 HTTPS 发给后台，不保存也不写日志。令牌由 secure_store 保存，前端拿不到。

use crate::panel::{self, PanelNotice};
use crate::secure_store;
use crate::state::AppState;
use base64::Engine as _;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::Sha256;
use std::sync::Mutex;
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter, Manager};

const CACHE_FILE: &str = "account.json";
const REFRESH_INTERVAL: Duration = Duration::from_secs(300);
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
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct ServerConfig {
    pub version: u32,
    pub brand: String,
    pub registration_enabled: bool,
    pub invite_required: bool,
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
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct AccountCache {
    me: Option<Me>,
    dismissed: Vec<String>,
}

#[derive(Default)]
struct Inner {
    token: Option<String>,
    resources: Option<ResourceCredentials>,
    cache: AccountCache,
    offline: bool,
    last_error: Option<String>,
    sync_error: Option<String>,
}

/// 账号的运行状态，只有启用账号的版本才注册。
pub struct AccountState {
    base: String,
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
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum AccountError {
    /// 后台明确返回的错误
    Api { status: u16, code: String, message: String },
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

/// 只接受 HTTPS；明文只允许本机地址，便于调试。
pub fn normalize_base(raw: &str) -> Option<String> {
    let u = url::Url::parse(raw.trim()).ok()?;
    let local = matches!(u.host_str(), Some("127.0.0.1" | "localhost" | "[::1]"));
    if (u.scheme() != "https" && !(u.scheme() == "http" && local)) || u.query().is_some() || u.fragment().is_some() {
        return None;
    }
    Some(u.as_str().trim_end_matches('/').to_string())
}

/// 构建时用 AURA_API_BASE 指定后台地址。调试构建也可以在运行时用同名环境变量覆盖。
pub fn configured_base() -> Option<String> {
    let runtime = if cfg!(debug_assertions) { std::env::var("AURA_API_BASE").ok() } else { None };
    normalize_base(runtime.as_deref().or(option_env!("AURA_API_BASE"))?)
}

fn http(proxy_port: Option<u16>) -> Result<reqwest::Client, AccountError> {
    let mut b = reqwest::Client::builder()
        .user_agent(panel::client_header())
        .timeout(Duration::from_secs(20))
        .connect_timeout(Duration::from_secs(8))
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

/// 账号接口的客户端。登录时代理可能还没起来，所以先直连；连不上且内核在运行时再经本地代理。
pub struct AccountClient {
    base: String,
    proxy_port: Option<u16>,
    device_id: String,
}

pub struct LoginOutcome {
    pub token: String,
    pub me: Me,
}

impl AccountClient {
    pub fn new(base: &str, proxy_port: Option<u16>, device_id: &str) -> Self {
        AccountClient { base: base.trim_end_matches('/').to_string(), proxy_port, device_id: device_id.to_string() }
    }

    async fn once(&self, client: &reqwest::Client, path: &str, body: Option<&Value>, token: Option<&str>) -> Result<(u16, Value), reqwest::Error> {
        let url = format!("{}/api/v1/{path}", self.base);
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
        let value = response.json::<Value>().await.unwrap_or(Value::Null);
        Ok((status, value))
    }

    async fn call(&self, path: &str, body: Option<&Value>, token: Option<&str>) -> Result<Value, AccountError> {
        let direct = self.once(&http(None)?, path, body, token).await;
        let result = match (direct, self.proxy_port) {
            (Err(e), Some(port)) if e.is_connect() || e.is_timeout() => self.once(&http(Some(port))?, path, body, token).await,
            (other, _) => other,
        };
        let (status, value) = result.map_err(|e| AccountError::Network(network_reason(e)))?;
        if status == 200 && value["ok"].as_bool() == Some(true) {
            return Ok(value);
        }
        match value["message"].as_str() {
            Some(message) if status >= 400 => {
                Err(AccountError::Api { status, code: value["code"].as_str().unwrap_or_default().to_string(), message: message.to_string() })
            }
            _ => Err(AccountError::Network(format!("服务返回了无法识别的内容（HTTP {status}）"))),
        }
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

    pub async fn activate(&self, token: &str, pull: &str, report: &str, reactivate: bool) -> Result<Me, AccountError> {
        parse_me(&self.call("devices/activate.php", Some(&json!({"pullCredential": pull, "reportCredential": report, "reactivate": reactivate})), Some(token)).await?)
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
    let Some(base) = configured_base() else { return };
    let state = app.state::<AppState>();
    let host = url::Url::parse(&base).ok().and_then(|u| u.host_str().map(String::from)).unwrap_or_default();
    let key = format!("{}|{host}", app.config().identifier);
    let mut inner = Inner { cache: crate::settings::load_json(&cache_path(&state)), ..Default::default() };
    match secure_store::load(&state.dirs.root, &key) {
        Ok(token) => inner.token = token,
        Err(e) => inner.last_error = Some(e),
    }
    app.manage(AccountState { base, key, inner: Mutex::new(inner), sync_lock: tokio::sync::Mutex::new(()), last_focus_refresh: Mutex::new(Instant::now()) });

    let handle = app.clone();
    tauri::async_runtime::spawn(async move {
        loop {
            let logged_in = handle.state::<AccountState>().inner.lock().unwrap().token.is_some();
            if logged_in {
                let _ = refresh(&handle).await;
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
    Ok(AccountClient::new(&account.base, proxy, &device))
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
        inner.offline = false;
        inner.last_error = None;
        inner.sync_error = None;
    }
    save_cache(app);
    sync_subscription(app, &outcome.me).await;
    emit(app);
    Ok(app.state::<AccountState>().status())
}

/// 让账号的托管订阅和后台保持一致。失败只记录原因：登录已经成功，用户可以在订阅页重试。
async fn sync_subscription(app: &AppHandle, me: &Me) {
    let result = sync_managed(app, me, false).await;
    let account = app.state::<AccountState>();
    account.inner.lock().unwrap().sync_error = result.err();
}

async fn sync_managed(app: &AppHandle, me: &Me, reactivate: bool) -> Result<(), String> {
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
        me = client(app)?.activate(&token, &resources.pull, &resources.report, reactivate).await?;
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
    let inner = account.inner.lock().unwrap();
    if inner.token.is_none() { return Err("请先登录".into()) }
    let me = inner.cache.me.as_ref().ok_or("请先刷新账号")?;
    // Older, non-managed API builds retain their original subscription behaviour.
    let Some(device) = &me.device else { return Ok(()) };
    let id = device.installation_id.as_deref().ok_or("本设备尚未激活")?;
    if !resource_endpoint(&account.base, url, "subscription", id) || device.status != "active" {
        return Err("托管订阅地址或设备授权无效".into());
    }
    opts.auth_token = Some(inner.resources.as_ref().ok_or("设备凭据不可用，请刷新账号")?.pull.clone());
    opts.user_agent = panel::client_header();
    opts.device_id = Some(panel::device_id(&app.state::<AppState>(), &account.base));
    Ok(())
}

pub fn report_credentials(app: &AppHandle, url: &str) -> Result<Option<(String, u64, String)>, String> {
    let Some(account) = app.try_state::<AccountState>() else { return Ok(None) };
    let mut inner = account.inner.lock().unwrap();
    let Some(me) = inner.cache.me.as_ref() else { return Ok(None) };
    let Some(device) = &me.device else { return Ok(None) };
    let id = device.installation_id.as_deref().ok_or("本设备尚未激活")?;
    if !resource_endpoint(&account.base, url, "usage", id) { return Ok(None) }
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
            if assert_proxy_allowed(app).is_err() { crate::commands::stop_core(app.clone()).await?; }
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
                inner.offline = false;
                inner.last_error = None;
            }
            save_cache(app);
            sync_subscription(app, &me).await;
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
    Ok(client(&app)?.config().await?)
}

#[tauri::command]
pub async fn account_login(app: AppHandle, account: String, password: String) -> Result<AccountStatus, String> {
    let outcome = client(&app)?.login(account.trim(), &password).await?;
    adopt_login(&app, outcome).await
}

#[tauri::command]
pub async fn account_register(app: AppHandle, username: String, password: String, email: String, invite_code: String) -> Result<AccountStatus, String> {
    let outcome = client(&app)?.register(username.trim(), &password, email.trim(), invite_code.trim()).await?;
    adopt_login(&app, outcome).await
}

#[tauri::command]
pub async fn account_forgot(app: AppHandle, account: String) -> Result<String, String> {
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

#[tauri::command]
pub async fn account_activate(app: AppHandle) -> Result<AccountStatus, String> {
    let account = app.try_state::<AccountState>().ok_or("这个版本没有启用账号")?;
    let me = account.inner.lock().unwrap().cache.me.clone().ok_or("请先登录")?;
    sync_managed(&app, &me, true).await?;
    app.state::<AccountState>().inner.lock().unwrap().sync_error = None;
    emit(&app);
    Ok(app.state::<AccountState>().status())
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
        inner.cache = AccountCache::default();
        inner.resources = None;
        inner.offline = false;
        inner.last_error = None;
        inner.sync_error = None;
    }
    save_cache(&app);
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
    fn only_session_invalid_forces_relogin() {
        assert!(AccountError::Api { status: 401, code: "session_invalid".into(), message: "".into() }.is_session_invalid());
        assert!(!AccountError::Api { status: 401, code: "invalid_credentials".into(), message: "".into() }.is_session_invalid());
        assert!(!AccountError::Api { status: 403, code: "device_revoked".into(), message: "".into() }.is_session_invalid());
    }
}
