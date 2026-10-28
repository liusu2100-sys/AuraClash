# 01 — 系统架构与 6 大功能模块详细规格说明书

## 一、 核心架构：Windows / macOS / Linux + Android 四端统一方案

本项目明确**不开发 iOS 端**，从而彻底摆脱 iOS NetworkExtension 严苛的 50MB 内存上限束缚，采用 **Tauri v2 + Rust + React 19** 构建四端统一架构：

1. **桌面三端 (Windows / macOS / Linux)**：
   - **守护进程模式 (`aura-service`)**：通过独立安装的轻量级系统服务以管理员权限运行 `mihomo` 核心，主界面以普通用户权限运行，开启/关闭 TUN 虚拟网卡彻底免去每次弹窗输入管理员密码。
   - **极速本地 IPC**：主程序与 Mihomo 核心之间优先采用 **Named Pipe (Windows)** 或 **Unix Domain Socket (macOS/Linux)** 通信，相比普通 HTTP 环回接口降低 60% 延迟与上下文切换开销。
   - **原生毛玻璃与独立托盘窗**：结合 `window-vibrancy` 开启 Windows 11 Mica/Acrylic 与 macOS HUD Vibrancy 原生模糊；额外提供一个 320x440 的独立无边框系统托盘悬浮窗 (`Tray Popover`)。

2. **Android 移动端 (`tauri-plugin-vpn`)**：
   - **VpnService 原生桥接**：通过 Tauri v2 Mobile Kotlin 插件调用 Android 系统 `VpnService.Builder`，建立虚拟网卡并获取文件描述符 (`tun_fd`)，通过 JNI 将 `tun_fd` 传递给编译为动态库 (`libmihomo.so`) 的 Mihomo 核心。
   - **分应用代理 (Per-App VPN)**：利用 `VpnService.Builder.addDisallowedApplication(packageName)`，在 UI 层支持一键智能绕过国内银行、支付、外卖及本地投屏 App。
   - **Android 快捷设置磁贴 (`TileService`)**：下拉系统通知栏即可一键启停 AuraClash 并查看当前连接节点。

3. **响应式双形态 UI 引擎**：
   - 当检测运行环境为桌面端（或窗口宽度 `>= 768px`）时，渲染 **「左侧高密度毛玻璃导航栏 + 顶部全局命令指挥栏 + Bento 多栏宽屏网格」**。
   - 当检测运行环境为 Android（或切换到移动端预览模式）时，自动隐藏左侧导航栏，切换为 **「底部毛玻璃灵动导航栏 (Bottom Dock) + 单列流式卡片 + 底部上滑抽屉 (Vaul Drawer)」**。

---

## 二、 6 大核心页面详细功能规格

### 模块 1：全息态势大屏 (`DashboardView`)
1. **顶部四联 Bento 核心指标卡**：
   - **主出口状态卡**：展示当前主策略组选中的节点名称、SVG 国旗、底层协议（如 `Hysteria2 · UDP QUIC`）、实时 RTT 延迟胶囊，以及该节点的 **AI / 流媒体解锁绿标 (`Claude ✓` / `OpenAI ✓` / `Netflix 4K ✓`)**。
   - **60fps 实时频谱流量卡**：使用双缓冲 HTML5 `<canvas>` 绘制平滑的上下行速率流式面积图，展示今日累计消耗流量与实时包转发率 (`pkt/s`)。
   - **并发套接字与内存监控卡**：实时显示当前活跃 TCP 与 UDP (QUIC) 会话数、Mihomo 内核 RSS 内存占用，以及 `Smart` 智能策略组自动规避晚高峰节点抖动的统计次数。
   - **AuraSub 聚合池健康卡**：展示当前已启用的机场订阅数 + 自建静态家宽节点数、可用节点总数（及自动剔除的失效节点数）、距离下次自动清洗同步的倒计时。
2. **中部左栏：进程/应用级流量显微镜 (`PerAppTelemetry`)**：
   - 基于 Mihomo `metadata.process` / `processPath`（Android 端为 `uid` 映射包名）实时聚合各应用的上下行速率与累计消耗。
   - **杀手级交互**：每个应用右侧提供「分流锁定」下拉胶囊，用户可直接在仪表盘上将 `claude.exe` 一键绑定至 `🤖 AIGC 链式家宽组`，底层自动追加最高优先级的 `PROCESS-NAME,claude.exe,🤖 AIGC 链式家宽组` 规则并热重载。
3. **中部右栏：场景化智能策略舱 (`SmartScenarioGrid`)**：
   - 预设 4 大高频场景卡片：「🤖 AI 编程防封号（自动启用专线前置 + 原生静态家宽落地）」、「🎬 4K 流媒体极速」、「🎮 游戏联机 FullCone UDP」、「🛡️ 隐私双跳隐匿模式」。

### 模块 2：三维节点矩阵 (`ProxiesMatrixView`)
1. **三种视图模式无缝切换**：
   - **极光卡片网格 (Bento Grid)**：每张卡片展示国旗、节点名、实时延迟胶囊、协议栈标签 (`VLESS-Reality` / `Hysteria2` / `TUIC v5`)、所属机场来源标签、倍率标识 (`1.5x`)、若为链式代理则高亮显示 `前置: 🇭🇰 HKG-01`、底部左侧展示 `GPT / Claude / NF 4K / Disney+` 解锁徽章，底部右侧内嵌 **SVG Sparkline 近 30 分钟延迟迷你波形图**。
   - **链式拓扑视图 (Chain Topology)**：以有向连线图直观展示 `本机 ➔ 机场专线前置组 ➔ 海外静态家宽落地池` 的每一段跳板延迟与总延迟。
   - **高密分组紧凑列表**：支持按地区（港/台/日/新/美/欧）、协议类型、是否有 AI 解锁能力、关键词快速过滤。
2. **并发真连接测速与解锁探测**：
   - 点击「⚡ 并发真连接测速 + 解锁探测」按钮，调用 Rust 端并发测试所有节点的真实 HTTP 握手延迟（非单纯 ICMP Ping）并探测 AI/流媒体可用性，卡片实时播放测速波纹过渡。

### 模块 3：AuraSub 原生多订阅聚合与节点清洗工坊 (`SubHubView`)
> **设计目的**：彻底省去用户自己搭建外部 Node.js Sub-Store 服务的麻烦，由 Rust 后端原生实现多源订阅合并与清洗。
1. **多源订阅池管理**：
   - 支持添加任意数量的远程机场订阅 URL（支持 Clash YAML、Base64 V2Ray、SIP008、Sing-box 格式自动识别转换），独立解析响应头中的 `Subscription-Userinfo` 显示各机场已用流量、总配额进度条与到期倒计时。
   - 支持创建「自建/独享单节点池」：直接粘贴多行 `vless://`、`hy2://`、`tuic://`、`ss://`、`socks5://` 链接（或 Android 端调用摄像头扫二维码），并可勾选 **「设为链式代理落地池 (Landing Pool)」**。
2. **可视化 4 步节点清洗流水线 (`NodeProcessingPipeline`)**：
   - **第 1 步（垃圾伪节点过滤）**：可配置正则/关键词黑名单（默认过滤含 `官网|剩余流量|到期|重置|群组|Telegram|套餐|过期` 的提示性伪节点）。
   - **第 2 步（标准化国旗与重命名）**：自动识别节点国家/地区与倍率，统一重写为 `[国旗] 地区码-线路性质-序号 [来源机场·倍率]`（例如：`🇭🇰 HKG-IEPL-01 [主力A·1.5x]`），告别各家机场杂乱无章的命名。
   - **第 3 步（去重与协议优选）**：自动合并相同 `server:port` 的重复节点。
   - **第 4 步（自动链式挂接与策略组注入）**：自动为所有标记为 `isLandingPool: true` 的海外静态家宽节点注入 `dialer-proxy: 🚀 极速专线前置组`，并将清洗后的全部节点按地区和功能自动注入到统一分流模板中。

### 模块 4：连接拓扑与规则命中回溯器 (`ConnectionInspectorView`)
1. **三段式实时流向图 (`SankeyFlowHeader`)**：
   - 在列表上方直观绘制 `发起进程/App (如 claude.exe) ➔ 命中的规则集 (如 RULE-SET: anthropic_ai) ➔ 实际代理链路 (如 HKG-01 ➔ US-AT&T家宽)` 的实时带宽流向。
2. **万级并发虚拟滚动表 + 规则回溯抽屉 (`RuleTraceDrawer`)**：
   - 支持按主机名 (SNI)、进程名、规则名、节点名毫秒级过滤，支持一键掐断指定异常长连接。
   - 点击任意一条连接，右侧滑出诊断抽屉，展示：
     - 完整元数据（源 IP:Port、目标 IP:Port、TLS 嗅探到的真实域名 SNI、进程完整路径）。
     - **规则命中回溯**：精确显示命中了配置文件或哪个 `rule-provider` 的具体哪一条规则。
     - **一键热改写分流**：提供快捷按钮「将该域名 (`api.anthropic.com`) 改为直连 / 改走指定策略组」或「将该进程 (`claude.exe`) 永久绑定至指定策略组」，点击后立即生效。

### 模块 5：可视化分流画布与零代码覆写工作台 (`VisualRuleStudioView`)
1. **域名/进程分流沙盒模拟器 (`RuleSimulator`)**：
   - 用户输入任意网址（如 `https://claude.ai/chats`）、IP 或进程名，点击「模拟追踪」，前端展示四步仿真结果：① Fake-IP 映射结果 ➔ ② TLS SNI 嗅探结果 ➔ ③ 命中的具体规则行 ➔ ④ 最终选定的出口节点链路。
2. **拖拽式链式代理画布 (`DialerFlowCanvas`)**：
   - 基于 `@xyflow/react`，左侧节点栏拖出「机场高速节点/策略组」，右侧拖出「自建 VPS / 静态住宅代理」，连线即自动生成 Mihomo 的 `dialer-proxy` 链式配置。
3. **零代码模块化覆写市场 (`MixinStore`)**：
   - 提供卡片式一键开关：如「QUIC 智能降级防运营商 QoS 限速」、「WebRTC STUN 严格阻断防真实 IP 泄漏」、「DNS 乐观缓存加速」、「Android 国内应用自动绕过白名单」；同时保留高级用户的 Monaco YAML/JS 脚本编辑器。

### 模块 6：全链路隐私与网络体检中心 (`NetworkDoctorView`)
1. **出口 IP 纯净度与欺诈风险评估**：检测当前代理出口 IP 的 ASN 类型（原生 ISP 住宅家宽 vs IDC 机房数据中心）、Scamalytics 欺诈评分（0~100，越低越安全，防 Claude/ChatGPT 封号）及风险等级。
2. **DNS 泄漏与污染对比检测**：并发测试本地直连 DNS 与代理远端 DoH 响应，验证是否存在境内递归 DNS 抢答或 EDNS 客户端子网泄漏。
3. **WebRTC 与 UDP NAT 类型探测**：检测浏览器/系统 WebRTC 是否暴露局域网或公网真实 IP；通过 STUN 探测当前节点的 UDP NAT 类型（`Full Cone NAT 1` 适合联机游戏语音 vs `Symmetric NAT 4`）。
