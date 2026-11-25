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

/// 经 TUN 发一个 DNS 查询。内核会用代理上的加密 DNS 回答，能收到应答说明 TUN、内核、节点、证书都通。
/// 名字是随机的，免得拿到缓存。
pub fn probe(label: &str) -> io::Result<bool> {
    use std::net::UdpSocket;
    use std::time::{Duration, Instant};
    let sock = UdpSocket::bind("0.0.0.0:0")?;
    let name = std::ffi::CString::new(TUN).map_err(io::Error::other)?;
    let r = unsafe { libc::setsockopt(sock.as_raw_fd(), libc::SOL_SOCKET, libc::SO_BINDTODEVICE, name.as_ptr().cast(), TUN.len() as u32 + 1) };
    if r != 0 {
        return Err(io::Error::last_os_error());
    }
    sock.connect("1.1.1.1:53")?;
    let id = u16::from_str_radix(&label[..4], 16).unwrap_or(1);
    let query = dns_query(id, &format!("{}.example.com", &label[..16]));
    let deadline = Instant::now() + Duration::from_secs(8);
    let mut buf = [0u8; 1500];
    // 丢包重发一次
    for wait in [3, 5] {
        sock.send(&query)?;
        sock.set_read_timeout(Some(Duration::from_secs(wait)))?;
        loop {
            match sock.recv(&mut buf) {
                Ok(n) if answered(&buf[..n], id) => return Ok(true),
                Ok(_) if Instant::now() < deadline => continue,
                _ => break,
            }
        }
    }
    Ok(false)
}

pub fn dns_query(id: u16, name: &str) -> Vec<u8> {
    let mut q = id.to_be_bytes().to_vec();
    q.extend([0x01, 0x00, 0, 1, 0, 0, 0, 0, 0, 0]);
    for label in name.split('.') {
        q.push(label.len() as u8);
        q.extend(label.bytes());
    }
    q.extend([0, 0, 1, 0, 1]);
    q
}

/// 有结果或者“没有这个名字”都算连通；SERVFAIL 说明内核没查到
fn answered(reply: &[u8], id: u16) -> bool {
    reply.len() >= 12 && reply[..2] == id.to_be_bytes() && reply[2] & 0x80 != 0 && matches!(reply[3] & 0x0f, 0 | 3)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dns_messages() {
        let q = dns_query(0x1234, "ab.example.com");
        assert_eq!(&q[..2], &[0x12, 0x34]);
        assert_eq!(&q[12..], b"\x02ab\x07example\x03com\x00\x00\x01\x00\x01");
        let reply = |flags: [u8; 2]| [&[0x12, 0x34, flags[0], flags[1]][..], &[0; 8]].concat();
        assert!(answered(&reply([0x81, 0x80]), 0x1234));
        assert!(answered(&reply([0x81, 0x83]), 0x1234), "没有这个名字也说明查通了");
        assert!(!answered(&reply([0x81, 0x82]), 0x1234), "SERVFAIL");
        assert!(!answered(&reply([0x01, 0x00]), 0x1234), "不是应答");
        assert!(!answered(&reply([0x81, 0x80]), 0x9999) && !answered(&[], 0x1234));
    }
}
