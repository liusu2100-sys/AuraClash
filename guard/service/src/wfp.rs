//! 把平台无关的规则翻译成 Windows 过滤平台（WFP）的过滤器。放在自己的子层里，权重最高；
//! 换规则时在一个事务里增删，阻断用的过滤器从不动，没有空隙。
//!
//! 过滤器的编号由内容算出来：内容一样编号就一样，读回编号就知道装的是什么。

use aura_guard::policy::{RuleSet, Stage};
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::net::Ipv4Addr;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, PartialOrd, Ord)]
pub enum Layer {
    /// 往外连
    ConnectV4,
    ConnectV6,
    /// 别人连进来
    AcceptV4,
    AcceptV6,
    /// 替虚拟机、WSL 转发
    ForwardV4,
    ForwardV6,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub enum Cond {
    Loopback,
    /// 程序文件（系统算出来的标识）
    App(Vec<u8>),
    /// 以 LocalSystem 身份运行
    LocalSystem,
    Protocol(u8),
    RemoteIp(Ipv4Addr),
    RemoteNet(Ipv4Addr, u8),
    RemoteNet6([u16; 8], u8),
    RemotePort(u16),
    LocalPort(u16),
    IcmpType(u16),
    /// 网卡（LUID）
    Interface(u64),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Filter {
    pub name: &'static str,
    pub layer: Layer,
    pub conds: Vec<Cond>,
    pub permit: bool,
    /// 0～15，大的先看
    pub weight: u8,
    pub life: Life,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum Life {
    /// 重启后还在
    Persistent,
    /// 系统刚启动、过滤引擎服务起来之前也在
    Boot,
    /// 重启就没了。带网卡编号、程序的放行都用它，免得重启后编号被别的网卡用上
    Volatile,
}

/// 规则里要用到、装的时候才知道的东西
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Local {
    /// 隔离内核的程序标识
    pub core: Vec<u8>,
    /// 只给自动测试用：额外放行的程序（测试用的节点）
    pub extra: Vec<Vec<u8>>,
}

const TCP: u8 = 6;
const UDP: u8 = 17;
const ICMPV6: u8 = 58;

/// 规则里的网卡写成 luid-十六进制
pub fn luid_name(luid: u64) -> String {
    format!("luid-{luid:016x}")
}

pub fn parse_luid(name: &str) -> Option<u64> {
    u64::from_str_radix(name.strip_prefix("luid-")?, 16).ok()
}

pub fn filters(rules: &RuleSet, local: &Local) -> Vec<Filter> {
    use Layer::*;
    let mut out = vec![];
    let mut add = |name, layer, conds, permit, weight, life| out.push(Filter { name, layer, conds, permit, weight, life });
    let all = [ConnectV4, ConnectV6, AcceptV4, AcceptV6];

    // —— 一直在的：阻断、回环、DHCP、邻居发现 ——
    for layer in [ConnectV4, ConnectV6, AcceptV4, AcceptV6, ForwardV4, ForwardV6] {
        add("阻断", layer, vec![], false, 0, Life::Persistent);
        add("开机阻断", layer, vec![], false, 0, Life::Boot);
    }
    for layer in all {
        add("回环", layer, vec![Cond::Loopback], true, 15, Life::Persistent);
        add("开机回环", layer, vec![Cond::Loopback], true, 15, Life::Boot);
    }
    add("DHCP", ConnectV4, vec![Cond::Protocol(UDP), Cond::LocalPort(68), Cond::RemotePort(67)], true, 12, Life::Persistent);
    add("DHCP", AcceptV4, vec![Cond::Protocol(UDP), Cond::LocalPort(68), Cond::RemotePort(67)], true, 12, Life::Persistent);
    for layer in [ConnectV6, AcceptV6] {
        for kind in 133..=136 {
            // 本地链路和组播，出不了本网段
            for (net, bits) in [([0xfe80, 0, 0, 0, 0, 0, 0, 0], 10), ([0xff02, 0, 0, 0, 0, 0, 0, 0], 16)] {
                add("邻居发现", layer, vec![Cond::Protocol(ICMPV6), Cond::IcmpType(kind), Cond::RemoteNet6(net, bits)], true, 12, Life::Persistent);
            }
        }
    }

    // —— 局域网：只许连进来，只许指定端口 ——
    for lan in &rules.lan {
        let Some(luid) = parse_luid(&lan.interface) else { continue };
        for port in &lan.ports {
            add(
                "局域网远程",
                AcceptV4,
                vec![Cond::Interface(luid), Cond::Protocol(TCP), Cond::LocalPort(*port), Cond::RemoteNet(lan.prefix.network, lan.prefix.bits)],
                true,
                11,
                Life::Volatile,
            );
        }
    }

    // —— 隔离内核连节点 ——
    if rules.stage != Stage::Sealed {
        for e in &rules.endpoints {
            add(
                "节点",
                ConnectV4,
                vec![Cond::App(local.core.clone()), Cond::LocalSystem, Cond::Protocol(TCP), Cond::RemoteIp(e.ip), Cond::RemotePort(e.port)],
                true,
                14,
                Life::Volatile,
            );
        }
        for app in &local.extra {
            for layer in [ConnectV4, AcceptV4] {
                add("测试节点", layer, vec![Cond::App(app.clone())], true, 13, Life::Volatile);
            }
        }
    }

    // —— 普通程序走虚拟网卡 ——
    if rules.stage == Stage::Full {
        if let Some(luid) = rules.tun.as_deref().and_then(parse_luid) {
            add("虚拟网卡", ConnectV4, vec![Cond::Interface(luid)], true, 13, Life::Volatile);
        }
    }
    out
}

/// 过滤器的编号：内容的摘要
pub fn key(filter: &Filter) -> [u8; 16] {
    let text = serde_json::to_vec(filter).unwrap_or_default();
    let digest = Sha256::digest([b"aura-isolation-1:".as_slice(), &text].concat());
    let mut out = [0u8; 16];
    out.copy_from_slice(&digest[..16]);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use aura_guard::node::Endpoint;
    use aura_guard::policy::{Network, Prefix, Uplink};
    use std::collections::BTreeSet;

    fn local() -> Local {
        Local { core: b"core".to_vec(), extra: vec![] }
    }
    fn network() -> Network {
        Network { id: "n".into(), uplinks: vec![Uplink { interface: luid_name(5), prefixes: vec![Prefix::private(Ipv4Addr::new(192, 168, 6, 20), 24).unwrap()] }], bridges: vec![] }
    }
    fn endpoint() -> Endpoint {
        Endpoint { ip: Ipv4Addr::new(8, 8, 8, 8), port: 443 }
    }
    fn full() -> RuleSet {
        RuleSet::full(vec![endpoint()], &luid_name(9), &[22, 3389], &network())
    }

    #[test]
    fn names_survive_the_rule_check() {
        assert_eq!(parse_luid(&luid_name(0x6008001000000)), Some(0x6008001000000));
        assert_eq!((parse_luid("eth0"), parse_luid("luid-xyz")), (None, None));
        assert!(full().check(Default::default()).is_ok(), "网卡名要过引擎的检查");
    }

    #[test]
    fn every_layer_is_blocked_at_every_stage_and_survives_a_reboot() {
        for rules in [RuleSet::sealed(&[], None), RuleSet::dial(vec![endpoint()], &[], &network()), full()] {
            let list = filters(&rules, &local());
            for layer in [Layer::ConnectV4, Layer::ConnectV6, Layer::AcceptV4, Layer::AcceptV6, Layer::ForwardV4, Layer::ForwardV6] {
                for life in [Life::Persistent, Life::Boot] {
                    assert!(list.iter().any(|f| f.layer == layer && !f.permit && f.conds.is_empty() && f.life == life), "{layer:?} {life:?}");
                }
            }
            // 没有条件的放行一条都不能有，转发一条放行都没有
            assert!(!list.iter().any(|f| f.permit && f.conds.is_empty()));
            assert!(!list.iter().any(|f| f.permit && matches!(f.layer, Layer::ForwardV4 | Layer::ForwardV6)));
        }
    }

    #[test]
    fn sealed_permits_only_loopback_dhcp_and_neighbours() {
        let names: BTreeSet<&str> = filters(&RuleSet::sealed(&[], None), &local()).iter().filter(|f| f.permit).map(|f| f.name).collect();
        assert_eq!(names, BTreeSet::from(["回环", "开机回环", "DHCP", "邻居发现"]));
    }

    #[test]
    fn the_core_rule_needs_the_program_the_account_and_the_endpoint() {
        let list = filters(&RuleSet::dial(vec![endpoint()], &[], &network()), &local());
        let core: Vec<&Filter> = list.iter().filter(|f| f.name == "节点").collect();
        assert_eq!(core.len(), 1);
        assert_eq!(core[0].conds, [Cond::App(b"core".to_vec()), Cond::LocalSystem, Cond::Protocol(6), Cond::RemoteIp(Ipv4Addr::new(8, 8, 8, 8)), Cond::RemotePort(443)]);
        assert!(!list.iter().any(|f| f.name == "虚拟网卡"));
        assert_eq!(filters(&full(), &local()).iter().filter(|f| f.name == "虚拟网卡").map(|f| f.conds.clone()).collect::<Vec<_>>(), [vec![Cond::Interface(9)]]);
    }

    #[test]
    fn lan_only_comes_in_on_the_chosen_ports() {
        let list = filters(&full(), &local());
        let lan: Vec<&Filter> = list.iter().filter(|f| f.name == "局域网远程").collect();
        assert_eq!(lan.len(), 2);
        assert!(lan.iter().all(|f| f.layer == Layer::AcceptV4 && f.conds.contains(&Cond::Interface(5)) && f.conds.contains(&Cond::RemoteNet(Ipv4Addr::new(192, 168, 6, 0), 24))));
    }

    #[test]
    fn rules_tied_to_a_network_card_do_not_outlive_a_reboot() {
        for f in filters(&full(), &local()) {
            let tied = f.conds.iter().any(|c| matches!(c, Cond::Interface(_) | Cond::App(_)));
            assert_eq!(tied, f.life == Life::Volatile, "{f:?}");
        }
    }

    #[test]
    fn keys_identify_the_content_and_never_collide() {
        let list = filters(&full(), &local());
        let keys: BTreeSet<[u8; 16]> = list.iter().map(key).collect();
        assert_eq!(keys.len(), list.len());
        // 换了虚拟网卡、换了内核程序，编号都变，旧的会被删掉
        let other = filters(&RuleSet::full(vec![endpoint()], &luid_name(10), &[22, 3389], &network()), &local());
        assert_ne!(keys, other.iter().map(key).collect());
        // 换阶段时阻断的编号不变，不会删了再加
        let sealed: BTreeSet<[u8; 16]> = filters(&RuleSet::sealed(&[], None), &local()).iter().map(key).collect();
        assert!(sealed.is_subset(&keys));
    }
}
