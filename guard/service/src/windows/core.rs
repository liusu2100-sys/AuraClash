//! 隔离内核进程：由服务拉起，放进随服务退出的作业对象，配置和控制管道只有系统和管理员能碰。

use super::{fail, journal, net, security, wide, TUN};
use crate::common::{http_request, parse_http};
use aura_guard::platform::Outcome;
use aura_guard::protocol::Code;
use serde_json::Value;
use std::fs::{self, OpenOptions};
use std::io::{Read, Write};
use std::os::windows::io::AsRawHandle;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};
use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};
use windows_sys::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, JobObjectExtendedLimitInformation, SetInformationJobObject, JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
};
use windows_sys::Win32::System::Threading::{OpenProcess, QueryFullProcessImageNameW, TerminateProcess, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_TERMINATE};

const READY: Duration = Duration::from_secs(40);
const CREATE_NO_WINDOW: u32 = 0x0800_0000;
/// 控制管道：只有系统和管理员
const PIPE_SDDL: &str = "D:P(A;;GA;;;SY)(A;;GA;;;BA)";

/// 装在受保护目录里的内核
pub fn program() -> PathBuf {
    #[cfg(feature = "test-hooks")]
    if let Some(path) = std::env::var_os("AURA_ISOLATION_TEST_CORE") {
        return path.into();
    }
    security::program_dir().join("aura-core.exe")
}

pub fn trusted() -> bool {
    if cfg!(feature = "test-hooks") && std::env::var_os("AURA_ISOLATION_TEST_CORE").is_some() {
        return true;
    }
    let path = program();
    fs::symlink_metadata(&path).is_ok_and(|m| m.is_file()) && security::owned_by_system(&path) && security::owned_by_system(&security::program_dir())
}

struct Job(HANDLE);
unsafe impl Send for Job {}
impl Drop for Job {
    fn drop(&mut self) {
        unsafe { CloseHandle(self.0) };
    }
}

pub struct Core {
    child: Option<Child>,
    job: Option<Job>,
    pipe: String,
}

impl Core {
    pub fn new() -> Self {
        Core { child: None, job: None, pipe: format!(r"\\.\pipe\aura-isolation-core-{}", std::process::id()) }
    }

    fn home(&self) -> PathBuf {
        security::data_dir().join("core")
    }

    /// 自己拉起的进程号
    pub fn pids(&self) -> Vec<u32> {
        self.child.as_ref().map(|c| vec![c.id()]).unwrap_or_default()
    }

    fn prepare(&self, dir: &Path, config: &Value) -> Result<PathBuf, String> {
        security::private_dir(&security::data_dir())?;
        let _ = fs::remove_dir_all(dir);
        // 在受保护的目录里，权限跟着继承
        fs::create_dir(dir).map_err(|_| "建不了运行目录")?;
        let path = dir.join("config.json");
        journal::write(&path, &serde_json::to_vec(config).map_err(|_| "编码失败")?).map_err(|_| "写不了配置")?;
        Ok(path)
    }

    fn command(&self, home: &Path, config: &Path) -> Outcome<Command> {
        if !trusted() {
            return Err(fail(Code::CoreFailed, "没有找到可信的 aura-core，请重新安装隔离服务"));
        }
        let mut cmd = Command::new(program());
        cmd.arg("-d").arg(home).arg("-f").arg(config).current_dir(home).stdin(Stdio::null()).creation_flags(CREATE_NO_WINDOW);
        cmd.env_clear();
        // 系统组件要用这几个，别的都不带
        for key in ["SystemRoot", "SystemDrive", "ProgramData", "ProgramFiles", "windir", "TEMP", "TMP"] {
            if let Some(v) = std::env::var_os(key) {
                cmd.env(key, v);
            }
        }
        cmd.env("LISTEN_NAMEDPIPE_SDDL", PIPE_SDDL);
        Ok(cmd)
    }

    pub fn check(&self, config: &Value) -> Outcome<()> {
        let dir = security::data_dir().join("check");
        let result = (|| {
            let path = self.prepare(&dir, config).map_err(|e| fail(Code::CoreFailed, e))?;
            let mut child = self.command(&dir, &path)?.arg("-t").stdout(Stdio::null()).stderr(Stdio::null()).spawn().map_err(|_| fail(Code::CoreFailed, "内核无法执行"))?;
            let deadline = Instant::now() + Duration::from_secs(15);
            loop {
                match child.try_wait() {
                    Ok(Some(s)) if s.success() => return Ok(()),
                    Ok(Some(_)) => return Err(Code::CoreConfigRejected.into()),
                    Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(30)),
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

    pub fn start(&mut self, config: &Value) -> Outcome<u64> {
        self.stop()?;
        let home = self.home();
        let path = self.prepare(&home, config).map_err(|e| fail(Code::CoreFailed, e))?;
        let log = OpenOptions::new().write(true).create(true).truncate(true).open(security::data_dir().join("core.log")).map_err(|_| fail(Code::CoreFailed, "写不了日志"))?;
        let job = new_job().ok_or(fail(Code::CoreFailed, "建不了作业对象"))?;
        let mut cmd = self.command(&home, &path)?;
        cmd.arg("-ext-ctl-pipe").arg(&self.pipe).stdout(log.try_clone().map_err(|_| fail(Code::CoreFailed, "写不了日志"))?).stderr(log);
        let mut child = cmd.spawn().map_err(|_| fail(Code::CoreFailed, "内核无法执行"))?;
        if unsafe { AssignProcessToJobObject(job.0, child.as_raw_handle().cast()) } == 0 {
            let _ = child.kill();
            let _ = child.wait();
            return Err(fail(Code::CoreFailed, "内核不能随服务退出"));
        }
        self.child = Some(child);
        self.job = Some(job);
        // 第一次要装虚拟网卡驱动，慢一些
        let deadline = Instant::now() + READY;
        loop {
            if !self.alive() {
                let _ = self.stop();
                return Err(fail(Code::CoreFailed, "内核启动后退出了"));
            }
            if let (Some(luid), true) = (net::tun(), self.get("/version").is_ok()) {
                return Ok(luid);
            }
            if Instant::now() > deadline {
                let _ = self.stop();
                return Err(fail(Code::CoreFailed, "内核或虚拟网卡一直没有就绪"));
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    }

    pub fn reload(&mut self, config: &Value) -> Outcome<()> {
        if !self.alive() {
            return Err(Code::CoreExited.into());
        }
        let path = self.home().join("config.json");
        let text = serde_json::to_vec(config).map_err(|_| fail(Code::CoreFailed, "编码失败"))?;
        journal::write(&path, &text).map_err(|_| fail(Code::CoreFailed, "写不了配置"))?;
        let body = serde_json::json!({ "path": path }).to_string();
        let (status, _) = self.request("PUT", "/configs?force=true", &body, Duration::from_secs(20)).map_err(|e| fail(Code::CoreFailed, e))?;
        if (200..300).contains(&status) { Ok(()) } else { Err(Code::CoreConfigRejected.into()) }
    }

    pub fn alive(&mut self) -> bool {
        self.child.as_mut().is_some_and(|c| matches!(c.try_wait(), Ok(None)))
    }

    pub fn stop(&mut self) -> Outcome<()> {
        if let Some(mut child) = self.child.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
        self.job = None;
        // 上一个服务进程留下的：同一个程序文件的都算
        for pid in leftovers() {
            unsafe {
                let h = OpenProcess(PROCESS_TERMINATE, 0, pid);
                if !h.is_null() {
                    TerminateProcess(h, 1);
                    CloseHandle(h);
                }
            }
        }
        for _ in 0..100 {
            if leftovers().is_empty() && !net::tun_present() {
                let _ = fs::remove_dir_all(self.home());
                return Ok(());
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        Err(fail(Code::CoreFailed, format!("内核或虚拟网卡 {TUN} 没有退出")))
    }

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

    /// 管道没有超时，放到单独的线程里，等不到就不等了
    fn request(&self, method: &str, path: &str, body: &str, timeout: Duration) -> Result<(u16, Vec<u8>), String> {
        let (pipe, text) = (self.pipe.clone(), http_request(method, path, body));
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let result = (|| -> std::io::Result<Vec<u8>> {
                let mut file = OpenOptions::new().read(true).write(true).open(&pipe)?;
                file.write_all(text.as_bytes())?;
                let mut out = vec![];
                // 对面关掉管道算正常结束
                match file.take(8 * 1024 * 1024).read_to_end(&mut out) {
                    Err(e) if out.is_empty() => Err(e),
                    _ => Ok(out),
                }
            })();
            let _ = tx.send(result);
        });
        let raw = rx.recv_timeout(timeout).map_err(|_| "内核没有应答")?.map_err(|_| "连不上内核")?;
        parse_http(&raw).ok_or_else(|| "内核的应答无法识别".into())
    }
}

fn new_job() -> Option<Job> {
    unsafe {
        let job = CreateJobObjectW(std::ptr::null(), std::ptr::null());
        if job.is_null() {
            return None;
        }
        let job = Job(job);
        let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
        info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        let r = SetInformationJobObject(job.0, JobObjectExtendedLimitInformation, (&info as *const JOBOBJECT_EXTENDED_LIMIT_INFORMATION).cast(), std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32);
        (r != 0).then_some(job)
    }
}

/// 进程的程序文件
pub fn image(pid: u32) -> Option<PathBuf> {
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if h.is_null() {
            return None;
        }
        let mut buf = [0u16; 1024];
        let mut len = buf.len() as u32;
        let r = QueryFullProcessImageNameW(h, 0, buf.as_mut_ptr(), &mut len);
        CloseHandle(h);
        (r != 0).then(|| PathBuf::from(String::from_utf16_lossy(&buf[..len as usize])))
    }
}

fn leftovers() -> Vec<u32> {
    let want = program().to_string_lossy().to_ascii_lowercase();
    let name = program().file_name().map(|n| n.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
    net::processes()
        .into_iter()
        .filter(|(_, n)| n.to_ascii_lowercase() == name)
        .filter(|(pid, _)| image(*pid).is_some_and(|p| p.to_string_lossy().to_ascii_lowercase() == want))
        .map(|(pid, _)| pid)
        .collect()
}

/// 内核的程序标识，写进过滤器
pub fn app_id() -> Option<Vec<u8>> {
    super::engine::app_id(&program())
}

/// 测试用的节点程序
pub fn test_permits() -> Vec<Vec<u8>> {
    #[cfg(feature = "test-hooks")]
    if let Some(list) = std::env::var_os("AURA_ISOLATION_TEST_PERMIT") {
        return std::env::split_paths(&list).filter_map(|p| super::engine::app_id(&p)).collect();
    }
    let _ = wide;
    vec![]
}
