//! 节点准入：只接受能固定到一个公网 IPv4:端口、启用证书校验的单跳 TCP 节点。
//!
//! 字段按协议列白名单。会改变拨号路径或削弱校验的字段直接拒绝；不认识的字段也拒绝，不悄悄丢掉，
//! 否则可能把“要走 ECH”“要校验指定证书”的节点变成普通节点。

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::net::{Ipv4Addr, SocketAddrV4};

pub const MAX_NODES: usize = 8;
const MAX_TEXT: usize = 512;

/// 测试用的放宽项，正式服务一律用默认值
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Limits {
    /// 允许 127.0.0.1 上的节点（客户端隔离实测用）
    pub allow_loopback: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Reject {
    pub code: RejectCode,
    pub field: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RejectCode {
    /// 协议不在首版范围
    Protocol,
    /// 传输方式不是 TCP 系
    Transport,
    Address,
    Port,
    /// 关掉了证书校验，或者该有 TLS 却没有
    Tls,
    /// 缺少用于校验的主机名
    ServerName,
    Credential,
    Cipher,
    /// 改变拨号路径的字段（链式、指定网卡、跳端口、插件等）
    Dialing,
    UnknownField,
    Format,
    Count,
}

impl std::fmt::Display for Reject {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let field = if self.field.is_empty() { String::new() } else { format!("（{}）", self.field) };
        let text = match self.code {
            RejectCode::Protocol => "只支持 VLESS、Trojan、VMess、Shadowsocks 节点",
            RejectCode::Transport => "只支持 TCP、WebSocket、gRPC 传输",
            RejectCode::Address => "拨号地址必须是公网 IPv4",
            RejectCode::Port => "端口无效",
            RejectCode::Tls => "必须启用 TLS 并校验证书",
            RejectCode::ServerName => "缺少用于校验证书的主机名",
            RejectCode::Credential => "凭据格式无效",
            RejectCode::Cipher => "加密方式不支持",
            RejectCode::Dialing => "不支持链式、指定网卡、跳端口和插件节点",
            RejectCode::UnknownField => "有不支持的字段",
            RejectCode::Format => "节点格式无效",
            RejectCode::Count => "要选 1～8 个节点",
        };
        write!(f, "{text}{field}")
    }
}

fn reject<T>(code: RejectCode, field: &str) -> Result<T, Reject> {
    Err(Reject { code, field: field.into() })
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Endpoint {
    pub ip: Ipv4Addr,
    pub port: u16,
}

/// 校验过的节点。`config` 是写进内核配置的内容，只含白名单字段
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Node {
    pub endpoint: Endpoint,
    pub config: Map<String, Value>,
}

/// 公网单播 IPv4：排除私有、保留、文档、组播、fake-ip 和运营商级 NAT 段
pub fn public_ipv4(ip: Ipv4Addr) -> bool {
    let [a, b, c, _] = ip.octets();
    !(a == 0
        || a == 10
        || a == 127
        || a >= 224
        || (a == 100 && (64..=127).contains(&b))
        || (a == 169 && b == 254)
        || (a == 172 && (16..=31).contains(&b))
        || (a == 192 && b == 168)
        || (a == 192 && b == 0 && (c == 0 || c == 2))
        || (a == 192 && b == 88 && c == 99)
        || (a == 198 && (18..=19).contains(&b))
        || (a == 198 && b == 51 && c == 100)
        || (a == 203 && b == 0 && c == 113))
}

pub fn valid_hostname(v: &str) -> bool {
    v.len() <= 253
        && v.contains('.')
        && v.parse::<Ipv4Addr>().is_err()
        && v.split('.').all(|l| {
            !l.is_empty() && l.len() <= 63 && !l.starts_with('-') && !l.ends_with('-') && l.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
        })
}

fn valid_uuid(v: &str) -> bool {
    let parts: Vec<&str> = v.split('-').collect();
    parts.iter().map(|p| p.len()).eq([8, 4, 4, 4, 12]) && parts.iter().all(|p| p.bytes().all(|b| b.is_ascii_hexdigit()))
}

/// 直接拒绝的字段：改变拨号路径、客户端证书、插件
const DIALING: &[&str] = &[
    "dialer-proxy", "interface-name", "routing-mark", "plugin", "plugin-opts", "ports", "hop-interval", "ech-opts", "certificate", "private-key", "ca", "ca-str",
    "obfs", "obfs-opts", "udp-relay-mode", "congestion-controller",
];
/// 只影响本机收发方式的字段，丢掉不影响安全和连通
const IGNORED: &[&str] = &["name", "tfo", "mptcp", "ip-version", "fast-open", "dialer-ip-version"];
const TLS_COMMON: &[&str] = &["client-fingerprint", "fingerprint", "alpn", "skip-cert-verify", "network", "ws-opts", "grpc-opts", "udp"];
const VLESS: &[&str] = &["uuid", "tls", "servername", "flow", "reality-opts", "encryption", "packet-encoding"];
const VMESS: &[&str] = &["uuid", "alterId", "cipher", "tls", "servername", "packet-encoding", "global-padding", "authenticated-length"];
const TROJAN: &[&str] = &["password", "sni", "reality-opts"];
const SS: &[&str] = &["cipher", "password", "udp", "udp-over-tcp", "udp-over-tcp-version"];
const SS_CIPHERS: &[&str] = &[
    "aes-128-gcm", "aes-192-gcm", "aes-256-gcm", "chacha20-ietf-poly1305", "xchacha20-ietf-poly1305",
    "2022-blake3-aes-128-gcm", "2022-blake3-aes-256-gcm", "2022-blake3-chacha20-poly1305",
];
const VMESS_CIPHERS: &[&str] = &["auto", "aes-128-gcm", "chacha20-poly1305"];

fn text<'a>(node: &'a Map<String, Value>, key: &str) -> Result<&'a str, Reject> {
    match node.get(key) {
        None | Some(Value::Null) => Ok(""),
        Some(Value::String(s)) if s.len() <= MAX_TEXT && !s.chars().any(|c| c.is_control()) => Ok(s),
        _ => reject(RejectCode::Format, key),
    }
}

fn flag(node: &Map<String, Value>, key: &str) -> Result<Option<bool>, Reject> {
    match node.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Bool(b)) => Ok(Some(*b)),
        _ => reject(RejectCode::Format, key),
    }
}

fn check_transport(node: &Map<String, Value>, out: &mut Map<String, Value>) -> Result<(), Reject> {
    let network = text(node, "network")?;
    let network = if network.is_empty() { "tcp" } else { network };
    match network {
        "tcp" => {}
        "ws" => {
            if let Some(opts) = node.get("ws-opts") {
                let Some(opts) = opts.as_object() else { return reject(RejectCode::Format, "ws-opts") };
                for (key, value) in opts {
                    let ok = match key.as_str() {
                        "path" | "early-data-header-name" => value.as_str().is_some_and(|s| s.len() <= MAX_TEXT),
                        "max-early-data" => value.as_u64().is_some_and(|n| n <= 65_535),
                        "headers" => value.as_object().is_some_and(|h| h.len() <= 8 && h.iter().all(|(k, v)| k.len() <= 64 && v.as_str().is_some_and(|s| s.len() <= MAX_TEXT))),
                        _ => return reject(RejectCode::UnknownField, &format!("ws-opts.{key}")),
                    };
                    if !ok {
                        return reject(RejectCode::Format, &format!("ws-opts.{key}"));
                    }
                }
                out.insert("ws-opts".into(), Value::Object(opts.clone()));
            }
        }
        "grpc" => {
            if let Some(opts) = node.get("grpc-opts") {
                let Some(opts) = opts.as_object() else { return reject(RejectCode::Format, "grpc-opts") };
                for (key, value) in opts {
                    if key != "grpc-service-name" {
                        return reject(RejectCode::UnknownField, &format!("grpc-opts.{key}"));
                    }
                    if !value.as_str().is_some_and(|s| s.len() <= MAX_TEXT) {
                        return reject(RejectCode::Format, &format!("grpc-opts.{key}"));
                    }
                }
                out.insert("grpc-opts".into(), Value::Object(opts.clone()));
            }
        }
        _ => return reject(RejectCode::Transport, network),
    }
    out.insert("network".into(), network.into());
    Ok(())
}

/// TLS 相关字段：不许关校验，主机名必须能用来校验证书
fn check_tls(node: &Map<String, Value>, sni_key: &str, out: &mut Map<String, Value>) -> Result<(), Reject> {
    if flag(node, "skip-cert-verify")?.unwrap_or(false) {
        return reject(RejectCode::Tls, "skip-cert-verify");
    }
    let sni = text(node, sni_key)?;
    if !valid_hostname(sni) {
        return reject(RejectCode::ServerName, sni_key);
    }
    out.insert(sni_key.into(), sni.into());
    out.insert("skip-cert-verify".into(), false.into());
    for key in ["client-fingerprint", "fingerprint"] {
        let v = text(node, key)?;
        if !v.is_empty() {
            out.insert(key.into(), v.into());
        }
    }
    if let Some(alpn) = node.get("alpn").filter(|v| !v.is_null()) {
        let ok = alpn.as_array().is_some_and(|a| a.len() <= 4 && a.iter().all(|v| v.as_str().is_some_and(|s| s.len() <= 32)));
        if !ok {
            return reject(RejectCode::Format, "alpn");
        }
        out.insert("alpn".into(), alpn.clone());
    }
    if let Some(reality) = node.get("reality-opts").filter(|v| !v.is_null()) {
        let Some(reality) = reality.as_object() else { return reject(RejectCode::Format, "reality-opts") };
        if reality.get("public-key").and_then(Value::as_str).unwrap_or("").is_empty() {
            return reject(RejectCode::Tls, "reality-opts.public-key");
        }
        for (key, value) in reality {
            let ok = match key.as_str() {
                "public-key" | "short-id" => value.as_str().is_some_and(|s| s.len() <= 128),
                "support-x25519mlkem768" => value.is_boolean(),
                _ => return reject(RejectCode::UnknownField, &format!("reality-opts.{key}")),
            };
            if !ok {
                return reject(RejectCode::Format, &format!("reality-opts.{key}"));
            }
        }
        out.insert("reality-opts".into(), Value::Object(reality.clone()));
    }
    Ok(())
}

/// 校验一个节点。`index` 从 1 开始，节点在内核里叫 `guard-<index>`，不带用户起的名字。
pub fn validate(raw: &Value, index: usize, limits: Limits) -> Result<Node, Reject> {
    let Some(node) = raw.as_object() else { return reject(RejectCode::Format, "") };
    let kind = text(node, "type")?;
    let allowed: Vec<&str> = match kind {
        "vless" => [VLESS, TLS_COMMON].concat(),
        "vmess" => [VMESS, TLS_COMMON].concat(),
        "trojan" => [TROJAN, TLS_COMMON].concat(),
        "ss" => SS.to_vec(),
        _ => return reject(RejectCode::Protocol, kind),
    };
    for (key, value) in node {
        if matches!(key.as_str(), "type" | "server" | "port") || allowed.contains(&key.as_str()) || IGNORED.contains(&key.as_str()) || value.is_null() {
            continue;
        }
        // 关着的多路复用没有影响
        if key == "smux" && value.get("enabled").and_then(Value::as_bool) != Some(true) {
            continue;
        }
        if key == "smux" || DIALING.contains(&key.as_str()) {
            return reject(RejectCode::Dialing, key);
        }
        return reject(RejectCode::UnknownField, key);
    }
    let ip: Ipv4Addr = match text(node, "server")?.parse() {
        Ok(ip) => ip,
        Err(_) => return reject(RejectCode::Address, "server"),
    };
    if !(public_ipv4(ip) || (limits.allow_loopback && ip.is_loopback())) {
        return reject(RejectCode::Address, "server");
    }
    let port = match node.get("port") {
        Some(Value::Number(n)) => n.as_u64(),
        Some(Value::String(s)) => s.parse().ok(),
        _ => None,
    };
    let port = match port.and_then(|p| u16::try_from(p).ok()).filter(|p| *p > 0) {
        Some(p) => p,
        None => return reject(RejectCode::Port, "port"),
    };

    let mut out = Map::new();
    out.insert("name".into(), format!("guard-{index}").into());
    out.insert("type".into(), kind.into());
    out.insert("server".into(), ip.to_string().into());
    out.insert("port".into(), port.into());
    match kind {
        "vless" => {
            if flag(node, "tls")? != Some(true) {
                return reject(RejectCode::Tls, "tls");
            }
            if !valid_uuid(text(node, "uuid")?) {
                return reject(RejectCode::Credential, "uuid");
            }
            out.insert("tls".into(), true.into());
            out.insert("uuid".into(), text(node, "uuid")?.into());
            for key in ["flow", "encryption", "packet-encoding"] {
                let v = text(node, key)?;
                if !v.is_empty() {
                    out.insert(key.into(), v.into());
                }
            }
            check_tls(node, "servername", &mut out)?;
            check_transport(node, &mut out)?;
        }
        "vmess" => {
            if !valid_uuid(text(node, "uuid")?) {
                return reject(RejectCode::Credential, "uuid");
            }
            // 旧的 MD5 认证不支持，只用 AEAD
            if node.get("alterId").is_some_and(|v| !v.is_null() && v.as_u64() != Some(0)) {
                return reject(RejectCode::Cipher, "alterId");
            }
            let cipher = text(node, "cipher")?;
            let cipher = if cipher.is_empty() { "auto" } else { cipher };
            if !VMESS_CIPHERS.contains(&cipher) {
                return reject(RejectCode::Cipher, "cipher");
            }
            out.insert("uuid".into(), text(node, "uuid")?.into());
            out.insert("alterId".into(), 0.into());
            out.insert("cipher".into(), cipher.into());
            for key in ["global-padding", "authenticated-length"] {
                if let Some(v) = flag(node, key)? {
                    out.insert(key.into(), v.into());
                }
            }
            let packet = text(node, "packet-encoding")?;
            if !packet.is_empty() {
                out.insert("packet-encoding".into(), packet.into());
            }
            if flag(node, "tls")?.unwrap_or(false) {
                out.insert("tls".into(), true.into());
                check_tls(node, "servername", &mut out)?;
            } else if flag(node, "skip-cert-verify")?.unwrap_or(false) {
                return reject(RejectCode::Tls, "skip-cert-verify");
            }
            check_transport(node, &mut out)?;
        }
        "trojan" => {
            let password = text(node, "password")?;
            if password.is_empty() {
                return reject(RejectCode::Credential, "password");
            }
            out.insert("password".into(), password.into());
            check_tls(node, "sni", &mut out)?;
            check_transport(node, &mut out)?;
        }
        _ => {
            let (cipher, password) = (text(node, "cipher")?, text(node, "password")?);
            if !SS_CIPHERS.contains(&cipher) {
                return reject(RejectCode::Cipher, "cipher");
            }
            if password.is_empty() {
                return reject(RejectCode::Credential, "password");
            }
            out.insert("cipher".into(), cipher.into());
            out.insert("password".into(), password.into());
            let over_tcp = flag(node, "udp-over-tcp")?.unwrap_or(false);
            if over_tcp {
                out.insert("udp-over-tcp".into(), true.into());
                if let Some(v) = node.get("udp-over-tcp-version").filter(|v| !v.is_null()) {
                    if !matches!(v.as_u64(), Some(1 | 2)) {
                        return reject(RejectCode::Format, "udp-over-tcp-version");
                    }
                    out.insert("udp-over-tcp-version".into(), v.clone());
                }
            }
            // 规则只放行到节点的 TCP，原生 UDP 转发到不了
            out.insert("udp".into(), over_tcp.into());
        }
    }
    if kind != "ss" {
        if let Some(udp) = flag(node, "udp")? {
            out.insert("udp".into(), udp.into());
        }
    }
    Ok(Node { endpoint: Endpoint { ip, port }, config: out })
}

pub fn validate_all(raw: &[Value], limits: Limits) -> Result<Vec<Node>, (usize, Reject)> {
    if raw.is_empty() || raw.len() > MAX_NODES {
        return Err((0, Reject { code: RejectCode::Count, field: String::new() }));
    }
    raw.iter().enumerate().map(|(i, n)| validate(n, i + 1, limits).map_err(|e| (i + 1, e))).collect()
}

/// 把订阅里的节点固定到核验过的地址。原来靠域名推出来的主机名要补上，否则换成 IP 后内核会拿 IP 当主机名。
pub fn pin(raw: &Value, endpoint: SocketAddrV4) -> Result<Value, Reject> {
    let Some(node) = raw.as_object() else { return reject(RejectCode::Format, "") };
    let mut node = node.clone();
    let kind = node.get("type").and_then(Value::as_str).unwrap_or("").to_string();
    let server = node.get("server").and_then(Value::as_str).unwrap_or("").to_string();
    let websocket = node.get("network").and_then(Value::as_str) == Some("ws");
    let header = node
        .get("ws-opts")
        .and_then(|o| o.get("headers"))
        .and_then(Value::as_object)
        .and_then(|h| h.iter().find(|(k, _)| k.eq_ignore_ascii_case("host")))
        .and_then(|(_, v)| v.as_str())
        .unwrap_or("")
        .to_string();
    let key = if kind == "trojan" { "sni" } else { "servername" };
    let tls = match kind.as_str() {
        "vless" | "trojan" => true,
        "vmess" => node.get("tls").and_then(Value::as_bool).unwrap_or(false),
        _ => false,
    };
    if tls && node.get(key).and_then(Value::as_str).unwrap_or("").is_empty() {
        // 和内核一样：VLESS、VMess 的 WebSocket 先用 Host 头，再用服务器域名
        let name = if websocket && kind != "trojan" && !header.is_empty() { &header } else { &server };
        if valid_hostname(name) {
            node.insert(key.into(), name.clone().into());
        }
    }
    // Trojan 的 WebSocket 用 sni 当 Host，不用补
    if websocket && matches!(kind.as_str(), "vless" | "vmess") && header.is_empty() && valid_hostname(&server) {
        let opts = node.entry("ws-opts").or_insert_with(|| Value::Object(Map::new()));
        if opts.is_null() {
            *opts = Value::Object(Map::new());
        }
        let Some(opts) = opts.as_object_mut() else { return reject(RejectCode::Format, "ws-opts") };
        let headers = opts.entry("headers").or_insert_with(|| Value::Object(Map::new()));
        if headers.is_null() {
            *headers = Value::Object(Map::new());
        }
        let Some(headers) = headers.as_object_mut() else { return reject(RejectCode::Format, "ws-opts.headers") };
        headers.insert("Host".into(), server.into());
    }
    node.insert("server".into(), endpoint.ip().to_string().into());
    node.insert("port".into(), endpoint.port().into());
    Ok(Value::Object(node))
}

/// 不看拨号地址，只看这个节点的协议和参数能不能用于隔离。界面用它列候选节点。
pub fn supported(raw: &Value) -> Result<(), Reject> {
    let port = raw.get("port").and_then(Value::as_u64).and_then(|p| u16::try_from(p).ok()).unwrap_or(443);
    validate(&pin(raw, SocketAddrV4::new(Ipv4Addr::new(8, 8, 8, 8), port))?, 1, Limits::default()).map(|_| ())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn vless() -> Value {
        json!({ "name": "香港 01", "type": "vless", "server": "8.8.4.4", "port": 443, "uuid": "01234567-89ab-cdef-0123-456789abcdef", "tls": true, "servername": "hk.example.com", "udp": true, "flow": "xtls-rprx-vision", "client-fingerprint": "chrome", "reality-opts": { "public-key": "k", "short-id": "1" }, "tfo": true })
    }
    fn with(mut v: Value, key: &str, value: Value) -> Value {
        v[key] = value;
        v
    }
    fn code(v: &Value) -> RejectCode {
        validate(v, 1, Limits::default()).unwrap_err().code
    }

    #[test]
    fn keeps_only_whitelisted_fields_and_renames() {
        let n = validate(&vless(), 3, Limits::default()).unwrap();
        assert_eq!(n.endpoint, Endpoint { ip: Ipv4Addr::new(8, 8, 4, 4), port: 443 });
        assert_eq!(n.config["name"], "guard-3", "内核里不带用户起的名字");
        assert_eq!((n.config["skip-cert-verify"].clone(), n.config["network"].clone()), (json!(false), json!("tcp")));
        assert!(!n.config.contains_key("tfo"));
    }

    #[test]
    fn address_must_be_public_ipv4() {
        for ip in ["10.0.0.1", "127.0.0.1", "192.168.1.1", "172.20.0.1", "169.254.1.1", "100.64.0.1", "198.18.0.1", "192.0.2.1", "203.0.113.9", "224.0.0.1", "255.255.255.255", "0.0.0.0", "hk.example.com", "2001:4860::8888", "8.8.8.8\n", "8.8.8.8 ", "08.8.8.8", ""] {
            assert_eq!(code(&with(vless(), "server", json!(ip))), if ip.ends_with('\n') { RejectCode::Format } else { RejectCode::Address }, "{ip:?}");
        }
        assert!(validate(&with(vless(), "server", json!("127.0.0.1")), 1, Limits { allow_loopback: true }).is_ok());
        for port in [json!(0), json!(65536), json!(-1), json!("x"), Value::Null] {
            assert_eq!(code(&with(vless(), "port", port)), RejectCode::Port);
        }
        assert!(validate(&with(vless(), "port", json!("8443")), 1, Limits::default()).is_ok(), "订阅里端口常写成字符串");
    }

    #[test]
    fn tls_and_names_are_required() {
        assert_eq!(code(&with(vless(), "tls", json!(false))), RejectCode::Tls);
        assert_eq!(code(&with(vless(), "skip-cert-verify", json!(true))), RejectCode::Tls);
        for name in ["", "8.8.4.4", "localhost", "a..b", "-a.com", "a b.com"] {
            assert_eq!(code(&with(vless(), "servername", json!(name))), RejectCode::ServerName, "{name}");
        }
        assert_eq!(code(&with(vless(), "uuid", json!("x"))), RejectCode::Credential);
        assert_eq!(code(&with(vless(), "reality-opts", json!({ "short-id": "1" }))), RejectCode::Tls);
    }

    #[test]
    fn fields_that_change_dialing_or_are_unknown_are_rejected() {
        for key in ["dialer-proxy", "interface-name", "routing-mark", "ech-opts", "certificate", "private-key", "ports", "plugin"] {
            assert_eq!(code(&with(vless(), key, json!("x"))), RejectCode::Dialing, "{key}");
        }
        assert_eq!(code(&with(vless(), "smux", json!({ "enabled": true }))), RejectCode::Dialing);
        assert!(validate(&with(vless(), "smux", json!({ "enabled": false })), 1, Limits::default()).is_ok());
        assert_eq!(code(&with(vless(), "new-option", json!(1))), RejectCode::UnknownField);
        assert!(validate(&with(vless(), "ech-opts", Value::Null), 1, Limits::default()).is_ok(), "空字段等于没写");
        for kind in ["hysteria2", "tuic", "wireguard", "socks5", "http", "ssr", "", "direct"] {
            assert_eq!(code(&with(vless(), "type", json!(kind))), RejectCode::Protocol, "{kind}");
        }
        assert_eq!(code(&with(vless(), "network", json!("kcp"))), RejectCode::Transport);
        assert!(validate(&with(with(vless(), "network", json!("ws")), "ws-opts", json!({ "path": "/a", "headers": { "Host": "a.com" } })), 1, Limits::default()).is_ok());
        assert_eq!(code(&with(with(vless(), "network", json!("ws")), "ws-opts", json!({ "v2ray-http-upgrade": true }))), RejectCode::UnknownField);
    }

    #[test]
    fn other_protocols() {
        let ss = json!({ "type": "ss", "server": "1.1.1.1", "port": 8388, "cipher": "aes-256-gcm", "password": "p", "udp": true });
        assert_eq!(validate(&ss, 1, Limits::default()).unwrap().config["udp"], json!(false), "规则只放行 TCP");
        assert_eq!(validate(&with(ss.clone(), "udp-over-tcp", json!(true)), 1, Limits::default()).unwrap().config["udp"], json!(true));
        for cipher in ["rc4-md5", "aes-256-cfb", "none", ""] {
            assert_eq!(code(&with(ss.clone(), "cipher", json!(cipher))), RejectCode::Cipher, "{cipher}");
        }
        assert_eq!(code(&with(ss, "plugin", json!("obfs"))), RejectCode::Dialing);
        let trojan = json!({ "type": "trojan", "server": "1.1.1.1", "port": 443, "password": "p", "sni": "a.example.com" });
        assert!(validate(&trojan, 1, Limits::default()).is_ok());
        assert_eq!(code(&with(trojan, "sni", json!(""))), RejectCode::ServerName);
        let vmess = json!({ "type": "vmess", "server": "1.1.1.1", "port": 443, "uuid": "01234567-89ab-cdef-0123-456789abcdef", "alterId": 0, "cipher": "auto" });
        assert!(validate(&vmess, 1, Limits::default()).is_ok());
        assert_eq!(code(&with(vmess.clone(), "alterId", json!(64))), RejectCode::Cipher);
        assert_eq!(code(&with(vmess.clone(), "cipher", json!("none"))), RejectCode::Cipher);
        assert_eq!(code(&with(vmess, "tls", json!(true))), RejectCode::ServerName, "开了 TLS 就要能校验证书");
    }

    #[test]
    fn pinning_keeps_the_hostname_for_verification() {
        let raw = json!({ "type": "trojan", "server": "hk.example.com", "port": 443, "password": "p" });
        assert!(supported(&raw).is_ok());
        let pinned = pin(&raw, "8.8.8.8:8443".parse().unwrap()).unwrap();
        assert_eq!((pinned["server"].clone(), pinned["port"].clone(), pinned["sni"].clone()), (json!("8.8.8.8"), json!(8443), json!("hk.example.com")));
        // 已经写了主机名的不改
        let named = json!({ "type": "trojan", "server": "hk.example.com", "port": 443, "password": "p", "sni": "cdn.example.com" });
        assert_eq!(pin(&named, "8.8.8.8:443".parse().unwrap()).unwrap()["sni"], json!("cdn.example.com"));
        // WebSocket 的 Host 也是靠域名推出来的，换成 IP 以后要补上；补的内容和内核原来用的一样
        let ws = json!({ "type": "vless", "server": "hk.example.com", "port": 443, "uuid": "01234567-89ab-cdef-0123-456789abcdef", "tls": true, "network": "ws", "ws-opts": { "path": "/a" } });
        let pinned = pin(&ws, "8.8.8.8:443".parse().unwrap()).unwrap();
        assert_eq!((&pinned["servername"], &pinned["ws-opts"]), (&json!("hk.example.com"), &json!({ "path": "/a", "headers": { "Host": "hk.example.com" } })));
        assert!(validate(&pinned, 1, Limits::default()).is_ok());
        let front = with(ws, "ws-opts", json!({ "headers": { "host": "front.example.com" } }));
        let pinned = pin(&front, "8.8.8.8:443".parse().unwrap()).unwrap();
        assert_eq!((&pinned["servername"], &pinned["ws-opts"]), (&json!("front.example.com"), &json!({ "headers": { "host": "front.example.com" } })));
        let trojan_ws = with(raw.clone(), "network", json!("ws"));
        let pinned = pin(&trojan_ws, "8.8.8.8:443".parse().unwrap()).unwrap();
        assert_eq!((&pinned["sni"], pinned.get("ws-opts")), (&json!("hk.example.com"), None));
        // 地址就是 IP、又没写主机名的，没法校验证书
        assert!(supported(&json!({ "type": "trojan", "server": "1.1.1.1", "port": 443, "password": "p" })).is_err());
    }

    #[test]
    fn count_is_limited_and_errors_never_contain_secrets() {
        assert_eq!(validate_all(&[], Limits::default()).unwrap_err().1.code, RejectCode::Count);
        assert_eq!(validate_all(&vec![vless(); 9], Limits::default()).unwrap_err().1.code, RejectCode::Count);
        assert_eq!(validate_all(&vec![vless(); 8], Limits::default()).unwrap().len(), 8);
        let secret = with(with(vless(), "uuid", json!("secret-uuid")), "server", json!("8.8.8.8"));
        assert!(!validate(&secret, 1, Limits::default()).unwrap_err().to_string().contains("secret"));
    }
}
