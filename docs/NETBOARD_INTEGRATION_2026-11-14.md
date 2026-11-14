# 当前 Netboard 工作区接入

对应后台：`/Users/tangjin/IdeaProjects/antigravitylib/phplib/netboard`。完整的灰度与回滚说明在该项目 `docs/auraclash-integration.md`，不要用旧 `netboard-client-api` 工作区覆盖当前后台。

## 构建

```sh
AURA_API_BASE=https://sub.example.com npm run tauri build
```

后台新增 `CLIENT_API_ENABLED`、`CLIENT_DEVICE_ACTIVATION_ENABLED`、`CLIENT_USAGE_REPORT_ENABLED`，均默认关闭。先部署迁移 15 并备份，再为测试账号打开前两个开关；上报还需第三个开关和后台 `AURA_REPORT_ENABLED`。客户端默认 basic，不自动弹窗，可手动关闭或选择 full，保留已有明确选择。

首版 API、订阅、上报同域 HTTPS。普通网页购买/续期仍要求网页登录，原生账号令牌不传给浏览器。不配置 `AURA_API_BASE` 的构建保留无账号方式。

## 协议 2

- 登录/注册提交 `protocol: 2`，所有认证请求带与本机安装一致的 `X-Aura-Device`。
- `/me` 只读，不占名额。首次有效套餐通过 `devices/activate.php` 激活；名额满时不得抢占已有外部链接，由后台明确预留名额。
- 配置 URL 为 `/api/v1/subscription.php?i=<installationId>`，URL 本身不是可分享给第三方客户端的订阅。
- `nbc_` 仅账号操作，`nbp_` 仅拉取，`nbr_` 仅上报。秘密仅在 Rust 安全存储，不进前端、URL、日志或备份。
- 管理员重置/移除或用户改密后，重新激活轮换秘密，超时重试复用已持久化的新秘密。
- 上报序号发送前安全持久化，后台拒绝乱序回退。旧面板协议仍用于普通非托管订阅。

## 客户端行为

设置页增加本机状态、设备列表、激活、移除和换网入口。普通退出保留名额；移除本机释放名额并退出。

启动、窗口恢复、手动和约 5 分钟抖动刷新同步权益。订阅 revision 变化再更新配置；304 复用原文件。新配置/地址验证失败保留旧文件和地址。

到期、停用或明确移除停止本应用正在使用的托管代理，但保留配置便于恢复；断网保留缓存和运行中的代理。只有 `session_invalid` 要求重新登录。切域名、Android Keystore/VPN、真实远端节点断流不是本次已验收能力。

## 本地验收

```sh
npm run build
npm test
cd src-tauri
NETBOARD_DIR=/path/to/netboard cargo test --locked --offline
cargo clippy --locked --offline --all-targets -- -D warnings
cd ..
NETBOARD_DIR=/path/to/netboard npm run test:app:account
```

真实应用测试使用独立 identifier、临时 HOME 和后台数据库，并复用本地 SOCKS 测试夹具；新连接按钮测试仅在隔离 debug 构建中模拟系统代理接管，不改动本机代理或启用 TUN。它验证真实 WebView、内核与最新后台，不证明公网部署、真实支付或远端节点服务质量。真实钥匙串测试默认 ignored，不能把文件模式测试当作钥匙串验收。独立连接会话与计时见 [代理连接交互与验收](CONNECTION_SERVICE.md)。
