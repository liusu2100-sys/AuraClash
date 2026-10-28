//! 分享链接（vless/vmess/trojan/ss/hy2/tuic/socks5/http/anytls）解析为 mihomo 代理配置。

use base64::engine::general_purpose::{STANDARD, STANDARD_NO_PAD, URL_SAFE, URL_SAFE_NO_PAD};
use base64::Engine;
use percent_encoding::percent_decode_str;
use serde_yaml::{Mapping, Value};
use std::collections::HashMap;
use url::Url;

/// 宽松 Base64 解码：同时兼容标准/URL 安全字母表与有无填充。
pub fn b64_decode(input: &str) -> Option<Vec<u8>> {
    let s: String = input.chars().filter(|c| !c.is_whitespace()).collect();
    for engine in [&STANDARD, &URL_SAFE, &STANDARD_NO_PAD, &URL_SAFE_NO_PAD] {
        if let Ok(v) = engine.decode(&s) {
            return Some(v);
        }
    }
    let trimmed = s.trim_end_matches('=');
    STANDARD_NO_PAD
        .decode(trimmed)
        .or_else(|_| URL_SAFE_NO_PAD.decode(trimmed))
        .ok()
}

fn decode(s: &str) -> String {
    percent_decode_str(s).decode_utf8_lossy().into_owned()
}

fn query_map(u: &Url) -> HashMap<String, String> {
    u.query_pairs().map(|(k, v)| (k.to_string(), v.to_string())).collect()
}

fn fragment_name(u: &Url) -> Option<String> {
    u.fragment().map(decode).filter(|s| !s.is_empty())
}

fn host_of(u: &Url) -> Option<String> {
    u.host_str().map(|h| h.trim_matches(|c| c == '[' || c == ']').to_string())
}

struct Builder(Mapping);

impl Builder {
    fn new(name: &str, typ: &str, server: &str, port: u16) -> Self {
        let mut m = Mapping::new();
        m.insert("name".into(), name.into());
        m.insert("type".into(), typ.into());
        m.insert("server".into(), server.into());
        m.insert("port".into(), Value::from(port));
        Builder(m)
    }
    fn set<V: Into<Value>>(&mut self, k: &str, v: V) -> &mut Self {
        self.0.insert(k.into(), v.into());
        self
    }
    fn opt(&mut self, k: &str, v: Option<&String>) -> &mut Self {
        if let Some(v) = v.filter(|v| !v.is_empty()) {
            self.0.insert(k.into(), v.clone().into());
        }
        self
    }
    fn alpn(&mut self, v: Option<&String>) -> &mut Self {
        if let Some(v) = v.filter(|v| !v.is_empty()) {
            let list: Vec<Value> = v.split(',').map(|s| Value::from(s.trim())).collect();
            self.0.insert("alpn".into(), Value::Sequence(list));
        }
        self
    }
    fn done(self) -> Mapping {
        self.0
    }
}

fn truthy(v: Option<&String>) -> bool {
    matches!(v.map(|s| s.as_str()), Some("1") | Some("true") | Some("True"))
}

/// 解析单条分享链接，失败返回 None。
pub fn parse_uri(line: &str) -> Option<Mapping> {
    let line = line.trim();
    let scheme = line.split("://").next()?.to_ascii_lowercase();
    match scheme.as_str() {
        "vmess" => parse_vmess(line),
        "vless" => parse_vless(line),
        "trojan" => parse_trojan(line),
        "ss" => parse_ss(line),
        "hysteria2" | "hy2" => parse_hy2(line),
        "tuic" => parse_tuic(line),
        "socks5" | "socks" | "socks5h" => parse_socks(line),
        "http" | "https" => parse_http(line),
        "anytls" => parse_anytls(line),
        _ => None,
    }
}

/// 为 ws/grpc/h2 等传输层补全 mihomo 对应字段。
fn apply_transport(b: &mut Builder, net: &str, host: Option<&String>, path: Option<&String>, service: Option<&String>) {
    match net {
        "ws" | "httpupgrade" => {
            b.set("network", "ws");
            let mut opts = Mapping::new();
            if let Some(p) = path.filter(|p| !p.is_empty()) {
                opts.insert("path".into(), p.clone().into());
            }
            if let Some(h) = host.filter(|h| !h.is_empty()) {
                let mut headers = Mapping::new();
                headers.insert("Host".into(), h.clone().into());
                opts.insert("headers".into(), Value::Mapping(headers));
            }
            if net == "httpupgrade" {
                opts.insert("v2ray-http-upgrade".into(), true.into());
            }
            b.set("ws-opts", Value::Mapping(opts));
        }
        "grpc" => {
            b.set("network", "grpc");
            let mut opts = Mapping::new();
            opts.insert("grpc-service-name".into(), service.or(path).cloned().unwrap_or_default().into());
            b.set("grpc-opts", Value::Mapping(opts));
        }
        "h2" | "http" => {
            b.set("network", "h2");
            let mut opts = Mapping::new();
            if let Some(p) = path.filter(|p| !p.is_empty()) {
                opts.insert("path".into(), p.clone().into());
            }
            if let Some(h) = host.filter(|h| !h.is_empty()) {
                opts.insert("host".into(), Value::Sequence(vec![h.clone().into()]));
            }
            b.set("h2-opts", Value::Mapping(opts));
        }
        _ => {}
    }
}

fn parse_vmess(line: &str) -> Option<Mapping> {
    let body = line.strip_prefix("vmess://")?;
    let raw = String::from_utf8(b64_decode(body)?).ok()?;
    let j: serde_json::Value = serde_json::from_str(&raw).ok()?;
    let s = |k: &str| -> Option<String> {
        match j.get(k)? {
            serde_json::Value::String(s) => Some(s.clone()),
            serde_json::Value::Number(n) => Some(n.to_string()),
            _ => None,
        }
    };
    let server = s("add")?;
    let port: u16 = s("port")?.parse().ok()?;
    let name = s("ps").unwrap_or_else(|| format!("{server}:{port}"));
    let mut b = Builder::new(&name, "vmess", &server, port);
    b.set("uuid", s("id")?)
        .set("alterId", s("aid").and_then(|v| v.parse::<i64>().ok()).unwrap_or(0))
        .set("cipher", s("scy").filter(|v| !v.is_empty()).unwrap_or_else(|| "auto".into()))
        .set("udp", true);
    if s("tls").as_deref() == Some("tls") {
        b.set("tls", true);
        b.opt("servername", s("sni").as_ref());
        b.alpn(s("alpn").as_ref());
        b.opt("client-fingerprint", s("fp").as_ref());
    }
    let net = s("net").unwrap_or_else(|| "tcp".into());
    apply_transport(&mut b, &net, s("host").as_ref(), s("path").as_ref(), s("path").as_ref());
    Some(b.done())
}

fn parse_vless(line: &str) -> Option<Mapping> {
    let u = Url::parse(line).ok()?;
    let q = query_map(&u);
    let server = host_of(&u)?;
    let port = u.port()?;
    let name = fragment_name(&u).unwrap_or_else(|| format!("{server}:{port}"));
    let mut b = Builder::new(&name, "vless", &server, port);
    b.set("uuid", decode(u.username())).set("udp", true);
    b.opt("flow", q.get("flow"));
    match q.get("security").map(|s| s.as_str()) {
        Some("tls") => {
            b.set("tls", true);
        }
        Some("reality") => {
            b.set("tls", true);
            let mut r = Mapping::new();
            if let Some(pbk) = q.get("pbk") {
                r.insert("public-key".into(), pbk.clone().into());
            }
            if let Some(sid) = q.get("sid") {
                r.insert("short-id".into(), sid.clone().into());
            }
            b.set("reality-opts", Value::Mapping(r));
        }
        _ => {}
    }
    b.opt("servername", q.get("sni").or(q.get("peer")));
    b.opt("client-fingerprint", q.get("fp"));
    b.alpn(q.get("alpn"));
    if truthy(q.get("allowInsecure")) || truthy(q.get("insecure")) {
        b.set("skip-cert-verify", true);
    }
    let net = q.get("type").cloned().unwrap_or_else(|| "tcp".into());
    apply_transport(&mut b, &net, q.get("host"), q.get("path"), q.get("serviceName"));
    Some(b.done())
}

fn parse_trojan(line: &str) -> Option<Mapping> {
    let u = Url::parse(line).ok()?;
    let q = query_map(&u);
    let server = host_of(&u)?;
    let port = u.port().unwrap_or(443);
    let name = fragment_name(&u).unwrap_or_else(|| format!("{server}:{port}"));
    let mut b = Builder::new(&name, "trojan", &server, port);
    b.set("password", decode(u.username())).set("udp", true);
    b.opt("sni", q.get("sni").or(q.get("peer")));
    b.opt("client-fingerprint", q.get("fp"));
    b.alpn(q.get("alpn"));
    if truthy(q.get("allowInsecure")) {
        b.set("skip-cert-verify", true);
    }
    if q.get("security").map(|s| s.as_str()) == Some("reality") {
        let mut r = Mapping::new();
        if let Some(pbk) = q.get("pbk") {
            r.insert("public-key".into(), pbk.clone().into());
        }
        if let Some(sid) = q.get("sid") {
            r.insert("short-id".into(), sid.clone().into());
        }
        b.set("reality-opts", Value::Mapping(r));
    }
    if let Some(net) = q.get("type") {
        apply_transport(&mut b, net, q.get("host"), q.get("path"), q.get("serviceName"));
    }
    Some(b.done())
}

fn parse_ss(line: &str) -> Option<Mapping> {
    let rest = line.strip_prefix("ss://")?;
    let (main, frag) = match rest.split_once('#') {
        Some((m, f)) => (m, Some(decode(f))),
        None => (rest, None),
    };
    let (main, query) = match main.split_once('?') {
        Some((m, q)) => (m, Some(q)),
        None => (main, None),
    };
    let main = main.trim_end_matches('/');

    // SIP002：ss://base64(method:password)@host:port 或 ss://method:password@host:port
    // 旧格式：ss://base64(method:password@host:port)
    let (userinfo, hostport) = match main.rsplit_once('@') {
        Some((ui, hp)) => {
            let ui = decode(ui);
            let ui = if ui.contains(':') {
                ui
            } else {
                String::from_utf8(b64_decode(&ui)?).ok()?
            };
            (ui, hp.to_string())
        }
        None => {
            let all = String::from_utf8(b64_decode(main)?).ok()?;
            let (ui, hp) = all.rsplit_once('@')?;
            (ui.to_string(), hp.to_string())
        }
    };
    let (cipher, password) = userinfo.split_once(':')?;
    let (host, port) = hostport.rsplit_once(':')?;
    let host = host.trim_matches(|c| c == '[' || c == ']');
    let port: u16 = port.parse().ok()?;
    let name = frag.filter(|s| !s.is_empty()).unwrap_or_else(|| format!("{host}:{port}"));
    let mut b = Builder::new(&name, "ss", host, port);
    b.set("cipher", cipher).set("password", password).set("udp", true);

    if let Some(q) = query {
        let params: HashMap<String, String> = url::form_urlencoded::parse(q.as_bytes()).into_owned().collect();
        if let Some(plugin) = params.get("plugin") {
            let mut parts = plugin.split(';');
            let pname = parts.next().unwrap_or_default();
            let mut opts = Mapping::new();
            let mut mode = None;
            for kv in parts {
                let (k, v) = kv.split_once('=').unwrap_or((kv, "true"));
                match k {
                    "obfs" => mode = Some(v.to_string()),
                    "obfs-host" => {
                        opts.insert("host".into(), v.into());
                    }
                    "mode" => {
                        opts.insert("mode".into(), v.into());
                    }
                    "host" => {
                        opts.insert("host".into(), v.into());
                    }
                    "path" => {
                        opts.insert("path".into(), v.into());
                    }
                    "tls" => {
                        opts.insert("tls".into(), true.into());
                    }
                    _ => {}
                }
            }
            match pname {
                "obfs-local" | "simple-obfs" => {
                    opts.insert("mode".into(), mode.unwrap_or_else(|| "http".into()).into());
                    b.set("plugin", "obfs").set("plugin-opts", Value::Mapping(opts));
                }
                "v2ray-plugin" => {
                    b.set("plugin", "v2ray-plugin").set("plugin-opts", Value::Mapping(opts));
                }
                _ => {}
            }
        }
    }
    Some(b.done())
}

fn parse_hy2(line: &str) -> Option<Mapping> {
    let normalized = line.replacen("hy2://", "hysteria2://", 1);
    let u = Url::parse(&normalized).ok()?;
    let q = query_map(&u);
    let server = host_of(&u)?;
    let port = u.port().unwrap_or(443);
    let name = fragment_name(&u).unwrap_or_else(|| format!("{server}:{port}"));
    let mut password = decode(u.username());
    if let Some(p) = u.password() {
        password = format!("{password}:{}", decode(p));
    }
    let mut b = Builder::new(&name, "hysteria2", &server, port);
    b.set("password", password);
    b.opt("sni", q.get("sni"));
    b.opt("obfs", q.get("obfs"));
    b.opt("obfs-password", q.get("obfs-password"));
    b.opt("ports", q.get("mport"));
    b.alpn(q.get("alpn"));
    if truthy(q.get("insecure")) {
        b.set("skip-cert-verify", true);
    }
    Some(b.done())
}

fn parse_tuic(line: &str) -> Option<Mapping> {
    let u = Url::parse(line).ok()?;
    let q = query_map(&u);
    let server = host_of(&u)?;
    let port = u.port()?;
    let name = fragment_name(&u).unwrap_or_else(|| format!("{server}:{port}"));
    let mut b = Builder::new(&name, "tuic", &server, port);
    b.set("uuid", decode(u.username())).set("password", decode(u.password().unwrap_or_default()));
    b.opt("congestion-controller", q.get("congestion_control"));
    b.opt("udp-relay-mode", q.get("udp_relay_mode"));
    b.opt("sni", q.get("sni"));
    b.alpn(q.get("alpn"));
    if truthy(q.get("allow_insecure")) || truthy(q.get("insecure")) {
        b.set("skip-cert-verify", true);
    }
    Some(b.done())
}

fn parse_socks(line: &str) -> Option<Mapping> {
    let u = Url::parse(line).ok()?;
    let server = host_of(&u)?;
    let port = u.port().unwrap_or(1080);
    let name = fragment_name(&u).unwrap_or_else(|| format!("{server}:{port}"));
    let mut b = Builder::new(&name, "socks5", &server, port);
    let user = decode(u.username());
    // 部分客户端把 user:pass 整体 Base64 编码在用户名位置
    let (user, pass) = match u.password() {
        Some(p) => (user, decode(p)),
        None if !user.is_empty() => match b64_decode(&user).and_then(|v| String::from_utf8(v).ok()) {
            Some(s) if s.contains(':') => {
                let (a, b) = s.split_once(':').unwrap();
                (a.to_string(), b.to_string())
            }
            _ => (user, String::new()),
        },
        None => (user, String::new()),
    };
    if !user.is_empty() {
        b.set("username", user).set("password", pass);
    }
    let q = query_map(&u);
    if truthy(q.get("tls")) {
        b.set("tls", true);
    }
    b.set("udp", true);
    Some(b.done())
}

fn parse_http(line: &str) -> Option<Mapping> {
    let u = Url::parse(line).ok()?;
    let server = host_of(&u)?;
    let tls = u.scheme() == "https";
    let port = u.port().unwrap_or(if tls { 443 } else { 80 });
    let name = fragment_name(&u)?; // 普通网址没有名字，视为非节点
    let mut b = Builder::new(&name, "http", &server, port);
    if !u.username().is_empty() {
        b.set("username", decode(u.username())).set("password", decode(u.password().unwrap_or_default()));
    }
    if tls {
        b.set("tls", true);
    }
    Some(b.done())
}

fn parse_anytls(line: &str) -> Option<Mapping> {
    let u = Url::parse(line).ok()?;
    let q = query_map(&u);
    let server = host_of(&u)?;
    let port = u.port().unwrap_or(443);
    let name = fragment_name(&u).unwrap_or_else(|| format!("{server}:{port}"));
    let mut b = Builder::new(&name, "anytls", &server, port);
    b.set("password", decode(u.username())).set("udp", true);
    b.opt("sni", q.get("sni"));
    b.opt("client-fingerprint", q.get("fp"));
    if truthy(q.get("insecure")) {
        b.set("skip-cert-verify", true);
    }
    Some(b.done())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn get<'a>(m: &'a Mapping, k: &str) -> &'a Value {
        m.get(k).unwrap_or_else(|| panic!("缺少字段 {k}: {m:?}"))
    }

    #[test]
    fn vless_reality() {
        let m = parse_uri("vless://11111111-2222-3333-4444-555555555555@1.2.3.4:443?encryption=none&flow=xtls-rprx-vision&security=reality&sni=www.apple.com&fp=chrome&pbk=PUBKEY&sid=ab12&type=tcp#%F0%9F%87%AD%F0%9F%87%B0%20HK%2001").unwrap();
        assert_eq!(get(&m, "name").as_str(), Some("🇭🇰 HK 01"));
        assert_eq!(get(&m, "type").as_str(), Some("vless"));
        assert_eq!(get(&m, "port").as_u64(), Some(443));
        assert_eq!(get(&m, "flow").as_str(), Some("xtls-rprx-vision"));
        assert_eq!(get(&m, "servername").as_str(), Some("www.apple.com"));
        let r = get(&m, "reality-opts").as_mapping().unwrap();
        assert_eq!(r.get("public-key").unwrap().as_str(), Some("PUBKEY"));
    }

    #[test]
    fn vless_ws() {
        let m = parse_uri("vless://uuid@example.com:8443?security=tls&type=ws&path=%2Fray&host=cdn.example.com#WS").unwrap();
        assert_eq!(get(&m, "network").as_str(), Some("ws"));
        let ws = get(&m, "ws-opts").as_mapping().unwrap();
        assert_eq!(ws.get("path").unwrap().as_str(), Some("/ray"));
    }

    #[test]
    fn vmess_base64_json() {
        let json = r#"{"v":"2","ps":"日本 01","add":"jp.example.com","port":"443","id":"abcd","aid":"0","net":"ws","type":"none","host":"jp.example.com","path":"/v","tls":"tls"}"#;
        let link = format!("vmess://{}", STANDARD.encode(json));
        let m = parse_uri(&link).unwrap();
        assert_eq!(get(&m, "name").as_str(), Some("日本 01"));
        assert_eq!(get(&m, "tls").as_bool(), Some(true));
        assert_eq!(get(&m, "network").as_str(), Some("ws"));
    }

    #[test]
    fn ss_sip002_and_legacy() {
        let ui = URL_SAFE_NO_PAD.encode("aes-256-gcm:pa:ss");
        let m = parse_uri(&format!("ss://{ui}@9.9.9.9:8388#SG")).unwrap();
        assert_eq!(get(&m, "cipher").as_str(), Some("aes-256-gcm"));
        assert_eq!(get(&m, "password").as_str(), Some("pa:ss"));

        let legacy = STANDARD.encode("chacha20-ietf-poly1305:pwd@8.8.8.8:443");
        let m = parse_uri(&format!("ss://{legacy}#Legacy")).unwrap();
        assert_eq!(get(&m, "server").as_str(), Some("8.8.8.8"));

        let m = parse_uri("ss://2022-blake3-aes-128-gcm:a2V5@1.1.1.1:443/?plugin=obfs-local%3Bobfs%3Dtls%3Bobfs-host%3Dbing.com#P").unwrap();
        assert_eq!(get(&m, "plugin").as_str(), Some("obfs"));
    }

    #[test]
    fn hy2_tuic_socks() {
        let m = parse_uri("hy2://pass@hy.example.com:8443?sni=hy.example.com&obfs=salamander&obfs-password=x&insecure=1#HY").unwrap();
        assert_eq!(get(&m, "type").as_str(), Some("hysteria2"));
        assert_eq!(get(&m, "skip-cert-verify").as_bool(), Some(true));

        let m = parse_uri("tuic://uuid:pwd@t.example.com:443?congestion_control=bbr&alpn=h3&sni=t.example.com#T").unwrap();
        assert_eq!(get(&m, "congestion-controller").as_str(), Some("bbr"));
        assert!(get(&m, "alpn").as_sequence().is_some());

        let m = parse_uri("socks5://user:p%40ss@5.6.7.8:1080#Home").unwrap();
        assert_eq!(get(&m, "password").as_str(), Some("p@ss"));
    }

    #[test]
    fn rejects_garbage() {
        assert!(parse_uri("https://example.com/sub").is_none());
        assert!(parse_uri("not a link").is_none());
    }
}
