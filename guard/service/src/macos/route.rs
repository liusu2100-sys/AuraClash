//! 路由：两条半边默认路由（0/1、128/1）指向 utun，比系统的默认路由更具体，公网都走 utun。
//! 系统的默认路由不动：隔离内核把连接绑在物理网卡上（IP_BOUND_IF），按那块网卡自己的路由出去。
//! 直连网段的路由更具体，局域网回包照旧走物理网卡。utun 消失时这两条路由自动没了。

use super::run;

const HALVES: [&str; 2] = ["0.0.0.0/1", "128.0.0.0/1"];
/// 两边各挑一个公网地址，确认都走 utun
const SAMPLES: [&str; 2] = ["1.1.1.1", "203.0.114.1"];

pub fn up(tun: &str) -> Result<(), String> {
    down(tun)?;
    for net in HALVES {
        run::check("route", &["-q", "-n", "add", "-inet", "-net", net, "-interface", tun], None)?;
    }
    if !is_up(tun)? {
        return Err("路由没有生效".into());
    }
    Ok(())
}

/// `route -n get` 的输出里，这个地址走哪块网卡
pub fn interface_of(output: &str) -> Option<&str> {
    output.lines().find_map(|l| l.trim().strip_prefix("interface:")).map(str::trim)
}

pub fn is_up(tun: &str) -> Result<bool, String> {
    for ip in SAMPLES {
        let out = run::check("route", &["-n", "get", "-inet", ip], None)?;
        if interface_of(&String::from_utf8_lossy(&out)) != Some(tun) {
            return Ok(false);
        }
    }
    Ok(true)
}

/// 删掉挂在这块 utun 上的两条路由。不在就算删掉了
pub fn down(tun: &str) -> Result<(), String> {
    for net in HALVES {
        let _ = run::run("route", &["-q", "-n", "delete", "-inet", "-net", net, "-interface", tun], None);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_interface_from_route_get() {
        let out = "   route to: 1.1.1.1\ndestination: 0.0.0.0\n       mask: 128.0.0.0\n  interface: utun7\n      flags: <UP,DONE,STATIC>\n";
        assert_eq!(interface_of(out), Some("utun7"));
        assert_eq!(interface_of("route: writing to routing socket: not in table\n"), None);
    }
}
