<p align="center"><img src="assets/logo.svg" width="96" alt="AuraClash"></p>

<h1 align="center">AuraClash</h1>

<p align="center">基于 <a href="https://github.com/MetaCubeX/mihomo">mihomo</a> 内核的开源代理客户端：看得见每条流量走了哪条规则，并能当场改掉它。</p>

## 特性

| 能力 | 说明 |
| --- | --- |
| **规则命中回溯** | 点击任意连接，显示它命中的规则序号、规则来自哪个文件第几行（或哪个覆写模块），并可一键改为直连/指定策略组，立即热重载 |
| **分流模拟器** | 输入网址/域名/IP（可选进程名），在内核中复现匹配过程，输出 DNS 模式 → 命中规则 → 最终出口与前置链；不建立真实连接、不污染命中统计 |
| **AuraSub 聚合工坊** | 多个机场订阅 + 自建节点合并：过滤伪节点、相同连接去重（保留不同凭证、SNI 与传输参数）、按地区/倍率/线路标准化命名；“落地池”节点自动挂到前置组形成链式代理；全部在本地完成，无需部署 Sub-Store |
| **应用流量** | 按进程实时聚合速率与流量，任意应用一键绑定到指定出口（自动生成置顶的 `PROCESS-NAME` 规则） |
| **解锁与体检** | 经指定出口检测 Claude / ChatGPT / Gemini / Netflix / YouTube / Disney+ / TikTok 可用性；出口 IP 画像（ASN、机房/住宅）；STUN 检测 NAT 类型；DNS、IPv6、WebRTC 泄漏检查 |
| **覆写模块** | 域名嗅探、DNS 防泄漏、QUIC 降级、WebRTC 防泄漏、广告拦截、局域网直连、GEO 镜像等零代码开关，叠加在任何订阅之上，订阅更新后依然有效 |
| **流量统计** | 内核按小时汇总经代理/直连的流量，可按节点、应用、规则分类、主域名查看，附带星期 × 时段的使用习惯热力图；明细保存在本机（保留 180 天）；账号订阅另有每日、每月用量和限额，用完可以自动暂停 |
| **账号** | 客户端内注册、登录、找回和修改密码、绑定邮箱、兑换卡密、管理设备，用户中心和购买页免登录打开（仅设置了 `AURA_API_BASE` 的版本） |
| **面板协议** | 发现上报地址后默认基础统计，不弹确认框，可随时关闭（账号订阅在后台开了流量保护时至少上报流量合计）；主域名统计仅手动开启，已有拒绝选择保持不变。按小时汇总观察用量并接收公告，设备 ID 按服务商区分。规范见 [docs/PANEL_PROTOCOL.md](docs/PANEL_PROTOCOL.md) |
| **体验** | ⌘K 命令面板（跳转、切换模式/节点、直接输入域名模拟分流）、深浅色主题、矢量国旗（Windows 也能正常显示）、托盘菜单、窄屏自动切换底部导航 |

## 架构

```
┌──────────────── AuraClash（Tauri v2）────────────────┐
│  React 19 + Tailwind v4 界面                          │
│     │ Tauri IPC                 │ HTTP / WebSocket   │
│  Rust 后端                      ▼                    │
│  · 配置流水线（订阅 → 覆写 → 我的规则 → 运行参数）     │
│  · 规则来源映射（序号 → 文件行号/模块）                │
│  · AuraSub 解析清洗 · 系统代理 · 托盘 · 进程守护       │
└───────────────┬─────────────────────────────────────┘
                │ 启动 sidecar（-watch-parent）
┌───────────────▼────────────── AuraCore（Go）──────────┐
│  mihomo（以库方式嵌入）    原版控制器 API 127.0.0.1:19097 │
│  扩展 API 127.0.0.1:19098：/aura/simulate /probe        │
│                           /ipinfo /nat                  │
└───────────────────────────────────────────────────────┘
```

- 两个 API 都只监听回环地址，并使用每台设备随机生成的密钥鉴权。
- 界面直接通过 HTTP/WebSocket 访问控制器（与 metacubexd 等面板兼容），Rust 负责进程、配置与系统集成。
- 内核在界面进程退出（包括被强杀）后会自动退出，不会遗留孤儿进程。

## 开发

依赖：Node.js 22+、当前 stable Rust（Windows 使用 MSVC 工具链）、Go 版本以 `core/go.mod` 为准；Linux 还需要 `libwebkit2gtk-4.1-dev` 等 Tauri 依赖。

```bash
npm install
npm run core:build        # 编译 AuraCore 到 src-tauri/binaries/
npm run tauri dev         # 启动桌面应用
npm run dev               # 仅启动界面（浏览器中自动使用模拟数据）
```

浏览器访问 `http://localhost:1420/?mock` 可强制使用模拟数据预览全部页面。

### 测试

```bash
(cd core && go test ./...)          # 内核扩展：目标解析、STUN、IP 画像、AI 服务判定
(cd src-tauri && cargo test)        # 分享链接解析、地区识别、清洗流水线、配置生成，以及端到端测试
npm test                            # 前端：格式化、地区识别、连接速率与规则序号定位
node scripts/screenshot.mjs out     # 模拟数据下截取各页面（需先 npm run dev）
npm run test:app                    # 真实应用实测，隔离运行，不改系统代理（macOS、Linux，需先 npm run core:build）
```

端到端测试 `src-tauri/tests/pipeline_e2e.rs` 会启动本地订阅服务器，走完“下载 → 解析清洗 → 生成配置 → 真实内核校验与启动 → 规则模拟”的完整链路。

### 打包

```bash
npm run pack                        # 本机打 Linux、Windows、macOS 的安装包，产物在 packages/
npm run check                       # 本机跑全部检查
```

安装包和检查都在本机做，不用 GitHub 的自动构建，准备工作和说明见 [docs/LOCAL_BUILD.md](docs/LOCAL_BUILD.md)。只打当前平台的普通版（不含隔离服务）也可以用 `npm run core:build` 加 `npm run tauri build`。

构建时设置 `AURA_API_BASE=https://你的面板地址`，应用就需要登录账号才能使用，规范见 [docs/ACCOUNT_API.md](docs/ACCOUNT_API.md)。`AURA_API_BASE` 可以写多个地址（逗号分开），配合后台“域名”页下发的签名地址列表，域名被封时自动换用，见 [docs/ACCOUNT_API.md](docs/ACCOUNT_API.md)。运营版的在线更新也走账号服务，需要同时设置 `AURA_UPDATER_PUBKEY` 和对应的 `TAURI_SIGNING_PRIVATE_KEY`（运营方自己的更新签名密钥），发布流程见 [docs/ACCOUNT_API.md](docs/ACCOUNT_API.md) 的“客户端更新”。运营版同时设置 `AURA_LEASE_PUBLIC_KEY`（后台 `php bin/secrets.php lease-public-key` 输出的公钥），到期或离线太久时客户端会自行停用托管订阅。不设置时和基础版一样，不需要登录。

分支规则见 [docs/BRANCHES.md](docs/BRANCHES.md)：通用改动都在 `main`，`dev` 只做后台对接。

本轮按维护者要求将完整开发快照交接到 `dev`；Windows 拉取、环境准备、启动命令和 Android 复用边界见 [Windows / Android 开发交接](docs/WINDOWS_ANDROID_HANDOFF_2026-11-15.md)。该快照不代表 Windows 或 Android 已通过实机验收，也不会自动合并到 `main`。

独立代理启动按钮、连接计时、异常恢复及隔离验收结果见 [连接交互与验收](docs/CONNECTION_SERVICE.md)。

Claude 专用线路的一键开启与关闭恢复见 [专用线路说明](docs/CLAUDE_ROUTING.md)；macOS 严格防直连助手、签名与实机验收边界见 [系统助手](docs/MACOS_GUARD.md)。macOS 首次开发或打包前还需运行 npm run guard:build；临时签名测试助手不能安装为系统服务。

严格隔离（全机公网只走所选节点）的 Linux 和 Windows 服务在测试，macOS 的还没有，没有服务的平台上不出现这个功能，见 [严格隔离](docs/NETWORK_ISOLATION.md)。

## 目录

```
core/            AuraCore：mihomo + 扩展 API（Go）
src-tauri/       Rust 后端：配置流水线、AuraSub、内核管理、托盘、系统代理
src/             React 界面
  lib/           API 抽象（真实/模拟）、类型、派生计算
  pages/         概览、代理、订阅、连接、规则与覆写、网络体检、日志、设置
scripts/         内核构建、本机打包和检查、截图脚本
```

## 路线图

- [ ] Android：VpnService + AuraCore（c-shared/JNI）、分应用代理、快捷设置磁贴
- [ ] 桌面服务模式（免每次授权的 TUN），替代当前的 setuid 授权方式
- [x] Windows 下内核的父进程监测（Job 随界面退出，并以进程句柄等待父进程）
- [ ] 界面多语言（目前仅简体中文）
- [ ] 可视化链式代理画布
- [x] WebDAV 备份、自动更新（v0.1）
- [x] 本机流量统计与面板用量上报协议（v0.2）

## 许可证

[GPL-3.0](LICENSE)。AuraCore 以库方式链接 mihomo（GPL-3.0），因此整个项目以 GPL-3.0 发布。
