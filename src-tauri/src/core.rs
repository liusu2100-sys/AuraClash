//! AuraCore 进程管理：生成运行配置、启动/停止/热重载、权限授予。

use crate::config;
use crate::state::{AppState, CoreStatus};
use std::fs::{self, File};
use std::io::{Read, Seek, SeekFrom};
use std::path::PathBuf;
use std::process::Command;
#[cfg(desktop)]
use std::process::Stdio;
use std::time::Duration;
#[cfg(desktop)]
use std::time::Instant;

/// Tauri `externalBin` 要求文件名带目标三元组，例如 `aura-core-x86_64-pc-windows-msvc.exe`。
pub fn core_binary_name() -> String {
    let triple = env!("TAURI_ENV_TARGET_TRIPLE");
    if cfg!(windows) {
        format!("aura-core-{triple}.exe")
    } else {
        format!("aura-core-{triple}")
    }
}

/// 查找 AuraCore。优先可执行文件旁边（Tauri 开发/安装目录），其次 `src-tauri/binaries`。
pub fn core_binary() -> PathBuf {
    let name = core_binary_name();
    let plain = if cfg!(windows) { "aura-core.exe" } else { "aura-core" };
    let mut candidates = Vec::new();
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            // 安装包里的内核不带三元组，必须排在最前。否则开发机上打的包会去用源码目录的内核，
            // macOS 的 setuid 授权也会落到那个文件上
            candidates.push(dir.join(plain));
            candidates.push(dir.join(&name));
            // `cargo test` 的可执行文件在 target/debug/deps 下，sidecar 在上一层
            if let Some(parent) = dir.parent() {
                candidates.push(parent.join(plain));
                candidates.push(parent.join(&name));
            }
        }
    }
    candidates.push(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("binaries").join(&name));
    candidates.into_iter().find(|p| p.exists()).unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("binaries").join(name))
}

pub fn controller_url(state: &AppState) -> String {
    format!("http://127.0.0.1:{}", state.settings().controller_port)
}

fn http() -> reqwest::Client {
    reqwest::Client::builder().no_proxy().timeout(Duration::from_secs(15)).build().expect("HTTP 客户端")
}

/// 构建运行配置；override_ext 用于在保存前预演某个扩展文件的新内容。
pub fn build(state: &AppState, override_ext: Option<(&str, &str, &str)>) -> Result<config::BuildOutput, String> {
    let mut out = build_unprotected(state, override_ext)?;
    crate::protection::overlay(&mut out, &state.protection.record(), &state.settings().active_profile, &crate::protection::network_identity(), crate::profiles::now())?;
    Ok(out)
}

pub fn build_unprotected(state: &AppState, override_ext: Option<(&str, &str, &str)>) -> Result<config::BuildOutput, String> {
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
    state.protection.runtime_verified.store(false, std::sync::atomic::Ordering::SeqCst);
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
#[cfg(any(desktop, test))]
fn last_error_line(log: &str) -> Option<String> {
    log.lines()
        .rev()
        .find(|l| l.contains("level=fatal") || l.contains("level=error") || l.contains("失败"))
        .map(|l| match l.find("msg=") {
            Some(i) => l[i + 4..].trim_matches('"').to_string(),
            None => l.to_string(),
        })
}

#[cfg(desktop)]
fn pid_file(state: &AppState) -> PathBuf {
    state.dirs.core_home.join("aura-core.pid")
}

/// 清理上次异常退出遗留的内核进程（仅当该 PID 确实是 aura-core 时）
#[cfg(desktop)]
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

/// 请内核收尾后自行退出。stop 可能在退出事件里调用，那里没有异步运行时，所以用同步连接
fn request_shutdown(port: u16, secret: &str) -> bool {
    use std::io::Write;
    let addr = std::net::SocketAddr::from(([127, 0, 0, 1], port));
    let Ok(mut sock) = std::net::TcpStream::connect_timeout(&addr, Duration::from_millis(300)) else { return false };
    let _ = sock.set_read_timeout(Some(Duration::from_millis(500)));
    let _ = sock.set_write_timeout(Some(Duration::from_millis(500)));
    let req = format!("POST /aura/shutdown HTTP/1.1\r\nHost: 127.0.0.1\r\nAuthorization: Bearer {secret}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
    if sock.write_all(req.as_bytes()).is_err() {
        return false;
    }
    let mut head = [0u8; 16];
    sock.read(&mut head).map(|n| head[..n].starts_with(b"HTTP/1.1 204")).unwrap_or(false)
}

/// 先让内核自行退出（保存数据、清理 TUN 路由），超时才强杀
pub fn stop(state: &AppState) {
    // 先改状态：崩溃监视看到「运行中但进程没了」才会介入
    set_status(state, |s| {
        s.running = false;
        s.starting = false;
    });
    let child = state.core.lock().unwrap().take();
    let ctl = state.core_ctl.lock().unwrap().take();
    if let Some(mut child) = child {
        if ctl.is_some_and(|(port, secret)| request_shutdown(port, &secret)) {
            let deadline = std::time::Instant::now() + Duration::from_secs(3);
            while std::time::Instant::now() < deadline && matches!(child.try_wait(), Ok(None)) {
                std::thread::sleep(Duration::from_millis(30));
            }
        }
        let _ = child.kill();
        let _ = child.wait();
    }
}

/// 用户手动停止内核，之后改设置不会把它拉起来
pub fn stop_by_user(state: &AppState) {
    state.user_stopped.store(true, std::sync::atomic::Ordering::SeqCst);
    stop(state);
}

pub fn user_stopped(state: &AppState) -> bool {
    state.user_stopped.load(std::sync::atomic::Ordering::SeqCst)
}

/// 内核拒绝新配置后调用：内核还在跑旧配置，把运行配置文件和状态也恢复回去
pub fn restore_runtime(state: &AppState) {
    let _ = write_runtime(state);
    if is_alive(state) {
        set_status(state, |st| st.error = None);
    }
}

/// 内核退出的原因，取日志里最后一条错误
#[cfg(desktop)]
pub fn exit_reason(state: &AppState) -> String {
    last_error_line(&log_tail(state, 8192)).unwrap_or_else(|| "内核意外退出".into())
}

pub async fn start(state: &AppState) -> Result<CoreStatus, String> {
    // 移动端还没有虚拟网卡。若在这里 fork 内核，WebView 进程里的 fork 会把界面卡死；
    // 二进制不存在时则会让「导入订阅」整段失败。设置仍照常保存。
    #[cfg(not(desktop))]
    {
        return Ok(set_status(state, |s| {
            s.running = false;
            s.starting = false;
            s.error = Some("Android 版尚未接入虚拟网卡，内核先不启动".into());
        }));
    }
    #[cfg(desktop)]
    {
        crate::isolation::assert_normal_allowed(state)?;
        state.user_stopped.store(false, std::sync::atomic::Ordering::SeqCst);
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
}

#[cfg(desktop)]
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
    // 更新程序会让内核文件丢掉 setuid，TUN 此时开不起来，要让用户看得到
    #[cfg(unix)]
    if state.settings().tun_enabled && !tun_permission() {
        state.notices.lock().unwrap().push(crate::extend::Notice {
            scope: "虚拟网卡".into(),
            level: "warn".into(),
            message: "内核没有虚拟网卡权限，TUN 未生效。请到「设置 → 虚拟网卡」点「授权」".into(),
        });
    }
    let s = state.settings();
    let bin = core_binary();
    if !bin.exists() {
        return Err(format!("找不到内核程序：{}", bin.display()));
    }
    #[cfg(windows)]
    if s.tun_enabled && !is_elevated_windows() {
        return Err("虚拟网卡需要管理员权限。请在设置里点「以管理员重启」，或先关闭虚拟网卡。".into());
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
    #[cfg(windows)]
    bind_kill_on_parent_exit(&child);
    let _ = fs::write(pid_file(state), child.id().to_string());
    *state.core.lock().unwrap() = Some(child);
    *state.core_ctl.lock().unwrap() = Some((s.aura_port, s.secret.clone()));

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
                crate::protection::confirm_runtime(state).await?;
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
        // 手动停止了，或者严格隔离开着：只保存，不启动
        if user_stopped(state) || state.isolation.active() {
            return Ok(state.status.lock().unwrap().clone());
        }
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
    crate::protection::confirm_runtime(state).await?;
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
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::Security::{GetTokenInformation, TokenElevation, TOKEN_ELEVATION, TOKEN_QUERY};
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

    unsafe {
        let mut token = std::ptr::null_mut();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) == 0 {
            return false;
        }
        let mut elevation: TOKEN_ELEVATION = std::mem::zeroed();
        let mut len = 0u32;
        let ok = GetTokenInformation(
            token,
            TokenElevation,
            &mut elevation as *mut _ as *mut _,
            std::mem::size_of::<TOKEN_ELEVATION>() as u32,
            &mut len,
        );
        CloseHandle(token);
        ok != 0 && elevation.TokenIsElevated != 0
    }
}

/// 拼出提权重启用的 PowerShell。路径里的单引号按 PowerShell 规则加倍。
#[cfg(windows)]
fn elevated_restart_script(exe: &str, pid: u32) -> String {
    let quoted = format!("'{}'", exe.replace('\'', "''"));
    format!(
        "Wait-Process -Id {pid} -ErrorAction SilentlyContinue; try {{ Start-Process -FilePath {quoted} -Verb RunAs -ErrorAction Stop }} catch {{ Start-Process -FilePath {quoted} }}"
    )
}

/// 等当前进程退出后弹出 UAC，以管理员身份重新打开本程序。
/// 用户如果拒绝授权，会按普通权限再打开一次，避免程序直接消失。
/// 必须先退出再启动：单实例锁还在时，新进程会被直接转回旧进程。
#[cfg(windows)]
pub fn spawn_elevated_restarter() -> Result<(), String> {
    use std::sync::atomic::{AtomicBool, Ordering};
    static STARTED: AtomicBool = AtomicBool::new(false);
    if STARTED.swap(true, Ordering::SeqCst) {
        return Ok(());
    }
    let exe = std::env::current_exe().map_err(|e| format!("找不到程序路径: {e}"))?;
    let script = elevated_restart_script(&exe.to_string_lossy(), std::process::id());
    let mut cmd = Command::new("powershell");
    cmd.args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-WindowStyle", "Hidden", "-Command", &script])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    use std::os::windows::process::CommandExt;
    // DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP | CREATE_NO_WINDOW
    // 界面退出后这个等待进程还要留着，不能跟内核一起被 Job 带走。
    cmd.creation_flags(0x0000_0008 | 0x0000_0200 | 0x0800_0000);
    cmd.spawn().map_err(|e| {
        STARTED.store(false, Ordering::SeqCst);
        format!("无法请求管理员权限: {e}")
    })?;
    Ok(())
}

/// Windows 没有 Unix 那种“父进程退出后子进程被 init 收养”的行为，`-watch-parent` 不可靠。
/// 把内核放进带 `KILL_ON_JOB_CLOSE` 的 Job。界面进程退出（包括被强杀）时句柄关闭，内核随之结束。
#[cfg(windows)]
fn parent_job() -> isize {
    use std::sync::OnceLock;
    use windows_sys::Win32::Foundation::{CloseHandle, GetLastError};
    use windows_sys::Win32::System::JobObjects::{
        CreateJobObjectW, SetInformationJobObject, JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
        JobObjectExtendedLimitInformation,
    };

    // HANDLE 是裸指针，不能放进 static。句柄在进程退出前一直保留，不 Close。
    static JOB: OnceLock<isize> = OnceLock::new();
    *JOB.get_or_init(|| unsafe {
        let job = CreateJobObjectW(std::ptr::null(), std::ptr::null());
        if job.is_null() {
            log::warn!("创建 Job Object 失败: {}", GetLastError());
            return 0;
        }
        let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
        info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        let ok = SetInformationJobObject(
            job,
            JobObjectExtendedLimitInformation,
            &info as *const _ as *const _,
            std::mem::size_of_val(&info) as u32,
        );
        if ok == 0 {
            log::warn!("设置 Job Object 失败: {}", GetLastError());
            CloseHandle(job);
            return 0;
        }
        job as isize
    })
}

#[cfg(windows)]
fn bind_kill_on_parent_exit(child: &std::process::Child) {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Foundation::{GetLastError, HANDLE};
    use windows_sys::Win32::System::JobObjects::AssignProcessToJobObject;

    let job = parent_job();
    if job == 0 {
        return;
    }
    let ok = unsafe { AssignProcessToJobObject(job as HANDLE, child.as_raw_handle()) };
    if ok == 0 {
        log::warn!("无法把内核加入 Job Object: {}", unsafe { GetLastError() });
    }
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
    #[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
    {
        let _ = (bin, path);
        Err("Android 版使用系统虚拟网卡，不在这里授权内核".into())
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

    #[test]
    fn sidecar_name_uses_target_triple() {
        let name = core_binary_name();
        assert!(name.starts_with("aura-core-"));
        assert!(name.contains(env!("TAURI_ENV_TARGET_TRIPLE")));
        if cfg!(windows) {
            assert!(name.ends_with(".exe"));
        } else {
            assert!(!name.ends_with(".exe"));
        }
    }

    #[cfg(windows)]
    #[test]
    fn elevated_restart_script_quotes_path() {
        let script = elevated_restart_script(r"D:\Program Files\Aura's\auraclash.exe", 42);
        assert!(script.contains("Wait-Process -Id 42"));
        assert!(script.contains(r"'D:\Program Files\Aura''s\auraclash.exe'"));
        assert!(script.contains("-Verb RunAs"));
        assert!(script.contains("catch { Start-Process -FilePath"));
    }

    /// 新建子进程必须进入可随界面退出的 Job，否则 Windows 上杀界面会留下内核。
    #[cfg(windows)]
    #[test]
    fn windows_child_is_in_kill_on_close_job() {
        use std::os::windows::io::AsRawHandle;
        use std::os::windows::process::CommandExt;
        use windows_sys::Win32::Foundation::HANDLE;
        use windows_sys::Win32::System::JobObjects::IsProcessInJob;

        let job = parent_job();
        assert_ne!(job, 0, "创建 Job Object 失败");
        let mut child = Command::new("cmd.exe")
            .args(["/c", "ping -n 15 127.0.0.1 > nul"])
            .creation_flags(0x0800_0000)
            .spawn()
            .expect("启动测试进程");
        bind_kill_on_parent_exit(&child);
        let mut in_job = 0i32;
        let ok = unsafe { IsProcessInJob(child.as_raw_handle(), job as HANDLE, &mut in_job) };
        let _ = child.kill();
        let _ = child.wait();
        assert_ne!(ok, 0, "IsProcessInJob 调用失败");
        assert_eq!(in_job, 1, "子进程没有进入 Job Object");
    }
}
