//! 现在的网络：物理网卡和它直连的私有网段，以及会和隔离冲突的别的 VPN、TUN。
//! 每秒都要看网卡，所以直接用 getifaddrs，不调用外部命令。

use super::run;
use aura_guard::policy::{Network, Prefix, Uplink};
use std::collections::{BTreeMap, BTreeSet};
use std::ffi::CStr;
use std::net::Ipv4Addr;

/// 不算出口的网卡：回环、隧道、VPN、AirDrop 之类的点对点无线
const VIRTUAL: [&str; 9] = ["lo", "utun", "ipsec", "ppp", "gif", "stf", "awdl", "llw", "anpi"];

pub fn physical(name: &str) -> bool {
    !VIRTUAL.iter().any(|p| name.starts_with(p))
}

/// 网卡 → (地址, 掩码位数)
fn addresses() -> BTreeMap<String, BTreeSet<(Ipv4Addr, u8)>> {
    let mut out: BTreeMap<String, BTreeSet<(Ipv4Addr, u8)>> = BTreeMap::new();
    let mut list: *mut libc::ifaddrs = std::ptr::null_mut();
    if unsafe { libc::getifaddrs(&mut list) } != 0 {
        return out;
    }
    let mut cur = list;
    while !cur.is_null() {
        let item = unsafe { &*cur };
        cur = item.ifa_next;
        let up = item.ifa_flags & (libc::IFF_UP | libc::IFF_RUNNING) as u32 == (libc::IFF_UP | libc::IFF_RUNNING) as u32;
        if !up || item.ifa_addr.is_null() || item.ifa_netmask.is_null() || unsafe { (*item.ifa_addr).sa_family } as i32 != libc::AF_INET {
            continue;
        }
        let read = |p: *const libc::sockaddr| Ipv4Addr::from(u32::from_be(unsafe { (*(p as *const libc::sockaddr_in)).sin_addr.s_addr }));
        let (addr, mask) = (read(item.ifa_addr), read(item.ifa_netmask));
        let name = unsafe { CStr::from_ptr(item.ifa_name) }.to_string_lossy().into_owned();
        out.entry(name).or_default().insert((addr, u32::from(mask).leading_ones() as u8));
    }
    unsafe { libc::freeifaddrs(list) };
    out
}

pub fn network() -> Network {
    build(&addresses())
}

fn build(addresses: &BTreeMap<String, BTreeSet<(Ipv4Addr, u8)>>) -> Network {
    let mut id = vec![];
    let mut uplinks = vec![];
    for (name, list) in addresses.iter().filter(|(n, _)| physical(n)) {
        let mut prefixes: Vec<Prefix> = list.iter().filter_map(|(ip, bits)| Prefix::private(*ip, *bits)).collect();
        prefixes.sort();
        prefixes.dedup();
        if prefixes.is_empty() {
            continue;
        }
        // 地址变了（换了网络、重新拿了地址）也算网络变了
        id.push(format!("{name}={}", list.iter().map(|(ip, bits)| format!("{ip}/{bits}")).collect::<Vec<_>>().join(",")));
        uplinks.push(Uplink { interface: name.clone(), prefixes });
    }
    Network { id: id.join(";"), uplinks, bridges: vec![] }
}

/// `netstat -rn -f inet` 里能接管全部公网的路由：默认路由或两条半边路由，挂在虚拟网卡上
pub fn capturing(output: &str, ours: Option<&str>) -> Option<String> {
    output.lines().find_map(|line| {
        let f: Vec<&str> = line.split_whitespace().collect();
        let (dest, netif) = (*f.first()?, *f.get(3)?);
        let wide = matches!(dest, "default" | "0/1" | "0.0.0.0/1" | "128.0/1" | "128.0.0.0/1");
        (wide && !physical(netif) && !netif.starts_with("lo") && Some(netif) != ours).then(|| netif.to_string())
    })
}

/// 别的 VPN、TUN（包括 AuraClash 普通模式的 TUN）在接管公网
pub fn foreign_capture(ours: Option<&str>) -> Option<String> {
    let out = run::check("netstat", &["-rn", "-f", "inet"], None).ok()?;
    capturing(&String::from_utf8_lossy(&out), ours).map(|name| format!("虚拟网卡 {name} 正在接管公网"))
}

/// 开启前的检查：只拦系统 VPN（ipsec、ppp），它们不会自己消失。
/// utun 上的接管可能就是 AuraClash 普通模式的 TUN，开启流程会先停掉它，等启动隔离内核前再查（foreign_capture），和 Linux 一样
pub fn conflict() -> Option<String> {
    let out = run::check("netstat", &["-rn", "-f", "inet"], None).ok()?;
    system_vpn(&String::from_utf8_lossy(&out)).map(|name| format!("系统 VPN（{name}）正在接管公网，请先断开"))
}

pub fn system_vpn(table: &str) -> Option<String> {
    capturing(table, None).filter(|name| !name.starts_with("utun"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn addrs(list: &[(&str, [u8; 4], u8)]) -> BTreeMap<String, BTreeSet<(Ipv4Addr, u8)>> {
        let mut out: BTreeMap<String, BTreeSet<(Ipv4Addr, u8)>> = BTreeMap::new();
        for (n, ip, bits) in list {
            out.entry(n.to_string()).or_default().insert((Ipv4Addr::from(*ip), *bits));
        }
        out
    }

    #[test]
    fn only_private_networks_on_real_interfaces_count() {
        let n = build(&addrs(&[("en0", [192, 168, 6, 20], 24), ("lo0", [127, 0, 0, 1], 8), ("utun4", [198, 18, 0, 1], 30), ("en1", [8, 8, 8, 8], 24), ("bridge100", [192, 168, 2, 1], 24)]));
        let names: Vec<&str> = n.uplinks.iter().map(|u| u.interface.as_str()).collect();
        assert_eq!(names, vec!["bridge100", "en0"], "公网地址和虚拟网卡不算");
        assert_eq!(n.uplinks[1].prefixes, vec![Prefix::private(Ipv4Addr::new(192, 168, 6, 0), 24).unwrap()]);
    }

    #[test]
    fn identity_changes_with_the_address() {
        let a = build(&addrs(&[("en0", [192, 168, 6, 20], 24)]));
        let b = build(&addrs(&[("en0", [192, 168, 6, 21], 24)]));
        assert_ne!(a.id, b.id);
        assert_eq!(a.id, build(&addrs(&[("en0", [192, 168, 6, 20], 24), ("utun9", [198, 18, 0, 1], 30)])).id, "虚拟网卡不影响");
        assert!(build(&addrs(&[])).uplinks.is_empty());
    }

    #[test]
    fn finds_other_tunnels_taking_over_the_internet() {
        let table = "Routing tables\n\nInternet:\nDestination        Gateway            Flags               Netif Expire\ndefault            192.168.6.1        UGScg                 en0       \n127                127.0.0.1          UCS                   lo0       \n";
        assert_eq!(capturing(table, None), None);
        let vpn = format!("{table}0/1                198.18.0.1         UGSc                utun4\n");
        assert_eq!(capturing(&vpn, None).as_deref(), Some("utun4"));
        assert_eq!(capturing(&vpn, Some("utun4")), None, "自己的不算");
        let ipsec = format!("{table}default            link#20            UCSIg              ipsec0\n");
        assert_eq!(capturing(&ipsec, None).as_deref(), Some("ipsec0"));
        // 开启前只拦系统 VPN；utun 上的（可能是普通模式的 TUN）等启动隔离内核前再查
        assert_eq!(system_vpn(&ipsec).as_deref(), Some("ipsec0"));
        assert_eq!(system_vpn(&vpn), None);
    }
}
