//! Linux 和 macOS 共用：调用系统命令、恢复记录。

pub mod journal;
// 有的函数只有其中一个系统用
#[allow(dead_code)]
pub mod run;

/// 恢复记录所在的目录，只有 root 能进
#[cfg(target_os = "linux")]
pub const STATE_DIR: &str = "/var/lib/aura-isolation";
#[cfg(target_os = "macos")]
pub const STATE_DIR: &str = "/Library/Application Support/AuraClash Isolation/state";
