//! AuraClash 严格隔离的系统服务。以系统权限运行，只接受本机的结构化请求，不接受命令、路径和规则文本。

#[cfg_attr(not(any(target_os = "linux", target_os = "macos", windows)), allow(dead_code))]
mod common;
// 规则翻译是纯函数，在别的系统上只编译来测试
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
mod nft;
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
mod pf;
#[cfg_attr(not(windows), allow(dead_code))]
mod wfp;

#[cfg(any(target_os = "linux", target_os = "macos"))]
mod posix;

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(windows)]
mod windows;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    #[cfg(target_os = "linux")]
    std::process::exit(linux::main(&args));
    #[cfg(target_os = "macos")]
    std::process::exit(macos::main(&args));
    #[cfg(windows)]
    std::process::exit(windows::main(&args));
    #[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
    {
        let _ = args;
        eprintln!("这个系统上的隔离服务还没有实现");
        std::process::exit(2);
    }
}
