//! macOS 的 PF 规则：翻译、读回整理、系统布局检查。都是纯函数，在别的系统上只编译来测试。
//!
//! 规则装在 com.apple 下面自己的子锚点里。系统自带的 /etc/pf.conf 已经有 `anchor "com.apple/*"`，
//! 不用改系统的主规则。子锚点按名字顺序执行，我们的名字排最前；每条规则都带 quick，
//! 一个包命中任何一条就不再看后面的规则，所以别的程序后加的放行规则盖不过我们。

use aura_guard::policy::RuleSet;

pub const PARENT: &str = "com.apple";
pub const NAME: &str = "000.aura-isolation";
pub const ANCHOR: &str = "com.apple/000.aura-isolation";
/// 主规则里必须排第一的那条
pub const ROOT_HOOK: &str = "anchor \"com.apple/*\" all";

/// 一整套规则的文本。名字、地址在 [`RuleSet::check`] 里已经查过，不会注入规则文本
pub fn rules(rules: &RuleSet, core_uid: u32) -> String {
    let mut out: Vec<String> = vec![
        "pass quick on lo0 all no state".into(),
        // DHCP 续租
        "pass out quick inet proto udp from any port 68 to any port 67 no state".into(),
    ];
    // IPv6 邻居发现和路由器请求：不放行的话网卡的地址会失效
    for kind in ["neighbrsol", "neighbradv", "routersol"] {
        out.push(format!("pass out quick inet6 proto icmp6 all icmp6-type {kind} no state"));
    }
    // 局域网：只放行本机这些端口发出的回包。入站不过滤，所以不需要状态
    for lan in &rules.lan {
        for port in &lan.ports {
            for proto in ["tcp", "udp"] {
                out.push(format!("pass out quick on {} inet proto {proto} from any port {port} to {}/{} no state", lan.interface, lan.prefix.network, lan.prefix.bits));
            }
        }
    }
    // 节点只许隔离内核的专用用户连
    for e in &rules.endpoints {
        out.push(format!("pass out quick inet proto tcp from any to {} port {} user {core_uid} keep state", e.ip, e.port));
    }
    if let Some(tun) = &rules.tun {
        out.push(format!("pass out quick on {tun} all no state"));
    }
    // 拒绝时回一个重置，程序马上知道连不上，不用干等超时
    out.push("block return out quick all".into());
    out.join("\n") + "\n"
}

/// pfctl 输出里的规则行。去掉空行和提示
pub fn lines(output: &str) -> Vec<String> {
    output
        .lines()
        .map(|l| l.split_whitespace().collect::<Vec<_>>().join(" "))
        .filter(|l| !l.is_empty() && !l.starts_with("pfctl:") && !l.contains("ALTQ") && !l.starts_with("present in the main ruleset") && !l.starts_with("See /etc/pf.conf"))
        .collect()
}

/// 主规则的第一条必须是系统自带的锚点。后面有什么不要紧：我们的规则都带 quick，命中就结束
pub fn root_ok(main_rules: &str) -> bool {
    lines(main_rules).first().map(String::as_str) == Some(ROOT_HOOK)
}

/// com.apple 下面没有排在我们前面的子锚点。`pfctl -a com.apple -s Anchors` 一行一个
pub fn first_anchor(listing: &str) -> Result<(), String> {
    for line in lines(listing) {
        let name = line.rsplit('/').next().unwrap_or("");
        if !name.is_empty() && name != NAME && name < NAME {
            return Err(format!("别的程序的防火墙规则排在前面（{name}）"));
        }
    }
    Ok(())
}

/// `pfctl -E` 返回的引用编号
pub fn token(output: &str) -> Option<u64> {
    output.lines().find_map(|l| {
        let (key, value) = l.split_once(':')?;
        (key.trim() == "Token").then(|| value.trim().parse().ok()).flatten().filter(|t| *t > 0)
    })
}

/// `pfctl -s info` 说 PF 开着
pub fn enabled(info: &str) -> bool {
    info.lines().any(|l| l.trim_start().starts_with("Status: Enabled"))
}

/// `pfctl -s References` 里还有这个引用
pub fn holds(references: &str, token: u64) -> bool {
    let token = token.to_string();
    references.lines().any(|l| l.split_whitespace().any(|w| w == token))
}

#[cfg(test)]
mod tests {
    use super::*;
    use aura_guard::node::{Endpoint, Limits};
    use aura_guard::policy::{Network, Prefix, Uplink};
    use std::net::Ipv4Addr;

    fn network() -> Network {
        Network { id: "n".into(), uplinks: vec![Uplink { interface: "en0".into(), prefixes: vec![Prefix::private(Ipv4Addr::new(192, 168, 6, 20), 24).unwrap()] }], bridges: vec![] }
    }
    fn endpoints() -> Vec<Endpoint> {
        vec![Endpoint { ip: Ipv4Addr::new(8, 8, 8, 8), port: 443 }, Endpoint { ip: Ipv4Addr::new(1, 2, 3, 4), port: 8443 }]
    }

    #[test]
    fn every_stage_ends_with_a_block_and_only_opens_what_it_should() {
        let sealed = rules(&RuleSet::sealed(&[22], Some(&network())), 299);
        assert!(sealed.ends_with("block return out quick all\n"));
        assert!(!sealed.contains("user") && !sealed.contains("utun"), "{sealed}");
        assert!(sealed.contains("pass out quick on en0 inet proto tcp from any port 22 to 192.168.6.0/24 no state"));

        let dial = rules(&RuleSet::dial(endpoints(), &[], &network()), 299);
        assert!(dial.contains("to 8.8.8.8 port 443 user 299 keep state") && dial.contains("to 1.2.3.4 port 8443 user 299"));
        assert!(!dial.contains("192.168.6.0"), "没选端口就不放行局域网");

        let full = rules(&RuleSet::full(endpoints(), "utun7", &[], &network()), 299);
        let lines: Vec<&str> = full.lines().collect();
        assert_eq!(lines[lines.len() - 2], "pass out quick on utun7 all no state");
        assert!(lines.iter().all(|l| l.contains(" quick ")), "每条都要 quick：{full}");
        assert!(RuleSet::full(endpoints(), "utun7", &[], &network()).check(Limits::default()).is_ok());
    }

    #[test]
    fn readback_and_system_layout() {
        assert_eq!(lines("  pass quick on lo0 all no state\n\nNo ALTQ support in kernel\n"), vec!["pass quick on lo0 all no state"]);
        assert!(root_ok("anchor \"com.apple/*\" all\n"));
        assert!(root_ok("anchor \"com.apple/*\" all\nanchor \"com.apple.internet-sharing\" all\n"), "后面的不要紧");
        assert!(!root_ok("pass out quick all\nanchor \"com.apple/*\" all\n"), "排在前面的放行会盖过我们");
        assert!(!root_ok(""), "系统锚点被删了");
        assert!(first_anchor("  com.apple/200.AirDrop\n  com.apple/250.ApplicationFirewall\n  com.apple/000.aura-isolation\n  com.apple/zz.claude-us\n").is_ok());
        assert!(first_anchor("  com.apple/000.a\n").is_err());
        assert!(first_anchor("").is_ok());
        assert_eq!(token("pf enabled\nToken : 1234567\n"), Some(1234567));
        assert_eq!(token("Token : 0\n"), None);
        assert_eq!(token("pf enabled\n"), None);
        assert!(enabled("Status: Enabled for 0 days 00:01:02           Debug: Urgent\n"));
        assert!(!enabled("Status: Disabled\n"));
        assert!(holds("TOKENS:\nPID      Process Name                  TOKEN                     TIMESTAMP\n1      launchd                       1234567                   1 min\n", 1234567));
        assert!(!holds("TOKENS:\n", 1234567));
    }

    /// 生成的规则要能被系统的 pfctl 解析。只解析不加载，不需要管理员身份
    #[cfg(target_os = "macos")]
    #[test]
    fn the_system_pfctl_accepts_every_stage() {
        use std::io::Write;
        use std::process::{Command, Stdio};
        for set in [RuleSet::sealed(&[22, 5900], Some(&network())), RuleSet::dial(endpoints(), &[22], &network()), RuleSet::full(endpoints(), "utun7", &[22], &network())] {
            let text = rules(&set, 299);
            let mut child = Command::new("/sbin/pfctl").args(["-o", "none", "-nvf", "-"]).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().unwrap();
            child.stdin.take().unwrap().write_all(text.as_bytes()).unwrap();
            let out = child.wait_with_output().unwrap();
            assert!(out.status.success(), "{text}");
            let parsed = lines(&String::from_utf8_lossy(&out.stdout));
            // 关掉优化后不合并、不调换，一条对一条
            assert_eq!(parsed.len(), text.lines().count(), "{parsed:?}");
            assert_eq!(parsed.last().map(String::as_str), Some("block return out quick all"));
            assert!(parsed.iter().all(|l| l.contains(" quick ")));
        }
    }
}
