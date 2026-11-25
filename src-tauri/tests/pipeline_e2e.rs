//! 端到端：本地订阅服务器 → 下载 → 解析清洗 → 生成运行配置 → 真实 AuraCore 校验并启动 → 规则模拟。
//! 需要先执行 `npm run core:build` 生成 sidecar；未找到内核时跳过。

use auraclash_lib::aurasub::{AuraSubConfig, PipelineOptions, Source};
use auraclash_lib::{config, profiles, settings::Settings};
use base64::Engine;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

/// 打包会把各平台的内核都放在这个目录里，只认本平台的
fn core_bin() -> Option<PathBuf> {
    let name = format!("aura-core-{}{}", env!("TAURI_ENV_TARGET_TRIPLE"), std::env::consts::EXE_SUFFIX);
    Some(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("binaries").join(name)).filter(|p| p.exists())
}

/// 极简 HTTP 服务器：按路径返回订阅内容
async fn serve(routes: Vec<(&'static str, String, &'static str)>) -> u16 {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        loop {
            let Ok((mut sock, _)) = listener.accept().await else { break };
            let routes = routes.clone();
            tokio::spawn(async move {
                let mut buf = vec![0u8; 4096];
                let n = sock.read(&mut buf).await.unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]);
                let path = req.split_whitespace().nth(1).unwrap_or("/").to_string();
                let (body, extra) = routes.iter().find(|(p, _, _)| *p == path).map(|(_, b, h)| (b.clone(), *h)).unwrap_or(("not found".into(), ""));
                let status = if body == "not found" { "404 Not Found" } else { "200 OK" };
                let resp = format!("HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n{extra}\r\n{body}", body.len());
                let _ = sock.write_all(resp.as_bytes()).await;
            });
        }
    });
    port
}

#[tokio::test]
async fn subscription_to_running_core() {
    let Some(bin) = core_bin() else {
        eprintln!("未找到 aura-core，跳过端到端测试");
        return;
    };

    let links = [
        "trojan://pw@127.0.0.1:1#剩余流量：100GB",
        "trojan://pw@hk1.invalid:443#香港 IEPL 01 x1.5",
        "trojan://pw@hk2.invalid:443#香港 02",
        "vless://00000000-0000-0000-0000-000000000000@jp.invalid:443?security=reality&sni=www.apple.com&pbk=Z84J2IelR9ch3k8VtlVhhs5ycBUlXA7wHBWcBrjqnAw&sid=01&fp=chrome&type=tcp#日本 01",
        "hy2://pw@sg.invalid:443?sni=sg.invalid#新加坡 01",
    ]
    .join("\n");
    let sub_a = base64::engine::general_purpose::STANDARD.encode(links);
    // 分享链接解析会明确启用 UDP；完全重复的 YAML 夹具也必须包含相同参数。
    let sub_b = "proxies:\n  - {name: '🇺🇸 美国 01', type: ss, server: us.invalid, port: 8388, cipher: aes-256-gcm, password: x}\n  - {name: '香港 02 重复', type: trojan, server: hk2.invalid, port: 443, password: pw, udp: true}\n".to_string();
    let port = serve(vec![
        ("/a", sub_a, "Subscription-Userinfo: upload=1073741824; download=2147483648; total=107374182400; expire=4102444800\r\nContent-Disposition: attachment; filename*=UTF-8''%E4%B8%BB%E5%8A%9B.yaml\r\nProfile-Update-Interval: 12\r\nProfile-Web-Page-Url: https://airport.example.com\r\n"),
        ("/b", sub_b, ""),
    ])
    .await;

    // 1. 单订阅导入：Base64 链接 → 完整配置
    let f = profiles::fetch(&format!("http://127.0.0.1:{port}/a"), None).await.unwrap();
    assert_eq!(f.filename.as_deref(), Some("主力"));
    assert_eq!(f.userinfo.as_ref().unwrap().total, 107374182400);
    assert_eq!(f.update_hours, Some(12));
    assert_eq!(f.home_url.as_deref(), Some("https://airport.example.com"));
    let imported = profiles::normalize_profile(&f.body).unwrap();
    assert_eq!(profiles::stats(&imported).0, 5);

    // 2. AuraSub 聚合：两个远程订阅 + 落地池
    let mut cfg = AuraSubConfig {
        sources: vec![
            Source { id: "a".into(), name: "主力".into(), url: format!("http://127.0.0.1:{port}/a"), ..Default::default() },
            Source { id: "b".into(), name: "备用".into(), url: format!("http://127.0.0.1:{port}/b"), ..Default::default() },
            Source { id: "c".into(), name: "家宽".into(), kind: "manual".into(), content: "socks5://u:p@203.0.113.10:1080#US AT&T Home".into(), landing: true, ..Default::default() },
            Source { id: "d".into(), name: "坏链接".into(), url: format!("http://127.0.0.1:{port}/missing"), ..Default::default() },
        ],
        options: PipelineOptions::default(),
    };
    let (proxies, report) = profiles::run_aurasub(&mut cfg, None, "").await;
    assert_eq!(report.filtered, 1, "应过滤“剩余流量”伪节点");
    assert_eq!(report.duplicated, 1, "hk2 重复应被去重");
    assert_eq!(report.total, 6);
    assert_eq!(report.landing, 1);
    assert!(report.sources.iter().find(|s| s.id == "d").unwrap().error.is_some());
    assert!(cfg.sources[0].userinfo.is_some(), "应记录订阅流量信息");
    let text = profiles::render_profile(&proxies, &report, &cfg.options);
    assert!(text.contains("🇭🇰 HK-01 IEPL [主力·1.5x]"));
    assert!(text.contains("dialer-proxy: 🚀 前置跳板"));

    // 3. 叠加用户规则与覆写模块，生成运行配置
    let s = Settings {
        mixed_port: 17991,
        user_rules: vec!["DOMAIN-SUFFIX,anthropic.com,🏠 落地家宽".into()],
        mixins: vec!["lan-direct".into(), "block-quic".into(), "sniffer".into()],
        ..Default::default()
    };
    let out = config::build_runtime(Some((&text, "AuraSub 聚合")), &s).unwrap();
    let home = std::env::temp_dir().join(format!("aura-e2e-{}", std::process::id()));
    std::fs::create_dir_all(&home).unwrap();
    // 测试环境下不依赖 GEO 数据库：去掉 GEOSITE/GEOIP 规则，只验证结构与其余规则
    let mut runtime = out.config.clone();
    let rules: Vec<serde_yaml::Value> = runtime["rules"].as_sequence().unwrap().iter().filter(|r| !r.as_str().unwrap().starts_with("GEO")).cloned().collect();
    runtime.insert("rules".into(), serde_yaml::Value::Sequence(rules));
    runtime.remove("dns");
    runtime.insert("geodata-mode".into(), false.into());
    let cfg_path = home.join("config.yaml");
    std::fs::write(&cfg_path, serde_yaml::to_string(&runtime).unwrap()).unwrap();

    // 4. 真实内核校验配置
    let check = Command::new(&bin).arg("-d").arg(&home).arg("-f").arg(&cfg_path).arg("-t").output().unwrap();
    assert!(check.status.success(), "内核拒绝了生成的配置：{}", String::from_utf8_lossy(&check.stderr));

    // 5. 启动内核，经扩展 API 模拟分流，验证用户规则置顶与链式代理
    let mut child = Command::new(&bin)
        .arg("-d")
        .arg(&home)
        .arg("-f")
        .arg(&cfg_path)
        .args(["-ext-ctl", "127.0.0.1:17992", "-aura-ctl", "127.0.0.1:17993", "-secret", "e2e"])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let client = reqwest::Client::builder().no_proxy().build().unwrap();
    let mut res = None;
    for _ in 0..40 {
        tokio::time::sleep(Duration::from_millis(150)).await;
        if let Ok(r) = client.post("http://127.0.0.1:17993/aura/simulate").bearer_auth("e2e").json(&serde_json::json!({"target": "https://api.anthropic.com/v1"})).send().await {
            res = Some(r.json::<serde_json::Value>().await.unwrap());
            break;
        }
    }
    let _ = child.kill();
    let _ = child.wait();
    let _ = std::fs::remove_dir_all(&home);
    let res = res.expect("扩展 API 未就绪");
    assert_eq!(res["rule"]["index"], 0, "用户规则应排在第一位：{res}");
    assert_eq!(res["rule"]["proxy"], "🏠 落地家宽");
    let chain: Vec<String> = serde_json::from_value(res["chain"].clone()).unwrap();
    assert_eq!(chain.last().map(String::as_str), Some("🇺🇸 US-01 [家宽]"));
    let dialer: Vec<String> = serde_json::from_value(res["dialer"].clone()).unwrap();
    assert_eq!(dialer.first().map(String::as_str), Some("🚀 前置跳板"), "落地节点应经由前置跳板：{res}");
    assert_eq!(out.rule_sources[0].origin, "user");
}

/// Verge 对齐功能：扩展配置 + 扩展脚本 + DNS 覆写 + TUN 参数 + 额外端口 + relay 链路，经真实内核校验并验证规则生效
#[tokio::test]
async fn verge_parity_config_accepted_by_core() {
    let Some(bin) = core_bin() else {
        eprintln!("未找到 aura-core，跳过");
        return;
    };
    let profile = "proxies:\n  - {name: A, type: socks5, server: 127.0.0.1, port: 1}\n  - {name: B, type: socks5, server: 127.0.0.1, port: 2}\nproxy-groups:\n  - {name: Proxy, type: select, proxies: [A, B, DIRECT]}\nrules:\n  - DOMAIN-SUFFIX,example.com,Proxy\n  - MATCH,DIRECT\n";
    let mut s = auraclash_lib::settings::Settings {
        mixins: vec![],
        mixed_port: 17981,
        socks_port: 17982,
        http_port: 17983,
        tcp_concurrent: true,
        ..Default::default()
    };
    s.dns.enabled = true;
    s.dns.enhanced_mode = "fake-ip".into();
    s.dns.nameserver_policy.insert("+.example.org".into(), vec!["223.5.5.5".into()]);
    s.tun.mtu = 1500;
    s.tun.route_exclude_address = vec!["192.168.0.0/16".into()];
    s.chains = vec![auraclash_lib::settings::ProxyChain { name: "🔗 链路".into(), proxies: vec!["Proxy".into(), "A".into(), "B".into()] }];
    let ext = config::Extends {
        global_merge: "prepend-rules:\n  - 'DOMAIN,chain.test,🔗 链路'\n",
        global_script: "",
        profile_merge: "",
        profile_script: "function main(config, name) {\n  config.rules.unshift('DOMAIN-KEYWORD,scripted,DIRECT');\n  config['proxy-groups'].push({ name: 'Auto', type: 'url-test', proxies: ['A', 'B'], url: 'https://www.gstatic.com/generate_204', interval: 300 });\n  return config;\n}",
    };
    let out = config::build_runtime_ext(Some((profile, "测试")), ext, &s).unwrap();
    let home = std::env::temp_dir().join(format!("aura-parity-{}", std::process::id()));
    std::fs::create_dir_all(&home).unwrap();
    let cfg_path = home.join("config.yaml");
    std::fs::write(&cfg_path, serde_yaml::to_string(&out.config).unwrap()).unwrap();

    let check = Command::new(&bin).arg("-d").arg(&home).arg("-f").arg(&cfg_path).arg("-t").output().unwrap();
    assert!(check.status.success(), "内核拒绝配置：{}\n{}", String::from_utf8_lossy(&check.stderr), serde_yaml::to_string(&out.config).unwrap());

    let mut child = Command::new(&bin)
        .arg("-d")
        .arg(&home)
        .arg("-f")
        .arg(&cfg_path)
        .args(["-ext-ctl", "127.0.0.1:17984", "-aura-ctl", "127.0.0.1:17985", "-secret", "p"])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let client = reqwest::Client::builder().no_proxy().build().unwrap();
    let sim = |target: &'static str| {
        let client = client.clone();
        async move {
            for _ in 0..40 {
                tokio::time::sleep(Duration::from_millis(150)).await;
                if let Ok(r) = client.post("http://127.0.0.1:17985/aura/simulate").bearer_auth("p").json(&serde_json::json!({ "target": target })).send().await {
                    return r.json::<serde_json::Value>().await.unwrap();
                }
            }
            panic!("扩展 API 未就绪");
        }
    };
    let scripted = sim("https://scripted.example.com").await;
    let chained = sim("https://chain.test").await;
    let proxies: serde_json::Value = client.get("http://127.0.0.1:17984/proxies").bearer_auth("p").send().await.unwrap().json().await.unwrap();
    // 额外端口已监听
    let socks_ok = std::net::TcpStream::connect("127.0.0.1:17982").is_ok();
    let http_ok = std::net::TcpStream::connect("127.0.0.1:17983").is_ok();
    let _ = child.kill();
    let _ = child.wait();
    let _ = std::fs::remove_dir_all(&home);

    assert_eq!(scripted["rule"]["payload"], "scripted", "脚本插入的规则应最先命中：{scripted}");
    assert_eq!(chained["rule"]["proxy"], "🔗 链路");
    // 链路：Proxy → A → B，最后一跳的前置链应为 [Proxy, 链路›A]
    assert_eq!(chained["chain"], serde_json::json!(["🔗 链路", "🔗 链路 › B"]), "{chained}");
    assert_eq!(chained["dialer"], serde_json::json!(["Proxy", "🔗 链路 › A"]), "{chained}");
    assert_eq!(proxies["proxies"]["🔗 链路"]["type"], "Selector");
    assert_eq!(proxies["proxies"]["Auto"]["type"], "URLTest");
    assert!(socks_ok && http_ok, "SOCKS/HTTP 独立端口应已监听");
    let origins: Vec<&str> = out.rule_sources.iter().map(|r| r.origin.as_str()).collect();
    assert_eq!(&origins[..3], &["script", "extend", "profile"]);
}

/// WebDAV 备份往返：上传 → 列表 → 下载恢复 → 删除（内存实现的最小 WebDAV 服务器，校验 Basic 认证）
#[tokio::test]
async fn webdav_roundtrip() {
    use std::collections::HashMap;
    use std::sync::{Arc, Mutex};
    let store: Arc<Mutex<HashMap<String, Vec<u8>>>> = Arc::default();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let st = store.clone();
    tokio::spawn(async move {
        loop {
            let Ok((mut sock, _)) = listener.accept().await else { break };
            let st = st.clone();
            tokio::spawn(async move {
                let mut buf = Vec::new();
                let mut tmp = [0u8; 65536];
                // 读取请求头与按 Content-Length 的请求体
                loop {
                    let n = sock.read(&mut tmp).await.unwrap_or(0);
                    if n == 0 {
                        break;
                    }
                    buf.extend_from_slice(&tmp[..n]);
                    if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                        let head = String::from_utf8_lossy(&buf[..pos]).to_lowercase();
                        let len: usize = head.lines().find_map(|l| l.strip_prefix("content-length:").map(|v| v.trim().parse().unwrap_or(0))).unwrap_or(0);
                        if buf.len() >= pos + 4 + len {
                            break;
                        }
                    }
                }
                let pos = buf.windows(4).position(|w| w == b"\r\n\r\n").unwrap_or(0);
                let head = String::from_utf8_lossy(&buf[..pos]).to_string();
                let body = buf[pos + 4..].to_vec();
                let mut parts = head.split_whitespace();
                let method = parts.next().unwrap_or("").to_string();
                let path = parts.next().unwrap_or("").to_string();
                let authed = head.to_lowercase().contains("authorization: basic dxnlcjpwyxnz"); // user:pass
                let (status, resp_body) = if !authed {
                    ("401 Unauthorized", String::new())
                } else {
                    match method.as_str() {
                        "MKCOL" => ("201 Created", String::new()),
                        "PUT" => {
                            st.lock().unwrap().insert(path.clone(), body);
                            ("201 Created", String::new())
                        }
                        "PROPFIND" => {
                            let xml: String = st.lock().unwrap().keys().map(|k| format!("<d:response><d:href>{k}</d:href></d:response>")).collect();
                            ("207 Multi-Status", format!("<d:multistatus><d:response><d:href>/dav/auraclash/</d:href></d:response>{xml}</d:multistatus>"))
                        }
                        "GET" => {
                            let found = st.lock().unwrap().get(&path).cloned();
                            match found {
                            Some(b) => {
                                let header = format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", b.len());
                                let mut out = header.into_bytes();
                                out.extend_from_slice(&b);
                                let _ = sock.write_all(&out).await;
                                return;
                            }
                            None => ("404 Not Found", String::new()),
                            }
                        }
                        "DELETE" => {
                            st.lock().unwrap().remove(&path);
                            ("204 No Content", String::new())
                        }
                        _ => ("405 Method Not Allowed", String::new()),
                    }
                };
                let _ = sock.write_all(format!("HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{resp_body}", resp_body.len()).as_bytes()).await;
            });
        }
    });

    use auraclash_lib::system;
    let root = std::env::temp_dir().join(format!("aura-dav-{}", std::process::id()));
    std::fs::create_dir_all(root.join("profiles")).unwrap();
    std::fs::create_dir_all(root.join("extend")).unwrap();
    std::fs::write(root.join("settings.json"), "{\"mixedPort\":1234}").unwrap();
    std::fs::write(root.join("profiles/x.yaml"), "rules: []").unwrap();

    let mut s = auraclash_lib::settings::Settings::default();
    s.webdav.url = format!("http://127.0.0.1:{port}/dav");
    s.webdav.username = "user".into();
    s.webdav.password = "wrong".into();
    assert!(system::webdav_list(&s).await.unwrap_err().contains("401"), "错误密码应提示认证失败");
    s.webdav.password = "pass".into();

    let name = system::backup_name();
    system::webdav_upload(&s, &name, system::create_backup(&root).unwrap()).await.unwrap();
    let list = system::webdav_list(&s).await.unwrap();
    assert_eq!(list, vec![name.clone()]);
    std::fs::remove_file(root.join("profiles/x.yaml")).unwrap();
    let data = system::webdav_download(&s, &name).await.unwrap();
    assert_eq!(system::restore_backup(&root, &data).unwrap(), 2);
    assert!(root.join("profiles/x.yaml").exists(), "恢复后文件应回来");
    system::webdav_delete(&s, &name).await.unwrap();
    assert!(system::webdav_list(&s).await.unwrap().is_empty());
    assert!(system::webdav_download(&s, "../etc/passwd").await.is_err(), "应拒绝路径穿越");
    let _ = std::fs::remove_dir_all(&root);
}
