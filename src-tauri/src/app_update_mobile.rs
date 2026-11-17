//! 手机版不能在应用内安装更新，检查时没有结果，界面引导用户去下载页。

use serde::Serialize;
use tauri::AppHandle;

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct AppUpdate {}

#[derive(Default)]
pub struct UpdateState;

#[tauri::command]
pub async fn check_app_update(_app: AppHandle) -> Result<Option<AppUpdate>, String> {
    Ok(None)
}

#[tauri::command]
pub async fn install_app_update(_app: AppHandle) -> Result<(), String> {
    Err("手机版请到下载页下载新版本".into())
}
