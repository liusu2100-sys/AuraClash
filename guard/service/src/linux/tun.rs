//! 由服务建 TUN 并配好地址，再把描述符交给隔离内核：内核进程不需要任何特权。
//! 网卡不是持久的，服务和内核都退出后自动消失。

use super::TUN;
use std::fs;
use std::io;
use std::net::Ipv4Addr;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};

pub const ADDRESS: Ipv4Addr = Ipv4Addr::new(198, 18, 0, 1);
const NETMASK: Ipv4Addr = Ipv4Addr::new(255, 255, 255, 252);
pub const MTU: u32 = 1400;

const TUNSETIFF: libc::c_ulong = 0x4004_54ca;
const IFF_TUN: i16 = 0x0001;
const IFF_NO_PI: i16 = 0x1000;

fn request(name: &str) -> libc::ifreq {
    let mut req: libc::ifreq = unsafe { std::mem::zeroed() };
    for (to, from) in req.ifr_name.iter_mut().zip(name.bytes().take(libc::IFNAMSIZ - 1)) {
        *to = from as libc::c_char;
    }
    req
}

fn ioctl(fd: i32, code: libc::c_ulong, req: &mut libc::ifreq) -> io::Result<()> {
    if unsafe { libc::ioctl(fd, code as _, req as *mut libc::ifreq) } < 0 { Err(io::Error::last_os_error()) } else { Ok(()) }
}

fn sockaddr(ip: Ipv4Addr) -> libc::sockaddr {
    let mut sin: libc::sockaddr_in = unsafe { std::mem::zeroed() };
    sin.sin_family = libc::AF_INET as u16;
    sin.sin_addr.s_addr = u32::from_ne_bytes(ip.octets());
    unsafe { std::mem::transmute::<libc::sockaddr_in, libc::sockaddr>(sin) }
}

pub fn open() -> io::Result<OwnedFd> {
    let raw = unsafe { libc::open(c"/dev/net/tun".as_ptr(), libc::O_RDWR | libc::O_CLOEXEC | libc::O_NONBLOCK) };
    if raw < 0 {
        return Err(io::Error::last_os_error());
    }
    let fd = unsafe { OwnedFd::from_raw_fd(raw) };
    let mut req = request(TUN);
    req.ifr_ifru.ifru_flags = IFF_TUN | IFF_NO_PI;
    ioctl(fd.as_raw_fd(), TUNSETIFF, &mut req)?;
    configure()?;
    Ok(fd)
}

fn configure() -> io::Result<()> {
    // IPv6 公网一律不通，网卡上也不要有 IPv6 地址
    let _ = fs::write(format!("/proc/sys/net/ipv6/conf/{TUN}/disable_ipv6"), "1");
    let raw = unsafe { libc::socket(libc::AF_INET, libc::SOCK_DGRAM | libc::SOCK_CLOEXEC, 0) };
    if raw < 0 {
        return Err(io::Error::last_os_error());
    }
    let sock = unsafe { OwnedFd::from_raw_fd(raw) };
    let s = sock.as_raw_fd();
    let mut req = request(TUN);
    req.ifr_ifru.ifru_mtu = MTU as i32;
    ioctl(s, libc::SIOCSIFMTU as _, &mut req)?;
    let mut req = request(TUN);
    req.ifr_ifru.ifru_addr = sockaddr(ADDRESS);
    ioctl(s, libc::SIOCSIFADDR as _, &mut req)?;
    let mut req = request(TUN);
    req.ifr_ifru.ifru_netmask = sockaddr(NETMASK);
    ioctl(s, libc::SIOCSIFNETMASK as _, &mut req)?;
    let mut req = request(TUN);
    ioctl(s, libc::SIOCGIFFLAGS as _, &mut req)?;
    unsafe { req.ifr_ifru.ifru_flags |= (libc::IFF_UP | libc::IFF_RUNNING) as i16 };
    ioctl(s, libc::SIOCSIFFLAGS as _, &mut req)
}

pub fn present() -> bool {
    fs::symlink_metadata(format!("/sys/class/net/{TUN}")).is_ok()
}

/// 经 TUN 发一个 DNS 查询。内核会用代理上的加密 DNS 回答，能收到应答说明 TUN、内核、节点、证书都通
pub fn probe(random: &str) -> io::Result<bool> {
    let sock = std::net::UdpSocket::bind("0.0.0.0:0")?;
    let name = std::ffi::CString::new(TUN).map_err(io::Error::other)?;
    let r = unsafe { libc::setsockopt(sock.as_raw_fd(), libc::SOL_SOCKET, libc::SO_BINDTODEVICE, name.as_ptr().cast(), TUN.len() as u32 + 1) };
    if r != 0 {
        return Err(io::Error::last_os_error());
    }
    crate::common::probe(&sock, random)
}
