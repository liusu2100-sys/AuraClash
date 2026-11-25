# 账号接口

2026-11-14：当前客户端已增加协议 2 的安装激活与独立拉取/上报凭据。下文原接口示例保留作旧版背景，不能用于部署新版后端。新版接入见 [Netboard 接入](NETBOARD_INTEGRATION_2026-11-14.md)。

AuraClash 在客户端内直接注册、登录，并自动导入账号的订阅。后台实现是 netboard，开启方式是 `CLIENT_API_ENABLED=1`（设备激活、用量上报另有两个开关，见 netboard 的 `docs/auraclash-integration.md`）。

## 启用

构建时设置后台地址：

```bash
AURA_API_BASE=https://sub.example.com,https://sub2.example.net AURA_LEASE_PUBLIC_KEY=<后台公钥> AURA_UPDATER_PUBKEY=<更新签名公钥> TAURI_SIGNING_PRIVATE_KEY=<更新签名私钥> npm run tauri build
```

- 地址必须是 `https://`。明文 `http://` 只允许本机地址。
- 可以写多个地址（逗号分开），最好是不同注册商、不同后缀的域名。**第一个是本机身份地址**：钥匙串条目和设备 ID 都按它算，以后发版不要改第一个，否则用户要重新登录、重新激活。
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
| `POST account/password.php` | 令牌 | 改密码，返回新令牌；其他设备和网页的登录全部失效 |
| `POST account/email.php` | 令牌 | 绑定或更换邮箱，要核对当前密码 |
| `POST account/verify-mail.php` | 令牌 | 重发验证邮件 |
| `POST account/redeem.php` | 令牌 | 兑换卡密 |
| `POST account/web-login.php` | 令牌 | 一次性网页登录地址（`target`：`member`、`shop`、`ticket`） |
| `GET devices/index.php` | 令牌 | 设备列表（名字、系统、版本、本月流量）和可以让出名额的设备链接 |
| `POST devices/activate.php` | 令牌 | 激活本机；名额满时带 `replaceLinkId` 让一条设备链接让出名额 |
| `POST devices/revoke.php` | 令牌 | 移除设备，字段 `id` |

`config.php` 和 `me.php` 的 `features` 列出后台支持的功能（`password`、`email`、`redeem`、`web_login`、`device_replace`、`traffic`）。没有列出的，客户端不显示入口，所以新客户端可以连旧后台。`config.php` 的 `mailEnabled` 为假时，登录页直接说明找回密码要联系客服。

令牌通过 `Authorization: Bearer` 发送。错误统一为 `{"ok":false,"code":"…","message":"…"}`：

| 状态码 | `code` | 客户端行为 |
| --- | --- | --- |
| `401` | `invalid_credentials` | 提示账号或密码错误。账号不存在时结果相同 |
| `401` | `session_invalid` | 删除令牌，回到登录页，已在运行的代理不断开 |
| `403` | `challenge_failed` | 重新取题 |
| `400` | `invalid_password` | 改密码、换邮箱时当前密码不对 |
| `429` | `rate_limited` | 显示提示，按响应头 `Retry-After` 倒计时，到时间前不能再提交 |
| 连不上或 `5xx` | | 保留上次的数据，显示离线状态 |

## 地址列表（域名被封时自动换用）

`config.php` 和 `me.php` 返回的 `endpoints` 是后台签名的地址列表：`e1.<base64url(JSON)>.<base64url(签名)>`，和有效期凭证同一把密钥，前缀不同不能互相冒充。JSON 含 `op`（运营方）、`ver`（版本，只增不减）、`iat` 和 `endpoints`（主域名在前）。实现见 `src-tauri/src/endpoints.rs`。

- 运营在后台“域名”页换主域名后，客户端下次刷新账号（约 5 分钟）就拿到新列表，存在 `account.json`，每次启动重新验签。
- 每次请求先用上次能用的地址。连不上时**同时**探测其余地址（请求公开的 `config.php`）：先直连，都不通且内核在运行时再经本地代理；谁先给出账号接口的应答就用谁，然后只向它发一次真正的请求。所以多个地址不通时不会挨个等超时。上次是经代理才连上的，下次直接先走代理。
- 返回了账号接口的 JSON 才算连上。连接失败、证书不对、拦截页都算“请求没到后台”，可以换地址；连上以后超时、断开或网关报 5xx 算“说不清到没到”：读请求照样换地址，登录、注册、激活这类写请求不重发（验证题只能用一次，重发会报错或重复提交），直接把错误交给用户重试。
- 托管订阅和用量上报地址如果属于这些地址，会换到现在能用的地址再请求。后台也按请求进来的域名生成订阅链接。
- 只认内置地址和验签通过的列表，令牌不会发给别的地址；版本比本地旧的列表不接受，防止拿旧列表（里面可能有被别人注册走的旧域名）骗客户端；`op` 不是本后台的不接受。没有验签公钥时只用内置地址。
- 退出登录不清除地址列表。设置页显示现在连的服务器。

## 客户端更新

设置了 `AURA_API_BASE` 的版本从账号服务检查更新：`/api/v1/client/update.php?target=…&arch=…&bundle=…&current_version=…&mirror=N`（Tauri 更新插件的动态接口格式，没有更新返回 204），和账号共用地址列表，域名被封也能更新。实现见 `src-tauri/src/app_update.rs`、`src/store/update.ts`。

- 更新包用运营方自己的 Tauri 签名密钥：构建时 `TAURI_SIGNING_PRIVATE_KEY` 签名，`AURA_UPDATER_PUBKEY`（对应的 .pub 内容）写进客户端验签。没设置 `AURA_UPDATER_PUBKEY` 时用 tauri.conf.json 里的公钥。
- 启动 8 秒后检查一次，之后每 6 小时一次。普通更新在开了“提醒新版本”时在概览显示横幅，可以“稍后”或“跳过此版本”；重要更新每次启动都提醒；低于后台设置的最低版本且过了强制时间，弹出关不掉的更新窗口。设置页导航有红点。
- 下载按后台给的镜像顺序尝试，验签失败或下载失败就换下一个；直连不通而内核在运行时经本地代理。都失败时引导用户去网页下载页。
- 更新插件只在 Rust 端使用，界面没有调用它的权限（`capabilities` 里不授予 `updater:*`）。
- 安装前先恢复系统代理、停内核（Windows 安装程序会直接结束进程）；安装失败会把内核重新拉起来。
- 调试构建可设 `AURA_UPDATE_DRY_RUN=1`：下载并验签后停止，不安装。
- 通用版（没设置 `AURA_API_BASE`）沿用 tauri.conf.json 里的更新地址。手机版不在应用内安装更新。

## 有效期凭证

`me.php` 返回的 `lease` 是后台用 Ed25519 签名的凭证：`v1.<base64url(JSON)>.<base64url(签名)>`，签名覆盖 `v1.<base64url(JSON)>`。JSON 含 `mid`（会员）、`dev`（设备 ID）、`st`（订阅状态）、`allow`（是否允许使用托管订阅）、`exp`（套餐到期）、`iat`（签发时间）和 `until`（最晚可用时间）。实现见 `src-tauri/src/lease.rs`。

- 验签公钥优先用构建时的 `AURA_LEASE_PUBLIC_KEY`（标准 base64）；没有时首次登录从 `config.php` 的 `leasePublicKey` 记下，存进系统钥匙串。两者都没有时不按凭证检查，只看后台返回的状态。
- 凭证不属于本账号或本设备、验签失败、`allow` 为假、本机时间到了 `until`、或者本机时间早于签发时间或以前见过的时间超过 5 分钟：停止正在用托管订阅的代理，删除托管订阅，界面显示原因（`accessBlock`）。用户自己导入的配置不动。
- **防止停住或回调时间：** 本机记着“见过的最晚时间”，它取本机时间、凭证签发时间和累计运行时长（单调时钟）中最晚的。到期按它和本机时间中较晚的算，所以把系统时间停住或每次启动前调回去，离线宽限最多也只能用到“累计运行这么久”。
- **强制更新：** 凭证里的 `minv`（最低版本）和 `minat`（强制时间）由后端执行：本机版本更旧且过了强制时间时，停掉并拒绝启动托管订阅的代理，界面显示原因；订阅不删，更新后直接可用。没到强制时间只提醒。要求写在签名的凭证里，屏蔽更新接口绕不过去。
- 连不上后台只算离线：在 `until` 之前照常使用，界面显示“离线可用至”（`usableUntil`）。续费或恢复联网刷新后，托管订阅自动重新导入。

## 流量保护

`me.php` 的 `traffic` 是账号订阅今日、本月的流量（上传加下载，所有 AuraClash 设备合计）和限额，上报接口的应答里也带最新的。实现见 `src-tauri/src/traffic.rs`、`src/components/account/traffic.tsx`。

- `enabled` 为真时，账号订阅至少上报流量合计（级别 `total`），用户不能关；节点、应用、分类、域名这些明细仍由用户决定。注册页、登录页、授权对话框和流量统计页都写明。自己导入的订阅不受影响。
- 每 20 秒读一次本机今天的实时用量，把后台还不知道的部分加进去：`max(0, 本机 - 后台记的本机部分)`。所以用完后几十秒内就能暂停，不用等 5 分钟一次的上报。
- `action` 为 `notice` 只提醒；为 `pause` 时停掉正在用账号订阅的代理并拒绝启动，订阅不删，到重置时间自动恢复。签名凭证里的 `tpu`（暂停到什么时候）是同一个结论，改本机缓存绕不过去。
- 合计的起点记在 `PanelLink.metered_from`：刚登录导入的从当前小时算起；改授权级别不重新起算。以前明确拒绝过的改为只报合计，从下一个整点开始，不补报。
- 内核每 250 毫秒看一次连接表，存活更短的连接归不到节点上，不计入合计，所以统计值会略小于真实值。
- 流量统计页“清空”时，账号订阅最近 8 天的每小时合计留在内核里（`metered`，没有明细，界面上查不到）。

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

- **密码：** 只从表单传到 Rust，再经 HTTPS 发给后台，不进全局状态，不保存，不写日志。登录页只记住上次的用户名。
- **网页：** 用户中心、购买页用系统浏览器打开一次性登录地址（`src/lib/external.ts`、`account_web_url`），账号令牌不进网址。应用里不要用 `window.open`：没有新窗口处理，Mac 上点了没反应。
- **锁：** `AccountState::trusted()`、`status()` 自己会锁 `inner`，持有 `inner` 时不要调用，否则会把自己锁死（`configure_fetch` 犯过这个错，账号版一导入订阅就卡死）。
- **令牌：** 只在 Rust 侧。macOS 存钥匙串，Windows 存凭据管理器。Linux 和安卓暂时存在数据目录下权限为 600 的 `account.token`，安卓换成 Keystore 的工作留到接入虚拟网卡时。令牌和 `account.json` 都不进备份。
- **托管订阅：** 登录后自动导入并设为当前配置，用户不能手动删除。订阅令牌被重置时自动换成新地址。
- **上报：** 账号订阅在流量保护打开时至少上报流量合计，明细单独授权；没开流量保护时可以全部关掉。公告走 `/me.php`，所以不上报明细也能收到到期提醒。
- **公告：** 账号公告和订阅自带的公告都进顶栏铃铛的公告中心，未读的计数。带 `popup: true` 或 `error` 级别的未读公告逐条弹窗，点“知道了”算已读，不再弹；窗口不可见或有其他对话框时排队等待。到期提醒（ID 以 `exp-` 开头为即将到期、`expd-` 为已到期）另外在概览页显示横幅，带续费按钮；已到期会弹窗一次。实现见 `src/components/Notices.tsx`。
- **断网：** 后台连不上时保持登录。令牌失效时只挡界面，已在运行的代理不断开。只有主动退出才停止内核、关闭系统代理并移除托管订阅。

## 测试

```bash
NETBOARD_DIR=<netboard 目录> cargo test --test account_e2e
NETBOARD_DIR=<netboard 目录> npm run test:app:account
```

第一条跑真实 netboard 和客户端的接口实现，第二条在真实应用的 WebView 里操作登录页（仅 macOS）。netboard 目录必须是包含 `public/api/v1` 的 `aura-client-api` 分支。
