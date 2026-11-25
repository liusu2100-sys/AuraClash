//! 由服务生成隔离内核的配置。只有批准的节点和一条“全部走代理”的规则，没有直连、没有外部规则集和 GEO 更新。

use crate::node::Node;
use serde_json::{json, Map, Value};

pub const GROUP: &str = "GUARD-PROXY";
const PROBE_URL: &str = "https://www.gstatic.com/generate_204";

/// 各平台不同的部分
#[derive(Debug, Clone, PartialEq)]
pub struct Layout {
    /// 内核 DNS 监听地址，系统 DNS 指向它
    pub dns_listen: String,
    pub tun_device: Option<String>,
    /// 服务建好 TUN 再传给内核时的描述符。有它时内核不建接口、不改 DNS
    pub tun_fd: Option<i32>,
    pub mtu: u32,
    /// 由内核自己加路由（Windows），还是由服务加（macOS、Linux）
    pub auto_route: bool,
    /// 内核自己找出口网卡。Linux 上出口由按用户的路由规则决定，不需要
    pub auto_detect: bool,
    /// native：给虚拟网卡配 DNS（Windows），网卡没了就没了；disabled：内核不碰 DNS
    pub dns_mode: &'static str,
}

pub fn build(nodes: &[Node], layout: &Layout) -> Value {
    let doh: Vec<String> = ["1.1.1.1", "8.8.8.8"].iter().map(|ip| format!("https://{ip}/dns-query#{GROUP}")).collect();
    let names: Vec<&Value> = nodes.iter().map(|n| &n.config["name"]).collect();
    let mut tun = json!({
        "enable": true, "stack": "gvisor", "mtu": layout.mtu, "auto-route": layout.auto_route,
        // 出口限制由系统规则负责。内核自带的 strict-route 在 Windows 上会给内核进程加最高权重的放行，反而盖过我们的限制
        "strict-route": false, "auto-redirect": false, "auto-detect-interface": layout.auto_detect,
        "dns-mode": layout.dns_mode, "dns-hijack": ["any:53", "tcp://any:53"],
    });
    let map = tun.as_object_mut().expect("tun 是对象");
    if let Some(device) = &layout.tun_device {
        map.insert("device".into(), device.clone().into());
    }
    if let Some(fd) = layout.tun_fd {
        map.insert("file-descriptor".into(), fd.into());
    }
    json!({
        "mode": "rule", "ipv6": false, "allow-lan": false, "bind-address": "127.0.0.1", "log-level": "error",
        "find-process-mode": "off", "geo-auto-update": false, "external-controller": "",
        "profile": { "store-selected": false, "store-fake-ip": false },
        "tun": tun,
        "dns": {
            "enable": true, "listen": layout.dns_listen, "ipv6": false, "use-system-hosts": true, "enhanced-mode": "redir-host",
            "prefer-h3": false, "respect-rules": true,
            "default-nameserver": ["1.1.1.1"], "nameserver": doh, "proxy-server-nameserver": doh,
        },
        "proxies": nodes.iter().map(|n| Value::Object(n.config.clone())).collect::<Vec<_>>(),
        "proxy-groups": [{
            "name": GROUP, "type": "fallback", "proxies": names, "empty-fallback": "REJECT",
            "url": PROBE_URL, "interval": 90, "timeout": 5000, "lazy": false,
        }],
        "rules": [format!("MATCH,{GROUP}")],
    })
}

/// 配置里有没有任何能直连的路径。写测试和上线前自查用。
pub fn has_direct_path(config: &Value) -> bool {
    let text = |v: &Value| v.as_str().unwrap_or("").to_ascii_uppercase();
    let rules = config["rules"].as_array().cloned().unwrap_or_default();
    let groups = config["proxy-groups"].as_array().cloned().unwrap_or_default();
    let forbidden = |name: &str| matches!(name, "DIRECT" | "PASS" | "COMPATIBLE" | "GLOBAL");
    let extra: Map<String, Value> = config.as_object().cloned().unwrap_or_default();
    rules.len() != 1
        || text(&rules[0]) != format!("MATCH,{GROUP}")
        || groups.iter().any(|g| !g["proxies"].as_array().is_some_and(|p| p.iter().all(|n| !forbidden(&text(n)))))
        || ["proxy-providers", "rule-providers", "listeners", "tunnels", "sub-rules"].iter().any(|k| extra.contains_key(*k))
        || !config["dns"]["nameserver"].as_array().is_some_and(|n| n.iter().all(|s| s.as_str().unwrap_or("").ends_with(&format!("#{GROUP}"))))
        || config["ipv6"] != json!(false)
        || config["allow-lan"] != json!(false)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::node::{validate, Limits};

    fn node(i: usize) -> Node {
        validate(&json!({ "type": "trojan", "server": format!("8.8.8.{i}"), "port": 443, "password": "p", "sni": "a.example.com" }), i, Limits::default()).unwrap()
    }
    fn layout() -> Layout {
        Layout { dns_listen: "127.77.0.1:53".into(), tun_device: Some("utun66".into()), tun_fd: Some(9), mtu: 1400, auto_route: false, auto_detect: true, dns_mode: "disabled" }
    }

    #[test]
    fn everything_goes_through_the_group() {
        let c = build(&[node(1), node(2)], &layout());
        assert!(!has_direct_path(&c));
        assert_eq!(c["proxy-groups"][0]["proxies"], json!(["guard-1", "guard-2"]));
        assert_eq!(c["tun"]["strict-route"], json!(false));
        assert_eq!((c["tun"]["file-descriptor"].clone(), c["tun"]["device"].clone()), (json!(9), json!("utun66")));
        assert_eq!(c["external-controller"], json!(""), "不开控制接口");
    }

    #[test]
    fn direct_path_detection_catches_changes() {
        let good = build(&[node(1)], &layout());
        let change = |f: &dyn Fn(&mut Value)| {
            let mut c = good.clone();
            f(&mut c);
            has_direct_path(&c)
        };
        assert!(change(&|c| c["rules"] = json!(["DOMAIN-SUFFIX,cn,DIRECT", format!("MATCH,{GROUP}")])));
        assert!(change(&|c| c["proxy-groups"][0]["proxies"] = json!(["guard-1", "DIRECT"])));
        assert!(change(&|c| c["proxy-providers"] = json!({})));
        assert!(change(&|c| c["dns"]["nameserver"] = json!(["223.5.5.5"])));
        assert!(change(&|c| c["ipv6"] = json!(true)));
        assert!(change(&|c| c["allow-lan"] = json!(true)));
    }
}
