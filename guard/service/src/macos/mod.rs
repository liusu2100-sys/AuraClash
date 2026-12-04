//! macOS 后端：PF 阻断、专用用户、服务建的 utun、两条半边默认路由、系统 DNS 指向虚拟网卡。
//!
//! 不需要 Developer ID 证书：安装时由管理员输入密码确认，服务记下授权的用户和 AuraClash 程序的签名摘要（cdhash），
//! 以后只认这个用户用这个程序。程序更新后摘要变了，要再授权一次。
//! 不改系统的主防火墙规则和 /etc/pf.conf，只动 com.apple 下面自己的子锚点。

mod auth;
mod core;
mod dns;
mod firewall;
mod journal;
mod net;
mod platform;
mod route;
// 有的函数 macOS 用不到（和 Linux 版的同名模块一样）
#[allow(dead_code)]
mod run;
mod serve;
mod setup;
mod sign;
mod tun;

use aura_guard::protocol::{Code, Failure};

/// 隔离内核的专用用户，安装时建
pub const USER: &str = "_auraisolation";
/// 程序和授权名单，归 root、别人只读
pub const PROGRAM_DIR: &str = "/Library/Application Support/AuraClash Isolation";
/// 恢复记录，只有 root 能进
pub const STATE_DIR: &str = "/Library/Application Support/AuraClash Isolation/state";
pub const RUN_DIR: &str = "/var/run/aura-isolation";
pub const SOCKET: &str = "/var/run/aura-isolation/control.sock";
pub const LABEL: &str = "io.github.auraclash.isolation";
pub const PLIST: &str = "/Library/LaunchDaemons/io.github.auraclash.isolation.plist";

pub fn fail(code: Code, detail: impl Into<String>) -> Failure {
    Failure::with(code, detail)
}

pub fn root() -> bool {
    unsafe { libc::geteuid() == 0 }
}

pub fn main(args: &[String]) -> i32 {
    let command = args.first().map(String::as_str).unwrap_or("");
    if command == "version" {
        println!("{}", env!("CARGO_PKG_VERSION"));
        return 0;
    }
    if !root() {
        eprintln!("需要管理员身份");
        return 1;
    }
    match command {
        // 由 launchd 启动
        "run" => serve::run(),
        // 由 AuraClash 请求管理员授权后调用：install --client <AuraClash 程序> --user <用户编号>
        "install" => setup::install(&args[1..]),
        "uninstall" => setup::uninstall(),
        "recover" => serve::recover(),
        // 隔离开着（或者没正常结束）返回 0
        "enabled" => i32::from(!journal::exists()),
        _ => {
            eprintln!("用法：aura-isolation run | install | uninstall | recover | enabled | version");
            2
        }
    }
}
