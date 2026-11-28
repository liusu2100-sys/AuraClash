//! 和系统服务之间的传输。一次请求一条连接，一行一个 JSON。
//!
//! Linux 的服务随 deb 安装；Windows、macOS 的由程序请求管理员授权后安装。
//! 打开 isolation-test 编译选项的隔离测试版会去连测试用的假服务。

use std::sync::Arc;
use std::time::Duration;

#[derive(Debug, Clone, PartialEq)]
pub enum TransportError {
    /// 服务没装
    Missing,
    /// 装了但联系不上、身份不对或者应答不完整
    Failed(String),
}

pub trait Transport: Send + Sync {
    /// 发一帧、收一帧。会阻塞，在阻塞线程里调用
    fn exchange(&self, frame: &[u8], timeout: Duration) -> Result<Vec<u8>, TransportError>;
    /// 以管理员身份离线恢复，会弹出系统的授权窗口
    fn recover(&self) -> Result<(), TransportError>;
    /// 请管理员安装服务、授权当前用户，会弹出系统的授权窗口
    fn setup(&self) -> Result<(), String> {
        Err("这个系统不需要授权".into())
    }
    /// 服务没装，但程序里带着安装文件
    fn installable(&self) -> bool {
        false
    }
    /// 允许 127.0.0.1 上的节点，只有测试服务是这样
    fn allow_loopback(&self) -> bool {
        false
    }
}

/// 这个平台的服务。None 表示还没有实现
pub fn platform(root: &std::path::Path) -> Option<Arc<dyn Transport>> {
    #[cfg(all(unix, feature = "isolation-test"))]
    if root.ends_with("io.github.auraclash.ft") {
        if let Some(path) = std::env::var_os("AURA_ISOLATION_TEST_SOCKET") {
            return Some(Arc::new(unix::Socket::new(path.into(), unix::current_uid(), true)));
        }
        return None;
    }
    let _ = root;
    #[cfg(target_os = "linux")]
    {
        Some(Arc::new(linux::Service::default()))
    }
    #[cfg(target_os = "macos")]
    {
        Some(Arc::new(macos::Service::default()))
    }
    #[cfg(windows)]
    {
        Some(Arc::new(windows::Service))
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
    {
        None
    }
}

#[cfg(all(unix, any(test, target_os = "linux", target_os = "macos", feature = "isolation-test")))]
pub mod unix {
    use super::{check_frame, Transport, TransportError};
    use aura_guard::protocol::MAX_FRAME;
    use std::io::{BufRead, BufReader, Read, Write};
    use std::os::unix::fs::{FileTypeExt, MetadataExt};
    use std::os::unix::net::UnixStream;
    use std::path::PathBuf;
    use std::time::Duration;

    #[cfg(any(test, feature = "isolation-test"))]
    pub fn current_uid() -> u32 {
        extern "C" {
            fn getuid() -> u32;
        }
        unsafe { getuid() }
    }

    /// 套接字对面进程的用户编号
    fn peer_uid(stream: &UnixStream) -> Option<u32> {
        use std::os::fd::AsRawFd;
        #[cfg(target_os = "linux")]
        {
            #[repr(C)]
            struct Ucred {
                pid: i32,
                uid: u32,
                gid: u32,
            }
            extern "C" {
                fn getsockopt(fd: i32, level: i32, name: i32, value: *mut std::ffi::c_void, len: *mut u32) -> i32;
            }
            const SOL_SOCKET: i32 = 1;
            const SO_PEERCRED: i32 = 17;
            let mut cred = Ucred { pid: 0, uid: u32::MAX, gid: u32::MAX };
            let mut len = std::mem::size_of::<Ucred>() as u32;
            let r = unsafe { getsockopt(stream.as_raw_fd(), SOL_SOCKET, SO_PEERCRED, (&mut cred as *mut Ucred).cast(), &mut len) };
            (r == 0).then_some(cred.uid)
        }
        #[cfg(not(target_os = "linux"))]
        {
            extern "C" {
                fn getpeereid(fd: i32, uid: *mut u32, gid: *mut u32) -> i32;
            }
            let (mut uid, mut gid) = (u32::MAX, u32::MAX);
            (unsafe { getpeereid(stream.as_raw_fd(), &mut uid, &mut gid) } == 0).then_some(uid)
        }
    }

    /// 本地套接字。套接字文件必须归指定用户（正式服务是 root），防止别的程序冒充
    pub struct Socket {
        path: PathBuf,
        owner: u32,
        loopback: bool,
    }

    impl Socket {
        pub fn new(path: PathBuf, owner: u32, loopback: bool) -> Self {
            Socket { path, owner, loopback }
        }
    }

    impl Transport for Socket {
        fn exchange(&self, frame: &[u8], timeout: Duration) -> Result<Vec<u8>, TransportError> {
            let meta = std::fs::symlink_metadata(&self.path).map_err(|_| TransportError::Missing)?;
            if meta.uid() != self.owner || !meta.file_type().is_socket() {
                return Err(TransportError::Failed("服务的身份不对".into()));
            }
            let failed = |what: &str| TransportError::Failed(what.into());
            let stream = UnixStream::connect(&self.path).map_err(|_| failed("连不上服务"))?;
            // 正式服务：对面的进程也必须是 root。套接字文件归属可以靠目录权限保证，进程身份更直接
            if self.owner == 0 && peer_uid(&stream) != Some(0) {
                return Err(failed("服务的身份不对"));
            }
            stream.set_read_timeout(Some(timeout)).and_then(|()| stream.set_write_timeout(Some(timeout))).map_err(|_| failed("连不上服务"))?;
            (&stream).write_all(frame).map_err(|_| failed("请求没发出去"))?;
            let mut line = Vec::new();
            BufReader::new((&stream).take(MAX_FRAME as u64 + 1)).read_until(b'\n', &mut line).map_err(|_| failed("等待应答超时"))?;
            check_frame(line)
        }

        // 测试用的假服务直接在套接字上恢复
        fn recover(&self) -> Result<(), TransportError> {
            super::recover_by_frame(self)
        }

        fn allow_loopback(&self) -> bool {
            self.loopback
        }
    }
}

#[cfg(any(test, target_os = "linux", target_os = "macos", windows, feature = "isolation-test"))]
fn check_frame(line: Vec<u8>) -> Result<Vec<u8>, TransportError> {
    if line.len() > aura_guard::protocol::MAX_FRAME || line.last() != Some(&b'\n') {
        return Err(TransportError::Failed("应答不完整".into()));
    }
    Ok(line)
}

/// 服务不需要提权就能恢复的情况（测试）
#[cfg(any(test, all(unix, any(target_os = "linux", target_os = "macos", feature = "isolation-test"))))]
pub fn recover_by_frame(transport: &dyn Transport) -> Result<(), TransportError> {
    use aura_guard::protocol::{Action, Request, Response, PROTOCOL};
    let request = Request { version: PROTOCOL, operation_id: uuid::Uuid::new_v4().simple().to_string(), action: Action::Recover {} };
    let mut frame = serde_json::to_vec(&request).unwrap_or_default();
    frame.push(b'\n');
    let reply = transport.exchange(&frame, Duration::from_secs(60))?;
    match serde_json::from_slice::<Response>(&reply) {
        Ok(r) if r.ok => Ok(()),
        Ok(r) => Err(TransportError::Failed(r.error.map(|e| super::describe(&e)).unwrap_or_default())),
        Err(_) => Err(TransportError::Failed("应答无法识别".into())),
    }
}

/// Linux：随 deb 安装的系统服务。要管理员做的事经 pkexec，由系统弹出授权窗口
#[cfg(target_os = "linux")]
mod linux {
    use super::unix::Socket;
    use super::{Transport, TransportError};
    use std::os::unix::fs::MetadataExt;
    use std::process::{Command, Stdio};
    use std::time::Duration;

    const HELPER: &str = "/usr/libexec/aura-isolation/aura-isolation";
    const SOCKET: &str = "/run/aura-isolation/control.sock";

    pub struct Service(Socket);

    impl Default for Service {
        fn default() -> Self {
            Service(Socket::new(SOCKET.into(), 0, false))
        }
    }

    fn elevated(action: &str) -> Result<(), String> {
        let safe = std::fs::symlink_metadata(HELPER).is_ok_and(|m| m.is_file() && m.uid() == 0 && m.mode() & 0o022 == 0);
        if !safe {
            return Err("没有找到隔离服务，请重新安装 AuraClash".into());
        }
        let status = Command::new("/usr/bin/pkexec").arg(HELPER).arg(action).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status().map_err(|_| "系统里没有 pkexec，无法请求管理员授权")?;
        match status.code() {
            Some(0) => Ok(()),
            // pkexec 的约定：126 用户取消，127 没有权限
            Some(126) => Err("已取消授权".into()),
            Some(127) => Err("没有管理员权限".into()),
            _ => Err("操作没有成功".into()),
        }
    }

    impl Transport for Service {
        fn exchange(&self, frame: &[u8], timeout: Duration) -> Result<Vec<u8>, TransportError> {
            self.0.exchange(frame, timeout)
        }

        fn recover(&self) -> Result<(), TransportError> {
            if std::fs::symlink_metadata(HELPER).is_err() {
                return Err(TransportError::Missing);
            }
            elevated("recover").map_err(TransportError::Failed)
        }

        fn setup(&self) -> Result<(), String> {
            elevated("authorize")
        }
    }
}

/// macOS：本地套接字。安装、恢复由程序旁边的 aura-isolation 经管理员授权后做，系统弹出密码框
#[cfg(target_os = "macos")]
mod macos {
    use super::unix::Socket;
    use super::{Transport, TransportError};
    use std::path::{Path, PathBuf};
    use std::process::{Command, Stdio};

    const SOCKET: &str = "/var/run/aura-isolation/control.sock";
    /// 安装好的服务程序，归 root
    const INSTALLED: &str = "/Library/Application Support/AuraClash Isolation/aura-isolation";

    pub struct Service(Socket);

    impl Default for Service {
        fn default() -> Self {
            Service(Socket::new(SOCKET.into(), 0, false))
        }
    }

    /// 程序旁边带的安装文件（应用包的 Contents/MacOS 里）
    fn bundled() -> Option<PathBuf> {
        let path = std::env::current_exe().ok()?.with_file_name("aura-isolation");
        path.is_file().then_some(path)
    }

    fn uid() -> u32 {
        extern "C" {
            fn getuid() -> u32;
        }
        unsafe { getuid() }
    }

    /// 参数逐个加引号交给 shell，不拼接用户可控的文本
    const SCRIPT: &str = "on run argv\nset command to \"\"\nrepeat with a in argv\nset command to command & quoted form of (a as text) & \" \"\nend repeat\ndo shell script command with administrator privileges with prompt \"AuraClash 需要管理员授权来安装、授权或恢复严格隔离服务\"\nend run";

    fn elevated(program: &Path, args: &[&str]) -> Result<(), String> {
        let output = Command::new("/usr/bin/osascript")
            .arg("-e")
            .arg(SCRIPT)
            .arg(program)
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .output()
            .map_err(|_| "无法请求管理员授权")?;
        if output.status.success() {
            return Ok(());
        }
        Err(failure(&String::from_utf8_lossy(&output.stderr)))
    }

    /// osascript 的报错，格式如“0:180: execution error: 安装失败：原因 (1)”。服务程序的报错不含地址和凭据，原样带上方便排查
    pub fn failure(stderr: &str) -> String {
        // -128：用户点了取消
        if stderr.contains("(-128)") {
            return "已取消授权".into();
        }
        let reason = stderr
            .lines()
            .rev()
            .find_map(|l| l.split_once("execution error:").map(|(_, r)| r.trim()))
            .map(|r| r.rsplit_once(" (").map_or(r, |(m, _)| m).trim().to_string())
            .filter(|r| !r.is_empty());
        reason.map(|r| format!("操作没有成功：{r}")).unwrap_or_else(|| "操作没有成功".into())
    }

    impl Transport for Service {
        fn exchange(&self, frame: &[u8], timeout: std::time::Duration) -> Result<Vec<u8>, TransportError> {
            self.0.exchange(frame, timeout)
        }

        fn recover(&self) -> Result<(), TransportError> {
            if std::fs::symlink_metadata(INSTALLED).is_err() {
                return Err(TransportError::Missing);
            }
            elevated(Path::new(INSTALLED), &["recover"]).map_err(TransportError::Failed)
        }

        fn setup(&self) -> Result<(), String> {
            let helper = bundled().ok_or("没有找到隔离服务的安装文件，请使用正式打包的 AuraClash")?;
            let client = std::env::current_exe().map_err(|_| "找不到程序自己")?;
            elevated(&helper, &["install", "--client", &client.to_string_lossy(), "--user", &uid().to_string()])
        }

        fn installable(&self) -> bool {
            bundled().is_some()
        }
    }

    #[cfg(test)]
    mod tests {
        #[test]
        fn explains_why_authorization_failed() {
            assert_eq!(super::failure("0:180: execution error: User canceled. (-128)\n"), "已取消授权");
            assert_eq!(super::failure("0:180: execution error: 安装失败：AuraClash 程序没有有效的签名 (1)\n"), "操作没有成功：安装失败：AuraClash 程序没有有效的签名");
            assert_eq!(super::failure(""), "操作没有成功");
        }
    }
}

/// Windows：命名管道。安装、恢复由程序旁边的 aura-isolation.exe 提权后做
#[cfg(windows)]
mod windows {
    use super::{check_frame, Transport, TransportError};
    use aura_guard::protocol::MAX_FRAME;
    use std::fs::{File, OpenOptions};
    use std::io::{BufRead, BufReader, Read, Write};
    use std::os::windows::fs::OpenOptionsExt;
    use std::os::windows::io::AsRawHandle;
    use std::path::PathBuf;
    use std::sync::mpsc;
    use std::time::{Duration, Instant};
    use windows_sys::Win32::Foundation::{CloseHandle, GetLastError, LocalFree, ERROR_CANCELLED, ERROR_PIPE_BUSY, ERROR_SUCCESS, HANDLE};
    use windows_sys::Win32::Security::Authorization::{ConvertSidToStringSidW, GetSecurityInfo, SE_KERNEL_OBJECT};
    use windows_sys::Win32::Security::{GetTokenInformation, TokenUser, OWNER_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR, PSID, TOKEN_QUERY, TOKEN_USER};
    use windows_sys::Win32::Storage::FileSystem::SECURITY_IDENTIFICATION;
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, GetExitCodeProcess, OpenProcessToken, WaitForSingleObject, INFINITE};
    use windows_sys::Win32::UI::Shell::{ShellExecuteExW, SEE_MASK_NOASYNC, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW};
    use windows_sys::Win32::UI::WindowsAndMessaging::SW_HIDE;

    const PIPE: &str = r"\\.\pipe\aura-isolation";

    pub struct Service;

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain([0]).collect()
    }

    fn sid_text(sid: PSID) -> Option<String> {
        unsafe {
            let mut text: *mut u16 = std::ptr::null_mut();
            if ConvertSidToStringSidW(sid, &mut text) == 0 {
                return None;
            }
            let mut n = 0;
            while *text.add(n) != 0 {
                n += 1;
            }
            let out = String::from_utf16_lossy(std::slice::from_raw_parts(text, n));
            LocalFree(text.cast());
            Some(out)
        }
    }

    fn current_user() -> Option<String> {
        unsafe {
            let mut token: HANDLE = std::ptr::null_mut();
            if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) == 0 {
                return None;
            }
            let mut len = 0;
            GetTokenInformation(token, TokenUser, std::ptr::null_mut(), 0, &mut len);
            let mut buf = vec![0u64; (len as usize).div_ceil(8).max(1)];
            let ok = GetTokenInformation(token, TokenUser, buf.as_mut_ptr().cast(), len, &mut len);
            CloseHandle(token);
            if ok == 0 {
                return None;
            }
            sid_text((*buf.as_ptr().cast::<TOKEN_USER>()).User.Sid)
        }
    }

    /// 管道归系统或管理员组：普通程序建不出来，冒充不了服务
    fn trusted(pipe: &File) -> bool {
        unsafe {
            let mut owner: PSID = std::ptr::null_mut();
            let mut sd: PSECURITY_DESCRIPTOR = std::ptr::null_mut();
            let r = GetSecurityInfo(pipe.as_raw_handle().cast(), SE_KERNEL_OBJECT, OWNER_SECURITY_INFORMATION, &mut owner, std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut(), &mut sd);
            if r != ERROR_SUCCESS {
                return false;
            }
            let sid = sid_text(owner).unwrap_or_default();
            LocalFree(sd);
            sid == "S-1-5-18" || sid == "S-1-5-32-544"
        }
    }

    fn open(deadline: Instant) -> Result<File, TransportError> {
        loop {
            // 只允许对面查我们是谁，不允许冒充我们
            match OpenOptions::new().read(true).write(true).security_qos_flags(SECURITY_IDENTIFICATION).open(PIPE) {
                Ok(f) => return Ok(f),
                Err(e) if e.raw_os_error() == Some(ERROR_PIPE_BUSY as i32) && Instant::now() < deadline => std::thread::sleep(Duration::from_millis(50)),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Err(TransportError::Missing),
                Err(_) => return Err(TransportError::Failed("连不上服务".into())),
            }
        }
    }

    /// 程序旁边带的安装文件
    fn helper() -> Option<PathBuf> {
        let path = std::env::current_exe().ok()?.with_file_name("aura-isolation.exe");
        path.is_file().then_some(path)
    }

    fn elevated(args: &str) -> Result<(), String> {
        let helper = helper().ok_or("没有找到隔离服务的安装文件，请重新安装 AuraClash")?;
        let (verb, file, params) = (wide("runas"), wide(&helper.to_string_lossy()), wide(args));
        unsafe {
            let mut info: SHELLEXECUTEINFOW = std::mem::zeroed();
            info.cbSize = std::mem::size_of::<SHELLEXECUTEINFOW>() as u32;
            info.fMask = SEE_MASK_NOCLOSEPROCESS | SEE_MASK_NOASYNC;
            info.lpVerb = verb.as_ptr();
            info.lpFile = file.as_ptr();
            info.lpParameters = params.as_ptr();
            info.nShow = SW_HIDE;
            if ShellExecuteExW(&mut info) == 0 {
                return Err(if GetLastError() == ERROR_CANCELLED { "已取消授权".into() } else { "无法请求管理员权限".into() });
            }
            if info.hProcess.is_null() {
                return Err("操作没有成功".into());
            }
            WaitForSingleObject(info.hProcess, INFINITE);
            let mut code = 1;
            GetExitCodeProcess(info.hProcess, &mut code);
            CloseHandle(info.hProcess);
            if code == 0 { Ok(()) } else { Err("操作没有成功".into()) }
        }
    }

    impl Transport for Service {
        fn exchange(&self, frame: &[u8], timeout: Duration) -> Result<Vec<u8>, TransportError> {
            let deadline = Instant::now() + timeout;
            let pipe = open(deadline)?;
            if !trusted(&pipe) {
                return Err(TransportError::Failed("服务的身份不对".into()));
            }
            // 管道没有超时，放到单独的线程里，等不到就不等了
            let (tx, rx) = mpsc::channel();
            let frame = frame.to_vec();
            std::thread::spawn(move || {
                let mut pipe = pipe;
                let result = pipe.write_all(&frame).and_then(|()| {
                    let mut line = vec![];
                    BufReader::new(pipe.take(MAX_FRAME as u64 + 1)).read_until(b'\n', &mut line).map(|_| line)
                });
                let _ = tx.send(result);
            });
            match rx.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
                Ok(Ok(line)) => check_frame(line),
                Ok(Err(_)) => Err(TransportError::Failed("应答不完整".into())),
                Err(_) => Err(TransportError::Failed("等待应答超时".into())),
            }
        }

        fn recover(&self) -> Result<(), TransportError> {
            if helper().is_none() {
                return Err(TransportError::Missing);
            }
            elevated("recover").map_err(TransportError::Failed)
        }

        fn setup(&self) -> Result<(), String> {
            let client = std::env::current_exe().map_err(|_| "找不到程序自己")?;
            let user = current_user().ok_or("查不到当前用户")?;
            elevated(&format!("install --client \"{}\" --user {user}", client.display()))
        }

        fn installable(&self) -> bool {
            helper().is_some()
        }
    }
}
