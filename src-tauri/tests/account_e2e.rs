//! 账号端到端测试：真实 netboard + 客户端的 Rust 实现（含 Altcha 求解），不启动内核。
//! 需要本机有 php，并通过 NETBOARD_DIR 指定包含 /api/v1 的 netboard 目录，否则跳过。

use auraclash_lib::account::{AccountClient, AccountError};
use auraclash_lib::{lease, panel, profiles, traffic};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

struct Kill(Vec<Child>);
impl Drop for Kill {
    fn drop(&mut self) {
        for c in &mut self.0 {
            let _ = c.kill();
            let _ = c.wait();
        }
    }
}

fn free_port() -> u16 {
    std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port()
}

async fn wait_http(url: &str) {
    let client = reqwest::Client::builder().no_proxy().build().unwrap();
    for _ in 0..100 {
        if client.get(url).send().await.is_ok() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    panic!("等待 {url} 超时");
}

/// netboard 同步用的上游订阅
async fn serve_upstream() -> u16 {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        loop {
            let Ok((mut sock, _)) = listener.accept().await else { break };
            tokio::spawn(async move {
                let mut buf = vec![0u8; 4096];
                let _ = sock.read(&mut buf).await;
                let body = "proxies:\n  - {name: '香港 01', type: ss, server: hk.invalid, port: 443, cipher: aes-128-gcm, password: x}\nproxy-groups:\n  - {name: '节点选择', type: select, proxies: ['香港 01']}\nrules:\n  - MATCH,节点选择\n";
                let head = format!("HTTP/1.1 200 OK\r\nContent-Type: text/yaml\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len());
                let _ = sock.write_all(head.as_bytes()).await;
                let _ = sock.write_all(body.as_bytes()).await;
            });
        }
    });
    port
}

fn code(e: &AccountError) -> (u16, String) {
    match e {
        AccountError::Api { status, code, .. } => (*status, code.clone()),
        other => panic!("期望后台错误，实际是 {other:?}"),
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn register_login_and_fetch_subscription() {
    let Some(nb) = std::env::var_os("NETBOARD_DIR").map(PathBuf::from).filter(|p| p.join("public/api/v1/me.php").exists()) else {
        eprintln!("未设置 NETBOARD_DIR 或该目录没有客户端接口，跳过");
        return;
    };
    let upstream = serve_upstream().await;
    let port = free_port();
    let base = format!("http://127.0.0.1:{port}");
    let home = std::env::temp_dir().join(format!("aura-account-e2e-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&home);
    std::fs::create_dir_all(&home).unwrap();
    let db = home.join("netboard.sqlite");
    let php_env = |c: &mut Command| {
        c.current_dir(&nb)
            .env("NETBOARD_DATABASE_PATH", &db)
            .env("PUBLIC_BASE_URL", &base)
            .env("ADMIN_PASSWORD", "e2e-only")
            .env("UPSTREAM_SUB_URL", format!("http://127.0.0.1:{upstream}/upstream.yaml"))
            .env("ALLOW_PRIVATE_UPSTREAMS", "1")
            .env("GEOIP_ENABLED", "0")
            .env("CLIENT_API_ENABLED", "1")
            .env("CLIENT_DEVICE_ACTIVATION_ENABLED", "1")
            .env("CLIENT_USAGE_REPORT_ENABLED", "1")
            // 有了主密钥，后台才签发有效期凭证
            .env("NETBOARD_SECRET_KEY", "4".repeat(64))
            .env("NETBOARD_LOG_DIR", home.join("nb-logs"));
    };
    for args in [vec!["bin/migrate.php"], vec!["bin/update.php", "--no-alerts"]] {
        let mut c = Command::new("php");
        php_env(&mut c);
        let out = c.args(&args).output().unwrap();
        assert!(out.status.success(), "{args:?}: {}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
    }
    let mut c = Command::new("php");
    php_env(&mut c);
    let server = c.args(["-S", &format!("127.0.0.1:{port}"), "-t", "public", "bin/router.php"]).stdout(Stdio::null()).stderr(Stdio::null()).spawn().unwrap();
    let _guard = Kill(vec![server]);
    wait_http(&format!("{base}/api/v1/config.php")).await;

    // 和应用一样按接口地址派生设备 ID
    let device = panel::derive_device_id("e2e-secret", &base);
    let client = AccountClient::new(&base, None, &device);

    let config = client.config().await.unwrap();
    assert_eq!(config.version, 1);
    assert!(config.registration_enabled);

    // 注册：用真实的工作量证明通过验证，并直接拿到令牌
    let first = client.register("alice_e2e", "password1", "alice_e2e@example.com", "").await.unwrap();
    assert!(first.token.starts_with("nbc_"));
    assert_eq!(first.me.member.username, "alice_e2e");
    assert_eq!(first.me.subscription.status, "none");
    assert_eq!(first.me.subscription.url, None);
    assert!(first.me.links.notices.ends_with("/notices.php"), "后台应当给出网页公告页地址");
    assert!(first.me.entitlements.ads);

    // 重复注册
    let conflict = client.register("alice_e2e", "password1", "", "").await.err().unwrap();
    assert_eq!(code(&conflict), (409, "conflict".into()));

    // 错误密码和不存在的账号结果相同
    let wrong = client.login("alice_e2e", "wrong-password").await.err().unwrap();
    let unknown = client.login("nobody_e2e", "wrong-password").await.err().unwrap();
    assert_eq!(code(&wrong), (401, "invalid_credentials".into()));
    assert_eq!(wrong, unknown);

    // 邮箱登录：同一设备再次登录，旧令牌失效
    let second = client.login("alice_e2e@example.com", "password1").await.unwrap();
    assert!(client.me(&first.token).await.err().unwrap().is_session_invalid());
    assert_eq!(client.me(&second.token).await.unwrap().member.username, "alice_e2e");

    // 后台给会员开通订阅后，/me 返回订阅地址和状态
    let mut c = Command::new("php");
    php_env(&mut c);
    let out = c
        .args([
            "-r",
            "require 'src/bootstrap.php'; \
             $m = (new Netboard\\Commerce\\MemberManager($store))->findByUsername('alice_e2e'); \
             $u = (new Netboard\\Subscription\\UserManager($store))->create('alice_e2e', ['expires_at' => date(DATE_ATOM, time() + 90 * 86400)], 'default', ['member_id' => $m['id']]); \
             echo $u['token'];",
        ])
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let sub_token = String::from_utf8_lossy(&out.stdout).trim().to_string();
    let me = client.me(&second.token).await.unwrap();
    assert_eq!(me.subscription.status, "active");
    assert!(!me.entitlements.ads);
    assert!(me.subscription.url.is_none(), "读取账号不能隐式占用设备名额");
    let pull = format!("nbp_{}", "a".repeat(64));
    let report = format!("nbr_{}", "b".repeat(64));
    let activated = client.activate(&second.token, &pull, &report, false, None).await.unwrap();
    let sub_url = activated.subscription.url.clone().unwrap();
    assert!(sub_url.starts_with(&format!("{base}/api/v1/subscription.php?i=")));
    assert!(!sub_url.contains(&sub_token));
    assert_eq!(client.activate(&second.token, &pull, &report, false, None).await.unwrap().subscription.url.as_ref(), Some(&sub_url));

    // 客户端用这个地址拉订阅：接口和订阅同一主机，设备 ID 一致，后台识别成同一台设备
    assert_eq!(panel::derive_device_id("e2e-secret", &sub_url), device);
    let opts = profiles::FetchOptions { device_id: Some(device.clone()), auth_token: Some(pull.clone()), user_agent: panel::client_header(), ..Default::default() };
    let fetched = profiles::fetch_opts(&sub_url, None, &opts).await.unwrap();
    assert!(profiles::normalize_profile(&fetched.body).unwrap().contains("香港 01"));
    assert!(fetched.panel.is_some(), "托管订阅同样走面板协议发现");
    let cached = profiles::FetchOptions { etag: fetched.etag.clone().unwrap(), ..opts.clone() };
    assert!(profiles::fetch_opts(&sub_url, None, &cached).await.unwrap().not_modified);
    let wrong = profiles::FetchOptions { auth_token: Some(report.clone()), ..opts.clone() };
    assert!(profiles::fetch_opts(&sub_url, None, &wrong).await.is_err());
    assert_eq!(client.devices(&second.token).await.unwrap()["devices"].as_array().unwrap().len(), 1);

    // 有效期凭证：用后台公布的公钥验签，发给的是本账号、本设备，现在可用，离线最多 72 小时
    let key = lease::decode_key(config.lease_public_key.as_deref().expect("配置了主密钥的后台应当公布验签公钥")).unwrap();
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs() as i64;
    let claims = lease::verify(activated.lease.as_deref().expect("激活后 /me 应当带有效期凭证"), &key).expect("凭证应当验签通过");
    assert_eq!((claims.mid.as_str(), claims.dev.as_str()), (activated.member.id.as_str(), device.as_str()));
    assert!(lease::evaluate(&claims, &activated.member.id, &device, now, 0).is_ok());
    assert!(claims.until <= claims.iat + 72 * 3600);
    // 换一台设备拿着这份凭证没用；离线超过截止时间也不行
    assert!(lease::evaluate(&claims, &activated.member.id, "another-device", now, 0).is_err());
    assert!(lease::evaluate(&claims, &activated.member.id, &device, claims.until, 0).is_err());

    // 换域名：后台设置主域名和备用域名（localhost 和 127.0.0.1 指向同一个后台）
    let alt = format!("http://localhost:{port}");
    let mut c = Command::new("php");
    php_env(&mut c);
    let script = format!("require 'src/bootstrap.php'; Netboard\\Support\\DomainSettings::save($store, $config, '{base}', ['{alt}']);");
    let out = c.args(["-r", &script]).output().unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    // 第一个地址连不上：自动换到下一个，并记下能用的地址
    let dead = format!("http://127.0.0.1:{}", free_port());
    let active = std::sync::Arc::new(std::sync::Mutex::new(dead.clone()));
    let failover = AccountClient::with_bases(vec![dead.clone(), alt.clone()], None, &device, Some(active.clone()));
    let config = failover.config().await.expect("第一个地址不通时应当换用下一个");
    assert_eq!(*active.lock().unwrap(), alt);
    // 地址列表签过名，主域名在前，和后台设置一致
    let list = lease::verify_endpoints(config.endpoints.as_deref().expect("后台应当下发地址列表"), &key).expect("地址列表应当验签通过");
    assert_eq!(list.endpoints, vec![base.clone(), alt.clone()]);
    assert_eq!(list.op, config.operator_id);
    assert!(list.ver >= 1);
    // 从哪个域名连进来，订阅链接就用哪个域名
    let via_alt = failover.me(&second.token).await.unwrap();
    assert!(via_alt.subscription.url.as_deref().unwrap().starts_with(&format!("{alt}/api/v1/subscription.php?i=")));
    assert!(lease::verify_endpoints(via_alt.endpoints.as_deref().unwrap(), &key).is_some());

    // 客户端更新：没有版本时 204；后台发布后返回 Tauri 更新插件认得的格式，镜像在前
    let http = reqwest::Client::builder().no_proxy().build().unwrap();
    let update_url = |current: &str, mirror: u32| format!("{alt}/api/v1/client/update.php?target=darwin&arch=aarch64&bundle=app&current_version={current}&mirror={mirror}");
    assert_eq!(http.get(update_url("0.2.0", 0)).send().await.unwrap().status().as_u16(), 204);
    let mut c = Command::new("php");
    php_env(&mut c);
    let manifest = r#"{"version":"0.9.0","notes":"修复","platforms":{"darwin-aarch64":{"signature":"c2lnbmF0dXJl","url":"https://github.com/o/r/releases/download/v0.9.0/AuraClash.app.tar.gz"}}}"#;
    let script = format!(
        "require 'src/bootstrap.php'; $r = new Netboard\\Client\\ReleaseManager($store); $x = $r->importManifest('{manifest}', 'e2e'); \
         $r->update($x['id'], ['mirrors' => ['https://cdn.example.com/aura/0.9.0/']]); $r->publish($x['id'], true); $r->saveSettings('0.9.0', time() - 60);"
    );
    let out = c.args(["-r", &script]).output().unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let found: serde_json::Value = http.get(update_url("0.2.0", 0)).send().await.unwrap().json().await.unwrap();
    assert_eq!(found["version"], "0.9.0");
    assert_eq!(found["url"], "https://cdn.example.com/aura/0.9.0/AuraClash.app.tar.gz");
    assert_eq!(found["signature"], "c2lnbmF0dXJl");
    assert_eq!((found["mirrors"].as_u64(), found["minimumVersion"].as_str()), (Some(2), Some("0.9.0")), "低于最低版本：带上最低版本和强制时间");
    assert!(found["enforceAt"].as_i64().is_some());
    assert!(found["downloadPage"].as_str().unwrap().starts_with(&alt));
    let second_mirror: serde_json::Value = http.get(update_url("0.2.0", 1)).send().await.unwrap().json().await.unwrap();
    assert!(second_mirror["url"].as_str().unwrap().starts_with("https://github.com/"), "最后才用原地址");
    assert_eq!(http.get(update_url("0.2.0", 2)).send().await.unwrap().status().as_u16(), 204, "地址用完");
    assert_eq!(http.get(update_url("0.9.0", 0)).send().await.unwrap().status().as_u16(), 204, "已是最新");
    assert_eq!(http.get(format!("{alt}/api/v1/client/update.php?target=evil&arch=x&current_version=1")).send().await.unwrap().status().as_u16(), 400);

    // 最低版本写进了签名的凭证：屏蔽更新接口也绕不过强制更新
    let outdated = failover.me(&second.token).await.unwrap();
    let claims = lease::verify(outdated.lease.as_deref().unwrap(), &key).unwrap();
    assert_eq!(claims.minv.as_deref(), Some("0.9.0"));
    assert!(lease::version_block(&claims, "0.2.0", now).unwrap().contains("0.9.0"));
    assert!(lease::version_block(&claims, "0.9.0", now).is_none());
    assert!(lease::version_block(&claims, "0.2.0", claims.minat.unwrap() - 1).is_none(), "强制时间之前只提醒");

    // 后台把订阅改成已到期：新凭证不再允许使用，私有拉取被拒绝
    let mut c = Command::new("php");
    php_env(&mut c);
    let out = c
        .args([
            "-r",
            "require 'src/bootstrap.php'; $users = new Netboard\\Subscription\\UserManager($store); \
             $u = $users->findByMemberId((new Netboard\\Commerce\\MemberManager($store))->findByUsername('alice_e2e')['id']); \
             $store->pdo()->prepare('UPDATE users SET limits_json = json_set(limits_json, \\'$.expires_at\\', :at) WHERE id = :id')->execute(['at' => date(DATE_ATOM, time() - 60), 'id' => $u['id']]);",
        ])
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let expired = client.me(&second.token).await.unwrap();
    assert_eq!(expired.subscription.status, "expired");
    assert!(expired.subscription.url.is_none());
    let claims = lease::verify(expired.lease.as_deref().unwrap(), &key).unwrap();
    assert!(!claims.allow);
    assert!(lease::evaluate(&claims, &expired.member.id, &device, now, 0).unwrap_err().contains("到期"));
    assert!(profiles::fetch_opts(&sub_url, None, &opts).await.is_err(), "到期后私有拉取应当被拒绝");

    // 退出：令牌立即失效，再退一次也只是收到失效错误
    client.logout(&second.token).await.unwrap();
    assert!(client.me(&second.token).await.err().unwrap().is_session_invalid());

    // 改密码后旧令牌失效
    let third = client.login("alice_e2e", "password1").await.unwrap();
    let mut c = Command::new("php");
    php_env(&mut c);
    let out = c
        .args([
            "-r",
            "require 'src/bootstrap.php'; $m = new Netboard\\Commerce\\MemberManager($store); \
             $m->changePassword($m->findByUsername('alice_e2e')['id'], 'password2');",
        ])
        .output()
        .unwrap();
    assert!(out.status.success());
    assert!(client.me(&third.token).await.err().unwrap().is_session_invalid());
    assert!(client.login("alice_e2e", "password2").await.is_ok());

    // 后台连不上时是网络错误，不能当成登录失效
    let dead = AccountClient::new(&format!("http://127.0.0.1:{}", free_port()), None, &device);
    assert!(matches!(dead.me("nbc_x").await, Err(AccountError::Network(_))));

    let _ = std::fs::remove_dir_all(&home);
}

/// 会员在客户端里走完整流程：注册、兑换卡密、激活（名额被自动生成的链接占满也能用）、流量超限暂停、
/// 网页免登录、换邮箱、改密码、移除设备。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn member_self_service_and_traffic_guard() {
    let Some(nb) = std::env::var_os("NETBOARD_DIR").map(PathBuf::from).filter(|p| p.join("public/api/v1/account/redeem.php").exists()) else {
        eprintln!("未设置 NETBOARD_DIR 或该目录没有账号操作接口，跳过");
        return;
    };
    let upstream = serve_upstream().await;
    let port = free_port();
    let base = format!("http://127.0.0.1:{port}");
    let home = std::env::temp_dir().join(format!("aura-member-e2e-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&home);
    std::fs::create_dir_all(&home).unwrap();
    let db = home.join("netboard.sqlite");
    let php_env = |c: &mut Command| {
        c.current_dir(&nb)
            .env("NETBOARD_DATABASE_PATH", &db)
            .env("PUBLIC_BASE_URL", &base)
            .env("ADMIN_PASSWORD", "e2e-only")
            .env("CARD_CODE_PEPPER", "e2e-pepper-0123456789")
            .env("UPSTREAM_SUB_URL", format!("http://127.0.0.1:{upstream}/upstream.yaml"))
            .env("ALLOW_PRIVATE_UPSTREAMS", "1")
            .env("GEOIP_ENABLED", "0")
            .env("MAIL_ENABLED", "0")
            .env("CLIENT_API_ENABLED", "1")
            .env("CLIENT_DEVICE_ACTIVATION_ENABLED", "1")
            .env("CLIENT_USAGE_REPORT_ENABLED", "1")
            .env("NETBOARD_SECRET_KEY", "5".repeat(64))
            .env("NETBOARD_LOG_DIR", home.join("nb-logs"));
    };
    let php = |code: &str| -> String {
        let mut c = Command::new("php");
        php_env(&mut c);
        let out = c.args(["-r", &format!("require 'src/bootstrap.php'; {code}")]).output().unwrap();
        assert!(out.status.success(), "{code}: {}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    };
    for args in [vec!["bin/migrate.php"], vec!["bin/update.php", "--no-alerts"]] {
        let mut c = Command::new("php");
        php_env(&mut c);
        assert!(c.args(&args).output().unwrap().status.success());
    }
    let mut c = Command::new("php");
    php_env(&mut c);
    let server = c.args(["-S", &format!("127.0.0.1:{port}"), "-t", "public", "bin/router.php"]).stdout(Stdio::null()).stderr(Stdio::null()).spawn().unwrap();
    let _guard = Kill(vec![server]);
    wait_http(&format!("{base}/api/v1/config.php")).await;

    let device = panel::derive_device_id("member-e2e", &base);
    let client = AccountClient::new(&base, None, &device);
    let config = client.config().await.unwrap();
    assert!(config.features.iter().any(|f| f == "redeem") && config.traffic_guard);
    assert_eq!(config.mail_enabled, Some(false));
    let key = lease::decode_key(config.lease_public_key.as_deref().unwrap()).unwrap();

    // 注册后没有套餐，用卡密开通。默认 2 台设备、每台设备一条链接
    let reg = client.register("bob_e2e", "password1", "", "").await.unwrap();
    assert_eq!(reg.me.subscription.status, "none");
    let card = php("$p = (new Netboard\\Commerce\\PlanManager($store))->create(['name' => '月卡', 'upstream_id' => 'default', 'duration_days' => 30]); echo (new Netboard\\Commerce\\CardManager($store, $config))->generate($p['id'], 1)['codes'][0];");
    assert_eq!(code(&client.redeem(&reg.token, "NB-0000-0000-0000-0000").await.err().unwrap()).0, 400);
    let (me, message) = client.redeem(&reg.token, &card).await.unwrap();
    assert_eq!((me.subscription.status.as_str(), message.as_str()), ("active", "开通成功。"));
    let slot = me.device.clone().unwrap();
    assert_eq!((slot.used, slot.limit, slot.status.as_str()), (2, 2, "activation_required"), "名额被自动生成的链接占满也能激活");
    let (pull, report) = (format!("nbp_{}", "a".repeat(64)), format!("nbr_{}", "b".repeat(64)));
    let active = client.activate(&reg.token, &pull, &report, false, None).await.unwrap();
    let installation = active.device.clone().unwrap().installation_id.unwrap();
    let opts = profiles::FetchOptions { device_id: Some(device.clone()), auth_token: Some(pull.clone()), user_agent: panel::client_header(), ..Default::default() };
    let fetched = profiles::fetch_opts(active.subscription.url.as_deref().unwrap(), None, &opts).await.unwrap();
    let report_url = fetched.panel.expect("托管订阅声明上报地址").report_url;

    // 流量保护：默认打开、只提醒；改成每天 1GB、超出暂停
    let t = active.traffic.clone().expect("/me 带流量用量");
    assert!(t.enabled && !t.paused && t.day.limit > 0);
    php("Netboard\\Aura\\TrafficGuard::save($store, ['enabled' => true, 'daily_bytes' => 1073741824, 'monthly_bytes' => 0, 'action' => 'pause', 'warn_percent' => 80, 'alert_admin' => false]);");
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs() as i64;
    let hour = now / 3600 * 3600;
    let http = reqwest::Client::builder().no_proxy().redirect(reqwest::redirect::Policy::none()).build().unwrap();
    let send = |sequence: u64, down: i64| {
        let exported = vec![serde_json::json!({ "h": hour, "total": {"up": 600_000_000i64, "down": down, "conns": 3}, "node": {"香港 01": {"up": 1, "down": 1, "conns": 1}}, "cat": {}, "app": {}, "domain": {} })];
        let mut body = panel::build_payload(&device, panel::consent::TOTAL, panel::build_hours(&exported, panel::consent::TOTAL, 0));
        body["sequence"] = serde_json::json!(sequence);
        http.post(&report_url).bearer_auth(&report).header("X-Aura-Device", &device).json(&body).send()
    };
    let first: serde_json::Value = send(1, 300_000_000).await.unwrap().json().await.unwrap();
    assert_eq!((first["ok"].as_bool(), first["traffic"]["state"].as_str()), (Some(true), Some("near")), "{first}");
    assert_eq!(php("echo $store->pdo()->query(\"SELECT COUNT(*) FROM aura_usage WHERE dim != 'total'\")->fetchColumn();"), "0", "仅合计级别不上报节点");
    // 还没超出，但本机又用了 300MB 没上报：客户端自己就能判断
    let near: traffic::Traffic = serde_json::from_value(first["traffic"].clone()).unwrap();
    assert!(traffic::block(Some(&near), None, Some(traffic::Local { from: near.day.start_at, bytes: 900_000_000 }), now).is_none());
    assert!(traffic::block(Some(&near), None, Some(traffic::Local { from: near.day.start_at, bytes: 1_200_000_000 }), now).unwrap().contains("流量已用完"));
    php("$store->pdo()->exec('UPDATE aura_devices SET last_report_at = 0');");
    let over: serde_json::Value = send(2, 900_000_000).await.unwrap().json().await.unwrap();
    assert_eq!((over["traffic"]["paused"].as_bool(), over["traffic"]["state"].as_str()), (Some(true), Some("over")), "{over}");
    let paused = client.me(&reg.token).await.unwrap();
    assert_eq!(paused.entitlements.proxy_allowed, Some(false));
    assert!(paused.subscription.url.is_some(), "只停代理，订阅保留");
    let claims = lease::verify(paused.lease.as_deref().unwrap(), &key).unwrap();
    assert!(claims.allow && claims.tpu.is_some_and(|at| at > now));
    assert!(lease::evaluate(&claims, &paused.member.id, &device, now, 0).is_ok(), "流量用完不算到期，不删订阅");
    assert!(paused.notices.iter().any(|n| n.id.starts_with("traffic-day-") && n.popup));
    // 管理员放行后恢复
    php("$u = (new Netboard\\Subscription\\UserManager($store))->findByMemberId((new Netboard\\Commerce\\MemberManager($store))->findByUsername('bob_e2e')['id']); (new Netboard\\Aura\\TrafficGuard($store))->pass($u, time());");
    let passed = client.me(&reg.token).await.unwrap();
    assert!(lease::verify(passed.lease.as_deref().unwrap(), &key).unwrap().tpu.is_none());
    assert!(passed.traffic.as_ref().is_some_and(|t| t.pass_until.is_some() && !t.paused));

    // 网页免登录：打开是确认页，不消耗；确认后登录并跳转；只能用一次
    assert_eq!(code(&client.web_login(&reg.token, "https://evil.example").await.err().unwrap()).0, 400);
    let url = client.web_login(&reg.token, "member").await.unwrap();
    assert!(url.starts_with(&format!("{base}/client_login.php?")) && !url.contains(&reg.token));
    let page = http.get(&url).send().await.unwrap();
    assert_eq!(page.status().as_u16(), 200);
    let cookie = page.headers().get_all("set-cookie").iter().filter_map(|v| v.to_str().ok()?.split(';').next().map(String::from)).collect::<Vec<_>>().join("; ");
    let html = page.text().await.unwrap();
    assert!(html.contains("bob_e2e"));
    let field = |name: &str| html.split(&format!("name=\"{name}\" value=\"")).nth(1).and_then(|s| s.split('"').next()).unwrap_or_default().to_string();
    let confirm = || {
        let body = url::form_urlencoded::Serializer::new(String::new()).extend_pairs([("_csrf", field("_csrf")), ("k", field("k")), ("to", field("to"))]).finish();
        http.post(format!("{base}/client_login.php")).header("cookie", &cookie).header("content-type", "application/x-www-form-urlencoded").body(body).send()
    };
    let done = confirm().await.unwrap();
    assert_eq!((done.status().as_u16(), done.headers()["location"].to_str().unwrap()), (302, "/member.php"));
    assert_eq!(http.get(&url).send().await.unwrap().status().as_u16(), 410, "用过就失效");
    assert_eq!(http.get(format!("{base}/client_login.php?k=bad")).send().await.unwrap().status().as_u16(), 410);

    // 换邮箱要核对密码；没开邮件时不发验证邮件
    let wrong = client.change_email(&reg.token, "bob@example.com", "nope").await.err().unwrap();
    assert_eq!(code(&wrong), (400, "invalid_password".into()));
    let (me, sent) = client.change_email(&reg.token, "bob@example.com", "password1").await.unwrap();
    assert_eq!((me.member.email.as_str(), sent), ("bob@example.com", false));
    assert!(client.send_verify_mail(&reg.token).await.is_err());

    // 设备列表带名字和流量；第二台设备没有名额，选一条没用过的链接让出来
    let listed = client.devices(&reg.token).await.unwrap();
    assert!(listed["devices"][0]["monthBytes"].as_i64().unwrap() > 1_000_000_000);
    assert_eq!(listed["links"].as_array().unwrap().len(), 1);
    let device2 = panel::derive_device_id("member-e2e-2", &base);
    let client2 = AccountClient::new(&base, None, &device2);
    let second = client2.login("bob@example.com", "password1").await.unwrap();
    php("$store->pdo()->exec(\"UPDATE device_links SET label = '妈妈的手机' WHERE allocation_type = 'external'\");");
    let (pull2, report2) = (format!("nbp_{}", "c".repeat(64)), format!("nbr_{}", "d".repeat(64)));
    assert_eq!(client2.me(&second.token).await.unwrap().device.unwrap().status, "limit_reached");
    assert_eq!(code(&client2.activate(&second.token, &pull2, &report2, true, None).await.err().unwrap()), (409, "device_limit".into()));
    let link = listed["links"][0]["id"].as_str().unwrap();
    assert_eq!(client2.activate(&second.token, &pull2, &report2, true, Some(link)).await.unwrap().device.unwrap().status, "active");

    // 移除第一台设备：它的登录、拉取都失效，名额还回来
    client2.revoke_device(&second.token, &installation).await.unwrap();
    assert!(client.me(&reg.token).await.err().unwrap().is_session_invalid());
    assert!(profiles::fetch_opts(active.subscription.url.as_deref().unwrap(), None, &opts).await.is_err());
    assert_eq!(client2.devices(&second.token).await.unwrap()["links"].as_array().unwrap().len(), 1);

    // 改密码：旧令牌失效，新令牌可用，凭据要换新
    let changed = client2.change_password(&second.token, "password1", "password-2").await.unwrap();
    assert!(client2.me(&second.token).await.err().unwrap().is_session_invalid());
    assert!(changed.me.device.unwrap().credentials_refresh_required);
    assert!(client2.login("bob_e2e", "password1").await.is_err());
    assert_eq!(client2.me(&changed.token).await.unwrap().member.username, "bob_e2e");

    // 猜密码会被限流，并带上要等多久
    let mut limited = None;
    for i in 0..12 {
        if let Err(e) = client2.change_password(&changed.token, &format!("guess-{i}"), "password-3").await {
            if code(&e).0 == 429 {
                limited = Some(e);
                break;
            }
        }
    }
    assert!(matches!(limited, Some(AccountError::Api { retry_after: Some(600), .. })), "{limited:?}");

    let _ = std::fs::remove_dir_all(&home);
}
