//! 现在的网络：能出公网的网卡、直连的私有网段，以及会冲突的东西。

use super::{from_wide, wide, TUN};
use crate::wfp::luid_name;
use aura_guard::policy::{Network, Prefix, Uplink};
use std::collections::BTreeSet;
use std::net::Ipv4Addr;
use windows_sys::Win32::Foundation::{CloseHandle, ERROR_BUFFER_OVERFLOW, INVALID_HANDLE_VALUE};
use windows_sys::Win32::NetworkManagement::IpHelper::{
    ConvertInterfaceAliasToLuid, GetAdaptersAddresses, GetBestRoute2, GAA_FLAG_INCLUDE_GATEWAYS, GAA_FLAG_SKIP_ANYCAST, GAA_FLAG_SKIP_DNS_SERVER, GAA_FLAG_SKIP_MULTICAST, IP_ADAPTER_ADDRESSES_LH, MIB_IPFORWARD_ROW2,
};
use windows_sys::Win32::NetworkManagement::Ndis::{IfOperStatusUp, NET_LUID_LH};
use windows_sys::Win32::Networking::WinSock::{AF_INET, SOCKADDR_IN, SOCKADDR_INET};
use windows_sys::Win32::System::Diagnostics::ToolHelp::{CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS};

#[derive(Debug, Clone, Default)]
pub struct Adapter {
    pub luid: u64,
    pub alias: String,
    pub description: String,
    pub kind: u32,
    pub up: bool,
    pub addresses: Vec<(Ipv4Addr, u8)>,
    pub gateways: Vec<Ipv4Addr>,
}

unsafe fn ipv4(p: *const SOCKADDR_IN) -> Option<Ipv4Addr> {
    if p.is_null() || (*p).sin_family != AF_INET {
        return None;
    }
    Some(Ipv4Addr::from((*p).sin_addr.S_un.S_addr.to_ne_bytes()))
}

pub fn adapters() -> Vec<Adapter> {
    let mut size = 32 * 1024u32;
    let flags = GAA_FLAG_INCLUDE_GATEWAYS | GAA_FLAG_SKIP_ANYCAST | GAA_FLAG_SKIP_MULTICAST | GAA_FLAG_SKIP_DNS_SERVER;
    let mut buf: Vec<u64>;
    loop {
        buf = vec![0; (size as usize).div_ceil(8)];
        let r = unsafe { GetAdaptersAddresses(u32::from(AF_INET), flags, std::ptr::null(), buf.as_mut_ptr().cast(), &mut size) };
        match r {
            0 => break,
            ERROR_BUFFER_OVERFLOW if size < 4 * 1024 * 1024 => continue,
            _ => return vec![],
        }
    }
    let mut out = vec![];
    let mut cur = buf.as_ptr().cast::<IP_ADAPTER_ADDRESSES_LH>();
    unsafe {
        while !cur.is_null() {
            let a = &*cur;
            let mut adapter = Adapter {
                luid: a.Luid.Value,
                alias: from_wide(a.FriendlyName),
                description: from_wide(a.Description),
                kind: a.IfType,
                up: a.OperStatus == IfOperStatusUp,
                ..Default::default()
            };
            let mut u = a.FirstUnicastAddress;
            while !u.is_null() {
                if let Some(ip) = ipv4((*u).Address.lpSockaddr.cast()) {
                    adapter.addresses.push((ip, (*u).OnLinkPrefixLength));
                }
                u = (*u).Next;
            }
            let mut g = a.FirstGatewayAddress;
            while !g.is_null() {
                if let Some(ip) = ipv4((*g).Address.lpSockaddr.cast()) {
                    adapter.gateways.push(ip);
                }
                g = (*g).Next;
            }
            out.push(adapter);
            cur = a.Next;
        }
    }
    out
}

pub fn network() -> Network {
    build(&adapters())
}

fn build(list: &[Adapter]) -> Network {
    let mut uplinks = vec![];
    let mut id = vec![];
    for a in list.iter().filter(|a| a.up && a.alias != TUN && !a.gateways.is_empty()) {
        let prefixes: BTreeSet<Prefix> = a.addresses.iter().filter_map(|(ip, bits)| Prefix::private(*ip, *bits)).collect();
        id.push(format!("{:x}/{:?}/{:?}", a.luid, a.addresses, a.gateways));
        uplinks.push(Uplink { interface: luid_name(a.luid), prefixes: prefixes.into_iter().collect() });
    }
    id.sort();
    uplinks.sort_by(|a, b| a.interface.cmp(&b.interface));
    Network { id: id.join(";"), uplinks, bridges: vec![] }
}

/// 隔离虚拟网卡的编号。没有、没起来、没配好地址都返回 None
pub fn tun() -> Option<u64> {
    adapters().into_iter().find(|a| a.alias == TUN && a.up && !a.addresses.is_empty()).map(|a| a.luid)
}

pub fn tun_present() -> bool {
    let mut luid: NET_LUID_LH = unsafe { std::mem::zeroed() };
    unsafe { ConvertInterfaceAliasToLuid(wide(TUN).as_ptr(), &mut luid) == 0 }
}

pub fn tun_address() -> Option<Ipv4Addr> {
    adapters().into_iter().find(|a| a.alias == TUN).and_then(|a| a.addresses.first().map(|(ip, _)| *ip))
}

/// 去这个地址走哪块网卡
pub fn best_route(to: Ipv4Addr) -> Option<u64> {
    let mut dest: SOCKADDR_INET = unsafe { std::mem::zeroed() };
    dest.Ipv4.sin_family = AF_INET;
    dest.Ipv4.sin_addr.S_un.S_addr = u32::from_ne_bytes(to.octets());
    let mut row: MIB_IPFORWARD_ROW2 = unsafe { std::mem::zeroed() };
    let mut source: SOCKADDR_INET = unsafe { std::mem::zeroed() };
    let r = unsafe { GetBestRoute2(std::ptr::null(), 0, std::ptr::null(), &dest, 0, &mut row, &mut source) };
    if r == 0 { Some(unsafe { row.InterfaceLuid.Value }) } else { None }
}

/// 别的接管：出公网走的不是有网关的真实网卡，或者开着已知的 VPN、TUN 网卡，或者普通内核还在
pub fn foreign_capture(own: &[u32]) -> Option<String> {
    let list = adapters();
    if let Some(a) = list.iter().find(|a| a.up && a.alias != TUN && tunnel(a)) {
        return Some(a.alias.clone());
    }
    if let Some(luid) = best_route(Ipv4Addr::new(1, 1, 1, 1)) {
        let via = list.iter().find(|a| a.luid == luid);
        if via.is_some_and(|a| a.alias != TUN && a.gateways.is_empty()) {
            return via.map(|a| a.alias.clone());
        }
    }
    processes().into_iter().any(|(pid, name)| name.to_ascii_lowercase().starts_with("aura-core") && !own.contains(&pid)).then(|| "AuraCore".into())
}

fn tunnel(a: &Adapter) -> bool {
    const KNOWN: &[&str] = &["wintun", "wireguard", "tap-windows", "openvpn", "tailscale", "zerotier", "meta tunnel", "sing-tun", "sing-box", "clash", "mihomo", "v2ray", "xray", "cloudflare warp"];
    let text = format!("{} {}", a.description, a.alias).to_ascii_lowercase();
    // 53 是“专有虚拟网卡”，wintun 就是这一类；131 是隧道
    matches!(a.kind, 53 | 131) && !a.addresses.is_empty() && KNOWN.iter().any(|k| text.contains(k))
}

/// 虚拟机的外部交换机：虚拟机的流量不经过本机的过滤层
pub fn conflict() -> Option<String> {
    adapters().into_iter().find(|a| a.up && !a.gateways.is_empty() && a.description.starts_with("Hyper-V Virtual Ethernet Adapter")).map(|a| format!("Hyper-V 外部交换机 {}", a.alias))
}

pub fn processes() -> Vec<(u32, String)> {
    let snap = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) };
    if snap == INVALID_HANDLE_VALUE {
        return vec![];
    }
    let mut out = vec![];
    let mut entry: PROCESSENTRY32W = unsafe { std::mem::zeroed() };
    entry.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
    let mut more = unsafe { Process32FirstW(snap, &mut entry) };
    while more != 0 {
        out.push((entry.th32ProcessID, unsafe { from_wide(entry.szExeFile.as_ptr()) }));
        more = unsafe { Process32NextW(snap, &mut entry) };
    }
    unsafe { CloseHandle(snap) };
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn adapter(luid: u64, alias: &str, ip: [u8; 4], gateway: bool) -> Adapter {
        Adapter { luid, alias: alias.into(), up: true, kind: 6, addresses: vec![(Ipv4Addr::from(ip), 24)], gateways: if gateway { vec![Ipv4Addr::new(192, 168, 6, 1)] } else { vec![] }, ..Default::default() }
    }

    #[test]
    fn only_adapters_with_a_gateway_are_uplinks() {
        let list = [adapter(5, "以太网", [192, 168, 6, 20], true), adapter(6, "vEthernet (WSL)", [172, 20, 0, 1], false), adapter(7, TUN, [198, 18, 0, 1], true)];
        let n = build(&list);
        assert_eq!(n.uplinks, [Uplink { interface: luid_name(5), prefixes: vec![Prefix::private(Ipv4Addr::new(192, 168, 6, 0), 24).unwrap()] }]);
        let mut moved = list.clone();
        moved[0].addresses = vec![(Ipv4Addr::new(192, 168, 6, 21), 24)];
        assert_ne!(build(&moved).id, n.id);
        assert!(build(&[]).uplinks.is_empty());
    }

    #[test]
    fn known_tunnels() {
        let mut a = adapter(1, "wg0", [10, 0, 0, 2], false);
        assert!(!tunnel(&a));
        a.kind = 53;
        a.description = "WireGuard Tunnel".into();
        assert!(tunnel(&a));
        a.addresses.clear();
        assert!(!tunnel(&a), "没连上的不算");
    }
}
