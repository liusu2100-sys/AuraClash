//! 阻断规则的平台无关描述。各平台后端把 [`RuleSet`] 原子地翻译成系统规则，并能读回比对。
//!
//! 不管哪个阶段都允许：回环、DHCP、IPv6 邻居发现，以及 `lan` 里的回包。其他出站一律拒绝，IPv6 公网也拒绝。

use crate::node::{public_ipv4, Endpoint, Limits, Node};
use crate::protocol::{Code, Failure, LanInput, SuspendReason};
use serde::{Deserialize, Serialize};
use std::net::Ipv4Addr;

pub const MAX_LAN_PORTS: usize = 8;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Policy {
    pub version: u64,
    pub nodes: Vec<Node>,
    pub lan_ports: Vec<u16>,
    pub not_after: Option<i64>,
    pub suspended: Option<SuspendReason>,
}

impl Policy {
    pub fn endpoints(&self) -> Vec<Endpoint> {
        let mut out: Vec<Endpoint> = self.nodes.iter().map(|n| n.endpoint).collect();
        out.sort();
        out.dedup();
        out
    }
}

pub fn lan_ports(input: &LanInput) -> Result<Vec<u16>, Failure> {
    let mut ports = input.ports.clone();
    ports.sort_unstable();
    ports.dedup();
    if ports.len() > MAX_LAN_PORTS || ports.contains(&0) {
        return Err(Failure::with(Code::LanRejected, "局域网远程端口最多 8 个"));
    }
    Ok(ports)
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
pub struct Prefix {
    pub network: Ipv4Addr,
    pub bits: u8,
}

impl Prefix {
    /// 只接受私有网段，并归一化到网络地址
    pub fn private(ip: Ipv4Addr, bits: u8) -> Option<Prefix> {
        if !(8..=32).contains(&bits) {
            return None;
        }
        let mask = u32::MAX << (32 - u32::from(bits));
        let network = Ipv4Addr::from(u32::from(ip) & mask);
        let inside = |base: [u8; 4], len: u8| bits >= len && u32::from(network) & (u32::MAX << (32 - u32::from(len))) == u32::from(Ipv4Addr::from(base));
        (inside([10, 0, 0, 0], 8) || inside([172, 16, 0, 0], 12) || inside([192, 168, 0, 0], 16) || inside([169, 254, 0, 0], 16)).then_some(Prefix { network, bits })
    }
}

/// 一块物理网卡和它直连的私有网段
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Uplink {
    pub interface: String,
    pub prefixes: Vec<Prefix>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct Network {
    /// 网卡、地址、网关变化时跟着变
    pub id: String,
    pub uplinks: Vec<Uplink>,
    /// 只连着本机容器、没有物理网口的网桥（Linux）。容器之间、主机和容器之间照常，容器上网也只能走 TUN
    #[serde(default)]
    pub bridges: Vec<String>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum Stage {
    /// 公网全断
    Sealed,
    /// 只许隔离内核连批准的节点，TUN 还没建好
    Dial,
    /// 再允许普通程序走 TUN
    Full,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct LanRule {
    pub interface: String,
    pub prefix: Prefix,
    pub ports: Vec<u16>,
}

/// 一整套规则。后端必须整套替换，不能先删后加
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct RuleSet {
    pub stage: Stage,
    /// 只对隔离内核的系统用户（或程序身份）放行，只放行 TCP
    pub endpoints: Vec<Endpoint>,
    pub tun: Option<String>,
    /// 只放行本机这些端口发出的回包，不许主动连局域网
    pub lan: Vec<LanRule>,
    #[serde(default)]
    pub bridges: Vec<String>,
}

fn safe_name(v: &str) -> bool {
    !v.is_empty() && v.len() <= 64 && v.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
}

impl RuleSet {
    /// 只留基本通信和局域网回包
    pub fn sealed(lan_ports: &[u16], network: Option<&Network>) -> RuleSet {
        RuleSet { stage: Stage::Sealed, endpoints: vec![], tun: None, lan: lan_rules(lan_ports, network), bridges: network.map(|n| n.bridges.clone()).unwrap_or_default() }
    }

    pub fn dial(endpoints: Vec<Endpoint>, lan_ports: &[u16], network: &Network) -> RuleSet {
        RuleSet { stage: Stage::Dial, endpoints, tun: None, lan: lan_rules(lan_ports, Some(network)), bridges: network.bridges.clone() }
    }

    pub fn full(endpoints: Vec<Endpoint>, tun: &str, lan_ports: &[u16], network: &Network) -> RuleSet {
        RuleSet { stage: Stage::Full, endpoints, tun: Some(tun.into()), lan: lan_rules(lan_ports, Some(network)), bridges: network.bridges.clone() }
    }

    /// 翻译成系统规则之前的最后检查：名字不会注入规则文本，地址都是公网
    pub fn check(&self, limits: Limits) -> Result<(), Failure> {
        let names = self.tun.iter().chain(self.lan.iter().map(|l| &l.interface)).chain(&self.bridges);
        let shape = match self.stage {
            Stage::Sealed => self.endpoints.is_empty() && self.tun.is_none(),
            Stage::Dial => !self.endpoints.is_empty() && self.tun.is_none(),
            Stage::Full => !self.endpoints.is_empty() && self.tun.is_some(),
        };
        let ok = shape
            && names.clone().all(|n| safe_name(n))
            && self.endpoints.iter().all(|e| e.port > 0 && (public_ipv4(e.ip) || (limits.allow_loopback && e.ip.is_loopback())))
            && self.lan.iter().all(|l| Prefix::private(l.prefix.network, l.prefix.bits) == Some(l.prefix) && !l.ports.is_empty() && l.ports.len() <= MAX_LAN_PORTS);
        if ok { Ok(()) } else { Err(Failure::with(Code::RulesFailed, "规则内容不合法")) }
    }
}

fn lan_rules(ports: &[u16], network: Option<&Network>) -> Vec<LanRule> {
    let Some(network) = network.filter(|_| !ports.is_empty()) else { return vec![] };
    let mut out = vec![];
    for uplink in &network.uplinks {
        for prefix in &uplink.prefixes {
            out.push(LanRule { interface: uplink.interface.clone(), prefix: *prefix, ports: ports.to_vec() });
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn network() -> Network {
        Network { id: "n1".into(), uplinks: vec![Uplink { interface: "en0".into(), prefixes: vec![Prefix::private(Ipv4Addr::new(192, 168, 6, 20), 24).unwrap()] }], bridges: vec!["docker0".into()] }
    }

    #[test]
    fn only_private_prefixes_are_accepted() {
        assert_eq!(Prefix::private(Ipv4Addr::new(192, 168, 6, 20), 24), Some(Prefix { network: Ipv4Addr::new(192, 168, 6, 0), bits: 24 }));
        assert!(Prefix::private(Ipv4Addr::new(10, 1, 2, 3), 8).is_some());
        for (ip, bits) in [([8, 8, 8, 8], 24), ([192, 168, 0, 1], 15), ([172, 32, 0, 1], 16), ([0, 0, 0, 0], 0), ([10, 0, 0, 0], 7), ([10, 0, 0, 1], 33)] {
            assert_eq!(Prefix::private(Ipv4Addr::from(ip), bits), None, "{ip:?}/{bits}");
        }
    }

    #[test]
    fn lan_is_limited_to_connected_networks_and_ports() {
        let sealed = RuleSet::sealed(&[22, 5900], Some(&network()));
        assert_eq!(sealed.lan.len(), 1);
        assert_eq!(sealed.lan[0].ports, vec![22, 5900]);
        assert!(RuleSet::sealed(&[], Some(&network())).lan.is_empty(), "没选端口就不放行");
        assert!(RuleSet::sealed(&[22], None).lan.is_empty(), "不知道网段就不放行");
        assert!(lan_ports(&LanInput { ports: (1..=9).collect() }).is_err());
        assert!(lan_ports(&LanInput { ports: vec![0] }).is_err());
        assert_eq!(lan_ports(&LanInput { ports: vec![22, 22, 3389] }).unwrap(), vec![22, 3389]);
    }

    #[test]
    fn rule_sets_are_checked_before_they_reach_the_system() {
        let e = Endpoint { ip: Ipv4Addr::new(8, 8, 8, 8), port: 443 };
        let ok = RuleSet::full(vec![e], "utun7", &[22], &network());
        assert!(ok.check(Limits::default()).is_ok());
        for bad in [
            RuleSet { tun: Some("utun7\npass all".into()), ..ok.clone() },
            RuleSet { tun: None, ..ok.clone() },
            RuleSet { endpoints: vec![], ..ok.clone() },
            RuleSet { endpoints: vec![Endpoint { ip: Ipv4Addr::new(192, 168, 1, 1), port: 1 }], ..ok.clone() },
            RuleSet { endpoints: vec![Endpoint { port: 0, ..e }], ..ok.clone() },
            RuleSet { stage: Stage::Sealed, ..ok.clone() },
            RuleSet { bridges: vec!["docker0 accept".into()], ..ok.clone() },
            RuleSet { lan: vec![LanRule { interface: "en0".into(), prefix: Prefix { network: Ipv4Addr::new(8, 0, 0, 0), bits: 8 }, ports: vec![22] }], ..ok.clone() },
            RuleSet { lan: vec![LanRule { interface: "en0; pass".into(), prefix: network().uplinks[0].prefixes[0], ports: vec![22] }], ..ok },
        ] {
            assert!(bad.check(Limits::default()).is_err(), "{bad:?}");
        }
        assert!(RuleSet::sealed(&[], None).check(Limits::default()).is_ok());
    }
}
