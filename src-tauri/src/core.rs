//! AuraCore 进程管理：生成运行配置、启动/停止/热重载、权限授予。

use crate::config;
use crate::state::{AppState, CoreStatus};
use std::fs::{self, File};
use std::io::{Read, Seek, SeekFrom};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

pub fn core_binary() -> PathBuf {
    let exe = std::env::current_exe().unwrap_or_default();
    let dir = exe.parent().map(|p| p.to_path_buf()).unwrap_or_default();
    let name = if cfg!(windows) { "aura-core.exe" } else { "aura-core" };
    dir.join(name)
}

pub fn controller_url(state: &AppState) -> String {
    format!("http://127.0.0.1:{}", state.settings().controller_port)
}

fn http() -> reqwest::Client {
    reqwest::Client::builder().no_proxy().timeout(Duration::from_secs(15)).build().expect("HTTP 客户端")
}

/// 构建运行配置；override_ext 用于在保存前预演某个扩展文件的新内容。
pub fn build(state: &AppState, override_ext: Option<(&str, &str, &str)>) -> Result<config::BuildOutput, String> {
    let settings = state.settings();
    let active = settings.active_profile.clone();
    let profile = active.as_ref().and_then(|id| {
        let text = fs::read_to_string(state.dirs.profile_file(id)).ok()?;
        let name = state.profiles.lock().unwrap().items.iter().find(|p| &p.id == id).map(|p| p.name.clone()).unwrap_or_default();
        Some((text, name))
    });
    let read = |scope: &str, kind: &str| -> String {
        match override_ext {
            Some((s, k, content)) if s == scope && k == kind => content.to_string(),
            _ => state.read_extend(scope, kind),
        }
    };
    let pid = active.unwrap_or_default();
    let (gm, gs) = (read("global", "merge"), read("global", "script"));
    let (pm, ps) = if pid.is_empty() { (String::new(), String::new()) } else { (read(&pid, "merge"), read(&pid, "script")) };
    let ext = config::Extends { global_merge: &gm, global_script: &gs, profile_merge: &pm, profile_script: &ps };
    config::build_runtime_ext(profile.as_ref().map(|(t, n)| (t.as_str(), n.as_str())), ext, &settings)
}

/// 构建并写入运行配置，返回配置路径。
pub fn write_runtime(state: &AppState) -> Result<PathBuf, String> {
    let out = build(state, None)?;
    let text = serde_yaml::to_string(&serde_yaml::Value::Mapping(out.config)).map_err(|e| e.to_string())?;
    let path = state.dirs.runtime_config();
    fs::write(&path, format!("# 由 AuraClash 自动生成，请勿手动修改\n{text}")).map_err(|e| format!("写入运行配置失败: {e}"))?;
    *state.rule_sources.lock().unwrap() = out.rule_sources;
    *state.notices.lock().unwrap() = out.notices;
    Ok(path)
}

fn set_status(state: &AppState, f: impl FnOnce(&mut CoreStatus)) -> CoreStatus {
    let mut s = state.status.lock().unwrap();
    f(&mut s);
    s.clone()
}

pub fn is_alive(state: &AppState) -> bool {
    let mut guard = state.core.lock().unwrap();
    match guard.as_mut() {
        Some(child) => matches!(child.try_wait(), Ok(None)),
        None => false,
    }
}

/// 读取内核日志末尾若干字节
pub fn log_tail(state: &AppState, max_bytes: u64) -> String {
    let Ok(mut f) = File::open(state.dirs.core_log()) else { return String::new() };
    let len = f.metadata().map(|m| m.len()).unwrap_or(0);
    let _ = f.seek(SeekFrom::Start(len.saturating_sub(max_bytes)));
    let mut buf = Vec::new();
    let _ = f.read_to_end(&mut buf);
    String::from_utf8_lossy(&buf).to_string()
}

/// 从日志中提取最后一条致命错误，便于向用户展示
fn last_error_line(log: &str) -> Option<String> {
    log.lines()
        .rev()
        .find(|l| l.contains("level=fatal") || l.contains("level=error") || l.contains("失败"))
        .map(|l| match l.find("msg=") {
            Some(i) => l[i + 4..].trim_matches('"').to_string(),
            None => l.to_string(),
        })
}

fn pid_file(state: &AppState) -> PathBuf {
    state.dirs.core_home.join("aura-core.pid")
}

/// 清理上次异常退出遗留的内核进程（仅当该 PID 确实是 aura-core 时）
fn kill_stale(state: &AppState) {
    let Ok(pid) = fs::read_to_string(pid_file(state)) else { return };
    let pid = pid.trim();
    if pid.is_empty() || !pid.chars().all(|c| c.is_ascii_digit()) {
        return;
    }
    #[cfg(unix)]
    {
        let name = Command::new("ps").args(["-p", pid, "-o", "comm="]).output().map(|o| String::from_utf8_lossy(&o.stdout).to_string()).unwrap_or_default();
        if name.contains("aura-core") {
            let _ = Command::new("kill").arg(pid).status();
            std::thread::sleep(Duration::from_millis(300));
        }
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let out = Command::new("tasklist").args(["/FI", &format!("PID eq {pid}"), "/NH"]).creation_flags(0x0800_0000).output();
        if out.map(|o| String::from_utf8_lossy(&o.stdout).contains("aura-core")).unwrap_or(false) {
            let _ = Command::new("taskkill").args(["/PID", pid, "/F"]).creation_flags(0x0800_0000).status();
        }
    }
    let _ = fs::remove_file(pid_file(state));
}

pub fn stop(state: &AppState) {
    if let Some(mut child) = state.core.lock().unwrap().take() {
        let _ = child.kill();
        let _ = child.wait();
    }
    set_status(state, |s| {
        s.running = false;
        s.starting = false;
    });
}

pub async fn start(state: &AppState) -> Result<CoreStatus, String> {
    stop(state);
    set_status(state, |s| {
        s.starting = true;
        s.error = None;
    });
    let result = spawn_and_wait(state).await;
    Ok(match result {
        Ok(version) => {
            crate::panel::sync_usage_tag(state).await;
            set_status(state, |s| {
                s.running = true;
                s.starting = false;
                s.version = Some(version);
            })
        }
        Err(e) => {
            stop(state);
            set_status(state, |s| s.error = Some(e.clone()));
            return Err(e);
        }
    })
}

async fn spawn_and_wait(state: &AppState) -> Result<String, String> {
    kill_stale(state);
    // 端口被占用时自动避让并保存
    let mut adjusted = state.settings();
    let changes = crate::system::resolve_port_conflicts(&mut adjusted);
    if !changes.is_empty() {
        state.save_settings(adjusted)?;
    }
    let cfg_path = write_runtime(state)?;
    if !changes.is_empty() {
        let mut n = state.notices.lock().unwrap();
        for c in changes {
            n.push(crate::extend::Notice { scope: "端口".into(), level: "warn".into(), message: c });
        }
    }
    let s = state.settings();
    let bin = core_binary();
    if !bin.exists() {
        return Err(format!("找不到内核程序：{}", bin.display()));
    }
    let log = File::create(state.dirs.core_log()).map_err(|e| format!("无法创建日志文件: {e}"))?;
    let mut cmd = Command::new(&bin);
    cmd.arg("-d")
        .arg(&state.dirs.core_home)
        .arg("-f")
        .arg(&cfg_path)
        .arg("-ext-ctl")
        .arg(format!("127.0.0.1:{}", s.controller_port))
        .arg("-aura-ctl")
        .arg(format!("127.0.0.1:{}", s.aura_port))
        .arg("-secret")
        .arg(&s.secret)
        .arg("-watch-parent")
        .stdin(Stdio::null())
        .stdout(log.try_clone().map_err(|e| e.to_string())?)
        .stderr(log);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    let child = cmd.spawn().map_err(|e| format!("启动内核失败: {e}"))?;
    let _ = fs::write(pid_file(state), child.id().to_string());
    *state.core.lock().unwrap() = Some(child);

    // 首次启动可能需要下载 GEO 数据，最长等待 90 秒
    let deadline = Instant::now() + Duration::from_secs(90);
    let client = http();
    let url = format!("{}/version", controller_url(state));
    loop {
        if !is_alive(state) {
            let tail = log_tail(state, 8192);
            return Err(last_error_line(&tail).unwrap_or_else(|| "内核意外退出".into()));
        }
        if let Ok(resp) = client.get(&url).bearer_auth(&s.secret).timeout(Duration::from_millis(800)).send().await {
            if resp.status().is_success() {
                let v: serde_json::Value = resp.json().await.unwrap_or_default();
                return Ok(v.get("version").and_then(|v| v.as_str()).unwrap_or("unknown").to_string());
            }
        }
        if Instant::now() > deadline {
            return Err("等待内核就绪超时".into());
        }
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
}

/// 热重载：内核运行中则通过 PUT /configs 应用，否则直接启动。
pub async fn reload(state: &AppState) -> Result<CoreStatus, String> {
    if !is_alive(state) {
        return start(state).await;
    }
    let path = write_runtime(state)?;
    let s = state.settings();
    let resp = http()
        .put(format!("{}/configs?force=true", controller_url(state)))
        .bearer_auth(&s.secret)
        .json(&serde_json::json!({ "path": path.to_string_lossy() }))
        .timeout(Duration::from_secs(90))
        .send()
        .await
        .map_err(|e| format!("重载配置失败: {e}"))?;
    if !resp.status().is_success() {
        let v: serde_json::Value = resp.json().await.unwrap_or_default();
        let msg = v.get("message").and_then(|m| m.as_str()).unwrap_or("未知错误").to_string();
        set_status(state, |st| st.error = Some(msg.clone()));
        return Err(format!("配置被内核拒绝：{msg}"));
    }
    crate::panel::sync_usage_tag(state).await;
    Ok(set_status(state, |st| st.error = None))
}

/// 通过控制器修改运行参数（如代理模式），不重写配置文件。
pub async fn patch_configs(state: &AppState, body: serde_json::Value) -> Result<(), String> {
    if !is_alive(state) {
        return Ok(());
    }
    let s = state.settings();
    let resp = http()
        .patch(format!("{}/configs", controller_url(state)))
        .bearer_auth(&s.secret)
        .json(&body)
        .send()
        .await
        .map_err(|e| e.to_string())?;
    if resp.status().is_success() {
        Ok(())
    } else {
        Err(format!("内核返回 HTTP {}", resp.status().as_u16()))
    }
}

/// TUN 需要的提权状态
pub fn tun_permission() -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if unsafe_is_root() {
            return true;
        }
        match fs::metadata(core_binary()) {
            Ok(m) => m.uid() == 0 && (m.mode() & 0o4000) != 0,
            Err(_) => false,
        }
    }
    #[cfg(windows)]
    {
        is_elevated_windows()
    }
}

#[cfg(unix)]
fn unsafe_is_root() -> bool {
    Command::new("id").arg("-u").output().map(|o| String::from_utf8_lossy(&o.stdout).trim() == "0").unwrap_or(false)
}

#[cfg(windows)]
fn is_elevated_windows() -> bool {
    // `net session` 只有管理员才能执行成功
    use std::os::windows::process::CommandExt;
    Command::new("net").arg("session").creation_flags(0x0800_0000).output().map(|o| o.status.success()).unwrap_or(false)
}

/// 为内核授予 TUN 所需权限（macOS/Linux：设置 setuid root）。
pub fn grant_tun_permission() -> Result<(), String> {
    let bin = core_binary();
    let path = bin.to_string_lossy().replace('\'', "'\\''");
    #[cfg(target_os = "macos")]
    {
        let script = format!(
            "do shell script \"chown root:admin '{path}' && chmod u+s '{path}'\" with administrator privileges with prompt \"AuraClash 需要为内核授予虚拟网卡（TUN）权限\""
        );
        let out = Command::new("osascript").arg("-e").arg(script).output().map_err(|e| e.to_string())?;
        if !out.status.success() {
            return Err(format!("授权失败：{}", String::from_utf8_lossy(&out.stderr).trim()));
        }
        Ok(())
    }
    #[cfg(target_os = "linux")]
    {
        let out = Command::new("pkexec")
            .arg("sh")
            .arg("-c")
            .arg(format!("chown root:root '{path}' && chmod u+s '{path}'"))
            .output()
            .map_err(|e| e.to_string())?;
        if !out.status.success() {
            return Err(format!("授权失败：{}", String::from_utf8_lossy(&out.stderr).trim()));
        }
        Ok(())
    }
    #[cfg(windows)]
    {
        let _ = path;
        Err("Windows 上请以管理员身份运行 AuraClash 以使用 TUN".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_error() {
        let log = "time=1 level=info msg=\"ok\"\ntime=2 level=fatal msg=\"Parse config error: rules[3] error\"\n";
        assert_eq!(last_error_line(log).as_deref(), Some("Parse config error: rules[3] error"));
    }
}
