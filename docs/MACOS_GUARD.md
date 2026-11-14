# macOS 系统防直连助手

## 范围与验收状态

当前交付实现 macOS 严格模式的系统助手、签名校验、PF 事务、心跳和恢复流程。Copilot 修复已排除，不在本轮范围。

普通专用线路只保护进入内核并识别出的流量；严格模式是全机公网限制，不是按应用隔离。Windows/Linux/Android 的系统防直连不在此实现内，能力检查会拒绝，不会静默降级。动态 provider、链式节点、插件和跳端口节点也不参与此版本严格准入。

这是代码和隔离验收完成的实现，不等于已经在本机安装或通过实机防泄漏验收。当前未安装 LaunchDaemon，未调用真实 PF，未改动本机 TUN、路由或 DNS。正式发布前仍需签名安装包与后述实机验收。

## 使用与权限

“安全工具”提供：
- 安装系统助手、卸载助手。
- 专用线路开关、严格防直连开关。
- 明确的全机范围与连接重置确认。
- 单独关闭严格模式、整体关闭并恢复、紧急恢复网络。
- 登录失效时仍可进入紧急网络恢复，不会被账号登录锁住恢复入口。

严格模式要求已授权的 TUN 接管；当前内核 TUN 仍使用项目原有授权机制。新助手只管理自有防火墙规则，不替代 TUN 内核运行服务，也不接受任意可执行文件或 shell 命令。

第一次安装、紧急恢复和卸载会发起系统管理员确认。正常签名 GUI 通过本地 Unix socket 使用助手。开发目录或临时签名包不能直接安装此助手，必须使用 Developer ID 签名包。

## 安全边界

- GUI 标识固定为 io.github.auraclash；助手校验连接 audit token 的代码签名、Apple 信任锚、Developer ID Application 证书扩展及同一 Team ID。
- 助手复制完成后重新验证目标二进制的签名、Team ID 与 io.github.auraclash.guard 标识。
- 固定 root 所有目录、可执行文件、socket、LaunchDaemon 和恢复日志；拒绝不安全权限或符号链接布局。
- IPC 只有 inspect/arm/commit/heartbeat/block/release 等枚举操作，长度上限 64 KiB。
- 接受的策略只含一个公网 IP、端口和受约束的 utun 名称，不接收 PF 文本、任意路径、URL、浏览器目录或节点密码。
- 操作绑定本机用户 UID 与事务 UUID；过期事务及其他用户不能接管或关闭现有保护。
- helper 仅修改 com.apple/000.auraclash.guard 自有 anchor。根规则必须是兼容的默认 com.apple/* 布局，且没有更靠前的子 anchor；不兼容时拒绝，不覆盖系统主规则。
- PF 启用使用引用 token，关闭仅释放自己的引用，不执行全局 pfctl -d。
- 阻断时仍保留受限的本地 DHCP 与 IPv6 邻居发现控制流量，避免地址更新被阻断；不因此放行普通局域网应用或公网 DNS。
- 启用严格模式会清理现有 PF 连接状态，避免旧状态绕过新规则。此操作影响已有网络连接，且不能恢复原 TCP 会话，界面要求单独确认。

## 保护与恢复流程

1. M2 核验两家地区来源，同时记录实际拨号上游 IP:端口。
2. 严格运行配置固定该上游，保留或补齐 TLS 名称，只保留受管节点和组；业务默认走受保护组。
3. DNS 经同一组的 DoH，TUN 使用项目锁定 Mihomo 版本支持的 dns-mode:native。其 macOS 实现采用临时 SystemConfiguration 注册，正常关闭由内核移除，不写永久网络服务 DNS。
4. 助手先写恢复日志，再取得自己的 PF 引用，加载阻断策略，清理旧连接状态，进入有期限的试运行。
5. 冷恢复时先只放行节点端点以核验和创建 TUN，再加入已确认的 TUN 接口。
6. 在最终试运行策略下重新核验节点出口、上游和运行配置，通过后提交。
7. GUI 持续心跳。GUI/内核异常、证据失效、TUN 消失或读回异常时进入阻断；服务重启后也先阻断，绝不自动恢复普通直连。
8. 用户主动关闭：先回到原运行配置，再释放自有 anchor 和 PF 引用，最后清理事务记录；恢复失败保留日志以便重试。

恢复规则保持边界：不回滚期间的订阅更新，不覆盖其他应用后来修改的网络设置。节点国家是最近核验结果，不是两次核验之间始终不变的保证。

程序内紧急恢复在管理员批准并确认助手解除阻断后，还会关闭专用线路并恢复本功能接管的运行状态；中途失败明确显示部分恢复并保留重试。离线命令只恢复助手资源，不能代替 GUI 的运行配置恢复。

## 文件与构建

助手源码：service/macos/AuraGuard.swift
原生客户端：src-tauri/src/guard.rs
严格事务：src-tauri/src/protection/strict.rs
构建入口：npm run guard:build

开发构建会生成临时签名的 helper 并运行纯模拟测试，但 --identity 会拒绝提供 Developer ID 身份。因此不会出现“开发包装成正式系统服务”的情况。

正式构建需要当前用户可用的 Developer ID Application 证书。示例：

~~~sh
export APPLE_SIGNING_IDENTITY='Developer ID Application: Your Name (TEAMID)'
npm run guard:build
npm run core:build
npm run build
npm run tauri build
~~~

打包后必须检查 .app/Contents/MacOS/aura-guard 的 identifier、Team ID 和签名有效性，并完成主程序签名、公证及对应 macOS 版本的验收。不能只上传前端文件。

证书类型检查依据 [Apple TN3127](https://developer.apple.com/documentation/technotes/tn3127-inside-code-signing-requirements/)；不只比较 Team ID，也不接受 Apple Development 证书冒充正式助手。

## 离线紧急恢复

程序无法打开时，可由本机管理员明确执行：

~~~sh
sudo /Library/PrivilegedHelperTools/io.github.auraclash.guard --recover
~~~

该命令只恢复本助手资源。恢复记录损坏时会保留损坏记录并尝试移除自有阻断；若原 PF 引用信息不可重建，不猜测或关闭全局 PF，必须明确报告部分恢复及人工核对要求。

卸载必须先解除保护；活动保护时助手拒绝卸载。服务、GUI、内核升级不得先删除保护再下载新版本。

## 隔离测试与实机门槛

已提供助手 --self-test：公网/保留地址、NUL/换行注入、TUN 名称、范围确认、用户与事务隔离、试运行超时、失联、锚点冲突、读回篡改、服务重启、启动身份及恢复重试。测试后端只在内存生成规则，不调用真实 PF。

Rust 测试覆盖严格配置、节点端点固定、TLS 名称保留、DNS 与拒绝组；前端和 Playwright 模拟覆盖开关、确认、整体/独立恢复、助手管理及尺寸/主题。

2026-11-15 本轮结果：

| 检查 | 结果 |
| --- | --- |
| 前端构建与测试 | 构建通过；84 项测试通过 |
| Rust 常规测试 | 101 项通过；真实 Keychain 与外部内核解析测试默认忽略 |
| 真实内核解析 | 单独指定 AURA_TEST_CORE 后执行生成严格配置的解析测试，通过；TUN 关闭 |
| 真实内核读回 | 临时内核只监听本地控制接口；核对 native DNS 参数、5 条规则及受保护组，通过后停止 |
| 助手故障注入 | 纯内存 --self-test 通过；临时签名不允许安装 |
| UI 模拟回归 | 普通线路 8 组、严格模式/恢复 8 组、原连接布局 14 组通过 |

真实解析回归的显式运行方式（只执行 -t，不接管网络）：

~~~sh
cd src-tauri
AURA_TEST_CORE="$PWD/binaries/aura-core-aarch64-apple-darwin" \
  cargo test --lib strict_generated_config_passes_the_real_mihomo_parser -- --ignored
~~~

测试还修复了锁定 Mihomo 版本对 respect-rules 的要求：必须提供非空 proxy-server-nameserver；该解析路径也固定使用受保护组的 DoH，不新增普通直连 DNS。

正式启用前仍须实测：安装/取消授权、真实美国节点、PF 规则顺序与计数、已有连接、DNS/IPv6、物理网卡直连、内核/GUI 强制退出、服务重启、重启启动顺序、多网卡切换、系统睡眠恢复、磁盘写失败、更新和卸载恢复。隔离通过不证明所有这些已经通过，尤其不承诺系统开机到服务启动之间没有任何窗口。
