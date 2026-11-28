//! 系统 DNS：开启时把每个网络服务的 DNS 设成 utun 里的地址，查询经 utun 由隔离内核接住，再经节点上的加密 DNS 回答。
//!
//! 必须改：DNS 服务器常在局域网里（比如路由器），走直连网段的路由，进不了 utun，阻断规则下就查不通。
//! 开启前记下原来的设置（快照存在恢复记录里），关闭、恢复时按快照还原。
//! 隔离期间新出现的网络服务不在快照里：只要它的 DNS 还是我们设的地址，还原时清空。

use super::run;
use super::tun::DNS;
use serde_json::{json, Map, Value};
use std::net::IpAddr;

/// 所有网络服务的名字，停用的也算（停用的前面有星号）
pub fn parse_services(output: &str) -> Vec<String> {
    output.lines().skip(1).map(|l| l.trim().trim_start_matches('*').trim().to_string()).filter(|l| !l.is_empty()).collect()
}

/// `networksetup -getdnsservers` 的输出。没设时是一句话
pub fn parse_servers(output: &str) -> Vec<String> {
    output.lines().map(str::trim).filter(|l| l.parse::<IpAddr>().is_ok()).map(String::from).collect()
}

fn services() -> Result<Vec<String>, String> {
    let out = run::check("networksetup", &["-listallnetworkservices"], None)?;
    Ok(parse_services(&String::from_utf8_lossy(&out)))
}

fn servers(service: &str) -> Result<Vec<String>, String> {
    let out = run::check("networksetup", &["-getdnsservers", service], None)?;
    Ok(parse_servers(&String::from_utf8_lossy(&out)))
}

fn set(service: &str, list: &[String]) -> Result<(), String> {
    let mut args = vec!["-setdnsservers", service];
    if list.is_empty() {
        args.push("Empty");
    } else {
        args.extend(list.iter().map(String::as_str));
    }
    run::check("networksetup", &args, None).map(|_| ())
}

fn ours() -> Vec<String> {
    vec![DNS.to_string()]
}

/// 记下每个网络服务现在的 DNS。已经是我们的地址（上次没正常还原）的记成“没设”
pub fn snapshot() -> Result<Value, String> {
    let mut map = Map::new();
    for service in services()? {
        let list = servers(&service)?;
        let list = if list == ours() { vec![] } else { list };
        map.insert(service, json!(list));
    }
    Ok(json!({ "dns": map }))
}

fn saved(snapshot: &Value, service: &str) -> Option<Vec<String>> {
    snapshot["dns"].get(service).and_then(Value::as_array).map(|l| l.iter().filter_map(Value::as_str).filter(|s| s.parse::<IpAddr>().is_ok()).map(String::from).collect())
}

/// 还原时这个服务应该是什么。None：不管它
pub fn wanted(snapshot: &Value, service: &str, now: &[String]) -> Option<Vec<String>> {
    match saved(snapshot, service) {
        Some(list) => Some(list),
        None if now == ours().as_slice() => Some(vec![]),
        None => None,
    }
}

pub fn capture() -> Result<(), String> {
    for service in services()? {
        if servers(&service)? != ours() {
            set(&service, &ours())?;
        }
    }
    flush();
    Ok(())
}

pub fn release(snapshot: &Value) -> Result<(), String> {
    for service in services()? {
        let now = servers(&service)?;
        if let Some(want) = wanted(snapshot, &service, &now) {
            if now != want {
                set(&service, &want)?;
            }
        }
    }
    flush();
    Ok(())
}

pub fn restored(snapshot: &Value) -> Result<bool, String> {
    for service in services()? {
        let now = servers(&service)?;
        if wanted(snapshot, &service, &now).is_some_and(|want| want != now) {
            return Ok(false);
        }
    }
    Ok(true)
}

/// 清掉系统的 DNS 缓存，免得还用着旧的结果
pub fn flush() {
    let _ = run::run("dscacheutil", &["-flushcache"], None);
    let _ = run::run("killall", &["-HUP", "mDNSResponder"], None);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_networksetup_output() {
        let list = "An asterisk (*) denotes that a network service is disabled.\nWi-Fi\n*Thunderbolt Bridge\nUSB 10/100/1000 LAN\n";
        assert_eq!(parse_services(list), vec!["Wi-Fi", "Thunderbolt Bridge", "USB 10/100/1000 LAN"]);
        assert!(parse_servers("There aren't any DNS Servers set on Wi-Fi.\n").is_empty());
        assert_eq!(parse_servers("192.168.6.1\nfe80::1\n"), vec!["192.168.6.1", "fe80::1"]);
    }

    #[test]
    fn restores_from_the_snapshot_and_cleans_up_new_services() {
        let snap = json!({ "dns": { "Wi-Fi": ["192.168.6.1"], "Ethernet": [] } });
        let mine = ours();
        assert_eq!(wanted(&snap, "Wi-Fi", &mine), Some(vec!["192.168.6.1".to_string()]));
        assert_eq!(wanted(&snap, "Ethernet", &mine), Some(vec![]));
        assert_eq!(wanted(&snap, "USB LAN", &mine), Some(vec![]), "隔离期间新出现、被我们改过的清空");
        assert_eq!(wanted(&snap, "USB LAN", &["9.9.9.9".to_string()]), None, "用户自己设的不动");
        assert_eq!(wanted(&json!({ "dns": { "Wi-Fi": ["x; rm"] } }), "Wi-Fi", &mine), Some(vec![]), "快照里不是地址的丢掉");
    }
}
