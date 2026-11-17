//! 检查和安装客户端更新。
//!
//! 运营版（构建时设置了 AURA_API_BASE）走账号服务的更新接口 /api/v1/client/update.php，和账号共用地址列表：
//! 域名被封时照样能检查、能下载；直连不通而内核在运行时经本地代理再试。没启用账号的通用版沿用
//! tauri.conf.json 里的更新地址。
//!
//! 验签公钥优先用构建时的 AURA_UPDATER_PUBKEY（运营方自己的 Tauri 签名密钥），没有时用 tauri.conf.json 里的。
//! 安装包有签名，镜像被篡改也装不上。

use crate::state::AppState;
use serde::Serialize;
use std::sync::Mutex;
use std::time::Duration;
use tauri::{AppHandle, Emitter, Manager};
use tauri_plugin_updater::{Update, UpdaterExt};

/// 检查更新的超时。下载另外建一个不限时的请求，免得大安装包被掐断
const CHECK_TIMEOUT: Duration = Duration::from_secs(20);

/// 给界面的更新信息
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct AppUpdate {
    pub version: String,
    pub current_version: String,
    pub notes: String,
    pub date: Option<String>,
    /// normal：普通，可以跳过；important：每次启动提醒；forced：低于最低版本且过了强制时间，必须更新
    pub importance: String,
    pub minimum_version: Option<String>,
    /// 强制更新的时间（Unix 秒）。之前只提醒
    pub enforce_at: Option<i64>,
    /// 在线更新失败时去这里手动下载
    pub download_page: Option<String>,
}

/// 上次检查的结果，安装时按它找下载地址
#[derive(Default)]
pub struct UpdateState {
    mirrors: Mutex<u32>,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct Progress {
    downloaded: u64,
    total: Option<u64>,
}

fn pubkey() -> Option<&'static str> {
    option_env!("AURA_UPDATER_PUBKEY").map(str::trim).filter(|k| !k.is_empty())
}

/// 运营版的更新接口地址（每个账号服务地址一个，按顺序试）；通用版返回 None，用配置文件里的。
fn endpoints(app: &AppHandle, mirror: u32) -> Option<Vec<url::Url>> {
    let bases = crate::account::service_bases(app)?;
    Some(
        bases
            .iter()
            .filter_map(|base| {
                url::Url::parse(&format!(
                    "{base}/api/v1/client/update.php?target={{{{target}}}}&arch={{{{arch}}}}&bundle={{{{bundle_type}}}}&current_version={{{{current_version}}}}&mirror={mirror}"
                ))
                .ok()
            })
            .collect(),
    )
}

async fn fetch(app: &AppHandle, mirror: u32, proxy: Option<u16>, timeout: Option<Duration>) -> Result<Option<Update>, String> {
    let mut builder = app.updater_builder();
    if let Some(key) = pubkey() {
        builder = builder.pubkey(key);
    }
    if let Some(list) = endpoints(app, mirror) {
        builder = builder.endpoints(list).map_err(|e| e.to_string())?;
    }
    if let Some(timeout) = timeout {
        builder = builder.timeout(timeout);
    }
    if let Some(port) = proxy {
        builder = builder.proxy(url::Url::parse(&format!("http://127.0.0.1:{port}")).map_err(|e| e.to_string())?);
    }
    builder.build().map_err(|e| e.to_string())?.check().await.map_err(|e| e.to_string())
}

/// 先直连，连不上且内核在运行时经本地代理。返回结果和是否用了代理。
async fn fetch_any(app: &AppHandle, mirror: u32, timeout: Option<Duration>) -> Result<(Option<Update>, Option<u16>), String> {
    match fetch(app, mirror, None, timeout).await {
        Ok(found) => Ok((found, None)),
        Err(direct) => {
            let state = app.state::<AppState>();
            let Some(port) = crate::core::is_alive(&state).then(|| state.settings().mixed_port) else { return Err(direct) };
            fetch(app, mirror, Some(port), timeout).await.map(|found| (found, Some(port))).map_err(|_| direct)
        }
    }
}

fn describe(update: &Update, now: i64) -> AppUpdate {
    let raw = &update.raw_json;
    let minimum_version = raw["minimumVersion"].as_str().map(String::from);
    let enforce_at = raw["enforceAt"].as_i64();
    let importance = if minimum_version.is_some() && enforce_at.is_some_and(|at| now >= at) {
        "forced"
    } else if raw["importance"].as_str() == Some("important") {
        "important"
    } else {
        "normal"
    };
    AppUpdate {
        version: update.version.clone(),
        current_version: update.current_version.clone(),
        notes: update.body.clone().unwrap_or_default().chars().take(4000).collect(),
        date: update.date.map(|d| d.to_string()),
        importance: importance.into(),
        minimum_version,
        enforce_at,
        download_page: raw["downloadPage"].as_str().filter(|u| u.starts_with("https://") || u.starts_with("http://")).map(String::from),
    }
}

fn now() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

#[tauri::command]
pub async fn check_app_update(app: AppHandle) -> Result<Option<AppUpdate>, String> {
    let (found, _) = fetch_any(&app, 0, Some(CHECK_TIMEOUT)).await?;
    let Some(update) = found else { return Ok(None) };
    let mirrors = update.raw_json["mirrors"].as_u64().unwrap_or(1).clamp(1, 6) as u32;
    *app.state::<UpdateState>().mirrors.lock().unwrap() = mirrors;
    Ok(Some(describe(&update, now())))
}

/// 下载并安装，然后重启。一个下载地址失败就换下一个镜像。
#[tauri::command]
pub async fn install_app_update(app: AppHandle) -> Result<(), String> {
    let mirrors = (*app.state::<UpdateState>().mirrors.lock().unwrap()).max(1);
    let mut last = String::from("没有找到更新");
    for mirror in 0..mirrors {
        let update = match fetch_any(&app, mirror, None).await {
            Ok((Some(update), _)) => update,
            Ok((None, _)) => break,
            Err(e) => {
                last = e;
                continue;
            }
        };
        let mut downloaded = 0u64;
        let progress = app.clone();
        let bytes = match update
            .download(
                move |chunk, total| {
                    downloaded += chunk as u64;
                    let _ = progress.emit("app-update-progress", Progress { downloaded, total });
                },
                || {},
            )
            .await
        {
            Ok(bytes) => bytes,
            Err(e) => {
                log::warn!("下载更新失败（第 {} 个地址）: {e}", mirror + 1);
                last = format!("下载失败：{e}");
                continue;
            }
        };
        // 调试构建的演练开关：下载并验签通过就停，不安装（调试版不在 .app 里，真装会替换错目录）。发布版没有这段
        #[cfg(debug_assertions)]
        if std::env::var("AURA_UPDATE_DRY_RUN").as_deref() == Ok("1") {
            return Err(format!("演练：第 {} 个下载地址验签通过（{} 字节），未安装", mirror + 1, bytes.len()));
        }
        // 安装前先恢复系统代理、停内核：Windows 的安装程序会直接结束本进程，来不及走正常退出的清理
        {
            let state = app.state::<AppState>();
            crate::sysproxy::clear_if_owned(&state);
            crate::core::stop(&state);
        }
        if let Err(e) = update.install(bytes) {
            // 没装上：把代理恢复起来，别让用户断网
            let _ = crate::commands::restart_core_inner(&app).await;
            return Err(format!("安装失败：{e}"));
        }
        app.restart();
    }
    Err(last)
}

