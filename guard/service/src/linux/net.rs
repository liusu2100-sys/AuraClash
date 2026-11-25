//! 现在的网络：物理网卡、直连的私有网段、容器网桥，以及会和隔离冲突的东西。
//! 每秒都要看，所以直接读 /proc 和 /sys，不调用外部命令。

use super::{run, TUN};
use aura_guard::policy::{Network, Prefix, Uplink};
use std::collections::{BTreeMap, BTreeSet};
use std::ffi::CStr;
use std::fs;
use std::net::Ipv4Addr;
use std::path::Path;

const SYS: &str = "/sys/class/net";
const IFF_TUN: u32 = 0x1;

fn sys(name: &str, file: &str) -> Option<String> {
    fs::read_to_string(format!("{SYS}/{name}/{file}")).ok().map(|s| s.trim().to_string())
}

fn has(name: &str, file: &str) -> bool {
    Path::new(&format!("{SYS}/{name}/{file}")).exists()
}

pub fn links() -> Vec<String> {
    let mut out: Vec<String> = fs::read_dir(SYS).map(|d| d.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect()).unwrap_or_default();
    out.sort();
    out
}

/// 连着本机容器、没有物理网口的网桥。放行它们不会让流量出本机
pub fn bridges() -> Vec<String> {
    links()
        .into_iter()
        .filter(|name| has(name, "bridge"))
        .filter(|name| {
            let ports = fs::read_dir(format!("{SYS}/{name}/brif")).map(|d| d.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect::<Vec<_>>()).unwrap_or_default();
            ports.iter().all(|p| is_local_port(p))
        })
        .collect()
}

fn typed(name: &str) -> bool {
    sys(name, "uevent").unwrap_or_default().contains("DEVTYPE=")
}

/// 叠在别的网卡上面（macvlan、ipvlan、VLAN、bond）。veth 的对端不算
fn stacked(name: &str) -> bool {
    fs::read_dir(format!("{SYS}/{name}")).is_ok_and(|d| d.flatten().any(|e| e.file_name().to_string_lossy().starts_with("lower_")))
}

/// 网桥上的口：只认 veth 和虚拟机的 tap。别的（物理网卡、VLAN、bond、macvlan、隧道）都当成能出去的
fn is_local_port(name: &str) -> bool {
    if has(name, "device") || typed(name) || stacked(name) {
        return false;
    }
    // veth 的 iflink 指向对端，tap 有 tun_flags
    has(name, "tun_flags") || sys(name, "iflink") != sys(name, "ifindex")
}

/// /proc/net/route 里的一行
#[derive(Debug, Clone, PartialEq)]
pub struct RouteLine {
    pub interface: String,
    pub destination: Ipv4Addr,
    pub gateway: Ipv4Addr,
    pub bits: u8,
}

/// 主路由表。地址按本机字节序的十六进制写
pub fn parse_routes(text: &str) -> Vec<RouteLine> {
    let addr = |v: &str| u32::from_str_radix(v, 16).ok().map(|n| Ipv4Addr::from(n.to_ne_bytes()));
    text.lines()
        .skip(1)
        .filter_map(|line| {
            let f: Vec<&str> = line.split_whitespace().collect();
            let (interface, destination, gateway, flags, mask) = (*f.first()?, addr(f.get(1)?)?, addr(f.get(2)?)?, u32::from_str_radix(f.get(3)?, 16).ok()?, addr(f.get(7)?)?);
            // 1 表示在用，0x200 是拒绝路由
            (flags & 1 != 0 && flags & 0x200 == 0).then(|| RouteLine { interface: interface.into(), destination, gateway, bits: u32::from(mask).leading_ones() as u8 })
        })
        .collect()
}

fn addresses() -> BTreeMap<String, BTreeSet<Ipv4Addr>> {
    let mut out: BTreeMap<String, BTreeSet<Ipv4Addr>> = BTreeMap::new();
    let mut head: *mut libc::ifaddrs = std::ptr::null_mut();
    if unsafe { libc::getifaddrs(&mut head) } != 0 {
        return out;
    }
    let mut cur = head;
    while !cur.is_null() {
        let entry = unsafe { &*cur };
        if !entry.ifa_addr.is_null() && i32::from(unsafe { (*entry.ifa_addr).sa_family }) == libc::AF_INET {
            let name = unsafe { CStr::from_ptr(entry.ifa_name) }.to_string_lossy().into_owned();
            let sin = unsafe { &*entry.ifa_addr.cast::<libc::sockaddr_in>() };
            out.entry(name).or_default().insert(Ipv4Addr::from(sin.sin_addr.s_addr.to_ne_bytes()));
        }
        cur = entry.ifa_next;
    }
    unsafe { libc::freeifaddrs(head) };
    out
}

/// 能出公网的网卡：真实硬件、VLAN、bond，以及默认路由走的那块（虚拟机、容器里的网卡没有硬件信息）
pub fn network() -> Network {
    let routes = parse_routes(&fs::read_to_string("/proc/net/route").unwrap_or_default());
    let addresses = addresses();
    build(&routes, &addresses, &bridges(), |name| {
        let kind = sys(name, "uevent").unwrap_or_default();
        has(name, "device") || has(name, "bonding") || kind.contains("DEVTYPE=vlan")
    })
}

fn build(routes: &[RouteLine], addresses: &BTreeMap<String, BTreeSet<Ipv4Addr>>, bridges: &[String], physical: impl Fn(&str) -> bool) -> Network {
    let mut uplinks: BTreeMap<String, BTreeSet<Prefix>> = BTreeMap::new();
    let mut id = String::new();
    for r in routes {
        let name = &r.interface;
        if name == TUN || name == "lo" || bridges.contains(name) {
            continue;
        }
        let default = r.bits == 0;
        if !default && !physical(name) && !routes.iter().any(|d| d.bits == 0 && &d.interface == name) {
            continue;
        }
        let entry = uplinks.entry(name.clone()).or_default();
        if r.gateway.is_unspecified() && r.bits > 0 {
            entry.extend(Prefix::private(r.destination, r.bits));
        }
        id.push_str(&format!("{name}/{}/{}/{};", r.destination, r.bits, r.gateway));
    }
    for (name, list) in addresses.iter().filter(|(n, _)| uplinks.contains_key(*n)) {
        id.push_str(&format!("{name}={list:?};"));
    }
    id.push_str(&bridges.join(","));
    // 没有默认路由就当没有网络
    let online = routes.iter().any(|r| r.bits == 0 && uplinks.contains_key(&r.interface));
    Network {
        id,
        uplinks: if online { uplinks.into_iter().map(|(interface, prefixes)| Uplink { interface, prefixes: prefixes.into_iter().collect() }).collect() } else { vec![] },
        bridges: bridges.to_vec(),
    }
}

/// 别的接管：TUN 网卡、WireGuard、普通的 AuraCore。返回它的名字
pub fn foreign_capture(core_user: u32) -> Option<String> {
    for name in links() {
        if name == TUN {
            continue;
        }
        let flags = sys(&name, "tun_flags").and_then(|f| u32::from_str_radix(f.trim_start_matches("0x"), 16).ok());
        // tap 一般是虚拟机的，接在网桥上；单独的 tap 可能是 VPN
        let tap_on_bridge = flags.is_some_and(|f| f & IFF_TUN == 0) && has(&name, "master");
        if flags.is_some() && !tap_on_bridge {
            return Some(name);
        }
        if sys(&name, "uevent").is_some_and(|u| u.contains("DEVTYPE=wireguard")) {
            return Some(name);
        }
    }
    other_core(core_user).then(|| "AuraCore".into())
}

/// 除了隔离内核以外，还有没有 AuraCore 在跑
fn other_core(core_user: u32) -> bool {
    use std::os::unix::fs::MetadataExt;
    let Ok(dir) = fs::read_dir("/proc") else { return false };
    dir.flatten().any(|e| {
        let name = e.file_name();
        if !name.to_string_lossy().bytes().all(|b| b.is_ascii_digit()) {
            return false;
        }
        let exe = fs::read_link(e.path().join("exe")).unwrap_or_default();
        let is_core = exe.file_name().is_some_and(|n| n.to_string_lossy().starts_with("aura-core"));
        is_core && e.metadata().is_ok_and(|m| m.uid() != core_user)
    })
}

/// 不兼容的网络：绕过 netfilter 输出钩子，或者另一套隔离
pub fn conflict() -> Option<String> {
    for name in links() {
        // macvlan、ipvlan 没有 DEVTYPE，只能从“叠在别的网卡上面”认出来
        if stacked(&name) && !typed(&name) && !has(&name, "bonding") {
            return Some(format!("macvlan 或 ipvlan 网卡 {name}"));
        }
    }
    // 放进容器里的看不到，问 Docker。它们的流量不经过本机的输出和转发钩子
    if Path::new("/run/docker.sock").exists() && run::exists("docker") {
        let drivers = run::check("docker", &["--host", "unix:///run/docker.sock", "network", "ls", "--format", "{{.Driver}}"], None).unwrap_or_default();
        if String::from_utf8_lossy(&drivers).lines().any(|d| matches!(d.trim(), "macvlan" | "ipvlan")) {
            return Some("Docker 的 macvlan 或 ipvlan 网络".into());
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    const ROUTES: &str = "Iface\tDestination\tGateway \tFlags\tRefCnt\tUse\tMetric\tMask\t\tMTU\tWindow\tIRTT\n\
        eth0\t00000000\t0106A8C0\t0003\t0\t0\t100\t00000000\t0\t0\t0\n\
        eth0\t0006A8C0\t00000000\t0001\t0\t0\t100\t00FFFFFF\t0\t0\t0\n\
        docker0\t000011AC\t00000000\t0001\t0\t0\t0\t0000FFFF\t0\t0\t0\n\
        veth9\t0000FEA9\t00000000\t0001\t0\t0\t0\t0000FFFF\t0\t0\t0\n\
        eth0\t0000000A\t0106A8C0\t0003\t0\t0\t0\t000000FF\t0\t0\t0\n\
        eth0\t00000008\t00000000\t0200\t0\t0\t0\t000000FF\t0\t0\t0\n";

    #[test]
    fn reads_the_main_route_table() {
        let r = parse_routes(ROUTES);
        assert_eq!(r[0], RouteLine { interface: "eth0".into(), destination: Ipv4Addr::UNSPECIFIED, gateway: Ipv4Addr::new(192, 168, 6, 1), bits: 0 });
        assert_eq!(r[1], RouteLine { interface: "eth0".into(), destination: Ipv4Addr::new(192, 168, 6, 0), gateway: Ipv4Addr::UNSPECIFIED, bits: 24 });
        assert_eq!(r.len(), 5, "拒绝路由不算");
        assert!(parse_routes("").is_empty() && parse_routes("x\ny z\n").is_empty());
    }

    #[test]
    fn only_connected_private_networks_on_real_uplinks_count() {
        let n = build(&parse_routes(ROUTES), &BTreeMap::new(), &["docker0".into()], |n| n == "eth0");
        // 10.0.0.0/8 经网关可达，不是直连，不算局域网
        assert_eq!(n.uplinks, [Uplink { interface: "eth0".into(), prefixes: vec![Prefix::private(Ipv4Addr::new(192, 168, 6, 0), 24).unwrap()] }]);
        assert_eq!(n.bridges, ["docker0"]);
        // 虚拟机里的网卡没有硬件信息，但默认路由走它
        assert_eq!(build(&parse_routes(ROUTES), &BTreeMap::new(), &[], |_| false).uplinks[0].interface, "eth0");
        // 没有默认路由就是没有网络
        let offline: Vec<RouteLine> = parse_routes(ROUTES).into_iter().filter(|r| r.bits > 0).collect();
        assert!(build(&offline, &BTreeMap::new(), &[], |n| n == "eth0").uplinks.is_empty());
    }

    #[test]
    fn identity_changes_with_address_and_gateway() {
        let routes = parse_routes(ROUTES);
        let with = |ip: [u8; 4]| build(&routes, &BTreeMap::from([("eth0".to_string(), BTreeSet::from([Ipv4Addr::from(ip)]))]), &[], |n| n == "eth0").id;
        assert_ne!(with([192, 168, 6, 2]), with([192, 168, 6, 3]));
        let mut other = routes.clone();
        other[0].gateway = Ipv4Addr::new(192, 168, 6, 254);
        assert_ne!(build(&other, &BTreeMap::new(), &[], |n| n == "eth0").id, build(&routes, &BTreeMap::new(), &[], |n| n == "eth0").id);
        // 自己的 TUN、容器的 veth 变化不算换网
        let mut own = routes.clone();
        own.push(RouteLine { interface: TUN.into(), destination: Ipv4Addr::new(198, 18, 0, 0), gateway: Ipv4Addr::UNSPECIFIED, bits: 30 });
        assert_eq!(build(&own, &BTreeMap::new(), &[], |n| n == "eth0").id, build(&routes, &BTreeMap::new(), &[], |n| n == "eth0").id);
    }
}
