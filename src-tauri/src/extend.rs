//! 扩展配置（YAML Merge）与扩展脚本（JavaScript），语义与 Clash Verge Rev 保持一致：
//! - 列表与标量直接替换；嵌套对象逐键合并；dns 与 hosts 整体替换
//! - prepend-/append- 前缀的 rules / proxies / proxy-groups 做列表拼接
//! - 由应用接管的字段会被忽略并记录提示
//! - 脚本形如 `function main(config, profileName) { return config }`，运行在无网络、无文件访问的 QuickJS 沙箱中

use serde::Serialize;
use serde_yaml::{Mapping, Value};
#[cfg(not(any(target_os = "android", target_os = "ios")))]
use std::time::{Duration, Instant};

/// 由应用设置接管、扩展不能修改的顶层字段
pub const OWNED_KEYS: &[&str] = &[
    "external-controller",
    "external-controller-tls",
    "external-controller-unix",
    "external-controller-pipe",
    "external-controller-cors",
    "external-ui",
    "secret",
    "mixed-port",
    "socks-port",
    "port",
    "redir-port",
    "tproxy-port",
    "mode",
    "allow-lan",
    "log-level",
    "ipv6",
    "unified-delay",
];

/// TUN 中由应用接管的子字段
pub const OWNED_TUN_KEYS: &[&str] = &["enable", "stack", "device", "auto-route", "route-exclude-address", "auto-redirect", "auto-detect-interface", "dns-hijack", "strict-route", "mtu"];

const LIST_OPS: &[(&str, &str, bool)] = &[
    ("prepend-rules", "rules", true),
    ("append-rules", "rules", false),
    ("prepend-proxies", "proxies", true),
    ("append-proxies", "proxies", false),
    ("prepend-proxy-groups", "proxy-groups", true),
    ("append-proxy-groups", "proxy-groups", false),
];

pub const MERGE_TEMPLATE: &str = "# 扩展配置（YAML）：覆盖或合并到订阅配置之上\n# 列表与标量直接替换，嵌套对象逐键合并，dns 与 hosts 整体替换\n# 以下特殊键用于在原有列表前后插入：\n# prepend-rules / append-rules / prepend-proxies / append-proxies / prepend-proxy-groups / append-proxy-groups\n\nprepend-rules: []\nappend-rules: []\n";

pub const SCRIPT_TEMPLATE: &str = "// 扩展脚本：在 main 中修改并返回配置\n// 运行环境为沙箱，不能访问网络或文件；可以使用 console.log 输出到扩展日志\nfunction main(config, profileName) {\n  return config;\n}\n";

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Notice {
    pub scope: String,
    pub level: String,
    pub message: String,
}

impl Notice {
    fn new(scope: &str, level: &str, message: impl Into<String>) -> Self {
        Notice { scope: scope.into(), level: level.into(), message: message.into() }
    }
}

fn merge_value(base: &mut Value, patch: &Value) {
    match (base, patch) {
        (Value::Mapping(b), Value::Mapping(p)) => {
            for (k, v) in p {
                match b.get_mut(k) {
                    Some(existing) if existing.is_mapping() && v.is_mapping() => merge_value(existing, v),
                    _ => {
                        b.insert(k.clone(), v.clone());
                    }
                }
            }
        }
        (b, p) => *b = p.clone(),
    }
}

/// 应用扩展配置，返回被它插入的规则（用于规则来源标注）
pub fn apply_merge(cfg: &mut Mapping, merge_text: &str, scope: &str, notices: &mut Vec<Notice>) -> Result<Vec<String>, String> {
    if merge_text.trim().is_empty() {
        return Ok(vec![]);
    }
    let parsed: Value = serde_yaml::from_str(merge_text).map_err(|e| format!("{scope}不是有效的 YAML：{e}"))?;
    let merge = match parsed {
        Value::Mapping(m) => m,
        Value::Null => return Ok(vec![]),
        _ => return Err(format!("{scope}顶层必须是键值结构")),
    };
    let mut added_rules = vec![];
    for (k, v) in &merge {
        let Some(key) = k.as_str() else { continue };
        if let Some((_, target, front)) = LIST_OPS.iter().find(|(op, _, _)| *op == key) {
            let Some(items) = v.as_sequence() else {
                if !v.is_null() {
                    notices.push(Notice::new(scope, "warn", format!("{key} 应为列表，已忽略")));
                }
                continue;
            };
            if *target == "rules" {
                added_rules.extend(items.iter().filter_map(|i| i.as_str().map(String::from)));
            }
            let entry = cfg.entry((*target).into()).or_insert_with(|| Value::Sequence(vec![]));
            if let Value::Sequence(list) = entry {
                if *front {
                    let mut new = items.clone();
                    new.extend(list.drain(..));
                    *list = new;
                } else {
                    list.extend(items.iter().cloned());
                }
            }
            continue;
        }
        if OWNED_KEYS.contains(&key) {
            notices.push(Notice::new(scope, "warn", format!("字段 {key} 由应用设置接管，扩展中的值已忽略")));
            continue;
        }
        if key == "tun" {
            if let Some(m) = v.as_mapping() {
                let mut filtered = m.clone();
                for owned in OWNED_TUN_KEYS {
                    if filtered.remove(*owned).is_some() {
                        notices.push(Notice::new(scope, "warn", format!("tun.{owned} 由应用设置接管，已忽略")));
                    }
                }
                let entry = cfg.entry("tun".into()).or_insert_with(|| Value::Mapping(Mapping::new()));
                merge_value(entry, &Value::Mapping(filtered));
            }
            continue;
        }
        // dns 与 hosts 整体替换，其余对象逐键合并
        match cfg.get_mut(k) {
            Some(existing) if key != "dns" && key != "hosts" && existing.is_mapping() && v.is_mapping() => merge_value(existing, v),
            _ => {
                cfg.insert(k.clone(), v.clone());
            }
        }
    }
    Ok(added_rules)
}

/// 在沙箱中执行扩展脚本，返回新的配置
pub fn run_script(cfg: &Mapping, script: &str, profile_name: &str, scope: &str, notices: &mut Vec<Notice>) -> Result<Mapping, String> {
    if script.trim().is_empty() {
        return Ok(cfg.clone());
    }
    #[cfg(any(target_os = "android", target_os = "ios"))]
    {
        let _ = (cfg, profile_name, scope, notices);
        return Err("Android 版暂不支持扩展脚本".into());
    }
    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    run_script_desktop(cfg, script, profile_name, scope, notices)
}

#[cfg(not(any(target_os = "android", target_os = "ios")))]
fn run_script_desktop(cfg: &Mapping, script: &str, profile_name: &str, scope: &str, notices: &mut Vec<Notice>) -> Result<Mapping, String> {
    let input = serde_json::to_string(&Value::Mapping(cfg.clone())).map_err(|e| e.to_string())?;
    let rt = rquickjs::Runtime::new().map_err(|e| e.to_string())?;
    rt.set_memory_limit(128 * 1024 * 1024);
    rt.set_max_stack_size(1024 * 1024);
    let deadline = Instant::now() + Duration::from_secs(5);
    rt.set_interrupt_handler(Some(Box::new(move || Instant::now() > deadline)));
    let ctx = rquickjs::Context::full(&rt).map_err(|e| e.to_string())?;

    let wrapper = format!(
        r#"(function() {{
  var __logs = [];
  var fmt = function(a) {{ return Array.prototype.map.call(a, function(x) {{ return typeof x === 'string' ? x : JSON.stringify(x); }}).join(' '); }};
  var console = {{ log: function() {{ __logs.push(['info', fmt(arguments)]); }}, info: function() {{ __logs.push(['info', fmt(arguments)]); }},
                  warn: function() {{ __logs.push(['warn', fmt(arguments)]); }}, error: function() {{ __logs.push(['error', fmt(arguments)]); }} }};
  try {{
{script}
    if (typeof main !== 'function') return JSON.stringify({{ error: '脚本中没有定义 main(config, profileName) 函数', logs: __logs }});
    var out = main(JSON.parse(__aura_cfg), __aura_name);
    if (out === undefined || out === null || typeof out !== 'object') return JSON.stringify({{ error: 'main 必须返回配置对象', logs: __logs }});
    return JSON.stringify({{ config: out, logs: __logs }});
  }} catch (e) {{
    return JSON.stringify({{ error: String(e && e.stack ? e + '\n' + e.stack : e), logs: __logs }});
  }}
}})()"#
    );

    let result: Result<String, String> = ctx.with(|ctx| {
        let globals = ctx.globals();
        globals.set("__aura_cfg", input.as_str()).map_err(|e| e.to_string())?;
        globals.set("__aura_name", profile_name).map_err(|e| e.to_string())?;
        ctx.eval::<String, _>(wrapper.as_str()).map_err(|e| {
            if Instant::now() > deadline {
                "执行超时（超过 5 秒）".to_string()
            } else {
                let ex = ctx.catch();
                format!("{e} {}", ex.as_exception().map(|x| x.message().unwrap_or_default()).unwrap_or_default())
            }
        })
    });
    let out = result.map_err(|e| format!("{scope}执行失败：{e}"))?;
    let v: serde_json::Value = serde_json::from_str(&out).map_err(|e| format!("{scope}返回值无法解析：{e}"))?;
    if let Some(logs) = v.get("logs").and_then(|l| l.as_array()) {
        for l in logs {
            let level = l.get(0).and_then(|x| x.as_str()).unwrap_or("info");
            let msg = l.get(1).and_then(|x| x.as_str()).unwrap_or_default();
            notices.push(Notice::new(scope, level, msg));
        }
    }
    if let Some(err) = v.get("error").and_then(|e| e.as_str()) {
        return Err(format!("{scope}执行失败：{err}"));
    }
    let config = v.get("config").cloned().unwrap_or_default();
    match serde_yaml::to_value(config).map_err(|e| e.to_string())? {
        Value::Mapping(m) => {
            for key in OWNED_KEYS {
                if m.get(*key) != cfg.get(*key) && m.get(*key).is_some() {
                    notices.push(Notice::new(scope, "warn", format!("脚本修改了 {key}，该字段由应用设置接管，修改不会生效")));
                }
            }
            Ok(m)
        }
        _ => Err(format!("{scope}返回的配置不是对象")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cfg() -> Mapping {
        serde_yaml::from_str(
            "mixed-port: 7890\nrules: [\"MATCH,DIRECT\"]\ndns: {enable: true, nameserver: [1.1.1.1], fallback: [8.8.8.8]}\nsniffer: {enable: false, sniff: {TLS: {ports: [443]}}}\ntun: {enable: false, stack: system}\nproxies: [{name: a, type: direct}]\n",
        )
        .unwrap()
    }

    #[test]
    fn merge_semantics() {
        let mut c = cfg();
        let mut notes = vec![];
        let merge = "prepend-rules: [\"DOMAIN,a.com,DIRECT\"]\nappend-rules: [\"DOMAIN,z.com,DIRECT\"]\nappend-proxies: [{name: b, type: direct}]\nmixed-port: 1\ndns: {enable: true, nameserver: [9.9.9.9]}\nsniffer: {enable: true}\ntun: {stack: gvisor, gso: true}\ntcp-concurrent: true\n";
        let added = apply_merge(&mut c, merge, "全局扩展配置", &mut notes).unwrap();
        let rules: Vec<&str> = c["rules"].as_sequence().unwrap().iter().map(|r| r.as_str().unwrap()).collect();
        assert_eq!(rules, vec!["DOMAIN,a.com,DIRECT", "MATCH,DIRECT", "DOMAIN,z.com,DIRECT"]);
        assert_eq!(added.len(), 2);
        assert_eq!(c["proxies"].as_sequence().unwrap().len(), 2);
        assert_eq!(c["mixed-port"].as_u64(), Some(7890), "接管字段不能被扩展覆盖");
        assert!(c["dns"].get("fallback").is_none(), "dns 应整体替换");
        assert_eq!(c["sniffer"]["enable"].as_bool(), Some(true));
        assert!(c["sniffer"].get("sniff").is_some(), "嵌套对象应逐键合并");
        assert_eq!(c["tun"]["stack"].as_str(), Some("system"), "tun.stack 由应用接管");
        assert_eq!(c["tun"]["gso"].as_bool(), Some(true));
        assert_eq!(c["tcp-concurrent"].as_bool(), Some(true));
        assert!(notes.iter().any(|n| n.message.contains("mixed-port")));
        assert!(notes.iter().any(|n| n.message.contains("tun.stack")));
    }

    #[test]
    fn merge_errors() {
        let mut c = cfg();
        assert!(apply_merge(&mut c, "a: [", "x", &mut vec![]).is_err());
        assert!(apply_merge(&mut c, "- 1", "x", &mut vec![]).is_err());
        assert!(apply_merge(&mut c, "  \n", "x", &mut vec![]).unwrap().is_empty());
    }

    #[test]
    fn script_runs() {
        let mut notes = vec![];
        let script = "function main(config, name) {\n  console.log('profile', name, config.rules.length);\n  config.rules.unshift('DOMAIN,b.com,REJECT');\n  config['mixed-port'] = 1;\n  config.proxies = config.proxies.filter(p => p.name !== 'a');\n  return config;\n}";
        let out = run_script(&cfg(), script, "主力", "扩展脚本", &mut notes).unwrap();
        assert_eq!(out["rules"][0].as_str(), Some("DOMAIN,b.com,REJECT"));
        assert_eq!(out["proxies"].as_sequence().unwrap().len(), 0);
        assert!(notes.iter().any(|n| n.message == "profile 主力 1"));
        assert!(notes.iter().any(|n| n.message.contains("mixed-port")));
    }

    #[test]
    fn script_failures_are_contained() {
        let c = cfg();
        let e = run_script(&c, "function main(c) { throw new Error('boom') }", "", "扩展脚本", &mut vec![]).unwrap_err();
        assert!(e.contains("boom"), "{e}");
        assert!(run_script(&c, "var x = 1;", "", "扩展脚本", &mut vec![]).unwrap_err().contains("main"));
        assert!(run_script(&c, "function main(c) { return 1 }", "", "扩展脚本", &mut vec![]).is_err());
        assert!(run_script(&c, "function main(c) { return (", "", "扩展脚本", &mut vec![]).is_err());
        let t = Instant::now();
        let e = run_script(&c, "function main(c) { while(true){} }", "", "扩展脚本", &mut vec![]).unwrap_err();
        assert!(e.contains("超时") || e.contains("interrupted"), "{e}");
        assert!(t.elapsed() < Duration::from_secs(8));
        // 沙箱中没有网络与文件能力
        let e = run_script(&c, "function main(c) { fetch('http://x'); return c }", "", "扩展脚本", &mut vec![]).unwrap_err();
        assert!(e.contains("fetch"), "{e}");
    }
}
