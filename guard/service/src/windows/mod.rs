//! Windows 后端：过滤平台（WFP）阻断、系统服务、命名管道。
//! 隔离内核用自带的虚拟网卡和路由，退出后自动消失；不改系统 DNS 设置和防火墙规则。

mod auth;
mod core;
mod engine;
mod journal;
mod net;
mod pipe;
mod platform;
mod security;
mod serve;
mod setup;

use aura_guard::protocol::{Code, Failure};

pub const SERVICE: &str = "AuraIsolation";
pub const PIPE: &str = r"\\.\pipe\aura-isolation";
/// 隔离内核建的虚拟网卡
pub const TUN: &str = "AuraIsolation";

pub fn fail(code: Code, detail: impl Into<String>) -> Failure {
    Failure::with(code, detail)
}

pub fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}

/// 以 0 结尾的宽字符串
///
/// # Safety
/// 指针要么为空，要么指向以 0 结尾的字符串
pub unsafe fn from_wide(p: *const u16) -> String {
    if p.is_null() {
        return String::new();
    }
    let mut n = 0;
    while *p.add(n) != 0 {
        n += 1;
    }
    String::from_utf16_lossy(std::slice::from_raw_parts(p, n))
}

pub fn main(args: &[String]) -> i32 {
    let command = args.first().map(String::as_str).unwrap_or("");
    match command {
        // 由服务管理器启动
        "run" => serve::run(),
        // 在控制台里跑，测试用
        "console" => serve::console(),
        "install" => setup::install(&args[1..]),
        "uninstall" => setup::uninstall(),
        "recover" => serve::recover(),
        // 测试用：删掉一条阻断，看服务发现不发现
        #[cfg(feature = "test-hooks")]
        "sabotage" => i32::from(engine::Engine::open().and_then(|w| w.sabotage()).is_err()),
        // 测试用：过滤器的条数
        #[cfg(feature = "test-hooks")]
        "filters" => {
            println!("{}", engine::Engine::open().and_then(|w| w.list()).map(|l| l.len()).unwrap_or(0));
            0
        }
        // 测试用：规则里的程序标识
        #[cfg(feature = "test-hooks")]
        "dump" => {
            let id = engine::app_id(&security::program_dir().join("aura-core.exe")).unwrap_or_default();
            println!("{} {}", id.len(), String::from_utf16_lossy(&id.chunks(2).map(|c| u16::from_le_bytes([c[0], *c.get(1).unwrap_or(&0)])).collect::<Vec<_>>()));
            0
        }
        "version" => {
            println!("{}", env!("CARGO_PKG_VERSION"));
            0
        }
        _ => {
            eprintln!("用法：aura-isolation run | console | install | uninstall | recover | version");
            2
        }
    }
}
