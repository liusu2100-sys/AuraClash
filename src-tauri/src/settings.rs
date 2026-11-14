//! 应用设置与持久化。

use serde::{de::DeserializeOwned, Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct Settings {
    // 内核
    pub mixed_port: u16,
    pub allow_lan: bool,
    pub ipv6: bool,
    pub mode: String,
    pub log_level: String,
    pub process_lookup: bool,
    pub controller_port: u16,
    pub aura_port: u16,
    pub secret: String,
    // TUN 与系统代理
    pub tun_enabled: bool,
    pub tun_stack: String,
    pub system_proxy: bool,
    pub connection_mode: String,
    pub proxy_bypass: String,
    // 配置
    pub active_profile: Option<String>,
    pub mixins: Vec<String>,
    /// 用户覆写规则，优先级最高，位于所有规则之前
    pub user_rules: Vec<String>,
    pub profile_update_minutes: u32,
    // 外观与行为
    pub theme: String,
    pub language: String,
    pub auto_launch: bool,
    pub silent_start: bool,
    pub close_to_tray: bool,
    pub test_url: String,

    // —— 与 Clash Verge Rev 对齐的扩展设置 ——
    /// 额外端口，0 表示不开启
    pub socks_port: u16,
    pub http_port: u16,
    pub redir_port: u16,
    pub tproxy_port: u16,
    pub unified_delay: bool,
    pub tcp_concurrent: bool,
    pub tun: TunOptions,
    pub dns: DnsOverride,
    /// 系统代理守卫：被其他程序改掉后自动恢复
    pub sysproxy_guard: bool,
    /// PAC 模式：系统代理改为自动配置脚本
    pub pac_enabled: bool,
    pub pac_script: String,
    /// 全局快捷键：动作 → 组合键
    pub hotkeys: BTreeMap<String, String>,
    /// 轻量模式：关闭窗口时销毁界面以节省内存
    pub lightweight: bool,
    pub hide_dock: bool,
    /// 切换节点后自动断开该策略组上的旧连接
    pub auto_close_connections: bool,
    pub test_timeout_ms: u32,
    /// 订阅请求的 User-Agent，留空使用默认值
    pub sub_user_agent: String,
    pub accent: String,
    pub custom_css: String,
    /// 托盘显示实时网速（macOS 菜单栏）
    pub tray_speed: bool,
    pub tray_icon: String,
    pub tray_proxy_groups: bool,
    pub webdav: WebDav,
    pub web_uis: Vec<String>,
    pub site_tests: Vec<SiteTest>,
    pub auto_check_update: bool,
    /// 自定义链式代理（mihomo 已移除 relay，改由 dialer-proxy 逐跳串联）
    pub chains: Vec<ProxyChain>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct ProxyChain {
    pub name: String,
    /// 依次经过的节点：第一跳可以是策略组，之后必须是具体节点
    pub proxies: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct TunOptions {
    pub device: String,
    pub auto_route: bool,
    pub strict_route: bool,
    pub auto_detect_interface: bool,
    /// 0 表示使用内核默认值
    pub mtu: u32,
    pub dns_hijack: Vec<String>,
    pub route_exclude_address: Vec<String>,
}

impl Default for TunOptions {
    fn default() -> Self {
        TunOptions {
            device: String::new(),
            auto_route: true,
            strict_route: false,
            auto_detect_interface: true,
            mtu: 0,
            dns_hijack: vec!["any:53".into(), "tcp://any:53".into()],
            route_exclude_address: vec![],
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct DnsOverride {
    /// 开启后用以下字段完全替换订阅中的 dns 配置
    pub enabled: bool,
    pub enhanced_mode: String,
    pub fake_ip_range: String,
    pub fake_ip_range6: String,
    pub fake_ip_filter: Vec<String>,
    pub default_nameserver: Vec<String>,
    pub nameserver: Vec<String>,
    pub fallback: Vec<String>,
    pub proxy_server_nameserver: Vec<String>,
    pub direct_nameserver: Vec<String>,
    pub nameserver_policy: BTreeMap<String, Vec<String>>,
    pub respect_rules: bool,
    pub use_hosts: bool,
    pub use_system_hosts: bool,
}

impl Default for DnsOverride {
    fn default() -> Self {
        DnsOverride {
            enabled: false,
            enhanced_mode: "fake-ip".into(),
            fake_ip_range: "198.18.0.1/16".into(),
            fake_ip_range6: String::new(),
            fake_ip_filter: vec!["+.lan".into(), "+.local".into(), "+.msftconnecttest.com".into(), "+.msftncsi.com".into(), "localhost.ptlogin2.qq.com".into(), "+.stun.*.*".into()],
            default_nameserver: vec!["223.5.5.5".into(), "119.29.29.29".into()],
            nameserver: vec!["https://dns.alidns.com/dns-query".into(), "https://doh.pub/dns-query".into()],
            fallback: vec![],
            proxy_server_nameserver: vec!["https://dns.alidns.com/dns-query".into(), "https://doh.pub/dns-query".into()],
            direct_nameserver: vec![],
            nameserver_policy: BTreeMap::new(),
            respect_rules: false,
            use_hosts: true,
            use_system_hosts: true,
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct WebDav {
    pub url: String,
    pub username: String,
    pub password: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct SiteTest {
    pub name: String,
    pub url: String,
}

pub const DEFAULT_PAC: &str = "function FindProxyForURL(url, host) {\n  return \"PROXY %proxy_host%:%mixed_port%; SOCKS5 %proxy_host%:%mixed_port%; DIRECT;\";\n}\n";

pub const HOTKEY_ACTIONS: &[(&str, &str)] = &[
    ("toggle_window", "显示/隐藏主界面"),
    ("toggle_system_proxy", "开关系统代理"),
    ("toggle_tun", "开关虚拟网卡"),
    ("mode_rule", "切换到规则模式"),
    ("mode_global", "切换到全局模式"),
    ("mode_direct", "切换到直连模式"),
    ("test_latency", "测试当前节点延迟"),
];

impl Default for Settings {
    fn default() -> Self {
        Settings {
            mixed_port: 7899,
            allow_lan: false,
            ipv6: false,
            mode: "rule".into(),
            log_level: "info".into(),
            process_lookup: true,
            controller_port: 19097,
            aura_port: 19098,
            secret: String::new(),
            tun_enabled: false,
            tun_stack: "mixed".into(),
            system_proxy: false,
            connection_mode: "system".into(),
            proxy_bypass: default_bypass().into(),
            active_profile: None,
            mixins: vec!["sniffer".into(), "lan-direct".into(), "geo-mirror".into()],
            user_rules: vec![],
            profile_update_minutes: 720,
            theme: "system".into(),
            language: "zh-CN".into(),
            auto_launch: false,
            silent_start: false,
            close_to_tray: true,
            test_url: "https://www.gstatic.com/generate_204".into(),
            socks_port: 0,
            http_port: 0,
            redir_port: 0,
            tproxy_port: 0,
            unified_delay: true,
            tcp_concurrent: true,
            tun: TunOptions::default(),
            dns: DnsOverride::default(),
            sysproxy_guard: true,
            pac_enabled: false,
            pac_script: DEFAULT_PAC.into(),
            hotkeys: BTreeMap::new(),
            lightweight: false,
            hide_dock: false,
            auto_close_connections: true,
            test_timeout_ms: 5000,
            sub_user_agent: String::new(),
            accent: String::new(),
            custom_css: String::new(),
            tray_speed: false,
            tray_icon: String::new(),
            tray_proxy_groups: true,
            webdav: WebDav::default(),
            web_uis: vec![
                "https://metacubex.github.io/metacubexd/#/setup?http=true&hostname=%host&port=%port&secret=%secret".into(),
                "https://yacd.metacubex.one/?hostname=%host&port=%port&secret=%secret".into(),
                "https://board.zash.run.place/#/setup?http=true&hostname=%host&port=%port&secret=%secret".into(),
            ],
            site_tests: [
                ("Google", "https://www.google.com/generate_204"),
                ("GitHub", "https://github.com"),
                ("YouTube", "https://www.youtube.com"),
                ("Claude", "https://claude.ai"),
                ("ChatGPT", "https://chatgpt.com"),
                ("Telegram", "https://web.telegram.org"),
                ("Apple", "https://www.apple.com"),
                ("Bilibili", "https://www.bilibili.com"),
            ]
            .iter()
            .map(|(n, u)| SiteTest { name: n.to_string(), url: u.to_string() })
            .collect(),
            auto_check_update: true,
            chains: vec![],
        }
    }
}

fn default_bypass() -> &'static str {
    if cfg!(target_os = "windows") {
        "localhost;127.*;192.168.*;10.*;172.16.*;172.17.*;172.18.*;172.19.*;172.20.*;172.21.*;172.22.*;172.23.*;172.24.*;172.25.*;172.26.*;172.27.*;172.28.*;172.29.*;172.30.*;172.31.*;<local>"
    } else {
        "127.0.0.1,192.168.0.0/16,10.0.0.0/8,172.16.0.0/12,localhost,*.local,timestamp.apple.com"
    }
}

pub fn random_secret() -> String {
    use rand::Rng;
    let mut rng = rand::rng();
    (0..24).map(|_| char::from(b"abcdefghijkmnpqrstuvwxyz23456789"[rng.random_range(0..32)])).collect()
}

/// 读取 JSON 文件，不存在或损坏时返回默认值（损坏文件会被备份）。
pub fn load_json<T: DeserializeOwned + Default>(path: &Path) -> T {
    match fs::read_to_string(path) {
        Ok(s) => serde_json::from_str(&s).unwrap_or_else(|e| {
            log::warn!("{} 解析失败，已备份并重置: {e}", path.display());
            let _ = fs::rename(path, path.with_extension("json.bak"));
            T::default()
        }),
        Err(_) => T::default(),
    }
}

/// 原子写入 JSON：先写临时文件再重命名，避免中途崩溃导致文件损坏。
pub fn save_json<T: Serialize>(path: &Path, value: &T) -> Result<(), String> {
    let tmp = path.with_extension("json.tmp");
    let data = serde_json::to_string_pretty(value).map_err(|e| e.to_string())?;
    fs::write(&tmp, data).map_err(|e| format!("写入 {} 失败: {e}", tmp.display()))?;
    fs::rename(&tmp, path).map_err(|e| format!("保存 {} 失败: {e}", path.display()))
}

/// 用 JSON 补丁合并设置，未知字段忽略。
pub fn merge_patch(settings: &Settings, patch: serde_json::Value) -> Result<Settings, String> {
    let mut base = serde_json::to_value(settings).map_err(|e| e.to_string())?;
    if let (Some(obj), Some(p)) = (base.as_object_mut(), patch.as_object()) {
        for (k, v) in p {
            if obj.contains_key(k) {
                obj.insert(k.clone(), v.clone());
            }
        }
    }
    serde_json::from_value(base).map_err(|e| format!("设置格式错误: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn patch_merges_known_fields_only() {
        let s = Settings::default();
        let p = merge_patch(&s, serde_json::json!({"mixedPort": 7000, "unknown": 1, "tunEnabled": true})).unwrap();
        assert_eq!(p.mixed_port, 7000);
        assert!(p.tun_enabled);
        assert_eq!(p.mode, "rule");
        assert!(merge_patch(&s, serde_json::json!({"mixedPort": "abc"})).is_err());
    }

    #[test]
    fn secret_shape() {
        let a = random_secret();
        assert_eq!(a.len(), 24);
        assert_ne!(a, random_secret());
    }
}
