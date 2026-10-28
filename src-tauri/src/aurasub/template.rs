//! 由清洗后的节点生成完整 mihomo 配置（策略组 + 分流规则 + DNS）。

use super::{region, PipelineOptions};
use serde_yaml::{Mapping, Value};

pub const GROUP_SELECT: &str = "🚀 节点选择";
pub const GROUP_AUTO: &str = "♻️ 自动选择";
pub const GROUP_LANDING: &str = "🏠 落地家宽";
pub const GROUP_AI: &str = "🤖 AI 服务";
pub const GROUP_MEDIA: &str = "📺 流媒体";
pub const GROUP_DIRECT: &str = "🎯 全球直连";
pub const GROUP_FINAL: &str = "🐟 漏网之鱼";

const TEST_URL: &str = "https://www.gstatic.com/generate_204";
const GEO_BASE: &str = "https://testingcf.jsdelivr.net/gh/MetaCubeX/meta-rules-dat@release";

fn seq<I: IntoIterator<Item = S>, S: Into<String>>(items: I) -> Value {
    Value::Sequence(items.into_iter().map(|s| Value::String(s.into())).collect())
}

fn group(name: &str, typ: &str, proxies: Vec<String>) -> Value {
    let mut m = Mapping::new();
    m.insert("name".into(), name.into());
    m.insert("type".into(), typ.into());
    if typ == "url-test" || typ == "fallback" {
        m.insert("url".into(), TEST_URL.into());
        m.insert("interval".into(), 300.into());
        m.insert("tolerance".into(), 50.into());
        m.insert("lazy".into(), true.into());
    }
    let proxies = if proxies.is_empty() { vec!["DIRECT".to_string()] } else { proxies };
    m.insert("proxies".into(), seq(proxies));
    Value::Mapping(m)
}

fn region_group_name(code: &str) -> String {
    let zh = region::region_by_code(code).map(|r| r.zh).unwrap_or(code);
    format!("{} {}节点", region::code_to_flag(code), zh)
}

/// 默认 DNS：国内域名走国内 DoH，海外域名经代理解析，防止 DNS 泄漏。
pub fn default_dns(proxy_group: &str) -> Value {
    let yaml = format!(
        r#"
enable: true
ipv6: false
listen: 0.0.0.0:1053
enhanced-mode: fake-ip
fake-ip-range: 198.18.0.1/16
fake-ip-filter: ["+.lan", "+.local", "+.msftconnecttest.com", "+.msftncsi.com", "localhost.ptlogin2.qq.com", "+.stun.*.*", "+.stun.*.*.*", "time.*.com", "ntp.*.com", "+.market.xiaomi.com"]
default-nameserver: [223.5.5.5, 119.29.29.29]
nameserver: ["https://dns.alidns.com/dns-query", "https://doh.pub/dns-query"]
proxy-server-nameserver: ["https://dns.alidns.com/dns-query", "https://doh.pub/dns-query"]
nameserver-policy:
  "geosite:geolocation-!cn": ["https://dns.cloudflare.com/dns-query#{proxy_group}", "https://dns.google/dns-query#{proxy_group}"]
"#
    );
    serde_yaml::from_str(&yaml).expect("内置 DNS 模板有效")
}

pub fn default_sniffer() -> Value {
    serde_yaml::from_str(
        r#"
enable: true
force-dns-mapping: true
parse-pure-ip: true
sniff:
  HTTP: {ports: [80, 8080-8880], override-destination: true}
  TLS: {ports: [443, 8443]}
  QUIC: {ports: [443, 8443]}
skip-domain: ["Mijia Cloud", "+.push.apple.com"]
"#,
    )
    .expect("内置嗅探模板有效")
}

pub fn geox_url() -> Value {
    let mut m = Mapping::new();
    m.insert("geoip".into(), format!("{GEO_BASE}/geoip.dat").into());
    m.insert("geosite".into(), format!("{GEO_BASE}/geosite.dat").into());
    m.insert("mmdb".into(), format!("{GEO_BASE}/country.mmdb").into());
    m.insert("asn".into(), format!("{GEO_BASE}/GeoLite2-ASN.mmdb").into());
    Value::Mapping(m)
}

/// 生成完整配置。region 为每个节点识别出的地区，与 proxies 一一对应。
pub fn build_profile(proxies: &[Mapping], regions: &[Option<String>], landing: &[bool], opts: &PipelineOptions) -> Mapping {
    let name_of = |p: &Mapping| p.get("name").and_then(|v| v.as_str()).unwrap_or_default().to_string();
    let relay_nodes: Vec<String> = proxies.iter().zip(landing).filter(|(_, l)| !**l).map(|(p, _)| name_of(p)).collect();
    let landing_nodes: Vec<String> = proxies.iter().zip(landing).filter(|(_, l)| **l).map(|(p, _)| name_of(p)).collect();

    // 按出现顺序收集地区（只统计非落地节点）
    let mut region_order: Vec<String> = vec![];
    for ((_, r), l) in proxies.iter().zip(regions).zip(landing) {
        if let (Some(code), false) = (r, *l) {
            if !region_order.contains(code) {
                region_order.push(code.clone());
            }
        }
    }
    let region_groups: Vec<(String, Vec<String>)> = if opts.region_groups {
        region_order
            .iter()
            .map(|code| {
                let members = proxies
                    .iter()
                    .zip(regions)
                    .zip(landing)
                    .filter(|((_, r), l)| !**l && r.as_deref() == Some(code.as_str()))
                    .map(|((p, _), _)| name_of(p))
                    .collect();
                (region_group_name(code), members)
            })
            .collect()
    } else {
        vec![]
    };
    let region_names: Vec<String> = region_groups.iter().map(|(n, _)| n.clone()).collect();
    let has_landing = !landing_nodes.is_empty();

    let mut groups = vec![];
    let mut select = vec![GROUP_AUTO.to_string()];
    if has_landing {
        select.push(GROUP_LANDING.into());
    }
    select.extend(region_names.iter().cloned());
    select.extend(relay_nodes.iter().cloned());
    select.push("DIRECT".into());
    groups.push(group(GROUP_SELECT, "select", select));
    groups.push(group(GROUP_AUTO, "url-test", relay_nodes.clone()));

    if has_landing {
        // 前置组只能包含非落地节点，避免链式循环
        let mut relay = vec![GROUP_AUTO.to_string()];
        relay.extend(region_names.iter().cloned());
        relay.extend(relay_nodes.iter().cloned());
        groups.push(group(&opts.relay_group, "select", relay));
        groups.push(group(GROUP_LANDING, "select", landing_nodes.clone()));
    }

    let mut ai = vec![];
    if has_landing {
        ai.push(GROUP_LANDING.to_string());
    }
    ai.push(GROUP_SELECT.into());
    // AI 服务优先展示美、日、新、台
    let mut preferred: Vec<String> = ["US", "JP", "SG", "TW"]
        .iter()
        .filter(|c| region_order.iter().any(|r| r == *c))
        .map(|c| region_group_name(c))
        .filter(|n| region_names.contains(n))
        .collect();
    preferred.extend(region_names.iter().filter(|n| !preferred.contains(n)).cloned().collect::<Vec<_>>());
    ai.extend(preferred);
    groups.push(group(GROUP_AI, "select", ai));

    let mut media = vec![GROUP_SELECT.to_string()];
    media.extend(region_names.iter().cloned());
    groups.push(group(GROUP_MEDIA, "select", media));
    groups.push(group(GROUP_DIRECT, "select", vec!["DIRECT".into(), GROUP_SELECT.into()]));
    groups.push(group(GROUP_FINAL, "select", vec![GROUP_SELECT.into(), "DIRECT".into()]));
    for (name, members) in region_groups {
        groups.push(group(&name, "url-test", members));
    }

    let rules = vec![
        "GEOSITE,private,DIRECT".to_string(),
        format!("GEOSITE,category-ai-!cn,{GROUP_AI}"),
        format!("GEOSITE,youtube,{GROUP_MEDIA}"),
        format!("GEOSITE,netflix,{GROUP_MEDIA}"),
        format!("GEOSITE,disney,{GROUP_MEDIA}"),
        format!("GEOSITE,spotify,{GROUP_MEDIA}"),
        format!("GEOSITE,github,{GROUP_SELECT}"),
        format!("GEOSITE,google,{GROUP_SELECT}"),
        format!("GEOSITE,telegram,{GROUP_SELECT}"),
        format!("GEOIP,telegram,{GROUP_SELECT},no-resolve"),
        format!("GEOSITE,geolocation-!cn,{GROUP_SELECT}"),
        format!("GEOSITE,cn,{GROUP_DIRECT}"),
        "GEOIP,private,DIRECT,no-resolve".to_string(),
        format!("GEOIP,CN,{GROUP_DIRECT}"),
        format!("MATCH,{GROUP_FINAL}"),
    ];

    let mut cfg = Mapping::new();
    cfg.insert("mode".into(), "rule".into());
    cfg.insert("unified-delay".into(), true.into());
    cfg.insert("tcp-concurrent".into(), true.into());
    cfg.insert("geodata-mode".into(), true.into());
    cfg.insert("geo-auto-update".into(), true.into());
    cfg.insert("geo-update-interval".into(), 24.into());
    cfg.insert("geox-url".into(), geox_url());
    cfg.insert("dns".into(), default_dns(GROUP_SELECT));
    cfg.insert("sniffer".into(), default_sniffer());
    cfg.insert("proxies".into(), Value::Sequence(proxies.iter().cloned().map(Value::Mapping).collect()));
    cfg.insert("proxy-groups".into(), Value::Sequence(groups));
    cfg.insert("rules".into(), seq(rules));
    cfg
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_valid_groups() {
        let p = |n: &str| -> Mapping { serde_yaml::from_str(&format!("{{name: '{n}', type: socks5, server: s, port: 1}}")).unwrap() };
        let proxies = vec![p("🇭🇰 HK-01"), p("🇺🇸 US-01 [家宽]")];
        let cfg = build_profile(&proxies, &[Some("HK".into()), Some("US".into())], &[false, true], &PipelineOptions::default());
        let groups = cfg.get("proxy-groups").unwrap().as_sequence().unwrap();
        let names: Vec<&str> = groups.iter().map(|g| g.get("name").unwrap().as_str().unwrap()).collect();
        assert!(names.contains(&"🚀 前置跳板"));
        assert!(names.contains(&"🏠 落地家宽"));
        assert!(names.contains(&"🇭🇰 香港节点"));
        // 前置组不得包含落地节点
        let relay = groups.iter().find(|g| g.get("name").unwrap().as_str() == Some("🚀 前置跳板")).unwrap();
        let members = relay.get("proxies").unwrap().as_sequence().unwrap();
        assert!(!members.iter().any(|m| m.as_str() == Some("🇺🇸 US-01 [家宽]")));
    }
}
