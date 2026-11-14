# 账号接口

2026-11-14：当前客户端已增加协议 2 的安装激活与独立拉取/上报凭据。下文原接口示例保留作旧版背景，不能用于部署新版后端。新版接入见 [Netboard 接入](NETBOARD_INTEGRATION_2026-11-14.md)。

AuraClash 在客户端内直接注册、登录，并自动导入账号的订阅。后台实现是 netboard 的 `aura-client-api` 分支，开启方式是 `CLIENT_API_ENABLED=1`。

## 启用

构建时设置后台地址：

```bash
AURA_API_BASE=https://sub.example.com npm run tauri build
```

- 地址必须是 `https://`。明文 `http://` 只允许本机地址。
- 没有设置时，应用不需要登录，账号相关的代码不会运行。
- 调试构建可以在运行时用同名环境变量覆盖地址。`AURA_TOKEN_STORE=file` 让令牌存到文件，测试时不碰真实钥匙串。

## 接口

所有地址都以 `/api/v1/` 开头，请求和响应都是 JSON。

| 接口 | 认证 | 作用 |
| --- | --- | --- |
| `GET config.php` | 无 | 品牌、注册开关、是否需要邀请码 |
| `GET auth/challenge.php` | 无 | 取人机验证题 |
| `POST auth/login.php` | 验证题 | 账号（用户名或邮箱）和密码换设备令牌 |
| `POST auth/register.php` | 验证题 | 注册并返回设备令牌 |
| `POST auth/forgot.php` | 验证题 | 发送重置密码邮件 |
| `GET me.php` | 令牌 | 账号、订阅、权益、公告 |
| `POST logout.php` | 令牌 | 吊销当前设备的令牌 |

令牌通过 `Authorization: Bearer` 发送。错误统一为 `{"ok":false,"code":"…","message":"…"}`：

| 状态码 | `code` | 客户端行为 |
| --- | --- | --- |
| `401` | `invalid_credentials` | 提示账号或密码错误。账号不存在时结果相同 |
| `401` | `session_invalid` | 删除令牌，回到登录页，已在运行的代理不断开 |
| `403` | `challenge_failed` | 重新取题 |
| `429` | `rate_limited` | 显示提示，响应带 `Retry-After` |
| 连不上或 `5xx` | | 保留上次的数据，显示离线状态 |

## 登录请求

```json
{
  "account": "alice",
  "password": "…",
  "challenge": "<base64 答案>",
  "device": { "id": "<32 位小写十六进制>", "name": "…", "os": "macos", "arch": "aarch64", "app": "0.2.0" }
}
```

注册请求把 `account` 换成 `username`，另外可带 `email` 和 `inviteCode`。

设备 ID 和面板协议相同，按接口地址的主机名派生。接口和订阅在同一主机时，后台会把它们识别成同一台设备。以后如果启用备用域名，要改成按固定的运营方 ID 派生，否则用户会多占设备名额。

## 人机验证

使用 Altcha 工作量证明（`PBKDF2/SHA-256`）。客户端从 0 开始尝试计数器，密码是 `nonce 字节 + 大端 4 字节计数器`，直到派生密钥以 `keyPrefix` 开头。答案是下面这段 JSON 的 base64，`challenge` 必须原样带回：

```json
{ "challenge": { "parameters": { "…": "…" }, "signature": "…" }, "solution": { "counter": 123, "derivedKey": "<十六进制>" } }
```

同一 IP 登录失败越多题越难，一道题只能用一次。工作量证明只能提高批量请求的成本。如果开放免费档，要配合邀请码或邮箱验证。

## /me.php

```json
{
  "ok": true,
  "member": { "id": "…", "username": "alice", "email": "…", "emailVerified": true },
  "subscription": { "status": "active", "url": "https://…/s.php?t=…", "expiresAt": 1798761600, "plan": { "id": "…", "name": "标准版" } },
  "entitlements": { "ads": false },
  "links": { "member": "https://…/member.php", "shop": "https://…/shop.php" },
  "notices": []
}
```

`status` 的取值是 `none`、`active`、`expiring`、`expired`、`disabled`。`entitlements.ads` 由后台决定：`active` 和 `expiring` 为 `false`，其余为 `true`。

## 客户端的约定

- **密码：** 只从登录表单传到 Rust，再经 HTTPS 发给后台，不进全局状态，不保存，不写日志。
- **令牌：** 只在 Rust 侧。macOS 存钥匙串，Windows 存凭据管理器。Linux 和安卓暂时存在数据目录下权限为 600 的 `account.token`，安卓换成 Keystore 的工作留到接入虚拟网卡时。令牌和 `account.json` 都不进备份。
- **托管订阅：** 登录后自动导入并设为当前配置，用户不能手动删除。订阅令牌被重置时自动换成新地址。
- **上报：** 登录不等于同意上报，用量上报仍然单独授权。公告走 `/me.php`，所以拒绝上报也能收到到期提醒。
- **断网：** 后台连不上时保持登录。令牌失效时只挡界面，已在运行的代理不断开。只有主动退出才停止内核、关闭系统代理并移除托管订阅。

## 测试

```bash
NETBOARD_DIR=<netboard 目录> cargo test --test account_e2e
NETBOARD_DIR=<netboard 目录> npm run test:app:account
```

第一条跑真实 netboard 和客户端的接口实现，第二条在真实应用的 WebView 里操作登录页（仅 macOS）。netboard 目录必须是包含 `public/api/v1` 的 `aura-client-api` 分支。
