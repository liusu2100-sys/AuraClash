//! 账号服务的地址：构建时写入的一组，加上后台签名下发的列表。
//!
//! 域名被封时运营在后台把备用域名设为主域名，客户端每次刷新账号都会拿到新的签名列表；
//! 当前地址连不上时按列表依次尝试，第一个能用的就记下来，以后先用它。
//!
//! 安全上的约束：
//! - 只认构建时写入的地址和验签通过的列表，账号令牌不会发给别的地址；
//! - 列表版本只增不减，旧列表（里面可能有已经放弃、被别人注册走的域名）不会被重新接受；
//! - 本机身份（钥匙串里的条目、设备 ID）只按第一个内置地址算，换域名不会丢登录、不用重新激活。

use crate::lease::EndpointList;

/// 最多用这么多个地址，防止异常列表让客户端一直试下去
const MAX_ENDPOINTS: usize = 8;

/// 构建时写入的地址：AURA_API_BASE，多个用逗号或空白分开，第一个是本机身份用的地址。
/// 调试构建可以用同名环境变量覆盖。
pub fn built_in() -> Vec<String> {
    let runtime = if cfg!(debug_assertions) { std::env::var("AURA_API_BASE").ok() } else { None };
    parse_list(runtime.as_deref().or(option_env!("AURA_API_BASE")).unwrap_or_default())
}

pub fn parse_list(raw: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for base in raw.split(|c: char| c == ',' || c.is_whitespace()).filter_map(crate::account::normalize_base) {
        if !out.contains(&base) {
            out.push(base);
        }
    }
    out.truncate(MAX_ENDPOINTS);
    out
}

/// 验签通过的列表能不能用：版本不旧、属于这个后台、地址都合法。返回规范化后的地址。
pub fn accept(list: &EndpointList, current_version: u64, operator: &str) -> Option<Vec<String>> {
    if list.ver < current_version || (!operator.is_empty() && !list.op.is_empty() && list.op != operator) {
        return None;
    }
    let endpoints = parse_list(&list.endpoints.join(","));
    // 有一个不合法就整份不用，免得后台填错时客户端只用到半份
    (endpoints.len() == list.endpoints.len().min(MAX_ENDPOINTS) && !endpoints.is_empty()).then_some(endpoints)
}

/// 要尝试的地址，按顺序：上次能用的、签名列表、内置地址。只包含可信地址。
pub fn candidates(active: &str, signed: &[String], built_in: &[String]) -> Vec<String> {
    let trusted = trusted(signed, built_in);
    let mut out = Vec::with_capacity(trusted.len());
    if trusted.iter().any(|b| b == active) {
        out.push(active.to_string());
    }
    for base in trusted {
        if !out.contains(&base) {
            out.push(base);
        }
    }
    out
}

/// 可信地址：签名列表在前，内置地址在后。
pub fn trusted(signed: &[String], built_in: &[String]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for base in signed.iter().chain(built_in) {
        if !out.contains(base) {
            out.push(base.clone());
        }
    }
    out.truncate(MAX_ENDPOINTS * 2);
    out
}

/// 托管订阅、上报地址如果属于某个可信地址，换成现在能用的地址；不属于的原样返回。
pub fn rebase(url: &str, trusted: &[String], target: &str) -> String {
    for base in trusted {
        if let Some(rest) = url.strip_prefix(base.as_str()) {
            if rest.starts_with('/') || rest.starts_with('?') {
                return format!("{target}{rest}");
            }
        }
    }
    url.to_string()
}

/// 两个地址是不是同一个站点（协议、主机、端口都相同）
pub fn same_origin(a: &str, b: &str) -> bool {
    match (url::Url::parse(a), url::Url::parse(b)) {
        (Ok(a), Ok(b)) => a.origin() == b.origin() && a.username().is_empty() && a.password().is_none(),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn same_origin_needs_scheme_host_and_port() {
        assert!(same_origin("https://a.com/client_login.php?k=1", "https://a.com"));
        for other in ["http://a.com/", "https://a.com.evil.com/", "https://a.com:8443/", "https://user@a.com/", "javascript:alert(1)", ""] {
            assert!(!same_origin(other, "https://a.com"), "{other}");
        }
    }

    fn list(ver: u64, op: &str, endpoints: &[&str]) -> EndpointList {
        EndpointList { v: 1, op: op.into(), ver, iat: 0, endpoints: endpoints.iter().map(|s| s.to_string()).collect() }
    }

    #[test]
    fn parses_built_in_lists() {
        assert_eq!(parse_list("https://a.example.com/, https://b.example.net\nhttps://a.example.com http://evil.example.org"), vec!["https://a.example.com", "https://b.example.net"]);
        assert!(parse_list("").is_empty());
    }

    #[test]
    fn accepts_only_newer_lists_for_this_backend_with_valid_addresses() {
        assert_eq!(accept(&list(3, "op", &["https://a.example.com", "https://b.example.net/"]), 3, "op"), Some(vec!["https://a.example.com".into(), "https://b.example.net".into()]));
        assert!(accept(&list(2, "op", &["https://a.example.com"]), 3, "op").is_none(), "旧版本不接受");
        assert!(accept(&list(4, "other", &["https://a.example.com"]), 3, "op").is_none(), "别的后台的列表不接受");
        assert!(accept(&list(4, "op", &["https://a.example.com", "http://b.example.net"]), 3, "op").is_none(), "有不合法地址整份不用");
        assert!(accept(&list(4, "op", &[]), 3, "op").is_none());
    }

    #[test]
    fn orders_candidates_with_the_last_working_address_first() {
        let signed = vec!["https://b.example.net".to_string(), "https://c.example.org".to_string()];
        let built_in = vec!["https://a.example.com".to_string(), "https://b.example.net".to_string()];
        assert_eq!(candidates("https://c.example.org", &signed, &built_in), vec!["https://c.example.org", "https://b.example.net", "https://a.example.com"]);
        // 上次用的地址已经不可信（例如被移出列表）时不再用它
        assert_eq!(candidates("https://evil.example.org", &signed, &built_in), vec!["https://b.example.net", "https://c.example.org", "https://a.example.com"]);
        assert_eq!(candidates("", &[], &built_in), built_in);
    }

    #[test]
    fn rebases_only_urls_under_a_trusted_address() {
        let trusted = vec!["https://a.example.com".to_string(), "https://b.example.net/panel".to_string()];
        assert_eq!(rebase("https://a.example.com/api/v1/subscription.php?i=x", &trusted, "https://c.example.org"), "https://c.example.org/api/v1/subscription.php?i=x");
        assert_eq!(rebase("https://b.example.net/panel/api/v1/usage.php?i=x", &trusted, "https://c.example.org"), "https://c.example.org/api/v1/usage.php?i=x");
        assert_eq!(rebase("https://a.example.com.evil.org/x", &trusted, "https://c.example.org"), "https://a.example.com.evil.org/x");
        assert_eq!(rebase("https://other.example/x", &trusted, "https://c.example.org"), "https://other.example/x");
    }
}
