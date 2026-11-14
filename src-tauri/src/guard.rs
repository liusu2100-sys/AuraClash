//! Fixed-path, authenticated macOS guard service client.
use serde::{Deserialize, Serialize};
#[cfg(target_os = "macos")]
use std::time::Duration;
use tauri::{AppHandle, Manager, State};
#[cfg(target_os = "macos")]
use tauri::Emitter;
use crate::state::AppState;

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct GuardStatus {
    pub installed: bool,
    pub available: bool,
    pub armed: bool,
    pub blocked: bool,
    pub phase: String,
    pub transaction: Option<String>,
    pub error: Option<String>,
    pub can_install: bool,
}
#[derive(Clone, Serialize, Deserialize)]
pub struct GuardPolicy { pub endpoint: String, pub port: u16, pub tun: String }
#[derive(Deserialize)]
struct Reply {
    #[cfg(target_os = "macos")]
    #[serde(rename = "protocolVersion")]
    version: u8,
    ok: bool, installed: bool, armed: bool, blocked: bool, phase: String, transaction: Option<String>, error: Option<String>,
}

pub struct GuardRuntime { pub status: std::sync::Mutex<GuardStatus> }
impl Default for GuardRuntime {
    fn default() -> Self { Self { status: std::sync::Mutex::new(GuardStatus { phase: "not-installed".into(), ..Default::default() }) } }
}
fn cache(state: &AppState, result: GuardStatus) -> GuardStatus {
    *state.guard.status.lock().unwrap() = result.clone();
    result
}
pub fn cached(state: &AppState) -> GuardStatus { state.guard.status.lock().unwrap().clone() }

#[cfg(target_os = "macos")]
fn bundled_helper() -> Option<std::path::PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let path = exe.parent()?.join("aura-guard");
    if !path.is_file() || !path.to_string_lossy().contains(".app/Contents/MacOS/") { return None; }
    Some(path)
}
#[cfg(target_os = "macos")]
async fn identity(path: &std::path::Path) -> bool {
    let mut command = tokio::process::Command::new(path);
    command.arg("--identity").kill_on_drop(true);
    let Ok(Ok(result)) = tokio::time::timeout(Duration::from_secs(3), command.output()).await else { return false; };
    let value = String::from_utf8_lossy(&result.stdout);
    result.status.success() && value.trim().len() == 10 && value.trim().bytes().all(|b| b.is_ascii_uppercase() || b.is_ascii_digit())
}
#[cfg(target_os = "macos")]
async fn exchange(action: &str, transaction: Option<&str>, policy: Option<&GuardPolicy>, reset: bool) -> Result<Reply, String> {
    use std::os::unix::{fs::{FileTypeExt, MetadataExt}, io::AsRawFd};
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, AsyncReadExt};
    const SOCKET: &str = "/var/run/io.github.auraclash.guard.sock";
    let meta = std::fs::symlink_metadata(SOCKET).map_err(|_| "GUARD_NOT_INSTALLED")?;
    if meta.uid() != 0 || !meta.file_type().is_socket() { return Err("GUARD_SOCKET_UNSAFE".into()); }
    let stream = tokio::time::timeout(Duration::from_secs(2), tokio::net::UnixStream::connect(SOCKET)).await
        .map_err(|_| "GUARD_UNAVAILABLE")?.map_err(|_| "GUARD_UNAVAILABLE")?;
    extern "C" { fn getpeereid(fd: std::ffi::c_int, uid: *mut u32, gid: *mut u32) -> std::ffi::c_int; }
    let (mut uid, mut gid) = (u32::MAX, u32::MAX);
    if unsafe { getpeereid(stream.as_raw_fd(), &mut uid, &mut gid) } != 0 || uid != 0 { return Err("GUARD_IDENTITY_UNVERIFIED".into()); }
    let request = serde_json::json!({ "version":1, "action":action, "transaction":transaction, "policy":policy, "resetConnections":reset });
    let (reader, mut writer) = stream.into_split();
    let mut bytes = serde_json::to_vec(&request).map_err(|_| "GUARD_REQUEST_INVALID")?; bytes.push(b'\n');
    writer.write_all(&bytes).await.map_err(|_| "GUARD_UNAVAILABLE")?;
    let mut line = String::new();
    let mut reader = tokio::io::BufReader::new(reader.take(65537));
    tokio::time::timeout(Duration::from_secs(if action == "arm" || action == "release" { 40 } else { 5 }), reader.read_line(&mut line)).await
        .map_err(|_| "GUARD_TIMEOUT")?.map_err(|_| "GUARD_RESPONSE_INVALID")?;
    if line.len() > 65536 || !line.ends_with('\n') { return Err("GUARD_RESPONSE_INVALID".into()); }
    let reply: Reply = serde_json::from_str(&line).map_err(|_| "GUARD_RESPONSE_INVALID")?;
    if reply.version != 1 { return Err("GUARD_PROTOCOL_UNSUPPORTED".into()); }
    Ok(reply)
}
#[cfg(not(target_os = "macos"))]
async fn exchange(_: &str, _: Option<&str>, _: Option<&GuardPolicy>, _: bool) -> Result<Reply, String> {
    Err("GUARD_PLATFORM_UNSUPPORTED".into())
}
pub async fn inspect(state: &AppState) -> GuardStatus {
    let can_install = {
        #[cfg(target_os = "macos")] { if let Some(path) = bundled_helper() { identity(&path).await } else { false } }
        #[cfg(not(target_os = "macos"))] { false }
    };
    match exchange("inspect", None, None, false).await {
        Ok(r) => cache(state, GuardStatus { installed: r.installed, available: r.installed && (r.ok || r.transaction.is_some()), armed:r.armed,
            blocked:r.blocked, phase:r.phase, transaction:r.transaction, error:r.error, can_install }),
        Err(e) => cache(state, GuardStatus { phase:"unavailable".into(), error:Some(e), can_install, ..Default::default() }),
    }
}
pub async fn action(state: &AppState, action: &str, tx: Option<&str>, policy: Option<&GuardPolicy>, reset: bool) -> Result<GuardStatus, String> {
    let r = exchange(action, tx, policy, reset).await?;
    let error = r.error.clone();
    let result = cache(state, GuardStatus { installed:r.installed, available:r.installed, armed:r.armed, blocked:r.blocked, phase:r.phase,
        transaction:r.transaction, error:r.error, can_install:cached(state).can_install });
    if !r.ok { return Err(error.unwrap_or("GUARD_REJECTED".into())); }
    Ok(result)
}
#[tauri::command]
pub async fn guard_service_status(state: State<'_, AppState>) -> Result<GuardStatus, String> { Ok(inspect(&state).await) }

#[cfg(target_os = "macos")]
async fn approved_helper_action(action: &str, installed: bool) -> Result<(), String> {
    let path = if installed { std::path::PathBuf::from("/Library/PrivilegedHelperTools/io.github.auraclash.guard") }
        else { bundled_helper().ok_or("SIGNED_BUNDLE_REQUIRED: 请使用包含系统助手的正式签名安装包")? };
    if !identity(&path).await { return Err("DEVELOPER_ID_REQUIRED: 系统助手必须使用有效的 Developer ID 签名".into()); }
    let script = "on run argv\nset helper to item 1 of argv\nset operation to item 2 of argv\ndo shell script (quoted form of helper) & \" \" & (quoted form of operation) with administrator privileges with prompt \"AuraClash 需要安装、恢复或移除系统防直连助手\"\nend run";
    let mut command = tokio::process::Command::new("/usr/bin/osascript");
    command.args(["-e", script]).arg(path).arg(action).kill_on_drop(true);
    let output = tokio::time::timeout(Duration::from_secs(120), command.output()).await.map_err(|_| "GUARD_AUTH_TIMEOUT")?
        .map_err(|_| "GUARD_INSTALL_FAILED")?;
    if !output.status.success() {
        if String::from_utf8_lossy(&output.stderr).contains("PARTIAL_RECOVERY_PF_REFERENCE_UNKNOWN") {
            return Err("GUARD_PARTIAL_RECOVERY: 自有阻断已移除，但原 PF 引用信息缺失，未关闭全局 PF，请由管理员核对".into());
        }
        return Err("GUARD_AUTH_CANCELLED_OR_FAILED: 操作取消或失败，保护状态未假定成功".into());
    }
    Ok(())
}
#[tauri::command]
pub async fn install_guard_service(app: AppHandle) -> Result<GuardStatus, String> {
    #[cfg(not(target_os = "macos"))] { let _ = app; return Err("GUARD_PLATFORM_UNSUPPORTED".into()); }
    #[cfg(target_os = "macos")] {
        approved_helper_action("--install", false).await?;
        let state = app.state::<AppState>();
        for _ in 0..20 {
            let status = inspect(&state).await;
            if status.installed { let _ = app.emit("guard-changed", &status); return Ok(status); }
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
        Err("GUARD_START_TIMEOUT: 服务未确认启动，请刷新检查".into())
    }
}
#[tauri::command]
pub async fn recover_guard_service(app: AppHandle) -> Result<GuardStatus, String> {
    #[cfg(not(target_os = "macos"))] { let _ = app; return Err("GUARD_PLATFORM_UNSUPPORTED".into()); }
    #[cfg(target_os = "macos")] {
        let state = app.state::<AppState>();
        let _operation = state.protection.gate.lock().await;
        approved_helper_action("--recover", true).await?;
        for _ in 0..20 {
            let status = inspect(&state).await;
            if status.available && !status.armed && !status.blocked && status.transaction.is_none() {
                crate::protection::disable_inner(app.clone()).await.map_err(|error|
                    format!("PARTIAL_RESTORE: 系统阻断已解除，运行配置恢复未完成，请重试：{error}"))?;
                let _ = app.emit("guard-changed", &status);
                return Ok(status);
            }
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
        Err("GUARD_RECOVERY_UNCONFIRMED: 助手尚未确认恢复，请刷新重试".into())
    }
}
#[tauri::command]
pub async fn uninstall_guard_service(app: AppHandle) -> Result<GuardStatus, String> {
    let state = app.state::<AppState>();
    if cached(&state).armed || crate::protection::strict_enabled(&state) { return Err("RELEASE_BEFORE_UNINSTALL".into()); }
    #[cfg(not(target_os = "macos"))] { return Err("GUARD_PLATFORM_UNSUPPORTED".into()); }
    #[cfg(target_os = "macos")] {
        approved_helper_action("--uninstall", true).await?;
        Ok(inspect(&state).await)
    }
}
