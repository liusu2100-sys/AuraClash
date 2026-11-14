//! 账号端到端测试：真实 netboard + 客户端的 Rust 实现（含 Altcha 求解），不启动内核。
//! 需要本机有 php，并通过 NETBOARD_DIR 指定包含 /api/v1 的 netboard 目录，否则跳过。

use auraclash_lib::account::{AccountClient, AccountError};
use auraclash_lib::{panel, profiles};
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
    let activated = client.activate(&second.token, &pull, &report, false).await.unwrap();
    let sub_url = activated.subscription.url.clone().unwrap();
    assert!(sub_url.starts_with(&format!("{base}/api/v1/subscription.php?i=")));
    assert!(!sub_url.contains(&sub_token));
    assert_eq!(client.activate(&second.token, &pull, &report, false).await.unwrap().subscription.url.as_ref(), Some(&sub_url));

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
