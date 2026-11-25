//! 和系统服务之间的传输。一次请求一条连接，一行一个 JSON。
//!
//! macOS、Windows 的系统服务还没有，所以正式版这里总是“没有服务”，界面不出现隔离功能。
//! 只有打开 isolation-test 编译选项的隔离测试版会去连测试用的假服务。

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
    /// 以管理员身份发一帧（离线恢复用）
    fn exchange_elevated(&self, frame: &[u8], timeout: Duration) -> Result<Vec<u8>, TransportError>;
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
            return Some(Arc::new(unix::Socket::new(path.into(), unix::current_uid())));
        }
    }
    let _ = root;
    None
}

#[cfg(all(unix, any(test, feature = "isolation-test")))]
pub mod unix {
    use super::{Transport, TransportError};
    use aura_guard::protocol::MAX_FRAME;
    use std::io::{BufRead, BufReader, Read, Write};
    use std::os::unix::fs::{FileTypeExt, MetadataExt};
    use std::os::unix::net::UnixStream;
    use std::path::PathBuf;
    use std::time::Duration;

    extern "C" {
        fn getuid() -> u32;
    }

    pub fn current_uid() -> u32 {
        unsafe { getuid() }
    }

    /// 本地套接字。套接字文件必须归指定用户（正式服务是 root），防止别的程序冒充
    pub struct Socket {
        path: PathBuf,
        owner: u32,
    }

    impl Socket {
        pub fn new(path: PathBuf, owner: u32) -> Self {
            Socket { path, owner }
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
            if line.len() > MAX_FRAME || line.last() != Some(&b'\n') {
                return Err(failed("应答不完整"));
            }
            Ok(line)
        }

        fn exchange_elevated(&self, frame: &[u8], timeout: Duration) -> Result<Vec<u8>, TransportError> {
            self.exchange(frame, timeout)
        }

        fn allow_loopback(&self) -> bool {
            true
        }
    }
}
