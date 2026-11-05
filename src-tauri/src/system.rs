//! 系统集成：端口避让、PAC、网卡信息、环境变量命令、本地与 WebDAV 备份。

use crate::settings::Settings;
use crate::state::AppState;
use serde::Serialize;
use std::fs;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::Path;
#[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux"))]
use std::process::Command;
use std::time::Duration;

// ===== 端口 =====

pub fn port_free(port: u16, all_interfaces: bool) -> bool {
    let host = if all_interfaces { "0.0.0.0" } else { "127.0.0.1" };
    TcpListener::bind((host, port)).is_ok()
}

/// 从 start 开始寻找可用端口，跳过 avoid 中的端口
pub fn next_free_port(start: u16, all_interfaces: bool, avoid: &[u16]) -> Option<u16> {
    (start..=u16::MAX).take(200).find(|p| !avoid.contains(p) && port_free(*p, all_interfaces))
}

/// 启动前检查端口占用，被占用时自动换到附近的可用端口；返回调整说明
pub fn resolve_port_conflicts(s: &mut Settings) -> Vec<String> {
    let mut changes = vec![];
    let mut used: Vec<u16> = vec![];
    let lan = s.allow_lan;
    for (label, port) in [
        ("混合代理端口", &mut s.mixed_port),
        ("控制器端口", &mut s.controller_port),
        ("扩展 API 端口", &mut s.aura_port),
        ("SOCKS 端口", &mut s.socks_port),
        ("HTTP 端口", &mut s.http_port),
        ("Redir 端口", &mut s.redir_port),
        ("TProxy 端口", &mut s.tproxy_port),
    ] {
        if *port == 0 {
            continue;
        }
        let wide = lan && label != "控制器端口" && label != "扩展 API 端口";
        if used.contains(port) || !port_free(*port, wide) {
            if let Some(p) = next_free_port(port.saturating_add(1), wide, &used) {
                changes.push(format!("{label} {} 已被占用，已自动改为 {p}", *port));
                *port = p;
            }
        }
        used.push(*port);
    }
    changes
}

/// 校验设置里的端口改动：运行中改到被占用的端口时，内核不会报错，只是悄悄不监听，
/// 所以必须在保存前拦下。启动时的自动避让见 resolve_port_conflicts。
pub fn check_port_change(old: &Settings, new: &Settings) -> Result<(), String> {
    let ports = |s: &Settings| {
        [
            ("混合代理端口", s.mixed_port),
            ("控制器端口", s.controller_port),
            ("扩展 API 端口", s.aura_port),
            ("SOCKS 端口", s.socks_port),
            ("HTTP 端口", s.http_port),
            ("Redir 端口", s.redir_port),
            ("TProxy 端口", s.tproxy_port),
        ]
    };
    let (before, after) = (ports(old), ports(new));
    if before == after {
        return Ok(());
    }
    for (label, port) in &after[..3] {
        if *port == 0 {
            return Err(format!("{label}不能为 0"));
        }
    }
    let mut used = vec![("PAC 端口", pac_port(new))];
    for (label, port) in after.iter().filter(|(_, p)| *p != 0) {
        if let Some((other, _)) = used.iter().find(|(_, p)| p == port) {
            return Err(format!("{label} {port} 与{other}相同"));
        }
        used.push((label, *port));
    }
    for (i, (label, port)) in after.iter().enumerate() {
        let wide = new.allow_lan && i != 1 && i != 2;
        // 本程序已经占着的端口不算冲突，比如两个端口互换
        if *port != 0 && !before.iter().any(|(_, p)| p == port) && !port_free(*port, wide) {
            return Err(format!("{label} {port} 已被其他程序占用"));
        }
    }
    Ok(())
}

// ===== PAC =====

pub fn pac_port(s: &Settings) -> u16 {
    s.controller_port.saturating_add(2)
}

pub fn render_pac(s: &Settings) -> String {
    s.pac_script.replace("%proxy_host%", "127.0.0.1").replace("%mixed_port%", &s.mixed_port.to_string())
}

/// 在本机回环地址上提供 PAC 文件
pub fn spawn_pac_server(app: tauri::AppHandle) {
    use tauri::Manager;
    tauri::async_runtime::spawn(async move {
        let port = pac_port(&app.state::<AppState>().settings());
        let Ok(listener) = tokio::net::TcpListener::bind(("127.0.0.1", port)).await else {
            log::warn!("PAC 服务端口 {port} 被占用");
            return;
        };
        loop {
            let Ok((mut sock, _)) = listener.accept().await else { continue };
            let body = render_pac(&app.state::<AppState>().settings());
            tokio::spawn(async move {
                use tokio::io::{AsyncReadExt, AsyncWriteExt};
                let mut buf = [0u8; 1024];
                let _ = sock.read(&mut buf).await;
                let resp = format!("HTTP/1.1 200 OK\r\nContent-Type: application/x-ns-proxy-autoconfig\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
                let _ = sock.write_all(resp.as_bytes()).await;
            });
        }
    });
}

#[cfg(target_os = "macos")]
fn network_services() -> Vec<String> {
    let out = Command::new("networksetup").arg("-listallnetworkservices").output().map(|o| String::from_utf8_lossy(&o.stdout).to_string()).unwrap_or_default();
    out.lines().skip(1).filter(|l| !l.starts_with('*') && !l.trim().is_empty()).map(String::from).collect()
}

/// 开启或关闭系统 PAC 自动代理
pub fn set_pac(enable: bool, url: &str) -> Result<(), String> {
    #[cfg(target_os = "macos")]
    {
        for svc in network_services() {
            if enable {
                let _ = Command::new("networksetup").args(["-setautoproxyurl", &svc, url]).status();
            }
            let _ = Command::new("networksetup").args(["-setautoproxystate", &svc, if enable { "on" } else { "off" }]).status();
        }
        Ok(())
    }
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        let key = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Internet Settings";
        let status = if enable {
            Command::new("reg").args(["add", key, "/v", "AutoConfigURL", "/t", "REG_SZ", "/d", url, "/f"]).creation_flags(0x0800_0000).status()
        } else {
            Command::new("reg").args(["delete", key, "/v", "AutoConfigURL", "/f"]).creation_flags(0x0800_0000).status()
        };
        status.map(|_| ()).map_err(|e| e.to_string())
    }
    #[cfg(target_os = "linux")]
    {
        if enable {
            let _ = Command::new("gsettings").args(["set", "org.gnome.system.proxy", "autoconfig-url", url]).status();
            Command::new("gsettings").args(["set", "org.gnome.system.proxy", "mode", "auto"]).status().map(|_| ()).map_err(|e| e.to_string())
        } else {
            Command::new("gsettings").args(["set", "org.gnome.system.proxy", "mode", "none"]).status().map(|_| ()).map_err(|e| e.to_string())
        }
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows", target_os = "linux")))]
    {
        let _ = (enable, url);
        Err("当前系统不支持系统代理".into())
    }
}

// ===== 网卡与环境变量 =====

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NetInterface {
    pub name: String,
    pub address: String,
    pub ipv6: bool,
    pub loopback: bool,
}

pub fn interfaces() -> Vec<NetInterface> {
    let mut list: Vec<NetInterface> = if_addrs::get_if_addrs()
        .unwrap_or_default()
        .into_iter()
        .map(|i| NetInterface { address: i.ip().to_string(), ipv6: i.ip().is_ipv6(), loopback: i.is_loopback(), name: i.name })
        .collect();
    list.sort_by(|a, b| a.loopback.cmp(&b.loopback).then(a.name.cmp(&b.name)).then(a.ipv6.cmp(&b.ipv6)));
    list
}

/// 生成在终端中使用代理的环境变量命令
pub fn env_command(s: &Settings, shell: &str) -> String {
    let http = format!("http://127.0.0.1:{}", s.mixed_port);
    let socks = format!("socks5://127.0.0.1:{}", s.mixed_port);
    match shell {
        "powershell" => format!("$env:HTTP_PROXY=\"{http}\"; $env:HTTPS_PROXY=\"{http}\"; $env:ALL_PROXY=\"{socks}\""),
        "cmd" => format!("set http_proxy={http} & set https_proxy={http} & set all_proxy={socks}"),
        "fish" => format!("set -x http_proxy {http}; set -x https_proxy {http}; set -x all_proxy {socks}"),
        _ => format!("export http_proxy={http} https_proxy={http} all_proxy={socks}"),
    }
}

// ===== 备份 =====

const BACKUP_FILES: &[&str] = &["settings.json", "profiles.json", "aurasub.json"];
const BACKUP_DIRS: &[&str] = &["profiles", "extend"];

/// 打包配置为 zip 字节
pub fn create_backup(root: &Path) -> Result<Vec<u8>, String> {
    let mut buf = std::io::Cursor::new(Vec::new());
    {
        let mut zip = zip::ZipWriter::new(&mut buf);
        let opts = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
        let mut add = |name: String, path: &Path| -> Result<(), String> {
            let data = fs::read(path).map_err(|e| e.to_string())?;
            zip.start_file(name, opts).map_err(|e| e.to_string())?;
            zip.write_all(&data).map_err(|e| e.to_string())
        };
        for f in BACKUP_FILES {
            let p = root.join(f);
            if p.exists() {
                add(f.to_string(), &p)?;
            }
        }
        for d in BACKUP_DIRS {
            for entry in fs::read_dir(root.join(d)).into_iter().flatten().flatten() {
                if entry.path().is_file() {
                    add(format!("{d}/{}", entry.file_name().to_string_lossy()), &entry.path())?;
                }
            }
        }
        zip.finish().map_err(|e| e.to_string())?;
    }
    Ok(buf.into_inner())
}

/// 从 zip 恢复配置；只接受白名单内的路径，防止压缩包路径穿越
pub fn restore_backup(root: &Path, data: &[u8]) -> Result<usize, String> {
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(data)).map_err(|e| format!("不是有效的备份文件：{e}"))?;
    let mut entries = vec![];
    for i in 0..zip.len() {
        let mut f = zip.by_index(i).map_err(|e| e.to_string())?;
        let name = f.name().to_string();
        let allowed = BACKUP_FILES.contains(&name.as_str())
            || BACKUP_DIRS.iter().any(|d| {
                name.strip_prefix(&format!("{d}/")).is_some_and(|rest| !rest.is_empty() && !rest.contains('/') && !rest.contains('\\') && !rest.starts_with('.') && !rest.contains(".."))
            });
        if !allowed {
            continue;
        }
        let mut content = vec![];
        f.read_to_end(&mut content).map_err(|e| e.to_string())?;
        entries.push((name, content));
    }
    if !entries.iter().any(|(n, _)| n == "settings.json" || n == "profiles.json") {
        return Err("备份中没有 AuraClash 配置".into());
    }
    for (name, content) in &entries {
        let path = root.join(name);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        fs::write(&path, content).map_err(|e| format!("写入 {name} 失败：{e}"))?;
    }
    Ok(entries.len())
}

pub fn backup_name() -> String {
    let host = std::env::var("HOSTNAME").or_else(|_| std::env::var("COMPUTERNAME")).unwrap_or_else(|_| std::env::consts::OS.to_string());
    let host: String = host.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '-').take(24).collect();
    format!("auraclash-{}-{}.zip", crate::profiles::now(), if host.is_empty() { "device" } else { &host })
}

fn dav_client() -> reqwest::Client {
    let b = reqwest::Client::builder().timeout(Duration::from_secs(30));
    // 与订阅下载同一原因：安卓不能走未初始化的平台证书校验器。
    #[cfg(target_os = "android")]
    let b = b.tls_backend_preconfigured(crate::profiles::mozilla_tls_config().expect("TLS 根证书"));
    b.build().expect("HTTP 客户端")
}

fn dav_dir(base: &str) -> String {
    format!("{}/auraclash/", base.trim_end_matches('/'))
}

pub async fn webdav_upload(s: &Settings, name: &str, data: Vec<u8>) -> Result<(), String> {
    let w = &s.webdav;
    if w.url.trim().is_empty() {
        return Err("请先填写 WebDAV 地址".into());
    }
    let c = dav_client();
    let dir = dav_dir(&w.url);
    let _ = c.request(reqwest::Method::from_bytes(b"MKCOL").unwrap(), &dir).basic_auth(&w.username, Some(&w.password)).send().await;
    let resp = c.put(format!("{dir}{name}")).basic_auth(&w.username, Some(&w.password)).body(data).send().await.map_err(|e| format!("上传失败：{e}"))?;
    if !resp.status().is_success() {
        return Err(format!("上传失败：HTTP {}", resp.status().as_u16()));
    }
    Ok(())
}

/// 解析 PROPFIND 响应中的 zip 文件名
pub fn parse_propfind(xml: &str) -> Vec<String> {
    let mut names: Vec<String> = xml
        .split("href>")
        .filter_map(|seg| seg.split('<').next())
        .filter(|h| h.ends_with(".zip"))
        .filter_map(|h| h.rsplit('/').next())
        .map(|n| percent_encoding::percent_decode_str(n).decode_utf8_lossy().to_string())
        .collect();
    names.sort();
    names.dedup();
    names.reverse();
    names
}

pub async fn webdav_list(s: &Settings) -> Result<Vec<String>, String> {
    let w = &s.webdav;
    let resp = dav_client()
        .request(reqwest::Method::from_bytes(b"PROPFIND").unwrap(), dav_dir(&w.url))
        .basic_auth(&w.username, Some(&w.password))
        .header("Depth", "1")
        .send()
        .await
        .map_err(|e| format!("连接 WebDAV 失败：{e}"))?;
    let status = resp.status();
    if status.as_u16() == 404 {
        return Ok(vec![]);
    }
    if !status.is_success() {
        return Err(format!("WebDAV 返回 HTTP {}{}", status.as_u16(), if status.as_u16() == 401 { "（账号或密码错误）" } else { "" }));
    }
    Ok(parse_propfind(&resp.text().await.unwrap_or_default()))
}

pub async fn webdav_download(s: &Settings, name: &str) -> Result<Vec<u8>, String> {
    if name.contains('/') || name.contains("..") {
        return Err("文件名无效".into());
    }
    let w = &s.webdav;
    let resp = dav_client().get(format!("{}{name}", dav_dir(&w.url))).basic_auth(&w.username, Some(&w.password)).send().await.map_err(|e| e.to_string())?;
    if !resp.status().is_success() {
        return Err(format!("下载失败：HTTP {}", resp.status().as_u16()));
    }
    Ok(resp.bytes().await.map_err(|e| e.to_string())?.to_vec())
}

pub async fn webdav_delete(s: &Settings, name: &str) -> Result<(), String> {
    if name.contains('/') || name.contains("..") {
        return Err("文件名无效".into());
    }
    let w = &s.webdav;
    dav_client().delete(format!("{}{name}", dav_dir(&w.url))).basic_auth(&w.username, Some(&w.password)).send().await.map_err(|e| e.to_string())?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn port_change_is_validated_before_saving() {
        let old = Settings::default();
        let blocker = TcpListener::bind("127.0.0.1:0").unwrap();
        let busy = blocker.local_addr().unwrap().port();

        let mut s = old.clone();
        s.mixed_port = busy;
        assert!(check_port_change(&old, &s).unwrap_err().contains("已被其他程序占用"));

        s = old.clone();
        s.mixed_port = old.controller_port;
        assert!(check_port_change(&old, &s).unwrap_err().contains("相同"));

        s = old.clone();
        s.aura_port = pac_port(&old);
        assert!(check_port_change(&old, &s).unwrap_err().contains("PAC"));

        s = old.clone();
        s.mixed_port = 0;
        assert!(check_port_change(&old, &s).unwrap_err().contains("不能为 0"));

        // 额外端口可以关闭；只有端口以外的改动时不做检查
        s = old.clone();
        s.socks_port = 0;
        assert!(check_port_change(&old, &s).is_ok());
        s = old.clone();
        s.theme = "dark".into();
        assert!(check_port_change(&old, &s).is_ok());

        // 自己占着的端口互换不算冲突
        let mut a = old.clone();
        a.socks_port = busy;
        let mut b = a.clone();
        b.socks_port = a.mixed_port;
        b.mixed_port = busy;
        assert!(check_port_change(&a, &b).is_ok());
    }

    #[test]
    fn port_conflicts_are_resolved() {
        let blocker = TcpListener::bind("127.0.0.1:0").unwrap();
        let busy = blocker.local_addr().unwrap().port();
        // 控制器端口与混合端口重复
        let mut s = Settings { mixed_port: busy, controller_port: busy, ..Default::default() };
        let changes = resolve_port_conflicts(&mut s);
        assert_ne!(s.mixed_port, busy);
        assert_ne!(s.controller_port, busy);
        assert_ne!(s.controller_port, s.mixed_port);
        assert!(changes.len() >= 2);
    }

    #[test]
    fn backup_roundtrip_and_traversal() {
        let src = std::env::temp_dir().join(format!("aura-bk-src-{}", std::process::id()));
        let dst = std::env::temp_dir().join(format!("aura-bk-dst-{}", std::process::id()));
        for d in [&src, &dst] {
            fs::create_dir_all(d.join("profiles")).unwrap();
            fs::create_dir_all(d.join("extend")).unwrap();
        }
        fs::write(src.join("settings.json"), "{\"mixedPort\":1}").unwrap();
        fs::write(src.join("profiles/a.yaml"), "rules: []").unwrap();
        fs::write(src.join("extend/global.merge.yaml"), "x: 1").unwrap();
        fs::write(src.join("core-secret.txt"), "no").unwrap();
        let data = create_backup(&src).unwrap();
        assert_eq!(restore_backup(&dst, &data).unwrap(), 3);
        assert_eq!(fs::read_to_string(dst.join("profiles/a.yaml")).unwrap(), "rules: []");

        // 构造带路径穿越的压缩包
        let mut buf = std::io::Cursor::new(Vec::new());
        {
            let mut z = zip::ZipWriter::new(&mut buf);
            let o = zip::write::SimpleFileOptions::default();
            z.start_file("settings.json", o).unwrap();
            z.write_all(b"{}").unwrap();
            z.start_file("profiles/../../evil.txt", o).unwrap();
            z.write_all(b"x").unwrap();
            z.finish().unwrap();
        }
        assert_eq!(restore_backup(&dst, &buf.into_inner()).unwrap(), 1);
        assert!(!dst.parent().unwrap().join("evil.txt").exists());
        assert!(restore_backup(&dst, b"not a zip").is_err());
        let _ = fs::remove_dir_all(&src);
        let _ = fs::remove_dir_all(&dst);
    }

    #[test]
    fn propfind_and_env() {
        let xml = r#"<d:multistatus><d:response><d:href>/dav/auraclash/</d:href></d:response><d:response><d:href>/dav/auraclash/auraclash-1-mac.zip</d:href></d:response><d:response><d:href>/dav/auraclash/auraclash-2-mac.zip</d:href></d:response></d:multistatus>"#;
        assert_eq!(parse_propfind(xml), vec!["auraclash-2-mac.zip", "auraclash-1-mac.zip"]);
        let s = Settings::default();
        assert!(env_command(&s, "bash").contains("http_proxy=http://127.0.0.1:7899"));
        assert!(env_command(&s, "powershell").starts_with("$env:HTTP_PROXY"));
        assert!(render_pac(&s).contains("PROXY 127.0.0.1:7899"));
        assert!(!interfaces().is_empty());
    }
}
