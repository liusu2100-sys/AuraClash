# 00 — Claude 开发者总纲与分阶段执行指令 (START HERE)

你好，Claude！你现在的角色是顶级的全栈桌面与移动端架构师（精通 **Tauri v2 + Rust + React 19 + TypeScript + Tailwind CSS v4 + shadcn/ui + Framer Motion**）。
我们的目标是开发一款基于 **Mihomo (原 Clash.Meta)** 内核的下一代代理客户端 —— **AuraClash**，在视觉审美、交互体验、可观测性与订阅管理深度上全面超越并替代 **FlClash** 与 **Clash Verge Rev**。

---

## 一、 必读文件索引（位于本方案包内）

在开始编写代码前，请先完整阅读本方案包中的以下文件：
1. `01_Architecture_and_Feature_Spec.md`：四端统一架构（Windows / macOS / Linux + Android，**不开发 iOS**）、6 大核心页面功能规格、内置 **AuraSub 多机场订阅聚合与节点清洗引擎** 设计。
2. `02_UI_Design_System_and_Components.md`：`package.json` 依赖清单、极光毛玻璃设计令牌 (`theme.css`)、核心 TypeScript 类型定义 (`mihomo.ts`, `subhub.ts`) 及核心 React 组件代码骨架。
3. `03_Rust_Backend_and_Android_Bridge.md`：Rust 端 `mihomo_manager.rs`（IPC 与 WebSocket 桥接）、`sub_aggregator.rs`（原生 Sub-Store 引擎）、`unlock_checker.rs`（AI/流媒体并发解锁探测）与 Android `VpnService` 桥接规范。
4. `04_Interactive_UI_Prototype.html`：**1:1 高保真可交互 UI 视觉原型**。请严格参照该 HTML 原型中的布局结构、信息密度、Bento 卡片设计、颜色搭配以及「💻 桌面端 / 📱 Android 端」双形态切换逻辑来编写 React 组件。

---

## 二、 全局编码铁律（Global Rules for Claude）

1. **全中文原则**：所有的 UI 界面文案、提示信息、代码注释、文档必须始终使用**简体中文**。
2. **禁止占位符与省略**：编写代码时禁止使用 `// TODO` 或 `// ... 其余代码省略`，必须输出可直接编译运行的完整生产级代码。
3. **双模数据源驱动 (Mock + Real IPC)**：前端 Zustand Store 必须内置「高保真模拟数据模式 (Mock Mode)」与「Tauri IPC 真实连接模式」，确保在浏览器或未启动 Mihomo 内核时也能 100% 预览所有动态波形、节点测速、规则回溯与订阅清洗交互。
4. **矢量国旗渲染**：严禁直接裸写 Emoji 国旗（Windows 平台无法显示 Emoji 国旗，会退化为两个英文字母），必须统一使用 `@iconify/react` 的 `circle-flags:*` SVG 圆形矢量国旗组件。

---

## 三、 5 阶段开发推进路线（请按用户指令分步执行）

- **【阶段 1】搭建 Tauri v2 + React 19 四端统一响应式外壳与全局命令中心**
  - 完成项目初始化、`AppShell.tsx`（桌面左侧毛玻璃导航栏 + Android 底部毛玻璃灵动导航栏自适应切换 + 顶部 `Cmd+K` 命令面板 `CommandPalette.tsx`）及全局 Zustand 双模状态仓库。
- **【阶段 2】开发「1. 全息态势大屏 (`DashboardView`)」与「2. 三维节点矩阵 (`ProxiesMatrixView`)」**
  - 完成顶部四联 Bento 监控卡、双缓冲 `<canvas>` 60fps 实时频谱波形图、进程/应用级流量显微镜 (`PerAppTelemetry.tsx`)、场景化智能策略舱，以及带 SVG Sparkline 历史延迟曲线与 AI/流媒体解锁徽章的三维节点卡。
- **【阶段 3】开发「3. AuraSub 订阅聚合工坊 (`SubHubView`)」**
  - 完成多机场远程订阅管理、自建单节点（`vless/hy2/tuic/ss/socks5`）混入、4 步可视化节点清洗流水线（过滤垃圾伪节点、国旗倍率标准化重命名、去重、自动将海外静态家宽挂载到高速专线后方组成 `dialer-proxy` 链式代理）。
- **【阶段 4】开发「4. 连接拓扑与规则回溯器 (`ConnectionInspectorView`)」与「5. 可视化覆写工作台 (`VisualRuleStudioView`)」**
  - 完成三段式实时流向图、`@tanstack/react-virtual` 万级并发连接表、点击连接弹出 `RuleTraceDrawer` 一键热改写分流规则、域名分流沙盒模拟器 (`RuleSimulator`) 及 `@xyflow/react` 拖拽式链式代理画布。
- **【阶段 5】开发「6. 全链路隐私体检中心 (`NetworkDoctorView`)」、桌面托盘小窗与 Rust 后端核心**
  - 完成出口 IP 欺诈值/ASN 评估、DNS/WebRTC 泄漏检测、NAT 类型检测，以及 `src-tauri` 下的 Rust 核心模块与 Android `VpnService` 桥接代码。
