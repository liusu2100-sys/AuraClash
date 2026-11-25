//! 策略路由：隔离内核的用户走主表直接出去，别的默认走 TUN。只加带自己标记的规则，删也只删自己的。

use super::{run, TUN};
use serde_json::Value;

const TABLE: &str = "28642";
/// 路由协议号，用来认自己的规则
const PROTO: &str = "186";
const PRIORITIES: [u32; 4] = [7640, 7641, 7642, 7643];

fn ours(rule: &Value) -> bool {
    rule["priority"].as_u64().is_some_and(|p| PRIORITIES.contains(&(p as u32)))
}

fn table_is_ours(value: &Value) -> bool {
    value.as_str() == Some(TABLE) || value.as_u64().is_some_and(|n| n.to_string() == TABLE)
}

fn rules() -> Result<Vec<Value>, String> {
    Ok(run::json("ip", &["-j", "-4", "rule", "show"])?.as_array().cloned().unwrap_or_default())
}

fn routes() -> Result<Vec<Value>, String> {
    let all = run::json("ip", &["-j", "-4", "route", "show", "table", "all"])?;
    Ok(all.as_array().cloned().unwrap_or_default().into_iter().filter(|r| table_is_ours(&r["table"])).collect())
}

pub fn up(core_user: u32) -> Result<(), String> {
    // 换网、重新接管时先清掉旧的
    down()?;
    let user = format!("{core_user}-{core_user}");
    run::check("ip", &["-4", "route", "add", "default", "dev", TUN, "table", TABLE, "proto", PROTO], None)?;
    let selectors: [&[&str]; 4] = [
        &["uidrange", &user, "lookup", "main"],
        &["ipproto", "udp", "sport", "68", "dport", "67", "lookup", "main"],
        // 直连网段照旧；默认路由不用主表的
        &["lookup", "main", "suppress_prefixlength", "0"],
        &["lookup", TABLE],
    ];
    for (priority, selector) in PRIORITIES.iter().zip(selectors) {
        let pref = priority.to_string();
        let mut args = vec!["-4", "rule", "add", "pref", &pref];
        args.extend(selector);
        args.extend(["protocol", PROTO]);
        run::check("ip", &args, None)?;
    }
    if !is_up()? {
        return Err("路由没有生效".into());
    }
    Ok(())
}

pub fn is_up() -> Result<bool, String> {
    let count = rules()?.iter().filter(|r| ours(r)).count();
    Ok(count == PRIORITIES.len() && !routes()?.is_empty())
}

pub fn down() -> Result<(), String> {
    for rule in rules()?.iter().filter(|r| ours(r)) {
        let pref = rule["priority"].to_string();
        run::check("ip", &["-4", "rule", "del", "pref", &pref, "protocol", PROTO], None)?;
    }
    if !routes()?.is_empty() {
        run::check("ip", &["-4", "route", "flush", "table", TABLE], None)?;
    }
    Ok(())
}

pub fn is_down() -> Result<bool, String> {
    Ok(!rules()?.iter().any(ours) && routes()?.is_empty())
}

/// 我们要用的优先级和表号被别的程序占着
pub fn occupied() -> Result<bool, String> {
    Ok(!is_down()?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn recognises_only_its_own_rules() {
        assert!(ours(&json!({ "priority": 7641 })));
        assert!(!ours(&json!({ "priority": 9000 })) && !ours(&json!({})));
        assert!(table_is_ours(&json!("28642")) && table_is_ours(&json!(28642)) && !table_is_ours(&json!("main")));
    }
}
