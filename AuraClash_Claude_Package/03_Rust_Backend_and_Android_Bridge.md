# 03 — Rust 后端核心引擎与 Android VpnService 桥接规范

## 一、 Rust 后端 (`src-tauri`) 核心模块职责

### 1. `sub_aggregator.rs` —— 内置 AuraSub 订阅聚合与节点清洗引擎
无需外部 Node.js 环境，直接在 Rust 层使用 `reqwest` + `serde_yaml` + `regex` + `base64` 实现：
1. **并发拉取与多格式解析**：
   - 支持同时拉取多个远程机场订阅 URL，读取响应头 `subscription-userinfo: upload=xxx; download=xxx; total=xxx; expire=xxx` 计算剩余流量与到期天数。
   - 自动识别响应体是 Clash YAML 还是 Base64 编码的 URI 列表（`vless://`, `hy2://`, `tuic://`, `trojan://`, `ss://`, `socks5://`），统一解析为内部 `MihomoProxyNode` 结构体。
2. **4 步节点清洗流水线**：
   - **垃圾过滤**：使用正则 `(?i)(官网|剩余流量|到期|重置|群组|套餐|过期|网址|通知)` 剔除提示性伪节点，并记录剔除数量返回给前端展示。
   - **标准化重命名**：识别地区关键词（香港/HK、台湾/TW、日本/JP、新加坡/SG、美国/US、英国/UK 等）与倍率正则 `(\d+(\.\d+)?\s*[xX倍])`，统一重命名为 `[地区码]-[线路类型]-[序号] [来源前缀·倍率]`。
   - **同入口去重**：以 `(server, port, type)` 作为哈希键去重。
   - **链式代理自动注入 (`dialer-proxy`)**：若某订阅源或手动节点池标记了 `is_landing_pool = true`（如海外原生静态家宽 Socks5/SS），自动为该池中的所有节点注入字段 `dialer-proxy: "🚀 极速专线前置组"`，实现零代码链式代理。

```rust
// src-tauri/src/sub_aggregator.rs 核心结构示意
use serde::{Deserialize, Serialize};
use serde_yaml::Value;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PipelineConfig {
    pub filter_keywords: Vec<String>,
    pub standardize_naming: bool,
    pub deduplicate_endpoint: bool,
    pub dialer_proxy_group: String,
}

#[tauri::command]
pub async fn sync_and_merge_subscriptions(
    sources: Vec<SubscriptionSourceInput>,
    pipeline: PipelineConfig,
) -> Result<MergedProfileSummary, String> {
    // 1. 并发拉取所有 enabled 订阅源
    // 2. 过滤垃圾伪节点
    // 3. 标准化重命名并映射 ISO 国旗码
    // 4. 对 is_landing_pool 节点注入 dialer-proxy
    // 5. 合成最终 Mihomo 配置并触发热重载 PUT /configs?force=true
    Ok(MergedProfileSummary {
        total_valid_nodes: 64,
        filtered_trash_nodes: 7,
        landing_chain_nodes: 2,
    })
}
```

---

### 2. `unlock_checker.rs` —— 并发流媒体与 AI 平台解锁探测器
通过 Mihomo 为每个节点或策略组暴露的本地混合端口/API，使用 Rust 异步并发发起探测请求（超时设为 3500ms）：
- **Claude (`claude.ai`)**：检测是否返回 `200/302` 且非 `unavailable in your region` 或 Cloudflare 阻断。
- **OpenAI (`chat.openai.com` / `ios.chat.openai.com`)**：检测区域解锁与 IDC 封禁状态。
- **Netflix (`www.netflix.com/title/81280792`)**：区分「完整解锁非自制剧」、「仅自制剧」、「不解锁」。
- **Disney+ / YouTube Premium / TikTok**：检测区域可用性与返回地区码。
- **ISP 住宅纯净度探测**：查询 `ipapi.is` / Scamalytics 接口获取 ASN 类型（`isp` 住宅家宽 vs `hosting` 机房）与欺诈评分。

---

### 3. `mihomo_manager.rs` —— 桌面端服务与高频遥测流桥接
- 管理 `mihomo` 核心进程启动、配置语法预检 (`mihomo -t -f config.yaml`)、配置热切换。
- 建立后台异步任务连接 Mihomo 的 `/traffic`、`/connections`、`/logs`、`/memory` WebSocket 接口：
  - 在 Rust 端直接对 `/connections` 进行 `process` 进程级流量聚合计算，每 500ms 通过 `app_handle.emit("telemetry-tick", payload)` 向前端推送一次聚合后的精简数据包，避免前端 JSON 解析阻塞主线程。
- 提供 `hot_override_rule` 命令：当用户在前端点击某条连接的「一键改写分流」时，自动将该规则插入到覆写规则队列顶部并执行热更新。

---

## 二、 Android 端 `VpnService` 原生桥接规范 (`gen/android`)

在 Android 平台上，通过 Tauri v2 Mobile Plugin 机制实现 `AuraVpnService.kt`：
1. **启动 TUN 并移交文件描述符**：
   ```kotlin
   val builder = Builder()
       .setSession("AuraClash")
       .setMtu(9000)
       .addAddress("198.18.0.1", 30)
       .addRoute("0.0.0.0", 0)
       .addDnsServer("198.18.0.2")

   // 自动绕过用户在 UI 中勾选的国内直连 App 包名
   disallowedPackages.forEach { pkg ->
       try { builder.addDisallowedApplication(pkg) } catch (_: Exception) {}
   }

   val pfd = builder.establish() ?: return
   val tunFd = pfd.detachFd()
   // 通过 JNI 传递给 Rust / libmihomo.so 启动 TUN 栈
   AuraClashBridge.startMihomoWithTunFd(tunFd, configDir)
   ```
2. **快捷磁贴 (`AuraTileService.kt`)**：
   - 继承 Android `TileService`，在下拉通知栏展示当前开关状态与主策略组节点名称，支持一键启停 VPN。
