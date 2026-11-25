//! 有效期凭证：后台用 Ed25519 签名的“托管订阅最晚能用到什么时候”。格式和字段见后台 src/Client/AccessLease.php。
//!
//! 订阅文件下载到本机以后，后台就收不回来了。客户端只要知道到期时间，就能在断网、或者用户屏蔽了后台域名时
//! 照样到点停用托管订阅。凭证和账号缓存一起存在普通文件里，所以必须验签，改一个字节就不认。
//!
//! 验签公钥优先用构建时写进去的 AURA_LEASE_PUBLIC_KEY；没写时首次登录从后台 /config 记下来，存进钥匙串。

use aws_lc_rs::signature::{UnparsedPublicKey, ED25519};
use base64::Engine as _;
use serde::Deserialize;

/// 系统时间比上次见过的时间早这么多，就认为时间被往回调了
const CLOCK_TOLERANCE: i64 = 300;

#[derive(Debug, Clone, Deserialize, PartialEq)]
pub struct Claims {
    pub v: u32,
    #[serde(default)]
    pub op: String,
    pub mid: String,
    pub dev: String,
    #[serde(default)]
    pub ins: Option<String>,
    /// none / active / expiring / expired / disabled
    pub st: String,
    pub allow: bool,
    #[serde(default)]
    pub exp: Option<i64>,
    pub iat: i64,
    pub until: i64,
    /// 最低客户端版本。写在签名的凭证里，屏蔽更新接口也绕不过去。旧后台没有
    #[serde(default)]
    pub minv: Option<String>,
    /// 从这个时间起，低于 minv 的版本不能再用托管订阅；为空表示只提醒
    #[serde(default)]
    pub minat: Option<i64>,
    /// 流量用完，暂停到什么时候。只停代理，托管订阅保留。旧后台没有
    #[serde(default)]
    pub tpu: Option<i64>,
}

/// 后台签名的账号服务地址列表（前缀 e1，和有效期凭证同一把密钥，前缀不同不能互相冒充）。
#[derive(Debug, Clone, Deserialize, PartialEq)]
pub struct EndpointList {
    pub v: u32,
    #[serde(default)]
    pub op: String,
    /// 列表版本，只增不减。客户端不接受比手上旧的列表
    pub ver: u64,
    pub iat: i64,
    /// 主域名在前
    pub endpoints: Vec<String>,
}

/// 构建时写死的公钥（标准 base64）。调试构建可以用同名环境变量覆盖，便于测试。
pub fn built_in_key() -> Option<Vec<u8>> {
    let runtime = if cfg!(debug_assertions) { std::env::var("AURA_LEASE_PUBLIC_KEY").ok() } else { None };
    decode_key(runtime.as_deref().or(option_env!("AURA_LEASE_PUBLIC_KEY"))?)
}

pub fn decode_key(raw: &str) -> Option<Vec<u8>> {
    let key = base64::engine::general_purpose::STANDARD.decode(raw.trim()).ok()?;
    (key.len() == 32).then_some(key)
}

/// 验签并取出内容。格式不对、签名不对、版本不认识都返回 None。
pub fn verify(lease: &str, public_key: &[u8]) -> Option<Claims> {
    let claims: Claims = serde_json::from_slice(&verified_body(lease, "v1", public_key)?).ok()?;
    (claims.v == 1).then_some(claims)
}

/// 验签地址列表。地址的格式由调用方再检查。
pub fn verify_endpoints(doc: &str, public_key: &[u8]) -> Option<EndpointList> {
    let list: EndpointList = serde_json::from_slice(&verified_body(doc, "e1", public_key)?).ok()?;
    (list.v == 1).then_some(list)
}

/// `<前缀>.<base64url(JSON)>.<base64url(签名)>`，签名覆盖“前缀.JSON”。
fn verified_body(doc: &str, prefix: &str, public_key: &[u8]) -> Option<Vec<u8>> {
    let mut parts = doc.split('.');
    let (version, body, signature) = (parts.next()?, parts.next()?, parts.next()?);
    if parts.next().is_some() || version != prefix {
        return None;
    }
    let b64 = base64::engine::general_purpose::URL_SAFE_NO_PAD;
    let signature = b64.decode(signature).ok()?;
    let signed = &doc[..version.len() + 1 + body.len()];
    UnparsedPublicKey::new(&ED25519, public_key).verify(signed.as_bytes(), &signature).ok()?;
    b64.decode(body).ok()
}

/// 本机这一刻能不能用托管订阅。Err 是给用户看的原因。
///
/// - `member` / `device`：当前登录的会员和本机设备 ID，凭证必须是发给这台设备的
/// - `now`：本机时间；`max_seen`：以前见过的最晚时间（本机时间、凭证签发时间、累计的运行时长），用来发现时间被往回调
///
/// 到期按 `now` 和 `max_seen` 中较晚的算：把系统时间停住或反复调回去，`max_seen` 仍然随运行时长往前走，
/// 离线宽限最多也只能用到“累计运行这么久”。
pub fn evaluate(claims: &Claims, member: &str, device: &str, now: i64, max_seen: i64) -> Result<(), String> {
    if claims.mid != member || claims.dev != device {
        return Err("有效期凭证不属于当前账号或本设备，请刷新账号".into());
    }
    if now + CLOCK_TOLERANCE < claims.iat.max(max_seen) {
        return Err("系统时间早于上次验证的时间，请校准时间后联网刷新账号".into());
    }
    if !claims.allow {
        return Err(match claims.st.as_str() {
            "expired" => "订阅已到期，请续费后刷新账号",
            "disabled" => "订阅已停用，请联系客服",
            "none" => "还没有可用的套餐，请购买或兑换后刷新账号",
            _ => "本设备的授权已失效，请在账号设置里重新激活",
        }
        .into());
    }
    let clock = now.max(max_seen);
    if clock >= claims.until {
        return Err(if claims.exp.is_some_and(|exp| clock >= exp) {
            "订阅已到期，请续费后刷新账号".into()
        } else {
            "太久没有联系上账号服务，请联网刷新账号后再使用".into()
        });
    }
    Ok(())
}

/// 把“见过的最晚时间”往前推：取本机时间、凭证签发时间、上次的值加上这段运行时长（单调时钟，不受改系统时间影响）中最晚的。
pub fn advance_seen(max_seen: i64, elapsed_secs: u64, now: i64, iat: i64) -> i64 {
    max_seen.saturating_add(elapsed_secs.min(i64::MAX as u64) as i64).max(now).max(iat)
}

/// 版本太旧、已经过了强制更新时间时返回原因。只是提醒期（没到强制时间或没设）返回 None。
pub fn version_block(claims: &Claims, app_version: &str, clock: i64) -> Option<String> {
    let minimum = claims.minv.as_deref().filter(|v| !v.is_empty())?;
    let enforce_at = claims.minat?;
    if clock < enforce_at || !version_less(app_version, minimum) {
        return None;
    }
    Some(format!("当前版本 {app_version} 已停止支持（最低 {minimum}），请更新后再使用"))
}

/// a 是否比 b 旧。比较“主.次.修订”，预发布版（1.2.3-beta）比同号正式版旧。认不出的版本号按不旧处理，避免误伤。
pub fn version_less(a: &str, b: &str) -> bool {
    fn parse(v: &str) -> Option<([u64; 3], bool)> {
        let v = v.trim().trim_start_matches(['v', 'V']);
        let v = v.split('+').next()?;
        let (core, pre) = match v.split_once('-') {
            Some((core, _)) => (core, true),
            None => (v, false),
        };
        let mut parts = core.split('.');
        let nums = [parts.next()?.parse().ok()?, parts.next()?.parse().ok()?, parts.next()?.parse().ok()?];
        parts.next().is_none().then_some((nums, pre))
    }
    match (parse(a), parse(b)) {
        // 元组比较：同号时预发布（true）排在正式版（false）之前，所以取反
        (Some((an, ap)), Some((bn, bp))) => (an, !ap) < (bn, !bp),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use aws_lc_rs::signature::{Ed25519KeyPair, KeyPair};

    fn sign(pair: &Ed25519KeyPair, claims: serde_json::Value) -> String {
        let body = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(claims.to_string());
        let signed = format!("v1.{body}");
        let signature = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(pair.sign(signed.as_bytes()).as_ref());
        format!("{signed}.{signature}")
    }

    fn pair(seed: u8) -> Ed25519KeyPair {
        Ed25519KeyPair::from_seed_unchecked(&[seed; 32]).unwrap()
    }

    #[test]
    fn compares_versions_and_blocks_only_after_the_enforce_time() {
        assert!(version_less("0.2.0", "0.3.0"));
        assert!(version_less("0.9.9", "0.10.0"));
        assert!(version_less("0.3.0-beta.1", "0.3.0"));
        assert!(!version_less("0.3.0", "0.3.0-beta.1"));
        assert!(!version_less("0.3.0", "0.3.0"));
        assert!(!version_less("v0.3.1+build.5", "0.3.0"));
        assert!(!version_less("dev", "0.3.0"), "认不出的版本号不拦");

        let mut c: Claims = serde_json::from_value(claims(true, None, 1000, 9000)).unwrap();
        assert_eq!(version_block(&c, "0.2.0", 5000), None, "旧后台的凭证没有最低版本");
        c.minv = Some("0.3.0".into());
        assert_eq!(version_block(&c, "0.2.0", 5000), None, "没设强制时间只提醒");
        c.minat = Some(6000);
        assert_eq!(version_block(&c, "0.2.0", 5999), None);
        assert!(version_block(&c, "0.2.0", 6000).unwrap().contains("0.3.0"));
        assert_eq!(version_block(&c, "0.3.0", 6000), None);
    }

    #[test]
    fn frozen_or_rolled_back_clocks_still_run_out_of_offline_grace() {
        let ok = verify(&sign(&pair(1), claims(true, None, 1000, 4000)), pair(1).public_key().as_ref()).unwrap();
        // 系统时间一直停在 1200，但程序累计运行了很久：max_seen 随运行时长往前走
        let mut seen = 1200;
        seen = advance_seen(seen, 250, 1200, 1000);
        assert_eq!(seen, 1450);
        assert!(evaluate(&ok, "m", "d", 1200, seen).is_ok(), "5 分钟以内的误差不算");
        seen = advance_seen(seen, 100, 1200, 1000);
        assert!(evaluate(&ok, "m", "d", 1200, seen).unwrap_err().contains("时间"), "系统时间落后于运行时长，按回拨处理");
        // 每次启动前把时间调到刚好在容差内：到期按 max_seen 算，累计运行满了照样停
        assert!(evaluate(&ok, "m", "d", 3990, 4000).unwrap_err().contains("联网"));
        // 正常情况：系统时间在走，取较晚的
        assert_eq!(advance_seen(1450, 60, 9000, 1000), 9000);
        assert_eq!(advance_seen(1450, 60, 0, 8000), 8000);
    }

    fn claims(allow: bool, exp: Option<i64>, iat: i64, until: i64) -> serde_json::Value {
        serde_json::json!({ "v": 1, "op": "o", "mid": "m", "dev": "d", "ins": "i", "st": if allow { "active" } else { "expired" }, "allow": allow, "exp": exp, "iat": iat, "until": until })
    }

    #[test]
    fn verifies_only_untampered_leases_signed_by_the_key() {
        let key = pair(7);
        let lease = sign(&key, claims(true, None, 1000, 2000));
        assert_eq!(verify(&lease, key.public_key().as_ref()).unwrap().until, 2000);

        // 换密钥、改内容、改签名、换版本都不认
        assert!(verify(&lease, pair(8).public_key().as_ref()).is_none());
        let forged = sign(&pair(8), claims(true, None, 1000, 9_999_999_999));
        assert!(verify(&forged, key.public_key().as_ref()).is_none());
        let (head, signature) = lease.rsplit_once('.').unwrap();
        let body = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(claims(true, None, 1000, 9_999_999_999).to_string());
        assert!(verify(&format!("v1.{body}.{signature}"), key.public_key().as_ref()).is_none());
        assert!(verify(&format!("{head}.AAAA"), key.public_key().as_ref()).is_none());
        assert!(verify(&lease.replacen("v1.", "v2.", 1), key.public_key().as_ref()).is_none());
        assert!(verify("", key.public_key().as_ref()).is_none());
    }

    #[test]
    fn accepts_leases_signed_by_the_php_backend() {
        // 后台 AccessLease 用种子 0x11 * 32 签发的真实凭证，确认两边格式一致
        let lease = "v1.eyJ2IjoxLCJvcCI6Im9wIiwibWlkIjoibTEiLCJkZXYiOiJkMSIsImlucyI6ImkxIiwic3QiOiJhY3RpdmUiLCJhbGxvdyI6dHJ1ZSwiZXhwIjpudWxsLCJpYXQiOjE4MDAwMDAwMDAsInVudGlsIjoxODAwMjU5MjAwfQ.rCnqHq53-d5OSiXE7m9zEo2Kard7Ti9121nonx5jaZWAu-tv62zwtUJ2FbxhneMcSR-0yqioCj4Sa50pSEikDA";
        let key = decode_key("0EqyMnQrtKs6E2i9RhXk5tAiSrcaAWuvhSCjMsl3hzc=").unwrap();
        let claims = verify(lease, &key).expect("后台签发的凭证应当验签通过");
        assert_eq!((claims.mid.as_str(), claims.dev.as_str(), claims.until), ("m1", "d1", 1_800_259_200));
    }

    #[test]
    fn accepts_endpoint_lists_signed_by_the_php_backend_and_keeps_them_apart_from_leases() {
        // 后台 AccessLease::issueEndpoints 用种子 0x11 * 32 签发
        let doc = "e1.eyJ2IjoxLCJvcCI6Im9wIiwidmVyIjozLCJpYXQiOjE4MDAwMDAwMDAsImVuZHBvaW50cyI6WyJodHRwczovL2EuZXhhbXBsZS5jb20iLCJodHRwczovL2IuZXhhbXBsZS5uZXQiXX0.rrpAUDnR-sP-xMNfbdb5AeIHlH-PwY0BwSbidNUAFUFOFjOZqdQ-yA45YQpHXKg_QhCiImE10VmQOoAg7mjrBg";
        let key = decode_key("0EqyMnQrtKs6E2i9RhXk5tAiSrcaAWuvhSCjMsl3hzc=").unwrap();
        let list = verify_endpoints(doc, &key).expect("后台签发的地址列表应当验签通过");
        assert_eq!((list.op.as_str(), list.ver, list.endpoints.len()), ("op", 3, 2));
        assert_eq!(list.endpoints[0], "https://a.example.com");
        // 前缀不同：地址列表不能当有效期凭证，反过来也不行；改前缀签名就对不上
        assert!(verify(doc, &key).is_none());
        assert!(verify_endpoints(&doc.replacen("e1.", "v1.", 1), &key).is_none());
        assert!(verify_endpoints(&doc.replacen("e1.", "e2.", 1), &key).is_none());
        assert!(verify_endpoints(doc, pair(9).public_key().as_ref()).is_none());
    }

    #[test]
    fn evaluates_expiry_offline_grace_revocation_and_clock_rollback() {
        let ok = verify(&sign(&pair(1), claims(true, Some(5000), 1000, 4000)), pair(1).public_key().as_ref()).unwrap();
        assert!(evaluate(&ok, "m", "d", 3999, 0).is_ok());
        // 离线宽限用完（还没到套餐到期）
        assert!(evaluate(&ok, "m", "d", 4000, 0).unwrap_err().contains("联网"));
        // 套餐到期
        let expiring = verify(&sign(&pair(1), claims(true, Some(1500), 1000, 1500)), pair(1).public_key().as_ref()).unwrap();
        assert!(evaluate(&expiring, "m", "d", 1500, 0).unwrap_err().contains("到期"));
        // 后台明确说不允许
        let denied = verify(&sign(&pair(1), claims(false, Some(900), 1000, 1000)), pair(1).public_key().as_ref()).unwrap();
        assert!(evaluate(&denied, "m", "d", 1000, 0).unwrap_err().contains("到期"));
        // 别的账号或设备的凭证
        assert!(evaluate(&ok, "other", "d", 2000, 0).is_err());
        assert!(evaluate(&ok, "m", "other", 2000, 0).is_err());
        // 把时间调到签发之前，或者早于以前见过的时间
        assert!(evaluate(&ok, "m", "d", 1000 - CLOCK_TOLERANCE - 1, 0).unwrap_err().contains("时间"));
        assert!(evaluate(&ok, "m", "d", 2000, 3000).unwrap_err().contains("时间"));
        assert!(evaluate(&ok, "m", "d", 2800, 3000).is_ok(), "几分钟以内的误差不算");
    }
}
