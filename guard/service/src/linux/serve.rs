//! 服务主循环：本地套接字、每秒检查、规则变动通知、开机就绪通知。

use super::platform::{mono, Linux};
use super::{auth, core, journal, run, RUN_DIR, SOCKET, USER};
use aura_guard::engine::{Caller, Engine};
use aura_guard::node::Limits;
use aura_guard::protocol::{Action, Request, Response, MAX_FRAME, PROTOCOL};
use aura_guard::service::Service;
use std::fs::{self, File, OpenOptions, Permissions};
use std::io::{BufRead, BufReader, Read, Write};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::os::unix::net::{UnixDatagram, UnixListener, UnixStream};
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

/// 同时处理的连接数上限
const MAX_CLIENTS: usize = 16;

type Guarded = Arc<Service<Linux>>;

fn boot(watching: &Arc<AtomicBool>, dirty: &Arc<AtomicBool>) -> Guarded {
    let platform = Linux::new(core::lookup(USER), dirty.clone(), watching.clone());
    Arc::new(Service::new(Engine::boot(platform, limits()), mono))
}

fn limits() -> Limits {
    Limits::default()
}

/// 同时只能有一个进程动系统规则。文件锁随进程退出释放
fn lock() -> Option<File> {
    journal::private_dir(RUN_DIR, 0o755).ok()?;
    let file = OpenOptions::new().write(true).create(true).truncate(false).mode(0o600).open(Path::new(RUN_DIR).join("lock")).ok()?;
    (unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } == 0).then_some(file)
}

pub fn run() -> i32 {
    let Some(_lock) = lock() else {
        eprintln!("已经有一个服务在运行");
        return 1;
    };
    let dirty = Arc::new(AtomicBool::new(true));
    let watching = Arc::new(AtomicBool::new(false));
    let service = boot(&watching, &dirty);
    // 这时阻断已经按恢复记录重建，可以让网络起来了
    notify("READY=1");
    let _ = fs::remove_file(SOCKET);
    let listener = match UnixListener::bind(SOCKET) {
        Ok(l) => l,
        Err(_) => {
            eprintln!("监听不了 {SOCKET}");
            return 1;
        }
    };
    // 谁都能连，能做什么看身份；没授权的只能查状态
    if fs::set_permissions(SOCKET, Permissions::from_mode(0o666)).is_err() {
        return 1;
    }
    watch_rules(service.clone(), watching, dirty);
    {
        let service = service.clone();
        std::thread::spawn(move || loop {
            std::thread::sleep(Duration::from_secs(1));
            service.tick();
        });
    }
    let clients = Arc::new(AtomicUsize::new(0));
    for stream in listener.incoming().flatten() {
        if clients.fetch_add(1, Ordering::SeqCst) >= MAX_CLIENTS {
            clients.fetch_sub(1, Ordering::SeqCst);
            continue;
        }
        let (service, clients) = (service.clone(), clients.clone());
        std::thread::spawn(move || {
            answer(&service, &stream);
            clients.fetch_sub(1, Ordering::SeqCst);
        });
    }
    0
}

fn answer(service: &Guarded, stream: &UnixStream) {
    let Some(caller) = auth::caller(stream) else { return };
    let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(5)));
    let mut line = vec![];
    if BufReader::new(stream.take(MAX_FRAME as u64 + 1)).read_until(b'\n', &mut line).is_err() {
        return;
    }
    let out = service.handle_frame(&line, caller);
    let mut stream = stream;
    let _ = stream.write_all(&out);
}

/// 有人动了 nftables 就马上核对，不等下一秒。直接收内核的通知：用 `nft monitor` 的话，输出经管道有缓冲，来不及
fn watch_rules(service: Guarded, watching: Arc<AtomicBool>, dirty: Arc<AtomicBool>) {
    std::thread::spawn(move || loop {
        if let Some(events) = rule_events() {
            watching.store(true, Ordering::SeqCst);
            let mut buf = vec![0u8; 64 * 1024];
            loop {
                let n = unsafe { libc::recv(events.as_raw_fd(), buf.as_mut_ptr().cast(), buf.len(), 0) };
                // 通知太多、缓冲区满了也算有变动
                let lost = n < 0 && std::io::Error::last_os_error().raw_os_error() == Some(libc::ENOBUFS);
                if n <= 0 && !lost {
                    break;
                }
                // 把已经到的一次收完，合成一次核对
                while unsafe { libc::recv(events.as_raw_fd(), buf.as_mut_ptr().cast(), buf.len(), libc::MSG_DONTWAIT) } > 0 {}
                dirty.store(true, Ordering::SeqCst);
                service.tick();
            }
            watching.store(false, Ordering::SeqCst);
        }
        std::thread::sleep(Duration::from_secs(5));
    });
}

/// nftables 的变动通知
fn rule_events() -> Option<OwnedFd> {
    const NFNLGRP_NFTABLES: u32 = 7;
    let raw = unsafe { libc::socket(libc::AF_NETLINK, libc::SOCK_RAW | libc::SOCK_CLOEXEC, libc::NETLINK_NETFILTER) };
    if raw < 0 {
        return None;
    }
    let fd = unsafe { OwnedFd::from_raw_fd(raw) };
    let mut addr: libc::sockaddr_nl = unsafe { std::mem::zeroed() };
    addr.nl_family = libc::AF_NETLINK as u16;
    addr.nl_groups = 1 << (NFNLGRP_NFTABLES - 1);
    let r = unsafe { libc::bind(fd.as_raw_fd(), (&addr as *const libc::sockaddr_nl).cast(), std::mem::size_of::<libc::sockaddr_nl>() as u32) };
    (r == 0).then_some(fd)
}

/// 告诉 systemd 可以继续启动网络了
fn notify(state: &str) {
    let Some(path) = std::env::var_os("NOTIFY_SOCKET") else { return };
    let Ok(sock) = UnixDatagram::unbound() else { return };
    let path = path.to_string_lossy().into_owned();
    if let Some(name) = path.strip_prefix('@') {
        use std::os::linux::net::SocketAddrExt;
        if let Ok(addr) = std::os::unix::net::SocketAddr::from_abstract_name(name) {
            let _ = sock.send_to_addr(state.as_bytes(), &addr);
        }
    } else {
        let _ = sock.send_to(state.as_bytes(), path);
    }
}

/// 管理员身份处理一个请求：服务在就交给服务，不在就自己来
fn privileged(frame: &[u8]) -> Result<Vec<u8>, String> {
    if let Ok(stream) = UnixStream::connect(SOCKET) {
        let _ = stream.set_read_timeout(Some(Duration::from_secs(60)));
        let mut stream = &stream;
        stream.write_all(frame).map_err(|_| "请求没发出去")?;
        let mut out = vec![];
        BufReader::new(stream.take(MAX_FRAME as u64 + 1)).read_until(b'\n', &mut out).map_err(|_| "服务没有应答")?;
        if !out.is_empty() {
            return Ok(out);
        }
    }
    let _lock = lock().ok_or("服务没有应答，又不能同时操作。请先停掉 aura-isolation 服务再试")?;
    let service = boot(&Arc::new(AtomicBool::new(false)), &Arc::new(AtomicBool::new(true)));
    Ok(service.handle_frame(frame, Caller { uid: 0, admin: true, allowed: true }))
}

/// 离线恢复：不管什么状态都移除本功能的规则
pub fn recover() -> i32 {
    let id: String = {
        let mut b = [0u8; 16];
        let _ = File::open("/dev/urandom").and_then(|mut f| f.read_exact(&mut b));
        b.iter().map(|x| format!("{x:02x}")).collect()
    };
    let request = Request { version: PROTOCOL, operation_id: id, action: Action::Recover {} };
    let mut frame = serde_json::to_vec(&request).unwrap_or_default();
    frame.push(b'\n');
    let reply = privileged(&frame).and_then(|out| serde_json::from_slice::<Response>(&out).map_err(|_| "应答无法识别".into()));
    // 规则在不在才是最要紧的，直接看系统
    let clear = run::json("nft", &["-j", "list", "tables"]).is_ok_and(|t| !t.to_string().contains(&format!("\"{}\"", crate::nft::TABLE)));
    match reply {
        Ok(r) if r.ok && clear => {
            println!("已恢复普通网络");
            0
        }
        Ok(r) if clear => {
            println!("阻断已移除，其他设置没有全部还原：{:?}", r.error.map(|e| e.code));
            0
        }
        other => {
            eprintln!("没有恢复成功：{}", other.err().unwrap_or_else(|| "规则还在".into()));
            eprintln!("可以手动移除阻断：nft delete table inet {}", crate::nft::TABLE);
            1
        }
    }
}

/// 界面用管理员身份转一个请求
pub fn relay() -> i32 {
    let mut frame = vec![];
    if BufReader::new(std::io::stdin().lock().take(MAX_FRAME as u64 + 1)).read_until(b'\n', &mut frame).is_err() {
        return 1;
    }
    match privileged(&frame) {
        Ok(out) => i32::from(std::io::stdout().write_all(&out).is_err()),
        Err(e) => {
            eprintln!("{e}");
            1
        }
    }
}
