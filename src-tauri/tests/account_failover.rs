//! 账号服务换地址的规则，用本机的假服务器验证：
//! 写请求说不清到没到时不重发；读请求会换地址；确定没到后台时写请求也换；其余地址同时探测，不挨个等超时。

use auraclash_lib::account::{AccountClient, AccountError};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

#[derive(Clone, Copy)]
enum Mode {
    /// 正常的账号接口
    Api,
    /// 收到请求后直接断开：请求可能已经被处理
    Drop,
    /// 拦截页：返回 200 的网页，不是账号接口
    BlockPage,
    /// 网关超时：返回 504 的网页
    Gateway,
    /// 连得上但一直不应答
    Hang,
}

type Log = Arc<Mutex<Vec<String>>>;

/// 启动一个假服务器，返回地址和收到的请求行（如 "POST /api/v1/logout.php"）。
async fn serve(mode: Mode) -> (String, Log) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://127.0.0.1:{}", listener.local_addr().unwrap().port());
    let log: Log = Arc::default();
    let seen = log.clone();
    tokio::spawn(async move {
        loop {
            let Ok((mut sock, _)) = listener.accept().await else { break };
            let seen = seen.clone();
            tokio::spawn(async move {
                let mut buf = vec![0u8; 8192];
                let n = sock.read(&mut buf).await.unwrap_or(0);
                let line: String = String::from_utf8_lossy(&buf[..n]).lines().next().unwrap_or_default().rsplitn(2, ' ').last().unwrap_or_default().to_string();
                // 经代理时请求行是完整地址，统一成“方法 路径”
                let line = match line.split_once(" http://") {
                    Some((method, rest)) => format!("{method} /{}", rest.split_once('/').map_or("", |(_, path)| path)),
                    None => line,
                };
                seen.lock().unwrap().push(line);
                let (status, kind, body) = match mode {
                    Mode::Api => ("200 OK", "application/json", r#"{"ok":true,"version":1}"#),
                    Mode::BlockPage => ("200 OK", "text/html", "<html>blocked</html>"),
                    Mode::Gateway => ("504 Gateway Timeout", "text/html", "<html>timeout</html>"),
                    Mode::Drop => return,
                    Mode::Hang => {
                        tokio::time::sleep(Duration::from_secs(60)).await;
                        return;
                    }
                };
                let head = format!("HTTP/1.1 {status}\r\nContent-Type: {kind}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len());
                let _ = sock.write_all(head.as_bytes()).await;
                let _ = sock.write_all(body.as_bytes()).await;
            });
        }
    });
    (base, log)
}

/// 一个没有服务在监听的地址：连接立刻被拒绝
fn dead() -> String {
    let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    format!("http://127.0.0.1:{port}")
}

fn client(bases: &[&str]) -> (AccountClient, Arc<Mutex<String>>) {
    let active = Arc::new(Mutex::new(bases[0].to_string()));
    (AccountClient::with_bases(bases.iter().map(|b| b.to_string()).collect(), None, "device", Some(active.clone())), active)
}

fn posts(log: &Log) -> usize {
    log.lock().unwrap().iter().filter(|l| l.starts_with("POST ")).count()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn write_requests_are_not_resent_when_delivery_is_unknown() {
    for mode in [Mode::Drop, Mode::Gateway] {
        let (flaky, flaky_log) = serve(mode).await;
        let (good, good_log) = serve(Mode::Api).await;
        let (c, active) = client(&[&flaky, &good]);
        // 退出登录是写请求：第一个地址收到了请求但没给出账号接口的应答，可能已经处理过
        assert!(matches!(c.logout("nbc_x").await, Err(AccountError::Network(_))));
        assert_eq!(posts(&flaky_log), 1);
        assert!(good_log.lock().unwrap().is_empty(), "不能换地址重发，也不必探测");
        assert_eq!(*active.lock().unwrap(), flaky, "现用地址不变");
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn read_requests_fail_over_and_remember_the_address() {
    let (flaky, _) = serve(Mode::Drop).await;
    let (good, good_log) = serve(Mode::Api).await;
    let (c, active) = client(&[&flaky, &good]);
    assert_eq!(c.config().await.unwrap().version, 1);
    assert_eq!(*active.lock().unwrap(), good, "记下能用的地址，下次先用它");
    assert!(good_log.lock().unwrap().iter().all(|l| l == "GET /api/v1/config.php"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn writes_fail_over_when_the_request_certainly_did_not_arrive() {
    // 连接被拒绝、或者被拦截页挡回：请求没到后台，换地址重发是安全的，而且只发一次
    for first in [dead(), serve(Mode::BlockPage).await.0] {
        let (blocked, blocked_log) = serve(Mode::BlockPage).await;
        let (good, good_log) = serve(Mode::Api).await;
        let (c, active) = client(&[&first, &blocked, &good]);
        c.logout("nbc_x").await.unwrap();
        assert_eq!(posts(&good_log), 1, "真正的请求只发一次");
        assert_eq!(posts(&blocked_log), 0, "探测只用公开的读接口，不把写请求发给不可用的地址");
        assert_eq!(*active.lock().unwrap(), good);
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn other_addresses_are_probed_at_once_instead_of_waiting_for_each_timeout() {
    // 三个地址连得上但不应答（挨个等要 8 秒一个），最后一个正常
    let hang = [serve(Mode::Hang).await.0, serve(Mode::Hang).await.0, serve(Mode::Hang).await.0];
    let (good, _) = serve(Mode::Api).await;
    let first = dead();
    let (c, active) = client(&[&first, &hang[0], &hang[1], &hang[2], &good]);
    let started = Instant::now();
    c.config().await.unwrap();
    assert!(started.elapsed() < Duration::from_secs(4), "用了 {:?}", started.elapsed());
    assert_eq!(*active.lock().unwrap(), good);

    // 全部不通：很快给出结果，不是每个地址等一遍
    let (c, _) = client(&[&dead(), &dead(), &dead(), &dead()]);
    let started = Instant::now();
    assert!(matches!(c.config().await, Err(AccountError::Network(_))));
    // Windows 连没人监听的端口要重试约 2 秒才报拒绝，先试一个、再一起探测其余的，正好卡在 4 秒多
    let limit = Duration::from_secs(if cfg!(windows) { 8 } else { 4 });
    assert!(started.elapsed() < limit, "用了 {:?}", started.elapsed());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn falls_back_to_the_local_proxy_and_uses_it_first_next_time() {
    // 直连全部不通，本机代理能连上（假代理：对任何请求都回账号接口的应答）
    let (proxy, proxy_log) = serve(Mode::Api).await;
    let proxy_port: u16 = proxy.rsplit(':').next().unwrap().parse().unwrap();
    let base = dead();
    let via_proxy = Arc::new(AtomicBool::new(false));
    let make = || AccountClient::with_bases(vec![base.clone()], Some(proxy_port), "device", None).remember_route(via_proxy.clone());
    make().config().await.unwrap();
    assert!(via_proxy.load(Ordering::Relaxed), "记下这次是经代理连上的");
    let before = proxy_log.lock().unwrap().len();
    // 下一次直接走代理：写请求一次到位
    make().logout("nbc_x").await.unwrap();
    assert_eq!(proxy_log.lock().unwrap()[before..], ["POST /api/v1/logout.php".to_string()]);
}
