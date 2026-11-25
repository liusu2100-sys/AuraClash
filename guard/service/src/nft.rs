//! 把平台无关的规则翻译成 nftables。一张自己的表，整套原子替换，不碰别人的表。
//!
//! 放在输出和转发两个钩子上，默认丢弃，优先级比别的过滤表晚。别的表里的“放行”盖不过这里的丢弃。
//! nat 的优先级抢在 Docker 的 -100 之前。
//! DNS 不改系统设置：完全放行阶段把发往 53 端口的查询转给隔离内核，规则移除后自动复原。

use aura_guard::policy::{RuleSet, Stage};
use serde_json::Value;
use std::fmt::Write;

pub const TABLE: &str = "aura_isolation";
/// 比对用的临时表，不生效（dormant）
pub const SCRATCH: &str = "aura_isolation_check";
/// 隔离内核的 DNS 端口
pub const DNS_PORT: u16 = 5364;

/// 规则里要用到的系统用户
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Users {
    /// 隔离内核的专用用户
    pub core: u32,
    /// systemd-networkd 的用户，它自己续租 DHCP
    pub networkd: Option<u32>,
}

/// 怎么装
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Mode {
    /// 链一直在，一个事务里只换规则。删表再建会有空隙：压力实验里每次替换漏几个包，这样一个都不漏
    Swap,
    /// 表被别人改坏了（多了链、钩子不对）才用：整张重建
    Rebuild,
    /// 比对用的临时表，不生效
    Scratch,
}

/// 链的名字和钩子是固定的，规则空着时 dns、input 两条链什么也不做
const CHAINS: [(&str, &str); 4] = [
    ("output", "type filter hook output priority 100; policy drop;"),
    ("forward", "type filter hook forward priority 100; policy drop;"),
    ("dns", "type nat hook output priority -110; policy accept;"),
    ("input", "type filter hook input priority 100; policy accept;"),
];

pub fn table(rules: &RuleSet, users: Users, name: &str, mode: Mode) -> String {
    let mut s = String::new();
    let flags = if mode == Mode::Scratch { " { flags dormant; }" } else { "" };
    let _ = writeln!(s, "add table inet {name}{flags}");
    if mode == Mode::Rebuild {
        let _ = writeln!(s, "delete table inet {name}\nadd table inet {name}");
    }
    for (chain, hook) in CHAINS {
        let _ = writeln!(s, "add chain inet {name} {chain} {{ {hook} }}");
    }
    for (chain, _) in CHAINS {
        let _ = writeln!(s, "flush chain inet {name} {chain}");
    }
    for (chain, rule) in statements(rules, users) {
        let _ = writeln!(s, "add rule inet {name} {chain} {rule}");
    }
    s
}

fn statements(rules: &RuleSet, users: Users) -> Vec<(&'static str, String)> {
    let core = users.core;
    let mut out: Vec<(&'static str, String)> = vec![("output", "oifname \"lo\" accept".into())];
    let mut add = |chain: &'static str, rule: String| out.push((chain, rule));
    let bridges = names(&rules.bridges);
    let tun = rules.tun.as_ref().filter(|_| rules.stage == Stage::Full);
    if let Some(bridges) = &bridges {
        add("output", format!("oifname {bridges} accept"));
    }
    if !rules.endpoints.is_empty() {
        let list: Vec<String> = rules.endpoints.iter().map(|e| format!("{} . {}", e.ip, e.port)).collect();
        add("output", format!("meta skuid {core} ip daddr . tcp dport {{ {} }} accept", list.join(", ")));
    }
    if let Some(tun) = tun {
        add("output", format!("oifname \"{tun}\" meta nfproto ipv4 accept"));
        // 转给隔离内核的 DNS。改了目的地址以后，这里看到的网卡还是原来那块
        for (family, to) in [("ip", "127.0.0.1"), ("ip6", "::1")] {
            for l4 in ["udp", "tcp"] {
                add("output", format!("{family} daddr {to} {l4} dport {DNS_PORT} ct status dnat accept"));
            }
        }
    }
    for lan in &rules.lan {
        let net = format!("{}/{}", lan.prefix.network, lan.prefix.bits);
        let ports: Vec<String> = lan.ports.iter().map(u16::to_string).collect();
        add("output", format!("oifname \"{}\" ip saddr {net} ip daddr {net} tcp sport {{ {} }} ct direction reply ct state established accept", lan.interface, ports.join(", ")));
    }
    let dhcp = match users.networkd {
        Some(uid) => format!("{{ 0, {uid} }}"),
        None => "0".into(),
    };
    add("output", format!("meta skuid {dhcp} ip daddr {{ 255.255.255.255, 10.0.0.0/8, 172.16.0.0/12, 192.168.0.0/16, 169.254.0.0/16 }} udp sport 68 udp dport 67 accept"));
    add("output", "icmpv6 type { nd-router-solicit, nd-neighbor-solicit, nd-neighbor-advert } ip6 hoplimit 255 accept".into());

    if let Some(bridges) = &bridges {
        add("forward", format!("iifname {bridges} oifname {bridges} accept"));
        if let Some(tun) = tun {
            add("forward", format!("iifname {bridges} oifname \"{tun}\" meta nfproto ipv4 accept"));
            add("forward", format!("iifname \"{tun}\" oifname {bridges} meta nfproto ipv4 ct state established,related accept"));
        }
    }

    if let Some(tun) = tun {
        add("dns", "oifname \"lo\" return".into());
        add("dns", format!("meta skuid {core} return"));
        // 已经要进 TUN 的，内核在 TUN 里会接住，不用转；连通探测也走这条路
        add("dns", format!("oifname \"{tun}\" return"));
        for l4 in ["udp", "tcp"] {
            add("dns", format!("{l4} dport 53 redirect to :{DNS_PORT}"));
        }
        // 内核的 DNS 要同时收 IPv4 和 IPv6 的转发，只能监听所有地址；外面进来的一律不收
        for l4 in ["udp", "tcp"] {
            add("input", format!("iifname != \"lo\" {l4} dport {DNS_PORT} drop"));
        }
    }
    out
}

/// 移除整张表。不存在也不报错
pub fn remove(name: &str) -> String {
    format!("add table inet {name}\ndelete table inet {name}\n")
}

fn names(list: &[String]) -> Option<String> {
    if list.is_empty() {
        return None;
    }
    let quoted: Vec<String> = list.iter().map(|n| format!("\"{n}\"")).collect();
    Some(format!("{{ {} }}", quoted.join(", ")))
}

/// 开机时服务还没起来之前用的静态规则，只留回环。这里只用来核对它和程序里的一致
#[cfg(test)]
const BOOT: &str = include_str!("../linux/sealed.nft");

/// 把 `nft -j list table` 的结果整理成可以比较的样子：去掉句柄和版本，表名统一。
/// 表带着 dormant 标记就是没生效，返回 None。
pub fn normalize(listing: &Value, name: &str, allow_dormant: bool) -> Option<Vec<Value>> {
    let mut out = vec![];
    let mut found = false;
    for item in listing["nftables"].as_array()? {
        let Some((kind, body)) = item.as_object().and_then(|o| o.iter().next()) else { continue };
        if kind == "metainfo" {
            continue;
        }
        let mut body = body.clone();
        if kind == "table" {
            if body["name"] != name || body["family"] != "inet" {
                return None;
            }
            found = true;
            let dormant = match &body["flags"] {
                Value::Null => false,
                Value::String(f) => f == "dormant",
                Value::Array(f) => f.iter().any(|f| f == "dormant"),
                _ => return None,
            };
            if dormant && !allow_dormant {
                return None;
            }
            out.push(Value::from("table"));
            continue;
        }
        if body["table"] != name {
            return None;
        }
        if let Some(map) = body.as_object_mut() {
            map.remove("handle");
            map.insert("table".into(), TABLE.into());
        }
        out.push(serde_json::json!({ kind.as_str(): body }));
    }
    found.then_some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use aura_guard::node::Endpoint;
    use aura_guard::policy::{Network, Prefix, Uplink};
    use serde_json::json;
    use std::net::Ipv4Addr;

    const USERS: Users = Users { core: 987, networkd: Some(998) };

    fn network() -> Network {
        Network { id: "n".into(), uplinks: vec![Uplink { interface: "eth0".into(), prefixes: vec![Prefix::private(Ipv4Addr::new(192, 168, 6, 20), 24).unwrap()] }], bridges: vec!["br-1".into(), "docker0".into()] }
    }
    fn endpoint(i: u8) -> Endpoint {
        Endpoint { ip: Ipv4Addr::new(8, 8, 8, i), port: 443 }
    }

    fn text(r: &RuleSet) -> String {
        table(r, USERS, TABLE, Mode::Swap)
    }
    fn chain(s: &str, name: &str) -> String {
        s.lines().filter(|l| l.starts_with(&format!("add rule inet {TABLE} {name} "))).map(|l| format!("{l}\n")).collect()
    }

    #[test]
    fn swapping_never_deletes_the_table_or_its_chains() {
        let s = text(&RuleSet::sealed(&[], None));
        assert!(!s.contains("delete"), "删表再建会有漏包的空隙");
        for (name, _) in CHAINS {
            assert!(s.find(&format!("add chain inet {TABLE} {name} {{")).unwrap() < s.find(&format!("flush chain inet {TABLE} {name}\n")).unwrap());
        }
        assert!(s.contains("output { type filter hook output priority 100; policy drop; }") && s.contains("forward { type filter hook forward priority 100; policy drop; }"));
        assert!(table(&RuleSet::sealed(&[], None), USERS, TABLE, Mode::Rebuild).contains("delete table inet aura_isolation\nadd table inet aura_isolation\n"));
        assert!(table(&RuleSet::sealed(&[], None), USERS, SCRATCH, Mode::Scratch).starts_with("add table inet aura_isolation_check { flags dormant; }\n"));
    }

    #[test]
    fn sealed_lets_nothing_out() {
        let s = text(&RuleSet::sealed(&[], None));
        for no in ["daddr . tcp dport", "aura-iso0", "redirect", "ct state established", "987"] {
            assert!(!s.contains(no), "{no}\n{s}");
        }
        assert_eq!((chain(&s, "forward"), chain(&s, "dns"), chain(&s, "input")), Default::default(), "转发一条放行都没有");
        let lan = text(&RuleSet::sealed(&[22, 3389], Some(&network())));
        assert!(lan.contains("oifname \"eth0\" ip saddr 192.168.6.0/24 ip daddr 192.168.6.0/24 tcp sport { 22, 3389 } ct direction reply ct state established accept"));
        assert!(lan.contains("iifname { \"br-1\", \"docker0\" } oifname { \"br-1\", \"docker0\" } accept"));
        assert!(!lan.contains("aura-iso0"));
    }

    #[test]
    fn dial_only_opens_the_core_user() {
        let s = text(&RuleSet::dial(vec![endpoint(1), endpoint(2)], &[], &network()));
        assert!(s.contains("meta skuid 987 ip daddr . tcp dport { 8.8.8.1 . 443, 8.8.8.2 . 443 } accept"));
        assert!(!s.contains("redirect") && !s.contains("aura-iso0"));
    }

    #[test]
    fn full_opens_the_tun_and_hands_dns_to_the_core() {
        let s = text(&RuleSet::full(vec![endpoint(1)], "aura-iso0", &[22], &network()));
        assert!(s.contains("oifname \"aura-iso0\" meta nfproto ipv4 accept"));
        assert!(s.contains("udp dport 53 redirect to :5364") && s.contains("tcp dport 53 redirect to :5364"));
        assert!(s.contains("ip6 daddr ::1 udp dport 5364 ct status dnat accept"));
        assert!(chain(&s, "input").contains("iifname != \"lo\" udp dport 5364 drop"));
        // 内核自己的查询不转，否则会转回自己；进 TUN 的也不转
        let dns = chain(&s, "dns");
        for first in ["oifname \"lo\" return", "skuid 987 return", "oifname \"aura-iso0\" return"] {
            assert!(dns.find(first).unwrap() < dns.find("redirect").unwrap(), "{first}");
        }
    }

    #[test]
    fn without_networkd_only_root_can_renew_dhcp() {
        let s = table(&RuleSet::sealed(&[], None), Users { core: 1, networkd: None }, TABLE, Mode::Swap);
        assert!(s.contains("meta skuid 0 ip daddr { 255.255.255.255"));
    }

    #[test]
    fn the_boot_rules_use_the_same_chains_and_block() {
        for (name, hook) in CHAINS.iter().take(2) {
            assert!(BOOT.contains(&format!("add chain inet {TABLE} {name} {{ {hook} }}")), "{name}");
        }
        assert_eq!(BOOT.lines().filter(|l| l.starts_with("add rule")).collect::<Vec<_>>(), [format!("add rule inet {TABLE} output oifname \"lo\" accept")]);
    }

    fn listing(name: &str, flags: Value, prio: i64, expr: Value) -> Value {
        json!({ "nftables": [
            { "metainfo": { "version": "1.1.3" } },
            { "table": { "family": "inet", "name": name, "handle": 7, "flags": flags } },
            { "chain": { "family": "inet", "table": name, "name": "output", "handle": 1, "type": "filter", "hook": "output", "prio": prio, "policy": "drop" } },
            { "rule": { "family": "inet", "table": name, "chain": "output", "handle": 9, "expr": expr } },
        ] })
    }

    #[test]
    fn comparison_ignores_handles_but_nothing_else() {
        let want = normalize(&listing(SCRATCH, json!(["dormant"]), 100, json!([1])), SCRATCH, true);
        assert!(want.is_some());
        assert_eq!(normalize(&listing(TABLE, Value::Null, 100, json!([1])), TABLE, false), want);
        assert_ne!(normalize(&listing(TABLE, Value::Null, 101, json!([1])), TABLE, false), want, "优先级被改");
        assert_ne!(normalize(&listing(TABLE, Value::Null, 100, json!([2])), TABLE, false), want, "规则被改");
        assert_eq!(normalize(&listing(TABLE, json!(["dormant"]), 100, json!([1])), TABLE, false), None, "表被停用");
        assert_eq!(normalize(&listing(TABLE, json!("dormant"), 100, json!([1])), TABLE, false), None);
        assert_eq!(normalize(&json!({ "nftables": [] }), TABLE, false), None);
        assert_eq!(normalize(&json!({}), TABLE, false), None);
    }
}
