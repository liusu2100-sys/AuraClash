# Windows / Android 开发交接

核对日期：2026-11-15。目标仓库：`liusu2100-sys/AuraClash`；交接分支：`dev`。

## 结论

不需要推倒重写，也不建议为 Windows、Android 再维护两套完全独立的业务代码。保留 Tauri 2 + React + Rust + Go/Mihomo 架构，共享界面、账号、订阅、规则及内核协议实现；分别补齐平台的网络接管、后台服务、安全存储和恢复适配。

“已有目标平台工程”“能够编译”“真正连接节点”“异常后不泄漏”“达到发布标准”是不同的验收层次。当前不能把 macOS 隔离测试结果当作 Windows 或 Android 的实机结果。

| 模块 | Windows | Android |
| --- | --- | --- |
| React 页面、类型、状态、主题 | 大部分复用 | 复用并调整触屏、返回键、键盘和窄屏交互 |
| Netboard 账号、设备授权、订阅接口 | 继续复用 | 继续复用，验证平台及安装标识 |
| Rust 配置编译、订阅解析、节点准入 | 大部分复用 | 复用与移动端依赖审计并行 |
| Go/Mihomo 协议与规则引擎 | 构建 Windows sidecar | 封装 Android 原生库，新增 TUN/套接字桥接 |
| 系统代理与 TUN | 补齐 Windows 权限、驱动和服务实现 | 使用 Android VpnService，不照搬桌面系统代理 |
| 后台保活和生命周期 | Windows 服务、进程与托盘 | 前台 VPN 服务、通知、休眠及网络切换 |
| 凭据与文件 | 复用现有 Windows 凭据存储，验证 ACL | 增加 Keystore 支持，不能把文件回退当成安全存储完成 |
| 严格防直连 | 新增 Windows 防护及恢复后端 | 结合系统始终开启 VPN 与阻止无 VPN 连接 |

不要估计一个笼统的代码复用百分比；平台相关工作的复杂度主要在系统权限与异常恢复，而不是页面数量。

## 当前代码状态

### 公共能力

当前工作树包含 Netboard 账号与设备对接、订阅卡片优化、基础统计默认策略、独立连接按钮和计时、紧凑系统代理/TUN 选择、连接恢复记录、Claude 专用线路与 macOS 严格模式源码。Copilot 修复明确排除，本轮未开发。

主要入口：

- `src/lib/backend.ts`、`src/lib/tauri.ts`、`src/lib/mock.ts`：真实/模拟后端契约。
- `src-tauri/src/account.rs`、`panel.rs`、`profiles.rs`：账号、设备资源和订阅。
- `src-tauri/src/connection.rs`、`proxy_lease.rs`：连接状态机、计时、系统代理归属与恢复。
- `src-tauri/src/protection.rs`、`protection/strict.rs`：节点准入、运行配置及保护事务。
- `core/aura/connection.go`、`protection.go`：路径核验和出口核验。

服务端 Netboard 是独立仓库，本次提交不包含其源代码、数据库、`.env` 或线上业务数据。账号联调需要可用的兼容服务端，不能只凭客户端页面出现即认定端到端对接成功。

### Windows

已存在 Windows sidecar 构建目标、内核父进程与 Job Object 管理、管理员权限判断、桌面依赖和 GitHub Actions 的 Windows 任务。

尚未完成本轮真实 Windows 验收。重点开发与验证：普通用户系统代理、TUN 权限和组件分发、普通权限 GUI + 受限特权服务、服务 IPC 身份验证、Windows 防直连、安装升级卸载，以及异常后的路由/DNS/代理恢复。当前 macOS PF 助手不可直接移植，非 macOS 的系统防直连接口会明确返回不支持。

### Android

`src-tauri/gen/android/` 已有工程，但 `MainActivity.kt` 只是 Tauri 外壳；当前 Manifest 没有 VPN 服务，`tauri.android.conf.json` 不包含桌面 sidecar，`scripts/build-core.mjs` 也没有 Android 目标。

不能只把桌面内核改名放入 APK，也不能把生成 APK 等同于 VPN 已可用。原生服务与内核桥接仍需开发，移动端 Rust/插件依赖也需要逐项验证。

## 在 Windows 拉取和启动

### 环境准备

建议先使用 Windows 11 x64 实机开发；Windows 10 与 Windows ARM64 后续单独验收。

1. 安装 Git、Node.js 22+（可采用 24.x）、npm。
2. 安装当前 stable Rust，选择 `x86_64-pc-windows-msvc`，不要使用 GNU 工具链代替首次验收环境。
3. 安装 Microsoft C++ Build Tools，选择“使用 C++ 的桌面开发”，安装对应 Windows SDK。
4. 确认 Microsoft Edge WebView2 Runtime 可用。
5. 安装 Go，满足 `core/go.mod` 的版本要求；本快照声明 `go 1.27.3`，不能照旧 README 的 Go 1.22 安装。

Windows 工具链要求参考 [Tauri 官方环境说明](https://v2.tauri.app/start/prerequisites/#windows)。安装后重新打开终端，确认：

```powershell
git --version
node --version
npm --version
rustc -vV
cargo --version
go version
```

若本地 Rust 安装了错误工具链，按 Tauri 官方说明选择 `stable-msvc`。Windows ARM64 不使用这里的 x64 目标照搬，需要配套原生工具链与独立测试。

### 首次克隆

```powershell
git clone --branch dev --single-branch https://github.com/liusu2100-sys/AuraClash.git
cd AuraClash
git status --short --branch
npm ci
npm run core:build
npm run tauri dev
```

仓库是公开的，拉取不用登录；推送要本人的 GitHub 权限，通过 Git Credential Manager 或 SSH 登录；不要把访问 token 写进 URL、文档或源码。

在 Windows 不要运行 `npm run isolation:build`，它只构建 macOS 的隔离服务（原来的 `guard:build` 已删除）。也不要从 Mac 复制 `node_modules`、`target`、`dist` 或内核二进制；请在 Windows 重新安装并构建。x64 Windows 预期生成 `src-tauri/binaries/aura-core-x86_64-pc-windows-msvc.exe`。

### 已有克隆更新

先执行 `git status`，本机有改动时自行保留或提交，不要直接覆盖。工作区确认干净后：

```powershell
git fetch origin
git switch dev
git pull --ff-only origin dev
npm ci
npm run core:build
npm run tauri dev
```

切换分支或更新内核源码后重新执行 `npm run core:build`，避免旧内核缺少新接口或返回字段。

### 只预览界面

```powershell
npm run dev
```

浏览器访问 `http://localhost:1420/?mock`。这是模拟后端，适合检查排版，不会证明实际 Windows 系统代理、TUN 或防直连正常。

### Netboard 账号联调

基础运行不设置 `AURA_API_BASE` 时不要求面板登录。需要账号版时，在 PowerShell 的当前会话中设置实际兼容后台，再启动：

```powershell
$env:AURA_API_BASE = "https://your-netboard.example"
npm run tauri dev
```

该地址是示例，必须替换；不需要把服务端管理员密码、客户端会话令牌或数据库放进客户端仓库。发布版需要在构建时设置同一变量；不能把调试期运行时覆盖当作发布版配置方式。

## Windows 开发顺序与验收

1. 普通权限启动、订阅导入/更新、节点切换、原始订阅保留、Netboard 设备授权；本机与账号资源不能串用。
2. 系统代理连接、路径核验与计时；关闭时恢复本程序接管的设置，保留其他应用后来修改的设置。
3. TUN 创建、取消授权、路由/DNS、IPv4/IPv6、休眠和网卡切换；权限具备不等于连接成功。
4. 特权后台服务：固定可信内核和配置范围、IPC 调用方验证、文件 ACL、升级校验；不接受任意 shell、路径或可执行文件。
5. 严格防直连：基于 Windows 原生机制实现独立防护、试运行/提交、失联阻断、明确恢复；不能拿 TUN 自动路由代替 kill switch。
6. 安装包、升级、卸载、异常退出、服务重启及多用户验收。先做受控虚拟机/测试机，再经用户允许测试日常网络。

Windows Filtering Platform 可作为设计依据，但当前并未实现该后端。参考 [Microsoft WFP](https://learn.microsoft.com/en-us/windows/win32/fwp/about-windows-filtering-platform)。

基础回归命令：

```powershell
npm run build
npm test
Push-Location core
go test ./...
Pop-Location
Push-Location src-tauri
cargo test --locked --lib
cargo clippy --locked --all-targets -- -D warnings
Pop-Location
```

`cargo test --locked --lib` 是基础隔离检查，不等于所有测试均与系统无关。完整 `cargo test --locked` 另包含端到端测试；指定 `NETBOARD_DIR` 后相关测试会启动隔离服务，需要 PHP 和兼容服务端。`scripts/app-e2e/` 当前主要面向 macOS/Linux，Windows 真实 UI 流程需要另外接入和验收。

安装包在通过基础检查后使用 `npm run tauri build`；首次可按需要选择 NSIS，MSI 的额外环境要求见 Tauri 官方说明。能产出安装包不代表这里列出的网络和恢复用例已经通过。

## Android 开发边界

> 2026-11-25 起以 [安卓版开发方案](ANDROID_PLAN.md) 为准：内核改为独立进程，不再用 JNI 加载。

先保留 React/Tauri 外壳，通过 Tauri 移动插件接入 Kotlin。第一阶段优先 ARM64 真机，先跑通 VPN 和 TCP/UDP/DNS，再做分应用代理及快捷磁贴。

1. 增加继承 `VpnService` 的服务、`BIND_VPN_SERVICE` 声明、首次用户授权、前台通知和明确停止入口。
2. 将现有 Go/Mihomo 包装为可在 Android 调用的库；明确 JNI/FFI 接口、线程、日志、停止和重复启动语义。
3. 把系统 VPN 提供的 TUN 文件描述符交给内核，明确其所有权与关闭时机，不能双方重复关闭。
4. 上游套接字通过 `VpnService.protect()` 等桥接排除 VPN，处理引导解析、底层网络选择和网络切换，避免回环。
5. 接入 Android Keystore 管理凭据、应用私有目录和敏感日志过滤；现有文件回退不能作为正式移动凭据方案。
6. UI、后台服务与连接状态解耦；关闭页面不应无意停止 VPN，用户明确断开必须真正结束接管。
7. 常驻、防直连依赖系统 always-on/lockdown 能力，正确呈现开关来源与实际状态。普通应用不能承诺无权限绕过系统授权或静默强制开启这些系统选项。
8. 分别验收 Wi-Fi/移动网络切换、休眠、进程回收、权限撤销、设备重启、其他 VPN 竞争、IPv6/DNS 和应用升级。

普通 VPN 使用不要求 root，但需要系统授权；Android 每个用户/工作资料同时只能运行一个 VPN 服务。参考 [Android VPN 开发说明](https://developer.android.com/develop/connectivity/vpn) 和 [Tauri 移动插件](https://v2.tauri.app/develop/plugins/develop-mobile/)。

Android SDK/NDK/JDK 的选择遵循项目 Gradle 配置和 Tauri 官方要求，不在此提前宣称已经完成移动构建。不要用生成工程命令覆盖已有 Android 自定义代码。

## 平台隔离约束

- 共享 `Backend` 契约和连接/恢复语义，系统实现分别落在平台模块中；不新增另一套订阅、账号或计费状态。
- 缺少平台能力时明确显示不支持；不能假显示系统保护成功，也不能静默降级为直连。
- 原系统代理、订阅更新、设备限制、用量上报选择和连接计时必须回归，Netboard 原功能不能因新客户端受影响。
- macOS 助手仍保持 Developer ID 签名准入；没有证书不妨碍 Windows/Android 代码开发，不为此放宽现有助手校验。
- Copilot 修复不在本轮范围。

## 交付与验证边界

本次按维护者明确要求，把 `dev` 当前完整源码快照及测试/文档提交到远端 `dev`，不切换到 `main`，不反向合并。仓库原有主线分工仍见 [BRANCHES.md](BRANCHES.md)，后续通用改动回归主线应单独规划，不能直接把账号版整体合并进基础版。

本机之前已通过前端 84 项、Rust 常规 101 项、独立真实内核解析/本地读回、助手纯内存故障测试，以及普通线路 8 组、严格模式/恢复 8 组、连接布局 14 组模拟 UI 检查。交接前会重新检查构建和静态检查。上述结果来自 macOS/隔离环境，不是 Windows 或 Android 的运行结果。

本次不上传 `node_modules`、构建目录、平台内核/助手二进制、证书、私钥、真实账号令牌或业务数据库。构建脚本、锁文件和原生源代码入库；另一台电脑按本文重建。

现有 GitHub 构建工作流的 push 触发是 `main` 和版本标签，PR 也会触发；仅推送 `dev` 不代表 CI 已经运行或通过。正式发布仍需分别验证平台安装包及实机网络行为。

相关文档：[连接状态与恢复](CONNECTION_SERVICE.md)、[Claude 专用线路](CLAUDE_ROUTING.md)、[严格隔离](NETWORK_ISOLATION.md)（macOS 助手已于 2026-11-28 删除，由严格隔离取代）、[TUN 服务规划](TUN_SERVICE_PLAN.md)、[Netboard 接口](ACCOUNT_API.md)。
