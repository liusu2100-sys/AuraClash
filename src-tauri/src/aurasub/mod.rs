//! AuraSub：多订阅聚合与节点清洗引擎（纯逻辑部分，不含网络 IO）。

pub mod region;
pub mod template;
pub mod uri;

use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_yaml::{Mapping, Value};
use std::collections::{BTreeMap, HashSet};

pub const DEFAULT_EXCLUDE: &str =
    r"(?i)(官网|官方|剩余|流量|到期|过期|重置|群组|套餐|网址|通知|公告|客服|订阅|续费|telegram|t\.me|expire|traffic|reset|website)";

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct UserInfo {
    pub upload: u64,
    pub download: u64,
    pub total: u64,
    /// Unix 秒，0 表示长期有效
    pub expire: u64,
}

/// 解析响应头 `subscription-userinfo: upload=1; download=2; total=3; expire=4`
pub fn parse_userinfo(header: &str) -> Option<UserInfo> {
    let mut info = UserInfo::default();
    let mut found = false;
    for part in header.split(';') {
        let Some((k, v)) = part.trim().split_once('=') else { continue };
        let v: u64 = v.trim().parse::<f64>().map(|f| f as u64).unwrap_or(0);
        match k.trim().to_ascii_lowercase().as_str() {
            "upload" => info.upload = v,
            "download" => info.download = v,
            "total" => info.total = v,
            "expire" => info.expire = v,
            _ => continue,
        }
        found = true;
    }
    found.then_some(info)
}

/// 解析订阅内容：Clash YAML、SIP008 JSON、Base64 链接列表或纯文本链接列表。
pub fn parse_subscription(body: &str) -> Result<Vec<Mapping>, String> {
    let body = body.trim_start_matches('\u{feff}').trim();
    if body.is_empty() {
        return Err("订阅内容为空".into());
    }
    if let Ok(Value::Mapping(m)) = serde_yaml::from_str::<Value>(body) {
        if let Some(Value::Sequence(list)) = m.get("proxies") {
            let nodes: Vec<Mapping> = list.iter().filter_map(|v| v.as_mapping().cloned()).collect();
            return Ok(nodes);
        }
        if let Some(Value::Sequence(servers)) = m.get("servers") {
            return Ok(servers.iter().filter_map(sip008).collect());
        }
    }
    let text = match uri::b64_decode(body).and_then(|v| String::from_utf8(v).ok()) {
        Some(t) if t.contains("://") => t,
        _ => body.to_string(),
    };
    let nodes: Vec<Mapping> = text.lines().filter_map(uri::parse_uri).collect();
    if nodes.is_empty() {
        return Err("无法识别的订阅格式（支持 Clash YAML、Base64、SIP008 与分享链接）".into());
    }
    Ok(nodes)
}

fn sip008(v: &Value) -> Option<Mapping> {
    let m = v.as_mapping()?;
    let get = |k: &str| m.get(k);
    let mut out = Mapping::new();
    let server = get("server")?.as_str()?.to_string();
    let port = get("server_port")?.as_u64()?;
    let name = get("remarks").and_then(|v| v.as_str()).map(String::from).unwrap_or_else(|| format!("{server}:{port}"));
    out.insert("name".into(), name.into());
    out.insert("type".into(), "ss".into());
    out.insert("server".into(), server.into());
    out.insert("port".into(), port.into());
    out.insert("cipher".into(), get("method")?.clone());
    out.insert("password".into(), get("password")?.clone());
    out.insert("udp".into(), true.into());
    Some(out)
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct Source {
    pub id: String,
    pub name: String,
    /// remote：远程订阅；manual：手动粘贴的节点链接
    pub kind: String,
    pub url: String,
    pub content: String,
    pub enabled: bool,
    /// 节点名中的来源标签，留空则使用 name
    pub prefix: String,
    /// 落地池：自动挂到前置组后面形成链式代理
    pub landing: bool,
    pub userinfo: Option<UserInfo>,
    pub updated_at: i64,
}

impl Default for Source {
    fn default() -> Self {
        Source {
            id: String::new(),
            name: String::new(),
            kind: "remote".into(),
            url: String::new(),
            content: String::new(),
            enabled: true,
            prefix: String::new(),
            landing: false,
            userinfo: None,
            updated_at: 0,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct PipelineOptions {
    pub exclude: String,
    pub rename: bool,
    pub dedupe: bool,
    /// 前置（跳板）策略组名称
    pub relay_group: String,
    /// 是否生成按地区分组的自动测速组
    pub region_groups: bool,
}

impl Default for PipelineOptions {
    fn default() -> Self {
        PipelineOptions {
            exclude: DEFAULT_EXCLUDE.into(),
            rename: true,
            dedupe: true,
            relay_group: "🚀 前置跳板".into(),
            region_groups: true,
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct AuraSubConfig {
    pub sources: Vec<Source>,
    pub options: PipelineOptions,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SourceReport {
    pub id: String,
    pub name: String,
    pub fetched: usize,
    pub filtered: usize,
    pub duplicated: usize,
    pub kept: usize,
    pub error: Option<String>,
    pub filtered_names: Vec<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NodeSummary {
    pub name: String,
    pub original: String,
    #[serde(rename = "type")]
    pub typ: String,
    pub server: String,
    pub port: u64,
    pub region: Option<String>,
    pub source: String,
    pub landing: bool,
    pub multiplier: Option<f64>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PipelineReport {
    pub sources: Vec<SourceReport>,
    pub total: usize,
    pub filtered: usize,
    pub duplicated: usize,
    pub landing: usize,
    pub regions: BTreeMap<String, usize>,
    pub nodes: Vec<NodeSummary>,
}

pub struct PipelineOutput {
    pub report: PipelineReport,
    pub proxies: Vec<Mapping>,
}

pub struct ProcessedNode {
    pub proxy: Mapping,
    pub region: Option<&'static str>,
    pub landing: bool,
}

fn str_field(m: &Mapping, k: &str) -> String {
    match m.get(k) {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Number(n)) => n.to_string(),
        _ => String::new(),
    }
}

/// 对完整连接参数排序后比较；不把凭证或指纹写入日志。
fn connection_identity(node: &Mapping, source: &Source, opts: &PipelineOptions) -> Option<(bool, String)> {
    fn canonical(v: serde_json::Value) -> serde_json::Value {
        match v {
            serde_json::Value::Object(m) => {
                let sorted: BTreeMap<_, _> = m.into_iter().map(|(k, v)| (k, canonical(v))).collect();
                serde_json::Value::Object(sorted.into_iter().collect())
            }
            serde_json::Value::Array(items) => serde_json::Value::Array(items.into_iter().map(canonical).collect()),
            other => other,
        }
    }
    let mut identity = node.clone();
    identity.remove("name");
    for key in ["type", "server"] {
        if let Some(Value::String(value)) = identity.get_mut(key) {
            *value = value.to_ascii_lowercase();
        }
    }
    if let Ok(port) = str_field(&identity, "port").parse::<u16>() {
        identity.insert("port".into(), port.into());
    }
    if source.landing {
        identity.insert("dialer-proxy".into(), opts.relay_group.clone().into());
    }
    // 不可规范化的特殊 YAML 保留原节点，避免错误删除。
    let value = canonical(serde_json::to_value(identity).ok()?);
    Some((source.landing, serde_json::to_string(&value).ok()?))
}

/// 执行四步清洗：过滤 → 相同连接去重 → 标准化重命名 → 落地池挂载前置组。
pub fn run_pipeline(inputs: Vec<(Source, Result<Vec<Mapping>, String>)>, opts: &PipelineOptions) -> PipelineOutput {
    let exclude = if opts.exclude.trim().is_empty() { None } else { Regex::new(&opts.exclude).ok() };
    let mut report = PipelineReport::default();
    let mut seen_endpoints = HashSet::new();
    let mut processed: Vec<(ProcessedNode, String, String)> = Vec::new();

    for (src, result) in inputs {
        let mut sr = SourceReport { id: src.id.clone(), name: src.name.clone(), ..Default::default() };
        let nodes = match result {
            Ok(n) => n,
            Err(e) => {
                sr.error = Some(e);
                report.sources.push(sr);
                continue;
            }
        };
        sr.fetched = nodes.len();
        let tag = if src.prefix.trim().is_empty() { src.name.trim().to_string() } else { src.prefix.trim().to_string() };
        for node in nodes {
            let name = str_field(&node, "name");
            let typ = str_field(&node, "type");
            if name.is_empty() || typ.is_empty() {
                continue;
            }
            // 第 1 步：过滤提示性伪节点
            if exclude.as_ref().is_some_and(|re| re.is_match(&name)) {
                sr.filtered += 1;
                if sr.filtered_names.len() < 20 {
                    sr.filtered_names.push(name);
                }
                continue;
            }
            // 第 2 步：完整连接身份相同才去重，同入口的不同账号或传输参数必须保留。
            if opts.dedupe && connection_identity(&node, &src, opts).is_some_and(|key| !seen_endpoints.insert(key)) {
                sr.duplicated += 1;
                continue;
            }
            let region = region::detect_region(&name);
            sr.kept += 1;
            processed.push((ProcessedNode { proxy: node, region, landing: src.landing }, name, tag.clone()));
        }
        report.filtered += sr.filtered;
        report.duplicated += sr.duplicated;
        report.sources.push(sr);
    }

    // 第 3 步：标准化重命名 “🇭🇰 HK-01 IEPL [来源·1.5x]”
    let mut counters: BTreeMap<(String, String), usize> = BTreeMap::new();
    let mut used_names: HashSet<String> = HashSet::new();
    let mut proxies = Vec::with_capacity(processed.len());
    for (mut node, original, tag) in processed {
        let mult = region::detect_multiplier(&original);
        let new_name = if opts.rename {
            let code = node.region.unwrap_or("UN");
            let n = counters.entry((tag.clone(), code.to_string())).or_insert(0);
            *n += 1;
            let flag = if node.region.is_some() { region::code_to_flag(code) } else { "🌐".into() };
            let mut s = format!("{flag} {code}-{:02}", n);
            if let Some(line) = region::detect_line(&original) {
                s.push(' ');
                s.push_str(&line);
            }
            let mut extra = vec![];
            if !tag.is_empty() {
                extra.push(tag.clone());
            }
            if let Some(m) = mult {
                extra.push(format!("{m}x"));
            }
            if !extra.is_empty() {
                s.push_str(&format!(" [{}]", extra.join("·")));
            }
            s
        } else {
            original.clone()
        };
        let mut unique = new_name.clone();
        let mut i = 2;
        while !used_names.insert(unique.clone()) {
            unique = format!("{new_name} #{i}");
            i += 1;
        }
        node.proxy.insert("name".into(), unique.clone().into());

        // 第 4 步：落地池节点挂载前置组
        if node.landing {
            node.proxy.insert("dialer-proxy".into(), opts.relay_group.clone().into());
            report.landing += 1;
        }
        if let Some(code) = node.region {
            *report.regions.entry(code.to_string()).or_insert(0) += 1;
        }
        report.nodes.push(NodeSummary {
            name: unique,
            original,
            typ: str_field(&node.proxy, "type"),
            server: str_field(&node.proxy, "server"),
            port: node.proxy.get("port").and_then(|v| v.as_u64()).unwrap_or(0),
            region: node.region.map(String::from),
            source: tag,
            landing: node.landing,
            multiplier: mult,
        });
        proxies.push(node.proxy);
    }
    report.total = proxies.len();
    PipelineOutput { report, proxies }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn userinfo() {
        let u = parse_userinfo("upload=1024; download=2048; total=1073741824; expire=1767225600").unwrap();
        assert_eq!(u.total, 1073741824);
        assert_eq!(u.expire, 1767225600);
        assert!(parse_userinfo("foo").is_none());
    }

    #[test]
    fn parse_formats() {
        let yaml = "proxies:\n  - {name: a, type: ss, server: 1.1.1.1, port: 1, cipher: aes-128-gcm, password: x}\n";
        assert_eq!(parse_subscription(yaml).unwrap().len(), 1);

        let links = "trojan://pw@a.com:443#A\nhy2://pw@b.com:443#B\n";
        let b64 = base64::Engine::encode(&base64::engine::general_purpose::STANDARD, links);
        assert_eq!(parse_subscription(&b64).unwrap().len(), 2);
        assert_eq!(parse_subscription(links).unwrap().len(), 2);

        let sip = r#"{"version":1,"servers":[{"server":"1.2.3.4","server_port":8388,"password":"p","method":"aes-256-gcm","remarks":"S"}]}"#;
        assert_eq!(parse_subscription(sip).unwrap().len(), 1);

        assert!(parse_subscription("<html>").is_err());
    }

    fn node(name: &str, server: &str) -> Mapping {
        serde_yaml::from_str(&format!("{{name: '{name}', type: trojan, server: {server}, port: 443, password: x}}")).unwrap()
    }

    #[test]
    fn dedupe_preserves_credentials_transport_and_landing_role() {
        let variants = [
            "{name: A, type: trojan, server: shared.invalid, port: 443, password: a}",
            "{name: B, type: trojan, server: shared.invalid, port: 443, password: b}",
            "{name: C, type: trojan, server: shared.invalid, port: 443, password: a, sni: other.invalid}",
            "{name: D, type: trojan, server: shared.invalid, port: 443, password: a, network: ws, ws-opts: {path: /one}}",
            "{name: E, type: trojan, server: shared.invalid, port: 443, password: a, network: ws, ws-opts: {path: /two}}",
            "{password: a, port: '443', server: SHARED.INVALID, type: trojan, name: SameAsA}",
        ];
        let nodes: Vec<Mapping> = variants.iter().map(|s| serde_yaml::from_str(s).unwrap()).collect();
        let landing_node = nodes[0].clone();
        let landing = Source { landing: true, ..Default::default() };
        let out = run_pipeline(vec![(Source::default(), Ok(nodes)), (landing, Ok(vec![landing_node]))], &PipelineOptions::default());
        assert_eq!(out.report.total, 6);
        assert_eq!(out.report.duplicated, 1);
        assert_eq!(out.report.landing, 1);
    }

    #[test]
    fn dedupe_ignores_nested_mapping_order_but_keeps_uuid_and_reality_parameters() {
        let a: Mapping = serde_yaml::from_str("{name: A, type: vless, server: x.invalid, port: 443, uuid: first, reality-opts: {public-key: key1, short-id: one}}").unwrap();
        let same: Mapping = serde_yaml::from_str("{name: Renamed, reality-opts: {short-id: one, public-key: key1}, uuid: first, port: 443, server: x.invalid, type: vless}").unwrap();
        let mut other_uuid = a.clone();
        other_uuid.insert("uuid".into(), "second".into());
        let mut other_reality = a.clone();
        other_reality.insert("reality-opts".into(), serde_yaml::from_str::<Value>("{public-key: key2, short-id: one}").unwrap());
        let out = run_pipeline(vec![(Source::default(), Ok(vec![a, same, other_uuid, other_reality]))], &PipelineOptions::default());
        assert_eq!(out.report.total, 3);
        assert_eq!(out.report.duplicated, 1);
    }

    #[test]
    fn pipeline_end_to_end() {
        let a = Source { id: "a".into(), name: "主力".into(), ..Default::default() };
        let b = Source { id: "b".into(), name: "家宽".into(), landing: true, kind: "manual".into(), ..Default::default() };
        let c = Source { id: "c".into(), name: "坏源".into(), ..Default::default() };
        let out = run_pipeline(
            vec![
                (
                    a,
                    Ok(vec![
                        node("剩余流量：100GB", "0.0.0.0"),
                        node("香港 IEPL 01 x1.5", "hk1.com"),
                        node("香港 02", "hk2.com"),
                        node("香港 02 重复", "hk2.com"),
                        node("日本 01", "jp1.com"),
                    ]),
                ),
                (b, Ok(vec![node("US AT&T Home", "us.home")])),
                (c, Err("超时".into())),
            ],
            &PipelineOptions::default(),
        );
        let r = &out.report;
        assert_eq!(r.filtered, 1);
        assert_eq!(r.duplicated, 1);
        assert_eq!(r.total, 4);
        assert_eq!(r.landing, 1);
        assert_eq!(r.sources[2].error.as_deref(), Some("超时"));
        let names: Vec<&str> = r.nodes.iter().map(|n| n.name.as_str()).collect();
        assert_eq!(names, vec!["🇭🇰 HK-01 IEPL [主力·1.5x]", "🇭🇰 HK-02 [主力]", "🇯🇵 JP-01 [主力]", "🇺🇸 US-01 [家宽]"]);
        let landing = out.proxies.iter().find(|p| p.get("dialer-proxy").is_some()).unwrap();
        assert_eq!(landing.get("dialer-proxy").unwrap().as_str(), Some("🚀 前置跳板"));
        assert_eq!(r.regions.get("HK"), Some(&2));
    }
}
