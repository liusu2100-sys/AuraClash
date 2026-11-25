//! 隔离内核：以专用用户运行，没有任何特权，只拿到一个已经建好的 TUN 描述符。
//! 查流量、换配置走只有 root 和这个用户能进的目录里的套接字。

use super::{fail, run, tun, RUN_DIR};
use aura_guard::platform::Outcome;
use aura_guard::protocol::Code;
use serde_json::Value;
use std::ffi::CString;
use std::fs::{self, DirBuilder, OpenOptions, Permissions};
use std::io::{Read, Write};
use std::os::fd::{AsRawFd, OwnedFd};
use std::os::unix::fs::{chown, DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt};
use std::os::unix::net::UnixStream;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{mpsc, Mutex, OnceLock};
use std::time::{Duration, Instant};

/// 传给内核的 TUN 描述符号
pub const TUN_FD: i32 = 3;
const READY: Duration = Duration::from_secs(20);

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct User {
    pub uid: u32,
    pub gid: u32,
}

/// 按名字查系统用户
pub fn lookup(name: &str) -> Option<User> {
    let name = CString::new(name).ok()?;
    let mut entry: libc::passwd = unsafe { std::mem::zeroed() };
    let mut result: *mut libc::passwd = std::ptr::null_mut();
    let mut buf = vec![0 as libc::c_char; 16 * 1024];
    let r = unsafe { libc::getpwnam_r(name.as_ptr(), &mut entry, buf.as_mut_ptr(), buf.len(), &mut result) };
    (r == 0 && !result.is_null() && entry.pw_uid != 0).then_some(User { uid: entry.pw_uid, gid: entry.pw_gid })
}

/// 内核程序。安装包里的，归 root、别人不能改。它可能被 TUN 授权设过 setuid，运行时禁止提权，不受影响
fn program() -> Outcome<PathBuf> {
    #[cfg(feature = "test-hooks")]
    if let Some(path) = std::env::var_os("AURA_ISOLATION_TEST_CORE") {
        return Ok(path.into());
    }
    let path = PathBuf::from("/usr/bin/aura-core");
    let trusted = |p: &Path| fs::symlink_metadata(p).is_ok_and(|m| m.uid() == 0 && m.mode() & 0o022 == 0);
    if fs::symlink_metadata(&path).is_ok_and(|m| m.is_file()) && trusted(&path) && trusted(Path::new("/usr/bin")) && trusted(Path::new("/usr")) {
        return Ok(path);
    }
    Err(fail(Code::CoreFailed, "没有找到可信的 aura-core，请重新安装"))
}

/// 进程都由一个常驻线程拉起：“父进程退出就跟着退”认的是拉起它的线程，不是进程。
/// 在处理请求的线程里拉起的话，请求一处理完内核就被杀了
fn spawn(cmd: Command) -> std::io::Result<Child> {
    type Job = (Command, mpsc::Sender<std::io::Result<Child>>);
    static QUEUE: OnceLock<Mutex<mpsc::Sender<Job>>> = OnceLock::new();
    let queue = QUEUE.get_or_init(|| {
        let (tx, rx) = mpsc::channel::<Job>();
        std::thread::spawn(move || {
            for (mut cmd, reply) in rx {
                let _ = reply.send(cmd.spawn());
            }
        });
        Mutex::new(tx)
    });
    let gone = || std::io::Error::other("拉起进程的线程没了");
    let (tx, rx) = mpsc::channel();
    queue.lock().map_err(|_| gone())?.send((cmd, tx)).map_err(|_| gone())?;
    rx.recv().map_err(|_| gone())?
}

pub struct Core {
    user: User,
    child: Option<Child>,
    /// 服务也留一份，内核退出时网卡还在，流量进了没人收，不会漏
    tun: Option<OwnedFd>,
}

impl Core {
    pub fn new(user: User) -> Self {
        Core { user, child: None, tun: None }
    }

    fn home(&self) -> PathBuf {
        Path::new(RUN_DIR).join("core")
    }
    fn control(&self) -> PathBuf {
        self.home().join("control.sock")
    }

    fn prepare_home(&self, dir: &Path) -> std::io::Result<()> {
        let _ = fs::remove_dir_all(dir);
        DirBuilder::new().mode(0o700).create(dir)?;
        chown(dir, Some(self.user.uid), Some(self.user.gid))
    }

    fn write_config(&self, dir: &Path, config: &Value) -> std::io::Result<PathBuf> {
        let path = dir.join("config.json");
        let _ = fs::remove_file(&path);
        // 内核只读，不能自己改
        let mut file = OpenOptions::new().write(true).create_new(true).mode(0o440).open(&path)?;
        file.write_all(&serde_json::to_vec(config)?)?;
        chown(&path, Some(0), Some(self.user.gid))?;
        fs::set_permissions(&path, Permissions::from_mode(0o440))?;
        Ok(path)
    }

    fn command(&self, home: &Path, config: &Path) -> Outcome<Command> {
        let mut cmd = Command::new(program()?);
        cmd.arg("-d").arg(home).arg("-f").arg(config).env_clear().env("HOME", home).env("PATH", "/usr/bin:/bin").current_dir(home).stdin(Stdio::null());
        #[cfg(feature = "test-hooks")]
        if let Some(ca) = std::env::var_os("AURA_ISOLATION_TEST_CA") {
            cmd.env("SSL_CERT_FILE", ca);
        }
        cmd.uid(self.user.uid).gid(self.user.gid);
        unsafe {
            cmd.pre_exec(|| {
                // 文件上的 setuid、能力位一律不起作用；服务死了内核跟着退出
                if libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0) != 0 || libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL) != 0 {
                    return Err(std::io::Error::last_os_error());
                }
                Ok(())
            });
        }
        Ok(cmd)
    }

    pub fn check(&self, config: &Value) -> Outcome<()> {
        let dir = Path::new(RUN_DIR).join("check");
        let result = (|| {
            self.prepare_home(&dir).map_err(|_| fail(Code::CoreFailed, "建不了检查目录"))?;
            let path = self.write_config(&dir, config).map_err(|_| fail(Code::CoreFailed, "写不了检查配置"))?;
            let mut cmd = self.command(&dir, &path)?;
            let mut child = cmd.arg("-t").stdout(Stdio::null()).stderr(Stdio::null()).spawn().map_err(|_| fail(Code::CoreFailed, "内核无法执行"))?;
            let deadline = Instant::now() + Duration::from_secs(10);
            loop {
                match child.try_wait() {
                    Ok(Some(s)) if s.success() => return Ok(()),
                    Ok(Some(_)) => return Err(Code::CoreConfigRejected.into()),
                    Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(20)),
                    _ => {
                        let _ = child.kill();
                        let _ = child.wait();
                        return Err(fail(Code::CoreFailed, "检查配置超时"));
                    }
                }
            }
        })();
        let _ = fs::remove_dir_all(&dir);
        result
    }

    pub fn start(&mut self, config: &Value) -> Outcome<()> {
        self.stop()?;
        let home = self.home();
        self.prepare_home(&home).map_err(|_| fail(Code::CoreFailed, "建不了运行目录"))?;
        let path = self.write_config(&home, config).map_err(|_| fail(Code::CoreFailed, "写不了配置"))?;
        let tun = tun::open().map_err(|e| fail(Code::CoreFailed, format!("虚拟网卡建不起来（{}）", e.kind())))?;
        let raw = tun.as_raw_fd();
        let log = OpenOptions::new().write(true).create(true).truncate(true).mode(0o600).open(Path::new(RUN_DIR).join("core.log")).map_err(|_| fail(Code::CoreFailed, "写不了日志"))?;
        let mut cmd = self.command(&home, &path)?;
        cmd.arg("-ext-ctl-unix").arg(self.control());
        cmd.stdout(log.try_clone().map_err(|_| fail(Code::CoreFailed, "写不了日志"))?).stderr(log);
        unsafe {
            cmd.pre_exec(move || {
                // 换成固定的描述符号，同时去掉 CLOEXEC
                let r = if raw == TUN_FD { libc::fcntl(raw, libc::F_SETFD, 0) } else { libc::dup2(raw, TUN_FD) };
                if r < 0 { Err(std::io::Error::last_os_error()) } else { Ok(()) }
            });
        }
        self.child = Some(spawn(cmd).map_err(|_| fail(Code::CoreFailed, "内核无法执行"))?);
        self.tun = Some(tun);
        let deadline = Instant::now() + READY;
        loop {
            if !self.alive() {
                let _ = self.stop();
                return Err(fail(Code::CoreFailed, "内核启动后退出了"));
            }
            if self.get("/version").is_ok() {
                return Ok(());
            }
            if Instant::now() > deadline {
                let _ = self.stop();
                return Err(fail(Code::CoreFailed, "内核一直没有就绪"));
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    pub fn reload(&mut self, config: &Value) -> Outcome<()> {
        if !self.alive() {
            return Err(Code::CoreExited.into());
        }
        let path = self.write_config(&self.home(), config).map_err(|_| fail(Code::CoreFailed, "写不了配置"))?;
        let body = serde_json::json!({ "path": path }).to_string();
        let (status, _) = self.request("PUT", "/configs?force=true", &body, Duration::from_secs(20)).map_err(|e| fail(Code::CoreFailed, e))?;
        if (200..300).contains(&status) { Ok(()) } else { Err(Code::CoreConfigRejected.into()) }
    }

    pub fn alive(&mut self) -> bool {
        self.child.as_mut().is_some_and(|c| matches!(c.try_wait(), Ok(None)))
    }

    pub fn stop(&mut self) -> Outcome<()> {
        if let Some(mut child) = self.child.take() {
            unsafe { libc::kill(child.id() as i32, libc::SIGTERM) };
            let deadline = Instant::now() + Duration::from_secs(3);
            while Instant::now() < deadline && matches!(child.try_wait(), Ok(None)) {
                std::thread::sleep(Duration::from_millis(20));
            }
            let _ = child.kill();
            let _ = child.wait();
        }
        self.tun = None;
        // 上一个服务进程留下的也算
        for pid in self.leftovers() {
            unsafe { libc::kill(pid, libc::SIGKILL) };
        }
        for _ in 0..50 {
            if self.leftovers().is_empty() && !tun::present() {
                let _ = fs::remove_dir_all(self.home());
                return Ok(());
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        Err(fail(Code::CoreFailed, "内核停不下来"))
    }

    /// 专用用户名下的进程，只可能是隔离内核
    fn leftovers(&self) -> Vec<i32> {
        let Ok(dir) = fs::read_dir("/proc") else { return vec![] };
        dir.flatten()
            .filter_map(|e| e.file_name().to_string_lossy().parse::<i32>().ok())
            .filter(|pid| {
                let status = fs::read_to_string(format!("/proc/{pid}/status")).unwrap_or_default();
                // 僵尸进程的状态是 Z，已经不跑了
                let field = |k: &str| status.lines().find_map(|l| l.strip_prefix(k)).unwrap_or("").trim().to_string();
                field("Uid:").split_whitespace().next() == Some(&self.user.uid.to_string()) && !field("State:").starts_with('Z')
            })
            .collect()
    }

    /// 经代理的累计上传、下载
    pub fn usage(&mut self) -> Outcome<(u64, u64)> {
        let v = self.get("/connections").map_err(|e| fail(Code::CoreFailed, e))?;
        match (v["uploadTotal"].as_u64(), v["downloadTotal"].as_u64()) {
            (Some(up), Some(down)) => Ok((up, down)),
            _ => Err(fail(Code::CoreFailed, "读不到流量")),
        }
    }

    fn get(&self, path: &str) -> Result<Value, String> {
        let (status, body) = self.request("GET", path, "", Duration::from_secs(3))?;
        if status != 200 {
            return Err("内核返回错误".into());
        }
        serde_json::from_slice(&body).map_err(|_| "内核的应答无法识别".into())
    }

    fn request(&self, method: &str, path: &str, body: &str, timeout: Duration) -> Result<(u16, Vec<u8>), String> {
        let mut s = UnixStream::connect(self.control()).map_err(|_| "连不上内核")?;
        s.set_read_timeout(Some(timeout)).and_then(|()| s.set_write_timeout(Some(timeout))).map_err(|_| "连不上内核")?;
        write!(s, "{method} {path} HTTP/1.1\r\nHost: core\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).map_err(|_| "请求没发出去")?;
        let mut raw = vec![];
        s.take(8 * 1024 * 1024).read_to_end(&mut raw).map_err(|_| "内核没有应答")?;
        parse_http(&raw).ok_or_else(|| "内核的应答无法识别".into())
    }
}

/// 内核是 HTTP/1.1，可能分块
pub fn parse_http(raw: &[u8]) -> Option<(u16, Vec<u8>)> {
    let split = raw.windows(4).position(|w| w == b"\r\n\r\n")?;
    let head = std::str::from_utf8(&raw[..split]).ok()?;
    let status = head.split_whitespace().nth(1)?.parse().ok()?;
    let mut body = &raw[split + 4..];
    if !head.to_ascii_lowercase().contains("transfer-encoding: chunked") {
        return Some((status, body.to_vec()));
    }
    let mut out = vec![];
    loop {
        let end = body.windows(2).position(|w| w == b"\r\n")?;
        let size = usize::from_str_radix(std::str::from_utf8(&body[..end]).ok()?.split(';').next()?.trim(), 16).ok()?;
        body = &body[end + 2..];
        if size == 0 {
            return Some((status, out));
        }
        out.extend(body.get(..size)?);
        body = body.get(size + 2..)?;
    }
}

/// 内核要用到的外部命令在不在
pub fn tools() -> bool {
    run::exists("nft") && run::exists("ip") && Path::new("/dev/net/tun").exists()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn http_replies() {
        assert_eq!(parse_http(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\n{}"), Some((200, b"{}".to_vec())));
        assert_eq!(parse_http(b"HTTP/1.1 204 No Content\r\n\r\n"), Some((204, vec![])));
        assert_eq!(parse_http(b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n3\r\nabc\r\n2\r\nde\r\n0\r\n\r\n"), Some((200, b"abcde".to_vec())));
        for bad in [&b""[..], b"HTTP/1.1 200 OK\r\n", b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n9\r\nabc", b"nonsense\r\n\r\n"] {
            assert_eq!(parse_http(bad), None);
        }
    }
}
