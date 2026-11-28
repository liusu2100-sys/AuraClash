//! 隔离内核：以专用用户运行，没有任何特权，只拿到一个已经建好的 utun 描述符。
//! 查流量、换配置走只有 root 和这个用户能进的目录里的套接字。
//! macOS 没有“父进程退出就跟着退”，服务重启时按专用用户找出上次留下的内核并结束。

use super::{fail, run, tun, PROGRAM_DIR, RUN_DIR};
use crate::common::{http_request, parse_http};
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
use std::time::{Duration, Instant};

/// 传给内核的 utun 描述符号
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

fn trusted(p: &Path) -> bool {
    fs::symlink_metadata(p).is_ok_and(|m| m.uid() == 0 && m.mode() & 0o022 == 0 && !m.file_type().is_symlink())
}

/// 安装时复制进来的内核，归 root、别人不能改，上面每一级目录也是
pub fn program() -> Option<PathBuf> {
    let path = Path::new(PROGRAM_DIR).join("aura-core");
    let chain = [Path::new("/Library"), Path::new("/Library/Application Support"), Path::new(PROGRAM_DIR), &path];
    (fs::symlink_metadata(&path).is_ok_and(|m| m.is_file()) && chain.iter().all(|p| trusted(p))).then_some(path)
}

pub struct Core {
    user: User,
    child: Option<Child>,
    /// 服务也留一份：内核退出时网卡还在，流量进了没人收，不会漏
    tun: Option<(OwnedFd, String)>,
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
        let program = program().ok_or(fail(Code::CoreFailed, "没有找到可信的 aura-core，请重新安装隔离服务"))?;
        let mut cmd = Command::new(program);
        cmd.arg("-d").arg(home).arg("-f").arg(config).env_clear().env("HOME", home).env("PATH", "/usr/bin:/bin").current_dir(home).stdin(Stdio::null());
        // 先换组再换用户，附加组也清掉
        cmd.uid(self.user.uid).gid(self.user.gid);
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

    /// 启动内核，返回它用的 utun 名字
    pub fn start(&mut self, config: &Value) -> Outcome<String> {
        self.stop()?;
        let home = self.home();
        self.prepare_home(&home).map_err(|_| fail(Code::CoreFailed, "建不了运行目录"))?;
        let path = self.write_config(&home, config).map_err(|_| fail(Code::CoreFailed, "写不了配置"))?;
        let (tun, name) = tun::open().map_err(|e| fail(Code::CoreFailed, format!("虚拟网卡建不起来（{}）", e.kind())))?;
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
        self.child = Some(cmd.spawn().map_err(|_| fail(Code::CoreFailed, "内核无法执行"))?);
        self.tun = Some((tun, name.clone()));
        let deadline = Instant::now() + READY;
        loop {
            if !self.alive() {
                let _ = self.stop();
                return Err(fail(Code::CoreFailed, "内核启动后退出了"));
            }
            if self.get("/version").is_ok() {
                return Ok(name);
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

    /// 服务手里的 utun 名字
    pub fn tun_name(&self) -> Option<String> {
        self.tun.as_ref().map(|(_, n)| n.clone())
    }

    /// 没有内核、服务也不拿着 utun：utun 和挂在上面的路由一定已经没了
    pub fn closed(&self) -> bool {
        self.tun.is_none() && self.leftovers().is_empty()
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
        let name = self.tun.take().map(|(_, n)| n);
        // 上一个服务进程留下的也算
        for pid in self.leftovers() {
            unsafe { libc::kill(pid, libc::SIGKILL) };
        }
        for _ in 0..100 {
            if self.leftovers().is_empty() && !name.as_deref().is_some_and(tun::present) {
                let _ = fs::remove_dir_all(self.home());
                return Ok(());
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        Err(fail(Code::CoreFailed, "内核停不下来"))
    }

    /// 专用用户名下的进程，只可能是隔离内核
    fn leftovers(&self) -> Vec<i32> {
        let Ok(out) = run::check("ps", &["-axo", "pid=,uid=,stat="], None) else { return vec![] };
        parse_processes(&String::from_utf8_lossy(&out), self.user.uid)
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
        s.write_all(http_request(method, path, body).as_bytes()).map_err(|_| "请求没发出去")?;
        let mut raw = vec![];
        s.take(8 * 1024 * 1024).read_to_end(&mut raw).map_err(|_| "内核没有应答")?;
        parse_http(&raw).ok_or_else(|| "内核的应答无法识别".into())
    }
}

/// `ps -axo pid=,uid=,stat=` 里这个用户还在跑的进程。僵尸进程（Z）不算
pub fn parse_processes(text: &str, uid: u32) -> Vec<i32> {
    text.lines()
        .filter_map(|l| {
            let f: Vec<&str> = l.split_whitespace().collect();
            let (pid, owner, stat) = (f.first()?.parse::<i32>().ok()?, f.get(1)?.parse::<u32>().ok()?, *f.get(2)?);
            (owner == uid && !stat.starts_with('Z') && pid > 1).then_some(pid)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_leftover_cores_by_user() {
        let ps = "    1     0 Ss\n  812   288 S\n  813   288 Z\n  900   501 S+\n";
        assert_eq!(parse_processes(ps, 288), vec![812]);
        assert!(parse_processes("garbage\n", 288).is_empty());
    }
}
