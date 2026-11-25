//! Linux 后端：nftables 阻断、专用用户、服务建的 TUN、按用户的策略路由。
//! 不改 resolv.conf、NetworkManager 和别的防火墙表。

mod auth;
mod core;
mod journal;
mod net;
mod platform;
mod route;
mod run;
mod serve;
mod tun;

use aura_guard::protocol::{Code, Failure};

/// 隔离内核的专用用户，安装时建
pub const USER: &str = "aura-isolation";
pub const RUN_DIR: &str = "/run/aura-isolation";
pub const STATE_DIR: &str = "/var/lib/aura-isolation";
pub const CONF_DIR: &str = "/etc/aura-isolation";
pub const SOCKET: &str = "/run/aura-isolation/control.sock";
pub const TUN: &str = "aura-iso0";

pub fn fail(code: Code, detail: impl Into<String>) -> Failure {
    Failure::with(code, detail)
}

pub fn main(args: &[String]) -> i32 {
    let command = args.first().map(String::as_str).unwrap_or("");
    if unsafe { libc::geteuid() } != 0 {
        eprintln!("需要管理员身份");
        return 1;
    }
    match command {
        "run" => serve::run(),
        "recover" => serve::recover(),
        "relay" => serve::relay(),
        "authorize" => auth::authorize(),
        // 安装包用：隔离开着返回 0
        "enabled" => i32::from(!journal::exists()),
        "version" => {
            println!("{}", env!("CARGO_PKG_VERSION"));
            0
        }
        _ => {
            eprintln!("用法：aura-isolation run | recover | relay | authorize | enabled | version");
            2
        }
    }
}
