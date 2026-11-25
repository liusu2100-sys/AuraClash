//! 端到端：真实 AuraCore 统计经代理的流量 → 按面板协议上报给真实 netboard。
//! 需要 `npm run core:build` 生成的内核；netboard 部分需要本机有 php，
//! 并通过 NETBOARD_DIR 指定 netboard 目录（未设置时跳过上报部分）。

use auraclash_lib::{panel, profiles};
use serde_json::Value;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

/// 打包会把各平台的内核都放在这个目录里，只认本平台的
fn core_bin() -> Option<PathBuf> {
    let name = format!("aura-core-{}{}", env!("TAURI_ENV_TARGET_TRIPLE"), std::env::consts::EXE_SUFFIX);
    Some(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("binaries").join(name)).filter(|p| p.exists())
}

fn free_port() -> u16 {
    std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port()
}

struct Guard(Vec<Child>);
impl Drop for Guard {
    fn drop(&mut self) {
        for c in &mut self.0 {
            let _ = c.kill();
            let _ = c.wait();
        }
    }
}

const BIG: usize = 300 * 1024;

/// 目标网站：/big 返回 300KB，/upstream.yaml 返回给 netboard 同步的上游订阅
async fn serve_target() -> u16 {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        loop {
            let Ok((mut sock, _)) = listener.accept().await else { break };
            tokio::spawn(async move {
                let mut buf = vec![0u8; 8192];
                let n = sock.read(&mut buf).await.unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]).to_string();
                let path = req.split_whitespace().nth(1).unwrap_or("/");
                let body = if path.starts_with("/upstream") {
                    "proxies:\n  - {name: '香港 01', type: ss, server: hk.invalid, port: 8388, cipher: aes-256-gcm, password: x}\n  - {name: '日本 02', type: ss, server: jp.invalid, port: 8388, cipher: aes-256-gcm, password: x}\nproxy-groups:\n  - {name: 节点选择, type: select, proxies: ['香港 01', '日本 02']}\nrules:\n  - MATCH,节点选择\n".to_string()
                } else {
                    // 模拟真实下载耗时，让连接跨过至少一次采样
                    tokio::time::sleep(Duration::from_millis(600)).await;
                    "x".repeat(BIG)
                };
                let resp = format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\nContent-Type: text/plain\r\nConnection: close\r\n\r\n{body}", body.len());
                let _ = sock.write_all(resp.as_bytes()).await;
            });
        }
    });
    port
}

async fn wait_http(url: &str, auth: Option<&str>) {
    let client = reqwest::Client::builder().no_proxy().build().unwrap();
    for _ in 0..100 {
        let mut req = client.get(url).timeout(Duration::from_millis(500));
        if let Some(a) = auth {
            req = req.bearer_auth(a);
        }
        if req.send().await.is_ok_and(|r| r.status().as_u16() < 500) {
            return;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    panic!("等待 {url} 超时");
}

// 多线程：测试线程同步等待 php 子进程时，模拟服务器仍需响应
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn core_usage_reported_to_netboard() {
    let Some(bin) = core_bin() else {
        eprintln!("未找到 aura-core，跳过");
        return;
    };
    let target = serve_target().await;
    let (mixed, socks, ctl, aura) = (free_port(), free_port(), free_port(), free_port());
    let home = std::env::temp_dir().join(format!("aura-panel-e2e-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&home);
    std::fs::create_dir_all(&home).unwrap();

    // 环回节点：经 mixed 端口进来的请求走 socks5 节点回到本内核的 socks 端口，再由 IN-PORT 规则直连目标。
    // 这样不依赖外网，也能产生一条真实的「经代理」连接和一条「直连」连接。
    let cfg = format!(
        "mixed-port: {mixed}\nsocks-port: {socks}\nmode: rule\nlog-level: info\ngeodata-mode: false\n\
         proxies:\n  - {{name: '环回节点', type: socks5, server: 127.0.0.1, port: {socks}}}\n\
         proxy-groups:\n  - {{name: '🚀 节点选择', type: select, proxies: ['环回节点']}}\n\
         rules:\n  - IN-PORT,{socks},DIRECT\n  - MATCH,🚀 节点选择\n"
    );
    let cfg_path = home.join("config.yaml");
    std::fs::write(&cfg_path, cfg).unwrap();
    let core = Command::new(&bin)
        .arg("-d")
        .arg(&home)
        .arg("-f")
        .arg(&cfg_path)
        .args(["-ext-ctl", &format!("127.0.0.1:{ctl}"), "-aura-ctl", &format!("127.0.0.1:{aura}"), "-secret", "e2e"])
        .stdout(std::fs::File::create(home.join("core.log")).unwrap())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let mut guard = Guard(vec![core]);
    let aura_base = format!("http://127.0.0.1:{aura}");
    wait_http(&format!("{aura_base}/aura/version"), Some("e2e")).await;

    let api = reqwest::Client::builder().no_proxy().build().unwrap();
    let r = api.post(format!("{aura_base}/aura/usage/context")).bearer_auth("e2e").json(&serde_json::json!({"tag": "p1"})).send().await.unwrap();
    assert!(r.status().is_success());

    // 经代理访问目标 3 次
    let via = reqwest::Client::builder().proxy(reqwest::Proxy::all(format!("http://127.0.0.1:{mixed}")).unwrap()).build().unwrap();
    for _ in 0..3 {
        let body = via.get(format!("http://127.0.0.1:{target}/big")).send().await.unwrap().text().await.unwrap();
        assert_eq!(body.len(), BIG);
    }
    tokio::time::sleep(Duration::from_millis(2500)).await;

    let kinds: Value = api.get(format!("{aura_base}/aura/usage?by=kind&from=0")).bearer_auth("e2e").send().await.unwrap().json().await.unwrap();
    let proxy_down = kinds["byKind"]["proxy"]["down"].as_i64().unwrap_or(0);
    let direct_down = kinds["byKind"]["direct"]["down"].as_i64().unwrap_or(0);
    assert!(proxy_down >= 3 * BIG as i64, "经代理流量统计不足：{kinds}\n{}", std::fs::read_to_string(home.join("core.log")).unwrap_or_default());
    assert!(direct_down >= 3 * BIG as i64, "直连流量统计不足：{kinds}");

    let exported: Vec<Value> = api.get(format!("{aura_base}/aura/usage/export?tag=p1&from=0")).bearer_auth("e2e").send().await.unwrap().json().await.unwrap();
    assert_eq!(exported.len(), 1);
    assert!(exported[0]["node"]["环回节点"]["down"].as_i64().unwrap() >= 3 * BIG as i64);
    assert_eq!(exported[0]["cat"]["Match"]["conns"].as_i64(), Some(3));
    assert!(exported[0]["node"].get("DIRECT").is_none(), "直连不应导出");
    let other: Vec<Value> = api.get(format!("{aura_base}/aura/usage/export?tag=other&from=0")).bearer_auth("e2e").send().await.unwrap().json().await.unwrap();
    assert!(other.is_empty());

    // —— netboard：同步上游 → 建子订阅 → 客户端拉订阅发现上报地址 → 上报 ——
    let Some(nb) = std::env::var_os("NETBOARD_DIR").map(PathBuf::from).filter(|p| p.join("public/aura_report.php").exists()) else {
        eprintln!("未设置 NETBOARD_DIR，跳过 netboard 上报部分");
        return;
    };
    let nb_port = free_port();
    let base = format!("http://127.0.0.1:{nb_port}");
    let db = home.join("netboard.sqlite");
    let php_env = |c: &mut Command| {
        c.current_dir(&nb)
            .env("NETBOARD_DATABASE_PATH", &db)
            .env("PUBLIC_BASE_URL", &base)
            .env("ADMIN_PASSWORD", "e2e-only")
            .env("UPSTREAM_SUB_URL", format!("http://127.0.0.1:{target}/upstream.yaml"))
            .env("ALLOW_PRIVATE_UPSTREAMS", "1")
            .env("GEOIP_ENABLED", "0")
            .env("NETBOARD_LOG_DIR", home.join("nb-logs"));
    };
    let mut c = Command::new("php");
    php_env(&mut c);
    let out = c.args(["bin/migrate.php"]).output().unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let mut c = Command::new("php");
    php_env(&mut c);
    let out = c.args(["bin/update.php", "--no-alerts"]).output().unwrap();
    assert!(out.status.success(), "同步上游失败：{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
    let mut c = Command::new("php");
    php_env(&mut c);
    let out = c.args(["bin/user.php", "create", "--name=e2e-user", "--expires-at=2099-12-31"]).output().unwrap();
    let text = String::from_utf8_lossy(&out.stdout).to_string();
    let token = text.lines().find_map(|l| l.strip_prefix("Token: ")).expect(&text).trim().to_string();

    let mut c = Command::new("php");
    php_env(&mut c);
    let server = c.args(["-S", &format!("127.0.0.1:{nb_port}"), "-t", "public", "bin/router.php"]).stdout(Stdio::null()).stderr(Stdio::null()).spawn().unwrap();
    guard.0.push(server);
    wait_http(&format!("{base}/login.php"), None).await;

    let sub_url = format!("{base}/s.php?t={token}");
    // 普通客户端看不到上报地址
    let plain = profiles::fetch(&sub_url, None).await.unwrap();
    assert!(plain.panel.is_none());
    // AuraClash 带设备 ID 拉取：发现上报地址
    let device = panel::derive_device_id("e2e-secret", &sub_url);
    let opts = profiles::FetchOptions { device_id: Some(device.clone()), ..Default::default() };
    let f = profiles::fetch_opts(&sub_url, None, &opts).await.unwrap();
    assert!(profiles::normalize_profile(&f.body).unwrap().contains("香港 01"));
    let link = panel::refresh_link(None, f.panel).expect("应发现面板上报地址");
    assert_eq!(link.report_url, format!("{base}/aura_report.php?t={token}"));
    assert_eq!(link.interval, 300);

    let body = panel::build_payload(&device, panel::consent::BASIC, panel::build_hours(&exported, panel::consent::BASIC, 0));
    let resp = api
        .post(&link.report_url)
        .header("X-Aura-Device", &device)
        .header("X-Aura-Client", panel::client_header())
        .json(&body)
        .send()
        .await
        .unwrap();
    let status = resp.status().as_u16();
    let v: Value = resp.json().await.unwrap();
    assert_eq!(status, 200, "上报失败：{v}");
    assert_eq!(v["accepted"], 1);
    assert_eq!(v["interval"], 300);

    // 立即重报被限流
    let again = api.post(&link.report_url).header("X-Aura-Device", &device).json(&body).send().await.unwrap();
    assert_eq!(again.status().as_u16(), 429);

    // 在 netboard 数据库里核对
    let mut c = Command::new("php");
    php_env(&mut c);
    let check = c
        .args([
            "-r",
            "require 'src/bootstrap.php'; $r = $store->auraUsage(); \
             echo json_encode(['total' => $r->grouped('total', 0, time() + 7200), 'node' => $r->grouped('node', 0, time() + 7200), \
             'domain' => $r->grouped('domain', 0, time() + 7200), 'devices' => $r->devices()], JSON_UNESCAPED_UNICODE);",
        ])
        .output()
        .unwrap();
    let saved: Value = serde_json::from_slice(&check.stdout).unwrap_or_else(|_| panic!("{}", String::from_utf8_lossy(&check.stdout)));
    assert_eq!(saved["total"][0]["down"], exported[0]["total"]["down"]);
    assert_eq!(saved["node"][0]["key"], "环回节点");
    assert!(saved["domain"].as_array().unwrap().is_empty(), "基础授权不应保存域名");
    let dev = &saved["devices"][0];
    assert_eq!(dev["device_id"], device.as_str());
    assert_eq!(dev["level"], "basic");
    assert_eq!(dev["os"], std::env::consts::OS);

    let _ = std::fs::remove_dir_all(&home);
}
