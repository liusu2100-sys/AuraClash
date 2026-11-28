//! 由服务建 utun 并配好地址，再把描述符交给隔离内核：内核进程不需要任何特权。
//! utun 不是持久的，所有拿着描述符的进程都退出后自动消失，挂在它上面的路由也跟着没了。

use std::ffi::CStr;
use std::io;
use std::net::{Ipv4Addr, UdpSocket};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};

/// 和内核配置里 TUN 的默认地址一致（198.18.0.1/30）
pub const ADDRESS: Ipv4Addr = Ipv4Addr::new(198, 18, 0, 1);
/// 系统 DNS 指向它：经路由进 utun，由内核接住
pub const DNS: Ipv4Addr = Ipv4Addr::new(198, 18, 0, 2);
const NETMASK: Ipv4Addr = Ipv4Addr::new(255, 255, 255, 252);
pub const MTU: u32 = 1400;

const CONTROL: &[u8] = b"com.apple.net.utun_control";
/// _IOW('i', 52, struct ifreq)
const SIOCSIFMTU: libc::c_ulong = 0x8020_6934;
/// _IOW('i', 26, struct ifaliasreq)
const SIOCAIFADDR: libc::c_ulong = 0x8040_691a;
const _: () = assert!(std::mem::size_of::<libc::ifreq>() == 32 && std::mem::size_of::<libc::ifaliasreq>() == 64);

fn check(r: libc::c_int) -> io::Result<()> {
    if r < 0 { Err(io::Error::last_os_error()) } else { Ok(()) }
}

fn name_field(name: &str) -> [libc::c_char; libc::IFNAMSIZ] {
    let mut out = [0 as libc::c_char; libc::IFNAMSIZ];
    for (to, from) in out.iter_mut().zip(name.bytes().take(libc::IFNAMSIZ - 1)) {
        *to = from as libc::c_char;
    }
    out
}

fn sockaddr(ip: Ipv4Addr) -> libc::sockaddr {
    let mut sin: libc::sockaddr_in = unsafe { std::mem::zeroed() };
    sin.sin_len = std::mem::size_of::<libc::sockaddr_in>() as u8;
    sin.sin_family = libc::AF_INET as u8;
    sin.sin_addr.s_addr = u32::from_ne_bytes(ip.octets());
    unsafe { std::mem::transmute::<libc::sockaddr_in, libc::sockaddr>(sin) }
}

/// 新建一块 utun，返回描述符和系统分配的名字（utunN）
pub fn open() -> io::Result<(OwnedFd, String)> {
    let raw = unsafe { libc::socket(libc::PF_SYSTEM, libc::SOCK_DGRAM, libc::SYSPROTO_CONTROL) };
    check(raw)?;
    let fd = unsafe { OwnedFd::from_raw_fd(raw) };
    check(unsafe { libc::fcntl(raw, libc::F_SETFD, libc::FD_CLOEXEC) })?;
    let mut info: libc::ctl_info = unsafe { std::mem::zeroed() };
    for (to, from) in info.ctl_name.iter_mut().zip(CONTROL) {
        *to = *from as libc::c_char;
    }
    check(unsafe { libc::ioctl(raw, libc::CTLIOCGINFO, &mut info) })?;
    let addr = libc::sockaddr_ctl {
        sc_len: std::mem::size_of::<libc::sockaddr_ctl>() as u8,
        sc_family: libc::AF_SYSTEM as u8,
        ss_sysaddr: libc::AF_SYS_CONTROL as u16,
        sc_id: info.ctl_id,
        // 0：由系统挑一个没用的编号
        sc_unit: 0,
        sc_reserved: [0; 5],
    };
    check(unsafe { libc::connect(raw, (&addr as *const libc::sockaddr_ctl).cast(), std::mem::size_of::<libc::sockaddr_ctl>() as u32) })?;
    let mut buf = [0 as libc::c_char; libc::IFNAMSIZ];
    let mut len = buf.len() as libc::socklen_t;
    check(unsafe { libc::getsockopt(raw, libc::SYSPROTO_CONTROL, libc::UTUN_OPT_IFNAME, buf.as_mut_ptr().cast(), &mut len) })?;
    let name = unsafe { CStr::from_ptr(buf.as_ptr()) }.to_string_lossy().into_owned();
    if !valid_name(&name) {
        return Err(io::Error::other("系统给的网卡名字不对"));
    }
    configure(&name)?;
    Ok((fd, name))
}

pub fn valid_name(name: &str) -> bool {
    name.strip_prefix("utun").is_some_and(|n| !n.is_empty() && n.len() <= 4 && n.bytes().all(|b| b.is_ascii_digit()))
}

fn configure(name: &str) -> io::Result<()> {
    let raw = unsafe { libc::socket(libc::AF_INET, libc::SOCK_DGRAM, 0) };
    check(raw)?;
    let sock = unsafe { OwnedFd::from_raw_fd(raw) };
    let mut req: libc::ifreq = unsafe { std::mem::zeroed() };
    req.ifr_name = name_field(name);
    req.ifr_ifru.ifru_mtu = MTU as i32;
    check(unsafe { libc::ioctl(sock.as_raw_fd(), SIOCSIFMTU, &mut req) })?;
    // 点对点网卡：本端和对端都写自己的地址，和 sing-tun 的做法一样
    let mut alias: libc::ifaliasreq = unsafe { std::mem::zeroed() };
    alias.ifra_name = name_field(name);
    alias.ifra_addr = sockaddr(ADDRESS);
    alias.ifra_broadaddr = sockaddr(ADDRESS);
    alias.ifra_mask = sockaddr(NETMASK);
    check(unsafe { libc::ioctl(sock.as_raw_fd(), SIOCAIFADDR, &mut alias) })
}

pub fn present(name: &str) -> bool {
    let Ok(c) = std::ffi::CString::new(name) else { return false };
    unsafe { libc::if_nametoindex(c.as_ptr()) != 0 }
}

/// 经 utun 发一个 DNS 查询。内核会用代理上的加密 DNS 回答，能收到应答说明网卡、内核、节点、证书都通
pub fn probe(name: &str, random: &str) -> io::Result<bool> {
    let c = std::ffi::CString::new(name).map_err(io::Error::other)?;
    let index = unsafe { libc::if_nametoindex(c.as_ptr()) };
    if index == 0 {
        return Err(io::Error::other("虚拟网卡不在"));
    }
    let sock = UdpSocket::bind("0.0.0.0:0")?;
    let index = index as libc::c_int;
    check(unsafe { libc::setsockopt(sock.as_raw_fd(), libc::IPPROTO_IP, libc::IP_BOUND_IF, (&index as *const libc::c_int).cast(), std::mem::size_of::<libc::c_int>() as u32) })?;
    crate::common::probe(&sock, random)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn interface_names() {
        assert!(valid_name("utun0") && valid_name("utun12"));
        for bad in ["utun", "utun1;", "en0", "utun12345", ""] {
            assert!(!valid_name(bad), "{bad}");
        }
    }

    /// 普通用户建不了 utun：确认报的是权限问题，而不是参数写错
    #[test]
    fn creating_a_utun_needs_root() {
        if super::super::root() {
            return;
        }
        let e = open().unwrap_err();
        assert_eq!(e.raw_os_error(), Some(libc::EPERM), "{e}");
    }
}
