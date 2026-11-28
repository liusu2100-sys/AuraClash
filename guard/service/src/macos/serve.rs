//! 服务主循环：本地套接字、每秒检查。由 launchd 启动，开机时先按恢复记录重建阻断。

use super::platform::{mono, random_id, Mac};
use super::{auth, core, firewall, journal, RUN_DIR, SOCKET, USER};
use aura_guard::engine::{Caller, Engine};
use aura_guard::node::Limits;
use aura_guard::protocol::{Action, Request, Response, MAX_FRAME, PROTOCOL};
use aura_guard::service::Service;
use std::fs::{self, File, OpenOptions, Permissions};
use std::io::{BufRead, BufReader, Read, Write};
use std::os::fd::AsRawFd;
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

/// 同时处理的连接数上限
const MAX_CLIENTS: usize = 16;

type Guarded = Arc<Service<Mac>>;

fn boot() -> Guarded {
    let platform = Mac::new(core::lookup(USER));
    Arc::new(Service::new(Engine::boot(platform, Limits::default()), mono))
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
    // 引擎启动时按恢复记录重建阻断，之后才开始接受请求
    let service = boot();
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
    let _lock = lock().ok_or("服务没有应答，又不能同时操作。请先停掉隔离服务再试")?;
    let service = boot();
    Ok(service.handle_frame(frame, Caller { uid: 0, admin: true, allowed: true }))
}

/// 离线恢复：不管什么状态都移除本功能的规则，还原 DNS
pub fn recover() -> i32 {
    let request = Request { version: PROTOCOL, operation_id: random_id(), action: Action::Recover {} };
    let mut frame = serde_json::to_vec(&request).unwrap_or_default();
    frame.push(b'\n');
    let reply = privileged(&frame).and_then(|out| serde_json::from_slice::<Response>(&out).map_err(|_| "应答无法识别".into()));
    // 规则在不在才是最要紧的，直接看系统
    let clear = firewall::absent().unwrap_or(false);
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
            eprintln!("可以手动移除阻断：sudo pfctl -a {} -F rules", crate::pf::ANCHOR);
            1
        }
    }
}
