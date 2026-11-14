//! 配置文件（订阅）管理：导入、更新、存储与 AuraSub 聚合生成。

use crate::aurasub::{self, template, AuraSubConfig, PipelineOptions, PipelineReport, Source, UserInfo};
use serde::{Deserialize, Serialize};
use serde_yaml::{Mapping, Value};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

pub const AURA_PROFILE_ID: &str = "aurasub";
const USER_AGENT: &str = concat!("clash.meta mihomo/1.19 AuraClash/", env!("CARGO_PKG_VERSION"));

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct Profile {
    pub id: String,
    pub name: String,
    /// remote / local / aura
    pub kind: String,
    pub url: String,
    pub updated_at: i64,
    pub userinfo: Option<UserInfo>,
    pub node_count: usize,
    pub group_count: usize,
    pub rule_count: usize,
    pub last_error: Option<String>,
    /// 单独的自动更新间隔（分钟），0 表示跟随全局设置
    pub update_minutes: u32,
    /// 更新方式：auto（先直连后代理）/ direct / proxy
    pub update_via: String,
    pub allow_insecure: bool,
    /// 单独的 User-Agent，留空跟随全局
    pub user_agent: String,
    /// 订阅响应头 profile-web-page-url 提供的机场首页
    pub home_url: String,
    /// 支持面板协议的订阅：上报地址、授权状态与服务商公告
    pub panel: Option<crate::panel::PanelLink>,
    /// 账号自动导入的订阅：由账号管理，用户不能删除，退出登录时移除
    pub managed: bool,
    pub etag: String,
    pub account_revision: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ProfileIndex {
    pub items: Vec<Profile>,
}

pub fn now() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

pub fn new_id() -> String {
    uuid::Uuid::new_v4().simple().to_string()[..12].to_string()
}

/// 统计配置中的节点/策略组/规则数量
pub fn stats(text: &str) -> (usize, usize, usize) {
    let Ok(Value::Mapping(m)) = serde_yaml::from_str::<Value>(text) else { return (0, 0, 0) };
    let len = |k: &str| m.get(k).and_then(|v| v.as_sequence()).map(|s| s.len()).unwrap_or(0);
    let provider_hint = m.get("proxy-providers").and_then(|v| v.as_mapping()).map(|p| p.len()).unwrap_or(0);
    (len("proxies") + provider_hint, len("proxy-groups"), len("rules"))
}

pub struct Fetched {
    pub not_modified: bool,
    pub etag: Option<String>,
    pub body: String,
    pub userinfo: Option<UserInfo>,
    pub filename: Option<String>,
    /// profile-update-interval 响应头（小时）
    pub update_hours: Option<u32>,
    pub home_url: Option<String>,
    /// 面板协议响应头
    pub panel: Option<crate::panel::Discovered>,
}

#[derive(Clone, Default)]
pub struct FetchOptions {
    /// Only supplied by the native account layer for an exact same-origin resource.
    pub auth_token: Option<String>,
    pub etag: String,
    pub user_agent: String,
    pub allow_insecure: bool,
    /// auto / direct / proxy
    pub via: String,
    /// 面板协议的设备 ID，随订阅请求发送
    pub device_id: Option<String>,
}

impl FetchOptions {
    pub fn for_profile(p: &Profile, global_ua: &str) -> Self {
        FetchOptions {
            auth_token: None,
            etag: p.etag.clone(),
            user_agent: if p.user_agent.trim().is_empty() { global_ua.trim().to_string() } else { p.user_agent.trim().to_string() },
            allow_insecure: p.allow_insecure,
            via: p.update_via.clone(),
            device_id: None,
        }
    }
}

/// Mozilla 根证书的 rustls 配置。
///
/// reqwest 0.13 的 `rustls` 特性默认走 `rustls-platform-verifier`。安卓上这个校验器
/// 必须先注入 JVM Context，否则握手时 `expect` 会 panic。panic 发生在 Tauri 的命令任务里，
/// 前端的 `invoke` 永远等不到回调，导入订阅就表现为卡死。这里改用内置根证书，不进 JNI。
pub fn mozilla_tls_config() -> Result<rustls::ClientConfig, String> {
    let provider = std::sync::Arc::new(rustls::crypto::aws_lc_rs::default_provider());
    let roots = rustls::RootCertStore::from_iter(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
    let mut config = rustls::ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .map_err(|e| format!("TLS 初始化失败: {e}"))?
        .with_root_certificates(roots)
        .with_no_client_auth();
    config.alpn_protocols = vec![b"h2".to_vec(), b"http/1.1".to_vec()];
    Ok(config)
}

fn client(proxy_port: Option<u16>, opts: &FetchOptions) -> Result<reqwest::Client, String> {
    let ua = if opts.user_agent.is_empty() { USER_AGENT } else { opts.user_agent.as_str() };
    let mut b = reqwest::Client::builder()
        .user_agent(ua)
        .danger_accept_invalid_certs(opts.allow_insecure)
        .timeout(Duration::from_secs(30))
        .connect_timeout(Duration::from_secs(10))
        .no_proxy();
    if opts.auth_token.is_some() {
        b = b.redirect(reqwest::redirect::Policy::none());
    }
    // 允许无效证书时 reqwest 自己换成不校验的验证器，不会碰到平台校验器。
    #[cfg(target_os = "android")]
    if !opts.allow_insecure {
        b = b.tls_backend_preconfigured(mozilla_tls_config()?);
    }
    if let Some(port) = proxy_port {
        let p = reqwest::Proxy::all(format!("http://127.0.0.1:{port}")).map_err(|e| e.to_string())?;
        b = b.proxy(p);
    }
    b.build().map_err(|e| e.to_string())
}

/// 下载订阅；直连失败且提供了本地代理端口时，自动改走代理重试。
pub async fn fetch(url: &str, proxy_port: Option<u16>) -> Result<Fetched, String> {
    fetch_opts(url, proxy_port, &FetchOptions::default()).await
}

/// 按订阅选项下载：direct 仅直连；proxy 仅经本地代理；auto 先直连、失败后经代理重试。
pub async fn fetch_opts(url: &str, proxy_port: Option<u16>, opts: &FetchOptions) -> Result<Fetched, String> {
    let url = url.trim();
    if !(url.starts_with("http://") || url.starts_with("https://")) {
        return Err("订阅地址必须以 http:// 或 https:// 开头".into());
    }
    match opts.via.as_str() {
        "direct" => fetch_with(url, None, opts).await,
        "proxy" => match proxy_port {
            Some(port) => fetch_with(url, Some(port), opts).await,
            None => Err("内核未运行，无法经代理更新".into()),
        },
        _ => {
            let direct = fetch_with(url, None, opts).await;
            match (direct, proxy_port) {
                (Ok(f), _) => Ok(f),
                (Err(e), Some(port)) => fetch_with(url, Some(port), opts).await.map_err(|e2| format!("直连失败：{e}；经代理重试也失败：{e2}")),
                (Err(e), None) => Err(e),
            }
        }
    }
}

async fn fetch_with(url: &str, proxy_port: Option<u16>, opts: &FetchOptions) -> Result<Fetched, String> {
    let mut req = client(proxy_port, opts)?.get(url);
    if let Some(token) = &opts.auth_token {
        req = req.bearer_auth(token);
    }
    if !opts.etag.is_empty() {
        req = req.header("If-None-Match", &opts.etag);
    }
    if let Some(id) = &opts.device_id {
        req = req.header("X-Aura-Device", id).header("X-Aura-Client", crate::panel::client_header());
    }
    let resp = req.send().await.map_err(|e| describe_reqwest(&e))?;
    let status = resp.status();
    if !status.is_success() && status.as_u16() != 304 {
        let value: serde_json::Value = resp.json().await.unwrap_or_default();
        return Err(format!("{}: {}（HTTP {}）", value["code"].as_str().unwrap_or("subscription_failed"), value["message"].as_str().unwrap_or("订阅更新失败"), status.as_u16()));
    }
    if opts.auth_token.is_some() && resp.headers().get("X-Netboard-Status").and_then(|v| v.to_str().ok()) != Some("active") {
        return Err("托管订阅状态无效，请刷新账号后重试".into());
    }
    let header = |k: &str| resp.headers().get(k).and_then(|v| v.to_str().ok()).map(String::from);
    let userinfo = header("subscription-userinfo").and_then(|h| aurasub::parse_userinfo(&h));
    let filename = header("content-disposition").and_then(|h| parse_filename(&h));
    let update_hours = header("profile-update-interval").and_then(|h| h.trim().parse::<f64>().ok()).filter(|h| *h > 0.0).map(|h| h.ceil() as u32);
    let home_url = header("profile-web-page-url").filter(|u| u.starts_with("http"));
    let panel = crate::panel::discover(header("aura-report"), header("aura-report-interval"));
    let etag = header("etag");
    let body = resp.text().await.map_err(|e| describe_reqwest(&e))?;
    Ok(Fetched { body, userinfo, filename, update_hours, home_url, panel, etag, not_modified: status.as_u16() == 304 })
}

fn describe_reqwest(e: &reqwest::Error) -> String {
    if e.is_timeout() {
        "请求超时".into()
    } else if e.is_connect() {
        let detail = format!("{e:?}");
        if detail.contains("certificate") || detail.contains("Certificate") {
            "证书校验失败（可在订阅选项中勾选“允许无效证书”）".into()
        } else {
            "无法连接到服务器".into()
        }
    } else {
        e.to_string()
    }
}

/// 从 Content-Disposition 中解析文件名，支持 RFC 5987 的 filename*=UTF-8''...
pub fn parse_filename(header: &str) -> Option<String> {
    let mut plain = None;
    for part in header.split(';') {
        let part = part.trim();
        if let Some(v) = part.strip_prefix("filename*=") {
            let v = v.trim_matches('"');
            let encoded = v.split("''").nth(1).unwrap_or(v);
            let name = percent_encoding::percent_decode_str(encoded).decode_utf8_lossy().to_string();
            return Some(strip_ext(&name));
        }
        if let Some(v) = part.strip_prefix("filename=") {
            plain = Some(strip_ext(v.trim_matches('"')));
        }
    }
    plain.filter(|s| !s.is_empty())
}

fn strip_ext(s: &str) -> String {
    s.trim_end_matches(".yaml").trim_end_matches(".yml").to_string()
}

/// 把任意订阅内容规整为可直接使用的 mihomo 配置文本。
/// 完整 Clash 配置原样保留；纯节点列表套用 AuraSub 模板生成策略组与规则。
pub fn normalize_profile(body: &str) -> Result<String, String> {
    if let Ok(Value::Mapping(m)) = serde_yaml::from_str::<Value>(body) {
        let has_groups = m.get("proxy-groups").and_then(|v| v.as_sequence()).is_some_and(|s| !s.is_empty());
        let has_rules = m.get("rules").and_then(|v| v.as_sequence()).is_some();
        let has_providers = m.get("proxy-providers").is_some();
        if has_groups && (has_rules || has_providers) {
            return Ok(body.to_string());
        }
    }
    let nodes = aurasub::parse_subscription(body)?;
    if nodes.is_empty() {
        return Err("订阅中没有可用节点".into());
    }
    let opts = PipelineOptions { rename: false, dedupe: false, exclude: String::new(), ..Default::default() };
    let src = Source { id: "import".into(), name: String::new(), ..Default::default() };
    let out = aurasub::run_pipeline(vec![(src, Ok(nodes))], &opts);
    Ok(render_profile(&out.proxies, &out.report, &opts))
}

pub fn render_profile(proxies: &[Mapping], report: &PipelineReport, opts: &PipelineOptions) -> String {
    let regions: Vec<Option<String>> = report.nodes.iter().map(|n| n.region.clone()).collect();
    let landing: Vec<bool> = report.nodes.iter().map(|n| n.landing).collect();
    let cfg = template::build_profile(proxies, &regions, &landing, opts);
    let header = format!(
        "# 由 AuraClash 生成于 {}\n# 节点 {} 个，过滤 {} 个，去重 {} 个\n",
        now(),
        report.total,
        report.filtered,
        report.duplicated
    );
    header + &serde_yaml::to_string(&Value::Mapping(cfg)).unwrap_or_default()
}

/// 抓取所有启用的 AuraSub 来源并运行清洗流水线。
pub async fn run_aurasub(cfg: &mut AuraSubConfig, proxy_port: Option<u16>, user_agent: &str) -> (Vec<Mapping>, PipelineReport) {
    let opts = FetchOptions { user_agent: user_agent.to_string(), ..Default::default() };
    let mut tasks = vec![];
    for src in cfg.sources.iter().filter(|s| s.enabled) {
        let src = src.clone();
        let opts = opts.clone();
        tasks.push(tokio::spawn(async move {
            let result = if src.kind == "manual" {
                aurasub::parse_subscription(&src.content).map(|n| (n, None))
            } else {
                match fetch_opts(&src.url, proxy_port, &opts).await {
                    Ok(f) => aurasub::parse_subscription(&f.body).map(|n| (n, f.userinfo)),
                    Err(e) => Err(e),
                }
            };
            (src, result)
        }));
    }
    let mut inputs = vec![];
    for t in tasks {
        if let Ok((src, result)) = t.await {
            if let Ok((_, Some(info))) = &result {
                if let Some(s) = cfg.sources.iter_mut().find(|s| s.id == src.id) {
                    s.userinfo = Some(info.clone());
                    s.updated_at = now();
                }
            }
            inputs.push((src, result.map(|(n, _)| n)));
        }
    }
    let out = aurasub::run_pipeline(inputs, &cfg.options);
    (out.proxies, out.report)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mozilla_roots_build() {
        let cfg = mozilla_tls_config().unwrap();
        assert_eq!(cfg.alpn_protocols, vec![b"h2".to_vec(), b"http/1.1".to_vec()]);
    }

    #[test]
    fn filename_parsing() {
        assert_eq!(parse_filename("attachment; filename*=UTF-8''%E4%B8%BB%E5%8A%9B.yaml").as_deref(), Some("主力"));
        assert_eq!(parse_filename("attachment; filename=\"abc.yml\"").as_deref(), Some("abc"));
        assert_eq!(parse_filename("inline"), None);
    }

    #[test]
    fn normalize_keeps_full_config_and_wraps_links() {
        let full = "proxies: []\nproxy-groups:\n  - {name: P, type: select, proxies: [DIRECT]}\nrules:\n  - MATCH,P\n";
        assert_eq!(normalize_profile(full).unwrap(), full);

        let links = "trojan://pw@hk.example.com:443#香港 01\nhy2://pw@jp.example.com:443#日本 01\n";
        let out = normalize_profile(links).unwrap();
        let (nodes, groups, rules) = stats(&out);
        assert_eq!(nodes, 2);
        assert!(groups >= 4);
        assert!(rules > 5);
        assert!(out.contains("香港 01"));
    }
}
