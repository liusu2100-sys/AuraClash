//! 安卓：经 Kotlin 插件控制 VPN 服务。Kotlin 在 gen/android/app/src/main/java/io/github/auraclash/vpn。
//! 放到 src-tauri/src/vpn.rs，在 lib.rs 里 `#[cfg(target_os = "android")] mod vpn;`，并加 `.plugin(vpn::plugin())`。

use serde::{de::DeserializeOwned, Deserialize, Serialize};
use std::sync::OnceLock;
use tauri::ipc::{Channel, InvokeResponseBody};
use tauri::plugin::{Builder, PluginHandle, TauriPlugin};
use tauri::Wry;

static HANDLE: OnceLock<PluginHandle<Wry>> = OnceLock::new();

/// 服务的状态。state：stopped、starting、running、stopping、error
#[derive(Debug, Clone, Default, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct VpnState {
    pub state: String,
    pub error: String,
    /// 连上的时间（毫秒）。界面进程重启后靠它恢复计时
    pub started_at: i64,
}

/// 和 Kotlin 的 LaunchSpec 对应
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LaunchSpec {
    pub home: String,
    pub config: String,
    pub controller_port: u16,
    pub aura_port: u16,
    pub secret: String,
    pub mtu: u32,
    pub ipv6: bool,
    pub apps_mode: String,
    pub apps: Vec<String>,
    pub title: String,
}

pub fn plugin() -> TauriPlugin<Wry> {
    Builder::new("aura-vpn")
        .setup(|_app, api| {
            let handle = api.register_android_plugin("io.github.auraclash.vpn", "VpnPlugin")?;
            let _ = HANDLE.set(handle);
            Ok(())
        })
        .build()
}

/// Kotlin 的命令在安卓主线程上执行。只能用异步的：同步版在主线程上等，会把自己锁死
async fn call<T: DeserializeOwned>(command: &str, payload: impl Serialize) -> Result<T, String> {
    let handle = HANDLE.get().ok_or("VPN 插件还没有准备好")?;
    handle.run_mobile_plugin_async(command, payload).await.map_err(|e| e.to_string())
}

/// 请求系统授权。用户拒绝时返回 false
pub async fn prepare() -> Result<bool, String> {
    #[derive(Deserialize)]
    struct Granted {
        granted: bool,
    }
    Ok(call::<Granted>("prepare", ()).await?.granted)
}

pub async fn start(spec: &LaunchSpec) -> Result<(), String> {
    #[derive(Serialize)]
    struct Args {
        spec: String,
    }
    let spec = serde_json::to_string(spec).map_err(|e| e.to_string())?;
    call::<serde_json::Value>("start", Args { spec }).await.map(drop)
}

pub async fn stop() -> Result<(), String> {
    call::<serde_json::Value>("stop", ()).await.map(drop)
}

pub async fn status() -> Result<VpnState, String> {
    call("status", ()).await
}

/// 状态每次变化都回调。应用启动时调用一次
pub async fn watch(on_change: impl Fn(VpnState) + Send + Sync + 'static) -> Result<(), String> {
    #[derive(Serialize)]
    struct Args {
        channel: Channel<VpnState>,
    }
    let channel = Channel::new(move |body| {
        if let InvokeResponseBody::Json(json) = body {
            if let Ok(state) = serde_json::from_str(&json) {
                on_change(state);
            }
        }
        Ok(())
    });
    call::<serde_json::Value>("watch", Args { channel }).await.map(drop)
}
