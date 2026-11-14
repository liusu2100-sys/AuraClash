//! 运行时配置流水线：订阅配置 → 覆写模块（Mixin）→ 用户规则 → 运行参数。
//! 同时生成“规则序号 → 来源”映射，供连接回溯定位规则出处。

use crate::aurasub::template;
use crate::extend::{self, Notice};
use crate::settings::{DnsOverride, Settings};
use serde::Serialize;
use serde_yaml::{Mapping, Value};

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MixinInfo {
    pub id: &'static str,
    pub name: &'static str,
    pub description: &'static str,
    pub category: &'static str,
}

pub const MIXINS: &[MixinInfo] = &[
    MixinInfo { id: "sniffer", name: "域名嗅探", description: "从 TLS/HTTP/QUIC 握手中还原真实域名，让纯 IP 连接也能按域名分流，并在连接列表中显示 SNI", category: "分流" },
    MixinInfo { id: "dns-guard", name: "DNS 防泄漏", description: "国内域名走国内 DoH，海外域名经代理解析，配合 Fake-IP 阻止 DNS 请求暴露给本地运营商", category: "隐私" },
    MixinInfo { id: "block-quic", name: "QUIC 降级", description: "拒绝 UDP 443，强制浏览器回落到 TCP，规避运营商对 QUIC 的限速与 QoS", category: "性能" },
    MixinInfo { id: "block-stun", name: "WebRTC 防泄漏", description: "拦截 STUN 端口（3478/19302），防止网页通过 WebRTC 获取真实 IP", category: "隐私" },
    MixinInfo { id: "ad-block", name: "广告拦截", description: "使用 GEOSITE category-ads-all 拦截常见广告与追踪域名", category: "隐私" },
    MixinInfo { id: "lan-direct", name: "局域网直连", description: "私有网段与 .local 域名始终直连，保证投屏、NAS、打印机可用", category: "分流" },
    MixinInfo { id: "geo-mirror", name: "GEO 数据镜像", description: "GeoIP/GeoSite 数据改从 jsDelivr 镜像下载，提升国内首次启动成功率", category: "性能" },
];

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct RuleSource {
    /// user / mixin / profile
    pub origin: String,
    /// mixin 名称或配置名称
    pub label: String,
    /// 在配置文件中的行号（从 1 开始），仅 profile 规则有
    pub line: Option<usize>,
    /// 用户规则在 user_rules 中的下标
    pub user_index: Option<usize>,
}

pub struct BuildOutput {
    pub config: Mapping,
    pub rule_sources: Vec<RuleSource>,
    pub notices: Vec<Notice>,
}

/// 参与构建的扩展内容（空字符串表示没有）
#[derive(Default, Clone, Copy)]
pub struct Extends<'a> {
    pub global_merge: &'a str,
    pub global_script: &'a str,
    pub profile_merge: &'a str,
    pub profile_script: &'a str,
}

fn mixin_rules(id: &str) -> Vec<String> {
    match id {
        "block-quic" => vec!["AND,((NETWORK,UDP),(DST-PORT,443)),REJECT".into()],
        "block-stun" => vec![
            "AND,((NETWORK,UDP),(DST-PORT,3478)),REJECT".into(),
            "AND,((NETWORK,UDP),(DST-PORT,19302)),REJECT".into(),
        ],
        "ad-block" => vec!["GEOSITE,category-ads-all,REJECT".into()],
        "lan-direct" => vec![
            "DOMAIN-SUFFIX,local,DIRECT".into(),
            "IP-CIDR,127.0.0.0/8,DIRECT,no-resolve".into(),
            "IP-CIDR,10.0.0.0/8,DIRECT,no-resolve".into(),
            "IP-CIDR,172.16.0.0/12,DIRECT,no-resolve".into(),
            "IP-CIDR,192.168.0.0/16,DIRECT,no-resolve".into(),
            "IP-CIDR,100.64.0.0/10,DIRECT,no-resolve".into(),
            "IP-CIDR,169.254.0.0/16,DIRECT,no-resolve".into(),
            "IP-CIDR6,fe80::/10,DIRECT,no-resolve".into(),
        ],
        _ => vec![],
    }
}

fn mixin_name(id: &str) -> String {
    MIXINS.iter().find(|m| m.id == id).map(|m| m.name.to_string()).unwrap_or_else(|| id.to_string())
}

/// 规范化单条规则文本，用于在原始文件中定位行号。
fn normalize_rule(s: &str) -> String {
    let s = s.trim().trim_start_matches('-').trim();
    let s = s.split(" #").next().unwrap_or(s).trim();
    let s = s.trim_matches(|c| c == '\'' || c == '"');
    s.split(',').map(|p| p.trim()).collect::<Vec<_>>().join(",")
}

/// 在配置原文中为每条规则查找行号（同名规则按出现顺序依次对应）。
pub fn locate_rule_lines(text: &str, rules: &[String]) -> Vec<Option<usize>> {
    let mut in_rules = false;
    let mut candidates: Vec<(usize, String)> = vec![];
    for (i, line) in text.lines().enumerate() {
        if !line.starts_with(' ') && !line.starts_with('\t') && !line.starts_with('-') && !line.trim().is_empty() {
            in_rules = line.trim_end().starts_with("rules:");
            continue;
        }
        if in_rules && line.trim_start().starts_with('-') {
            candidates.push((i + 1, normalize_rule(line)));
        }
    }
    let mut used = vec![false; candidates.len()];
    rules
        .iter()
        .map(|r| {
            let key = normalize_rule(r);
            let pos = candidates.iter().enumerate().position(|(i, (_, c))| !used[i] && *c == key)?;
            used[pos] = true;
            Some(candidates[pos].0)
        })
        .collect()
}

fn first_group_name(cfg: &Mapping) -> Option<String> {
    cfg.get("proxy-groups")?
        .as_sequence()?
        .iter()
        .find_map(|g| g.get("name").and_then(|n| n.as_str()).map(String::from))
}

fn rule_list(cfg: &Mapping) -> Vec<String> {
    cfg.get("rules")
        .and_then(|v| v.as_sequence())
        .map(|s| s.iter().filter_map(|v| v.as_str().map(String::from)).collect())
        .unwrap_or_default()
}

/// 构建最终运行配置（无扩展）。
pub fn build_runtime(profile: Option<(&str, &str)>, settings: &Settings) -> Result<BuildOutput, String> {
    build_runtime_ext(profile, Extends::default(), settings)
}

/// 构建最终运行配置，执行顺序与 Clash Verge Rev 一致：
/// 订阅 → 全局扩展配置 → 全局扩展脚本 → 订阅扩展配置 → 订阅扩展脚本 → 应用设置写回 → 覆写模块与我的规则。
pub fn build_runtime_ext(profile: Option<(&str, &str)>, ext: Extends, settings: &Settings) -> Result<BuildOutput, String> {
    let (mut cfg, profile_text, profile_name) = match profile {
        Some((text, name)) => {
            let v: Value = serde_yaml::from_str(text).map_err(|e| format!("配置文件不是有效的 YAML：{e}"))?;
            match v {
                Value::Mapping(m) => (m, text, name),
                Value::Null => (Mapping::new(), text, name),
                _ => return Err("配置文件顶层必须是键值结构".into()),
            }
        }
        None => (Mapping::new(), "", "空配置"),
    };

    // 记录扩展执行前的订阅规则及其行号，用于规则来源标注
    let original_rules = rule_list(&cfg);
    let original_lines = locate_rule_lines(profile_text, &original_rules);

    let mut notices = vec![];
    let global_added = extend::apply_merge(&mut cfg, ext.global_merge, "全局扩展配置", &mut notices)?;
    cfg = extend::run_script(&cfg, ext.global_script, profile_name, "全局扩展脚本", &mut notices)?;
    let profile_added = extend::apply_merge(&mut cfg, ext.profile_merge, "订阅扩展配置", &mut notices)?;
    cfg = extend::run_script(&cfg, ext.profile_script, profile_name, "订阅扩展脚本", &mut notices)?;

    apply_chains(&mut cfg, &settings.chains, &mut notices);

    // 订阅与扩展不能另开端口，否则会绕过应用的局域网共享开关和端口检查。
    for key in ["listeners", "tunnels"] {
        if cfg.remove(key).is_some_and(|v| !v.is_null() && v.as_sequence().map_or(true, |items| !items.is_empty())) {
            notices.push(Notice { scope: "监听配置".into(), level: "warn".into(), message: format!("已忽略 {key}：监听端口由应用设置统一管理") });
        }
    }

    // 控制器由启动参数接管，去掉配置中的同类字段避免冲突或暴露端口
    for k in [
        "external-controller",
        "external-controller-tls",
        "external-controller-unix",
        "external-controller-pipe",
        "external-controller-cors",
        "external-ui",
        "external-ui-url",
        "external-ui-name",
        "secret",
        "port",
        "socks-port",
        "redir-port",
        "tproxy-port",
    ] {
        cfg.remove(k);
    }

    cfg.insert("mixed-port".into(), Value::from(settings.mixed_port));
    for (key, port) in [("socks-port", settings.socks_port), ("port", settings.http_port), ("redir-port", settings.redir_port), ("tproxy-port", settings.tproxy_port)] {
        if port > 0 {
            cfg.insert(key.into(), Value::from(port));
        }
    }
    cfg.insert("allow-lan".into(), settings.allow_lan.into());
    cfg.insert("bind-address".into(), if settings.allow_lan { "*" } else { "127.0.0.1" }.into());
    cfg.insert("ipv6".into(), settings.ipv6.into());
    cfg.insert("mode".into(), settings.mode.clone().into());
    cfg.insert("log-level".into(), settings.log_level.clone().into());
    cfg.insert("find-process-mode".into(), if settings.process_lookup { "always" } else { "off" }.into());
    cfg.insert("unified-delay".into(), settings.unified_delay.into());
    cfg.insert("tcp-concurrent".into(), settings.tcp_concurrent.into());
    let mut profile_opts = Mapping::new();
    profile_opts.insert("store-selected".into(), true.into());
    profile_opts.insert("store-fake-ip".into(), true.into());
    cfg.insert("profile".into(), Value::Mapping(profile_opts));

    let enabled = |id: &str| settings.mixins.iter().any(|m| m == id);
    if enabled("sniffer") {
        cfg.insert("sniffer".into(), template::default_sniffer());
    }
    if enabled("geo-mirror") {
        cfg.insert("geox-url".into(), template::geox_url());
    }
    // DNS 覆写优先于「DNS 防泄漏」模块
    if settings.dns.enabled {
        cfg.insert("dns".into(), dns_override(&settings.dns, settings.ipv6));
    } else if enabled("dns-guard") {
        let group = first_group_name(&cfg).unwrap_or_else(|| "DIRECT".into());
        cfg.insert("dns".into(), template::default_dns(&group));
    }

    // TUN：保留扩展中设置的非接管字段（如 gso），接管字段由设置写入
    let mut tun = cfg.get("tun").and_then(|t| t.as_mapping()).cloned().unwrap_or_default();
    let t = &settings.tun;
    tun.insert("enable".into(), settings.tun_enabled.into());
    tun.insert("stack".into(), settings.tun_stack.clone().into());
    tun.insert("auto-route".into(), t.auto_route.into());
    tun.insert("strict-route".into(), t.strict_route.into());
    tun.insert("auto-detect-interface".into(), t.auto_detect_interface.into());
    tun.insert("dns-hijack".into(), Value::Sequence(t.dns_hijack.iter().map(|s| Value::from(s.as_str())).collect()));
    for k in ["device", "mtu", "route-exclude-address", "auto-redirect"] {
        tun.remove(k);
    }
    if !t.device.trim().is_empty() {
        tun.insert("device".into(), t.device.trim().into());
    }
    if t.mtu > 0 {
        tun.insert("mtu".into(), Value::from(t.mtu));
    }
    if !t.route_exclude_address.is_empty() {
        tun.insert("route-exclude-address".into(), Value::Sequence(t.route_exclude_address.iter().map(|s| Value::from(s.as_str())).collect()));
    }
    if cfg!(target_os = "linux") && t.auto_route {
        tun.insert("auto-redirect".into(), true.into());
    }
    cfg.insert("tun".into(), Value::Mapping(tun));
    if settings.tun_enabled {
        // TUN 必须配合内置 DNS 才能接管解析
        let dns_enabled = cfg.get("dns").and_then(|d| d.get("enable")).and_then(|v| v.as_bool()).unwrap_or(false);
        if !dns_enabled {
            let group = first_group_name(&cfg).unwrap_or_else(|| "DIRECT".into());
            cfg.insert("dns".into(), template::default_dns(&group));
        }
    }
    if !settings.ipv6 {
        if let Some(Value::Mapping(dns)) = cfg.get_mut("dns") {
            dns.insert("ipv6".into(), false.into());
        }
    }

    // DNS 模板也可能包含 0.0.0.0，关闭共享时不能遗留一个对外开放的解析器。
    if !settings.allow_lan {
        if let Some(Value::Mapping(dns)) = cfg.get_mut("dns") {
            if let Some(listen) = dns.get("listen").and_then(Value::as_str).filter(|s| !s.is_empty()) {
                let parsed = listen.parse::<std::net::SocketAddr>().ok();
                let port = parsed.map(|a| a.port())
                    .or_else(|| listen.strip_prefix(':').and_then(|s| s.parse::<u16>().ok()))
                    .or_else(|| listen.strip_prefix("localhost:").and_then(|s| s.parse::<u16>().ok()))
                    .ok_or_else(|| "DNS 监听地址无效，请使用 IP:端口".to_string())?;
                let local = parsed.filter(|a| a.ip().is_loopback()).map(|a| a.to_string()).unwrap_or_else(|| format!("127.0.0.1:{port}"));
                dns.insert("listen".into(), local.into());
            }
        }
    }

    // 规则拼接：我的规则 → 覆写模块规则 → 订阅（经扩展处理后）的规则
    let final_profile_rules = rule_list(&cfg);
    let profile_has_rules = !final_profile_rules.is_empty();
    let mut rules: Vec<String> = vec![];
    let mut sources: Vec<RuleSource> = vec![];
    for (i, r) in settings.user_rules.iter().enumerate() {
        rules.push(r.clone());
        sources.push(RuleSource { origin: "user".into(), label: "我的规则".into(), line: None, user_index: Some(i) });
    }
    for m in MIXINS {
        if !enabled(m.id) {
            continue;
        }
        for r in mixin_rules(m.id) {
            rules.push(r);
            sources.push(RuleSource { origin: "mixin".into(), label: mixin_name(m.id), line: None, user_index: None });
        }
    }
    // 依次在“订阅原文 → 订阅扩展 → 全局扩展”中认领每条规则，认领不到的视为脚本生成
    // 每项是（来源类型，来源名称，尚未认领的规则及其行号）
    type RulePool = (String, String, Vec<(String, Option<usize>)>);
    let mut pools: Vec<RulePool> = vec![
        ("profile".into(), profile_name.to_string(), original_rules.iter().cloned().zip(original_lines).collect()),
        ("extend".into(), "订阅扩展配置".into(), profile_added.into_iter().map(|r| (r, None)).collect()),
        ("extend".into(), "全局扩展配置".into(), global_added.into_iter().map(|r| (r, None)).collect()),
    ];
    for r in final_profile_rules {
        let key = normalize_rule(&r);
        let mut src = RuleSource { origin: "script".into(), label: "扩展脚本".into(), line: None, user_index: None };
        for (origin, label, pool) in pools.iter_mut() {
            if let Some(pos) = pool.iter().position(|(c, _)| normalize_rule(c) == key) {
                let (_, line) = pool.remove(pos);
                src = RuleSource { origin: origin.clone(), label: label.clone(), line, user_index: None };
                break;
            }
        }
        rules.push(r);
        sources.push(src);
    }
    if !profile_has_rules {
        rules.push("MATCH,DIRECT".into());
        sources.push(RuleSource { origin: "profile".into(), label: profile_name.to_string(), line: None, user_index: None });
    }
    cfg.insert("rules".into(), Value::Sequence(rules.into_iter().map(Value::String).collect()));

    Ok(BuildOutput { config: cfg, rule_sources: sources, notices })
}

/// 把链路 [h1, h2, …, hn] 展开为 dialer-proxy 串联的节点副本，并生成同名选择组。
/// h1 可为节点或策略组；h2..hn 必须是配置 proxies 中的具体节点。
pub fn apply_chains(cfg: &mut Mapping, chains: &[crate::settings::ProxyChain], notices: &mut Vec<Notice>) {
    for chain in chains {
        let name = chain.name.trim();
        if name.is_empty() || chain.proxies.len() < 2 {
            continue;
        }
        let find = |cfg: &Mapping, n: &str| -> Option<Mapping> {
            cfg.get("proxies")?.as_sequence()?.iter().filter_map(|p| p.as_mapping()).find(|p| p.get("name").and_then(|v| v.as_str()) == Some(n)).cloned()
        };
        let mut prev = chain.proxies[0].clone();
        let mut copies = vec![];
        let mut ok = true;
        for hop in &chain.proxies[1..] {
            let Some(mut node) = find(cfg, hop) else {
                notices.push(Notice { scope: "链式代理".into(), level: "warn".into(), message: format!("链路「{name}」中的「{hop}」不是配置中的具体节点（可能来自代理集合），已跳过该链路") });
                ok = false;
                break;
            };
            let copy_name = format!("{name} › {hop}");
            node.insert("name".into(), copy_name.clone().into());
            node.insert("dialer-proxy".into(), prev.clone().into());
            copies.push(Value::Mapping(node));
            prev = copy_name;
        }
        if !ok {
            continue;
        }
        if let Some(Value::Sequence(list)) = cfg.get_mut("proxies") {
            list.extend(copies);
        }
        let mut group = Mapping::new();
        group.insert("name".into(), name.into());
        group.insert("type".into(), "select".into());
        group.insert("proxies".into(), Value::Sequence(vec![prev.into()]));
        let groups = cfg.entry("proxy-groups".into()).or_insert_with(|| Value::Sequence(vec![]));
        if let Value::Sequence(list) = groups {
            list.retain(|g| g.get("name").and_then(|v| v.as_str()) != Some(name));
            list.push(Value::Mapping(group));
        }
    }
}

/// 由 DNS 覆写设置生成 dns 段
pub fn dns_override(d: &DnsOverride, ipv6: bool) -> Value {
    let list = |v: &Vec<String>| Value::Sequence(v.iter().filter(|s| !s.trim().is_empty()).map(|s| Value::from(s.trim())).collect());
    let mut m = Mapping::new();
    m.insert("enable".into(), true.into());
    m.insert("ipv6".into(), ipv6.into());
    m.insert("enhanced-mode".into(), d.enhanced_mode.clone().into());
    m.insert("fake-ip-range".into(), d.fake_ip_range.clone().into());
    if !d.fake_ip_range6.trim().is_empty() {
        m.insert("fake-ip-range6".into(), d.fake_ip_range6.trim().into());
    }
    m.insert("fake-ip-filter".into(), list(&d.fake_ip_filter));
    m.insert("default-nameserver".into(), list(&d.default_nameserver));
    m.insert("nameserver".into(), list(&d.nameserver));
    for (k, v) in [("fallback", &d.fallback), ("proxy-server-nameserver", &d.proxy_server_nameserver), ("direct-nameserver", &d.direct_nameserver)] {
        if v.iter().any(|s| !s.trim().is_empty()) {
            m.insert(k.into(), list(v));
        }
    }
    if !d.nameserver_policy.is_empty() {
        let mut p = Mapping::new();
        for (k, v) in &d.nameserver_policy {
            p.insert(k.as_str().into(), list(v));
        }
        m.insert("nameserver-policy".into(), Value::Mapping(p));
    }
    m.insert("respect-rules".into(), d.respect_rules.into());
    m.insert("use-hosts".into(), d.use_hosts.into());
    m.insert("use-system-hosts".into(), d.use_system_hosts.into());
    Value::Mapping(m)
}

/// 把订阅里的 Clash 类型名换成 mihomo `/proxies` 使用的类型名。
pub fn clash_type_to_api(t: &str) -> String {
    match t.to_ascii_lowercase().as_str() {
        "select" | "selector" => "Selector",
        "url-test" | "urltest" => "URLTest",
        "fallback" => "Fallback",
        "load-balance" | "loadbalance" => "LoadBalance",
        "relay" => "Relay",
        "ss" | "shadowsocks" => "Shadowsocks",
        "ssr" | "shadowsocksr" => "ShadowsocksR",
        "vmess" => "Vmess",
        "vless" => "Vless",
        "trojan" => "Trojan",
        "hysteria" | "hy" => "Hysteria",
        "hysteria2" | "hy2" => "Hysteria2",
        "tuic" => "Tuic",
        "wireguard" | "wg" => "WireGuard",
        "socks" | "socks5" => "Socks5",
        "http" | "https" => "Http",
        "anytls" => "AnyTLS",
        "ssh" => "Ssh",
        "snell" => "Snell",
        "mieru" => "Mieru",
        "direct" => "Direct",
        "reject" => "Reject",
        "reject-drop" | "rejectdrop" => "RejectDrop",
        "pass" => "Pass",
        "compatible" => "Compatible",
        "dns" => "Dns",
        _ => return t.to_string(),
    }
    .to_string()
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct ProxyView {
    pub name: String,
    #[serde(rename = "type")]
    pub kind: String,
    pub history: Vec<serde_json::Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub now: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub all: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hidden: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    #[serde(rename = "dialer-proxy", skip_serializing_if = "Option::is_none")]
    pub dialer_proxy: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub udp: Option<bool>,
}

fn yaml_str<'a>(m: &'a Mapping, key: &str) -> Option<&'a str> {
    m.get(key).and_then(|v| v.as_str())
}

fn yaml_strings(v: Option<&Value>) -> Vec<String> {
    v.and_then(|v| v.as_sequence()).map(|s| s.iter().filter_map(|x| x.as_str().map(str::to_string)).collect()).unwrap_or_default()
}

fn proxy_view_of(name: &str, kind: &str) -> ProxyView {
    ProxyView {
        name: name.to_string(),
        kind: kind.to_string(),
        history: vec![],
        now: None,
        all: None,
        hidden: None,
        icon: None,
        dialer_proxy: None,
        udp: None,
    }
}

/// 把代理集合里的节点并进配置，并写回引用了该集合的策略组。
pub fn attach_provider_nodes(cfg: &mut Mapping, named: &[(String, Vec<Value>)]) {
    if named.is_empty() {
        return;
    }
    let mut nodes = cfg.get("proxies").and_then(|v| v.as_sequence()).cloned().unwrap_or_default();
    let mut by_provider: std::collections::HashMap<String, Vec<String>> = std::collections::HashMap::new();
    for (provider, list) in named {
        let mut names = vec![];
        for node in list {
            if let Some(name) = node.as_mapping().and_then(|m| yaml_str(m, "name")) {
                names.push(name.to_string());
                nodes.push(node.clone());
            }
        }
        by_provider.insert(provider.clone(), names);
    }
    cfg.insert("proxies".into(), Value::Sequence(nodes));
    let Some(Value::Sequence(groups)) = cfg.get_mut("proxy-groups") else { return };
    for group in groups.iter_mut() {
        let Some(m) = group.as_mapping_mut() else { continue };
        let uses = yaml_strings(m.get("use"));
        if uses.is_empty() {
            continue;
        }
        let mut members = yaml_strings(m.get("proxies"));
        for provider in uses {
            for name in by_provider.get(&provider).into_iter().flatten() {
                if !members.iter().any(|existing| existing == name) {
                    members.push(name.clone());
                }
            }
        }
        m.insert("proxies".into(), Value::Sequence(members.into_iter().map(Value::String).collect()));
    }
}

fn yaml_port(v: &Value) -> Option<u16> {
    let n = v.as_u64().or_else(|| v.as_str().and_then(|s| s.parse().ok()))?;
    u16::try_from(n).ok().filter(|p| *p > 0)
}

/// 从订阅配置中取出某个节点的服务器和端口，供内核未启动时做直连测速。
pub fn node_endpoint(cfg: &Mapping, name: &str) -> Option<(String, u16)> {
    let list = cfg.get("proxies")?.as_sequence()?;
    for item in list {
        let m = item.as_mapping()?;
        if yaml_str(m, "name") != Some(name) {
            continue;
        }
        let server = yaml_str(m, "server")?.trim();
        let port = m.get("port").and_then(yaml_port)?;
        if server.is_empty() {
            return None;
        }
        return Some((server.to_string(), port));
    }
    None
}

/// 内核没启动时，用配置文件里的节点和策略组拼出与 `/proxies` 相同的结构，供界面直接展示。
pub fn proxy_view(cfg: &Mapping) -> std::collections::BTreeMap<String, ProxyView> {
    let mut out = std::collections::BTreeMap::new();
    out.insert("DIRECT".into(), proxy_view_of("DIRECT", "Direct"));
    out.insert("REJECT".into(), proxy_view_of("REJECT", "Reject"));

    let proxies = cfg.get("proxies").and_then(|v| v.as_sequence()).cloned().unwrap_or_default();
    for item in &proxies {
        let Some(m) = item.as_mapping() else { continue };
        let Some(name) = yaml_str(m, "name") else { continue };
        let mut view = proxy_view_of(name, &clash_type_to_api(yaml_str(m, "type").unwrap_or("Compatible")));
        view.udp = m.get("udp").and_then(|v| v.as_bool());
        view.dialer_proxy = yaml_str(m, "dialer-proxy").map(str::to_string);
        out.insert(name.to_string(), view);
    }

    let groups = cfg.get("proxy-groups").and_then(|v| v.as_sequence()).cloned().unwrap_or_default();
    let mut group_names = vec![];
    for item in &groups {
        let Some(m) = item.as_mapping() else { continue };
        let Some(name) = yaml_str(m, "name") else { continue };
        let mut members = yaml_strings(m.get("proxies"));
        if members.is_empty() {
            members.push("DIRECT".into());
        }
        for member in &members {
            out.entry(member.clone()).or_insert_with(|| proxy_view_of(member, "Compatible"));
        }
        let mut view = proxy_view_of(name, &clash_type_to_api(yaml_str(m, "type").unwrap_or("select")));
        view.now = members.first().cloned();
        view.all = Some(members);
        view.hidden = m.get("hidden").and_then(|v| v.as_bool()).filter(|h| *h);
        view.icon = yaml_str(m, "icon").map(str::to_string);
        group_names.push(name.to_string());
        out.insert(name.to_string(), view);
    }

    if group_names.is_empty() {
        let names: Vec<String> = proxies.iter().filter_map(|p| p.as_mapping().and_then(|m| yaml_str(m, "name").map(str::to_string))).collect();
        if !names.is_empty() {
            let mut view = proxy_view_of("节点", "Selector");
            view.now = names.first().cloned();
            view.all = Some(names);
            group_names.push("节点".into());
            out.insert("节点".into(), view);
        }
    }

    let mut global = proxy_view_of("GLOBAL", "Selector");
    global.now = group_names.first().cloned().or_else(|| Some("DIRECT".into()));
    global.all = Some(if group_names.is_empty() { vec!["DIRECT".into()] } else { group_names });
    out.insert("GLOBAL".into(), global);
    out
}

/// 校验用户规则的基本格式：类型,内容,策略[,参数]
pub fn validate_rule(rule: &str) -> Result<String, String> {
    let rule = rule.trim();
    let parts: Vec<&str> = rule.split(',').map(|s| s.trim()).collect();
    if parts.len() < 2 || parts.iter().any(|p| p.is_empty()) {
        return Err("规则格式应为：类型,内容,策略组（如 DOMAIN-SUFFIX,example.com,DIRECT）".into());
    }
    if parts[0].eq_ignore_ascii_case("MATCH") && parts.len() == 2 {
        return Ok(parts.join(","));
    }
    if parts.len() < 3 {
        return Err("缺少目标策略组".into());
    }
    Ok(parts.join(","))
}

#[cfg(test)]
mod tests {
    use super::*;

    const PROFILE: &str = "mixed-port: 7890\nexternal-controller: 0.0.0.0:9090\nsecret: leak\nproxy-groups:\n  - {name: Proxy, type: select, proxies: [DIRECT]}\nrules:\n  - DOMAIN-SUFFIX,google.com,Proxy\n  - 'DOMAIN,a.com,DIRECT'\n  - DOMAIN-SUFFIX,google.com,Proxy\n  - MATCH,Proxy\n";

    #[test]
    fn builds_with_sources() {
        let s = Settings { user_rules: vec!["DOMAIN,claude.ai,Proxy".into()], mixins: vec!["block-quic".into()], ..Default::default() };
        let out = build_runtime(Some((PROFILE, "测试")), &s).unwrap();
        let cfg = &out.config;
        assert!(cfg.get("external-controller").is_none());
        assert!(cfg.get("secret").is_none());
        assert_eq!(cfg.get("mixed-port").unwrap().as_u64(), Some(7899));
        let rules = rule_list(cfg);
        assert_eq!(rules[0], "DOMAIN,claude.ai,Proxy");
        assert!(rules[1].starts_with("AND,"));
        assert_eq!(rules.len(), 6);
        assert_eq!(out.rule_sources[0].origin, "user");
        assert_eq!(out.rule_sources[1].origin, "mixin");
        assert_eq!(out.rule_sources[2].line, Some(7));
        assert_eq!(out.rule_sources[3].line, Some(8));
        assert_eq!(out.rule_sources[4].line, Some(9));
        assert_eq!(out.rule_sources[5].line, Some(10));
    }

    #[test]
    fn tun_forces_dns() {
        let s = Settings { tun_enabled: true, ..Default::default() };
        let out = build_runtime(Some((PROFILE, "测试")), &s).unwrap();
        assert_eq!(out.config.get("dns").unwrap().get("enable").unwrap().as_bool(), Some(true));
        assert_eq!(out.config.get("tun").unwrap().get("enable").unwrap().as_bool(), Some(true));
    }

    #[test]
    fn runtime_drops_extra_listeners_after_all_extensions() {
        let profile = format!("{PROFILE}\nlisteners:\n  - {{name: extra, type: mixed, listen: 0.0.0.0, port: 29992}}\ntunnels:\n  - tcp/0.0.0.0:29993/1.1.1.1:53\n");
        let ext = Extends { profile_script: "function main(c) { c.listeners = [{ name: 'script', type: 'mixed', listen: '::', port: 29994 }]; return c }", ..Default::default() };
        for allow_lan in [false, true] {
            let settings = Settings { allow_lan, ..Default::default() };
            let out = build_runtime_ext(Some((&profile, "远程订阅")), ext, &settings).unwrap();
            assert!(out.config.get("listeners").is_none());
            assert!(out.config.get("tunnels").is_none());
            assert_eq!(out.config.get("allow-lan").and_then(Value::as_bool), Some(allow_lan));
            assert_eq!(out.config.get("bind-address").and_then(Value::as_str), Some(if allow_lan { "*" } else { "127.0.0.1" }));
            assert_eq!(out.notices.iter().filter(|n| n.scope == "监听配置").count(), 2);
        }
    }

    #[test]
    fn private_runtime_restricts_dns_listener_including_generated_tun_dns() {
        for listen in ["0.0.0.0:1053", "[::]:1053", ":1053", "localhost:1053"] {
            let profile = format!("{PROFILE}\ndns:\n  enable: true\n  listen: '{listen}'\n");
            let out = build_runtime(Some((&profile, "订阅")), &Settings::default()).unwrap();
            assert_eq!(out.config["dns"]["listen"].as_str(), Some("127.0.0.1:1053"));
        }
        let out = build_runtime(None, &Settings { tun_enabled: true, ..Default::default() }).unwrap();
        assert_eq!(out.config["dns"]["listen"].as_str(), Some("127.0.0.1:1053"));
        let profile = format!("{PROFILE}\ndns: {{listen: '[::1]:1053'}}\n");
        let out = build_runtime(Some((&profile, "订阅")), &Settings::default()).unwrap();
        assert_eq!(out.config["dns"]["listen"].as_str(), Some("[::1]:1053"));
        let profile = format!("{PROFILE}\ndns: {{listen: '0.0.0.0:1053'}}\n");
        let out = build_runtime(Some((&profile, "订阅")), &Settings { allow_lan: true, ..Default::default() }).unwrap();
        assert_eq!(out.config["dns"]["listen"].as_str(), Some("0.0.0.0:1053"));
    }

    #[test]
    fn proxy_view_lists_nodes_without_core() {
        let yaml = r#"
proxies:
  - {name: 香港 01, type: ss, server: a.example, port: 1, udp: true, dialer-proxy: DIRECT}
  - {name: 日本 01, type: vmess, server: b.example, port: 2}
proxy-groups:
  - {name: 🚀 节点选择, type: select, proxies: [香港 01, 日本 01, DIRECT], icon: https://example/a.png}
  - {name: ♻️ 自动选择, type: url-test, proxies: [香港 01, 日本 01], hidden: true}
"#;
        let Value::Mapping(cfg) = serde_yaml::from_str(yaml).unwrap() else { panic!("yaml") };
        let view = proxy_view(&cfg);
        assert_eq!(view["香港 01"].kind, "Shadowsocks");
        assert_eq!(view["香港 01"].udp, Some(true));
        assert_eq!(view["香港 01"].dialer_proxy.as_deref(), Some("DIRECT"));
        assert_eq!(view["日本 01"].kind, "Vmess");
        assert_eq!(view["🚀 节点选择"].kind, "Selector");
        assert_eq!(view["🚀 节点选择"].now.as_deref(), Some("香港 01"));
        assert_eq!(view["🚀 节点选择"].all.as_ref().map(|a| a.len()), Some(3));
        assert_eq!(view["🚀 节点选择"].icon.as_deref(), Some("https://example/a.png"));
        assert_eq!(view["♻️ 自动选择"].kind, "URLTest");
        assert_eq!(view["♻️ 自动选择"].hidden, Some(true));
        assert_eq!(view["DIRECT"].kind, "Direct");
        assert_eq!(view["GLOBAL"].all.as_ref().unwrap(), &vec!["🚀 节点选择".to_string(), "♻️ 自动选择".to_string()]);
    }

    #[test]
    fn node_endpoint_reads_server_port() {
        let yaml = "proxies:\n  - {name: 香港 01, type: ss, server: hk.example, port: 443}\n  - {name: 坏的, type: ss, server: x, port: 0}\n";
        let Value::Mapping(cfg) = serde_yaml::from_str(yaml).unwrap() else { panic!("yaml") };
        assert_eq!(node_endpoint(&cfg, "香港 01"), Some(("hk.example".into(), 443)));
        assert_eq!(node_endpoint(&cfg, "坏的"), None);
        assert_eq!(node_endpoint(&cfg, "不存在"), None);
    }

    #[test]
    fn provider_nodes_join_the_group() {
        let yaml = "proxy-groups:\n  - {name: Proxy, type: select, use: [airport], proxies: [DIRECT]}\n";
        let mut cfg = match serde_yaml::from_str::<Value>(yaml).unwrap() {
            Value::Mapping(m) => m,
            _ => panic!("yaml"),
        };
        let node = serde_yaml::from_str::<Value>("{name: 香港 01, type: ss}").unwrap();
        attach_provider_nodes(&mut cfg, &[("airport".into(), vec![node])]);
        let view = proxy_view(&cfg);
        assert_eq!(view["香港 01"].kind, "Shadowsocks");
        assert!(view["Proxy"].all.as_ref().unwrap().iter().any(|n| n == "香港 01"));
    }

    #[test]
    fn empty_profile_is_direct() {
        let out = build_runtime(None, &Settings::default()).unwrap();
        assert_eq!(rule_list(&out.config).last().unwrap(), "MATCH,DIRECT");
    }

    #[test]
    fn extends_and_sources() {
        let mut s = Settings { mixins: vec![], socks_port: 7891, tcp_concurrent: false, ..Default::default() };
        s.tun.mtu = 1400;
        s.tun.device = "aura0".into();
        s.dns.enabled = true;
        let ext = Extends {
            global_merge: "append-rules: ['DOMAIN,global.com,DIRECT']\nsocks-port: 1\n",
            global_script: "",
            profile_merge: "prepend-rules: ['DOMAIN,profile.com,DIRECT']\n",
            profile_script: "function main(c, n) { c.rules.splice(1, 0, 'DOMAIN,script.com,DIRECT'); return c }",
        };
        let out = build_runtime_ext(Some((PROFILE, "测试")), ext, &s).unwrap();
        let rules = rule_list(&out.config);
        assert_eq!(rules[0], "DOMAIN,profile.com,DIRECT");
        assert_eq!(rules[1], "DOMAIN,script.com,DIRECT");
        assert_eq!(rules.last().unwrap(), "DOMAIN,global.com,DIRECT");
        let origins: Vec<(&str, &str)> = out.rule_sources.iter().map(|r| (r.origin.as_str(), r.label.as_str())).collect();
        assert_eq!(origins[0], ("extend", "订阅扩展配置"));
        assert_eq!(origins[1], ("script", "扩展脚本"));
        assert_eq!(origins[2].0, "profile");
        assert_eq!(out.rule_sources[2].line, Some(7));
        assert_eq!(origins.last().unwrap(), &("extend", "全局扩展配置"));
        assert_eq!(out.config["socks-port"].as_u64(), Some(7891), "端口以应用设置为准");
        assert_eq!(out.config["tcp-concurrent"].as_bool(), Some(false));
        assert_eq!(out.config["tun"]["mtu"].as_u64(), Some(1400));
        assert_eq!(out.config["tun"]["device"].as_str(), Some("aura0"));
        assert_eq!(out.config["dns"]["nameserver"][0].as_str(), Some("https://dns.alidns.com/dns-query"));
        assert!(out.notices.iter().any(|n| n.message.contains("socks-port")));
    }

    #[test]
    fn extension_errors_surface() {
        let ext = Extends { profile_script: "function main(c) { return c.nope.x }", ..Default::default() };
        let e = build_runtime_ext(Some((PROFILE, "测试")), ext, &Settings::default()).err().unwrap();
        assert!(e.contains("订阅扩展脚本"), "{e}");
    }

    #[test]
    fn rule_validation() {
        assert_eq!(validate_rule(" DOMAIN , a.com , DIRECT ").unwrap(), "DOMAIN,a.com,DIRECT");
        assert!(validate_rule("DOMAIN,a.com").is_err());
        assert!(validate_rule("MATCH,DIRECT").is_ok());
    }
}
