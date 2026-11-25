//! 和系统服务之间的传输。一次请求一条连接，一行一个 JSON。
//!
//! Linux 的服务随 deb 安装，套接字归 root。macOS、Windows 的服务还没有，那里总是“没有服务”，界面不出现隔离功能。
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
    /// 以管理员身份发一帧（离线恢复用），会弹出系统的授权窗口
    fn exchange_elevated(&self, frame: &[u8], timeout: Duration) -> Result<Vec<u8>, TransportError>;
    /// 请管理员授权当前用户使用隔离
    fn authorize(&self) -> Result<(), String> {
        Err("这个系统不需要授权".into())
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
    #[cfg(not(target_os = "linux"))]
    {
        None
    }
}

#[cfg(all(unix, any(test, target_os = "linux", feature = "isolation-test")))]
pub mod unix {
    use super::{Transport, TransportError};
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
            stream.set_read_timeout(Some(timeout)).and_then(|()| stream.set_write_timeout(Some(timeout))).map_err(|_| failed("连不上服务"))?;
            (&stream).write_all(frame).map_err(|_| failed("请求没发出去"))?;
            let mut line = Vec::new();
            BufReader::new((&stream).take(MAX_FRAME as u64 + 1)).read_until(b'\n', &mut line).map_err(|_| failed("等待应答超时"))?;
            check_frame(line)
        }

        fn exchange_elevated(&self, frame: &[u8], timeout: Duration) -> Result<Vec<u8>, TransportError> {
            self.exchange(frame, timeout)
        }

        fn allow_loopback(&self) -> bool {
            self.loopback
        }
    }

    pub fn check_frame(line: Vec<u8>) -> Result<Vec<u8>, TransportError> {
        if line.len() > MAX_FRAME || line.last() != Some(&b'\n') {
            return Err(TransportError::Failed("应答不完整".into()));
        }
        Ok(line)
    }
}

/// Linux：随 deb 安装的系统服务。要管理员做的事经 pkexec，由系统弹出授权窗口
#[cfg(target_os = "linux")]
mod linux {
    use super::unix::{check_frame, Socket};
    use super::{Transport, TransportError};
    use std::io::Write;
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

    fn elevated(action: &str, input: &[u8]) -> Result<Vec<u8>, String> {
        let safe = std::fs::symlink_metadata(HELPER).is_ok_and(|m| m.is_file() && m.uid() == 0 && m.mode() & 0o022 == 0);
        if !safe {
            return Err("没有找到隔离服务，请重新安装 AuraClash".into());
        }
        let mut child = Command::new("/usr/bin/pkexec").arg(HELPER).arg(action).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().map_err(|_| "系统里没有 pkexec，无法请求管理员授权")?;
        if let Some(mut pipe) = child.stdin.take() {
            let _ = pipe.write_all(input);
        }
        let out = child.wait_with_output().map_err(|_| "授权没有完成")?;
        match out.status.code() {
            Some(0) => Ok(out.stdout),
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

        fn exchange_elevated(&self, frame: &[u8], _: Duration) -> Result<Vec<u8>, TransportError> {
            if std::fs::symlink_metadata(HELPER).is_err() {
                return Err(TransportError::Missing);
            }
            check_frame(elevated("relay", frame).map_err(TransportError::Failed)?)
        }

        fn authorize(&self) -> Result<(), String> {
            elevated("authorize", b"").map(|_| ())
        }
    }
}
