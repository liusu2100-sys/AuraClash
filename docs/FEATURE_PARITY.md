# 与 Clash Verge Rev 的功能对照

对照基准：Clash Verge Rev **v2.5.8**（2026-10-09）。
状态：✅ 已实现并有自动化测试 · ☑️ 已实现，需在真机上手动验证（涉及系统界面） · ⚠️ 实现方式不同 · ❌ 未实现

测试列说明：`A` = 真实应用实测（`npm run test:app`，`scripts/app-e2e/`），`R` = Rust 单元测试，`E` = 真实内核端到端测试（`src-tauri/tests/pipeline_e2e.rs`），`U` = 界面自动化测试（`scripts/ui-e2e.mjs`），`G` = Go 测试，`M` = 已在 macOS 真机运行验证。

## 订阅

| Verge 功能 | AuraClash | 状态 | 测试 |
| --- | --- | --- | --- |
| 订阅链接导入 | 订阅页导入框 | ✅ | E U |
| 允许无效证书（危险） | 导入框开关 + 订阅选项 | ✅ | U |
| 新建/本地文件导入 | 新建本地配置、从文件导入 | ✅ | U |
| 拖入文件导入 | 拖入 YAML 到窗口 | ✅ | U（浏览器）☑️（Tauri 原生拖放） |
| clash://install-config 深链接 | 注册 clash / clash-meta / auraclash 协议，导入前需确认 | ✅ | U M |
| content-disposition / profile-update-interval / subscription-userinfo / profile-web-page-url 响应头 | 全部解析：名称、间隔、流量与到期、机场首页按钮 | ✅ | E |
| 订阅二维码分享 | 订阅卡片 → 二维码 | ✅ | U |
| 订阅自动更新、失败提示 | 全局间隔 + 单订阅间隔，失败原因显示在卡片 | ✅ | U |
| 拖拽排序 | 订阅卡片拖拽 | ✅ | U |
| 订阅 UA、经代理更新 | 全局 UA + 单订阅 UA；更新方式：自动/仅直连/仅代理 | ✅ | U |
| 代理集合 / 规则集合更新 | 代理页「代理集合」、规则页「规则集合」 | ✅ | U |

## 扩展（Merge / Script）

| Verge 功能 | AuraClash | 状态 | 测试 |
| --- | --- | --- | --- |
| 扩展配置（YAML），全局 + 单订阅 | 同名功能，语义一致：列表替换、对象逐键合并、dns/hosts 整体替换 | ✅ | R E U |
| prepend/append rules/proxies/proxy-groups | 支持全部 6 个键 | ✅ | R E |
| 扩展脚本（JS），`main(config, profileName)` | QuickJS 沙箱：无网络/文件，128MB 内存上限，5 秒超时 | ✅ | R E U |
| 执行顺序与作用域提示 | 编辑器顶部高亮当前步骤 | ✅ | U |
| 接管字段忽略并记录提示 | 端口、模式、TUN 接管字段等，记入「扩展日志」 | ✅ | R U |
| 规则可视化编辑（前置/后置） | 「我的规则」置顶列表 + 扩展配置 prepend/append | ✅ | U |
| 查看运行时配置 | 订阅页「运行时配置」 | ✅ | U |

## 代理

| Verge 功能 | AuraClash | 状态 | 测试 |
| --- | --- | --- | --- |
| 策略组/节点选择、测速、过滤、排序 | 卡片/列表视图、地区筛选、按延迟/名称排序 | ✅ | U |
| 节点置顶 | 每个策略组独立置顶 | ✅ | U |
| 快速定位当前节点 | 定位按钮 | ✅ | U |
| 策略组图标（配置 icon 字段） | 支持 URL / data URI | ✅ | — |
| 切换节点后断开旧连接 | 设置项，默认开启 | ✅ | U |
| 重启后恢复所选节点 | store-selected | ✅ | M |
| 解锁检测（多目标） | 7 项服务，单节点/整组/出口体检 | ✅ | G U |
| 链式代理 | 基于 dialer-proxy 逐跳串联（mihomo 已移除 relay），任意订阅可用 | ✅ | E U |
| 托盘策略组子菜单 + 测速 | 托盘直接切换节点、测试延迟 | ☑️ | — |

## 内核与网络

| Verge 功能 | AuraClash | 状态 | 测试 |
| --- | --- | --- | --- |
| mixed / socks / http / redir / tproxy 端口 | 全部支持；端口被占用时自动避让 | ✅ | R E U |
| 统一延迟、TCP 并发、日志级别、IPv6、局域网共享 | 全部支持 | ✅ | E U |
| DNS 覆写 | 完整字段 + 按域名指定 DNS + fake-ip-range6 | ✅ | E U |
| TUN 开关与高级设置 | stack / device / mtu / auto-route / strict-route / auto-detect-interface / dns-hijack / route-exclude-address | ✅ | E U |
| 系统代理 + 绕过列表 | 支持 | ☑️ | M（未在真机切换，避免改动系统网络） |
| 系统代理守卫 | 每 5 秒检查并恢复 | ☑️ | — |
| PAC 模式 | 本地 PAC 服务 + 可编辑脚本 | ✅ | M U |
| 内核重启、启动失败原因 | 设置页、托盘、顶栏电源按钮；内核意外退出时自动重启，反复退出则停手并关闭系统代理 | ✅ | A M |
| GEO 数据库更新、清空 Fake-IP | 支持 | ✅ | U |
| 本机网卡信息 | 设置 → 本机网卡 | ✅ | R U |
| 服务模式（免授权 TUN） | 目前为 setuid 授权（macOS/Linux）或 UAC 提权重启（Windows） | ⚠️ | — |
| 切换 Alpha 内核 / 在线升级内核 | AuraCore 内嵌 mihomo，内核随应用更新 | ⚠️ | — |

## 界面、托盘与系统

| Verge 功能 | AuraClash | 状态 | 测试 |
| --- | --- | --- | --- |
| 主题、强调色、自定义 CSS | 支持 | ✅ | U |
| 托盘网速（macOS）、自定义托盘图标 | 支持 | ☑️ | R |
| 全局快捷键 | 7 个动作，界面录制 | ✅ | U ☑️（系统级触发） |
| 开机自启、静默启动、关闭到托盘 | 支持 | ☑️ | — |
| 轻量模式 | 关闭窗口销毁界面，托盘唤起重建 | ☑️ | — |
| 隐藏 Dock 图标（macOS） | 支持 | ☑️ | — |
| 外部面板（Web UI）列表 | 支持 %host/%port/%secret 占位符 | ✅ | U |
| 复制终端代理命令 | Bash/Zsh/Fish/PowerShell/CMD | ✅ | R U |
| WebDAV 备份与恢复 | 上传/列表/恢复/删除，恢复防路径穿越 | ✅ | R E U |
| 本地备份导出/导入 | .zip | ✅ | R |
| 日志查看、过滤、导出 | 支持 | ✅ | U |
| 网站测速（Verge「测试」页） | 体检页，按分流规则自动选出口，可增删网站 | ✅ | G U |
| 自动检查更新、下载安装 | 已接入 updater（需发布仓库与签名密钥） | ☑️ | — |
| 多语言 | 目前仅简体中文 | ❌ | — |

## AuraClash 独有

规则命中回溯（序号、文件行号、来源模块）、一键改写分流、分流模拟器、AuraSub 多订阅聚合清洗与落地池、应用级流量与一键绑定、出口 IP 画像、NAT 类型检测、WebRTC 泄漏检查、零代码覆写模块、⌘K 命令面板。

v0.2 新增：本机流量统计（按节点/应用/分类/主域名 + 使用习惯热力图，`G U`）、面板用量上报协议与服务商公告（`R E U`，端到端测试见 `src-tauri/tests/panel_e2e.rs`）。

## 尚未实现

1. **服务模式**：以系统服务运行内核，免去 setuid；含 Windows 服务与防火墙规则。
2. **多语言界面**：英文及其他语言。
3. **ARM64 Windows/Linux 安装包、Windows 固定 WebView2 版本**：CI 尚未配置。
4. **连接表自定义列**、**拖拽交换策略组标题栏**：次要的交互细节。
