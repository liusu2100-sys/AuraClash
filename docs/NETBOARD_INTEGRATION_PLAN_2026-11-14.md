# AuraClash × Netboard 对接分析与二次开发方案

日期：2026-11-14。范围：当前代码、已有 API 工作区、数据库结构和本地隔离测试；本次未修改后台源码、配置或业务数据，未部署。

## 1. 结论

Netboard 适合继续作为 AuraClash 的运营后台。会员、套餐、卡密、订单、子订阅、设备链接、节点池和用量接收已经具备，无需再建立一套会员或订阅系统。

推荐路线是：**以指定目录的最新工作区为主线，移植已有客户端 API，再让 API 返回本安装实例的设备专属订阅。** 客户端负责交互与代理运行；后台负责账号、权益、设备授权和订阅生成。

当前不能只配置一个后台地址就视为完整对接：指定工作区没有客户端账号 API；另一个工作区中的 API 仍按旧规则返回共用订阅地址，与最新设备链接规则不一致。

首版目标：注册/登录 → 查看权益 → 领取本机专属订阅 → 拉取节点并连接 → 网页购买/续费 → 客户端同步权益 → 自愿授权用量上报。原有第三方客户端继续使用现有订阅入口。

## 2. 本次检查到的版本和能力

### 2.1 三个工作区

| 项目 | 路径 | 当前状态 | 对接意义 |
| --- | --- | --- | --- |
| AuraClash | /Users/tangjin/IdeaProjects/Claudelib/AuraClash | dev，HEAD 71cce4a，有此前优化的未提交变更 | 已有原生账号、托管订阅、面板协议实现 |
| Netboard 当前后台 | /Users/tangjin/IdeaProjects/antigravitylib/phplib/netboard | stage0-1-optimizations，HEAD ca06be4，检查时有 130 条工作区变更 | 应以此工作区的实际代码作为集成基础，HEAD 不能代表全部代码 |
| Netboard 已有 API | /Users/tangjin/IdeaProjects/antigravitylib/phplib/netboard-client-api | aura-client-api，HEAD 8ba11ba，工作区干净 | 可复用的账号 API 来源，业务结构较旧 |

不要直接切换指定后台到 aura-client-api，也不要用该分支覆盖当前目录。当前后台包含设备链接、绑定和节点池等更新；API 分支还包含当前后台明确不采用的“凭链接认领订阅”方向。

### 2.2 能力对照

| 能力 | 当前后台 | 已有 API / AuraClash | 处理方式 |
| --- | --- | --- | --- |
| 会员注册、登录、密码恢复 | 网页业务已具备 | API 分支和客户端已具备 | 移植并适配最新会员服务 |
| 套餐、卡密、订单、续期 | 已具备 | 客户端可打开会员中心/商店 | 首版复用网页交易流程 |
| 支付 | 当前文档流程为人工对账、后台确认 | 未发现完整原生支付闭环 | 首版明确人工确认边界 |
| 会员与订阅关系 | members 是账号，users 是子订阅；一会员一子订阅 | API 已按 member_id 查询 | 保留现有模型 |
| 历史订阅转账号 | 管理员核验后绑定 | 旧分支另有认领实现 | 保留管理员绑定，不移植链接自助认领 |
| 配置下发 | SubscriptionPull；支持转换、ETag/304、设备链接 | AuraClash 已能拉取并转换 | 直接复用，不另写节点接口 |
| 设备名额 | 共用链接活跃设备与设备专属链接两套机制 | client_sessions 是第三套登录会话记录 | 建立安装实例与设备链接的明确关联 |
| 设备链接绑定 | 客户端族/平台 + 网络；含更新机会 | 尚未关联登录会话的 device_id | 为托管设备补充授权校验和换网规则 |
| 节点池 | 已具备推送、配置生成及子订阅复用 | 客户端只消费最终配置 | 不把节点池管理逻辑放到客户端 |
| 公告、到期提醒 | 已具备 | API 的 /me 已返回 notices | 拒绝上报仍可收到公告 |
| Aura 用量上报 | aura_report.php 已具备，支持设备链接令牌 | 客户端已有独立授权和上报 | 保留协议并强化授权上下文 |
| 账号 API 开关 | 当前缺少路由、服务和配置开关 | API 分支有 CLIENT_API_ENABLED | 补齐后才能连接当前后台登录 |

当前 composer.json 要求 PHP >=8.3，本机验证环境是 PHP 8.5.12。不要沿用旧文档中的 PHP 8.1 部署基线。

## 3. 必须优先解决的问题

### P0-1：账号 API 存在于另一个工作区，尚未进入当前后台

当前目录没有 public/api/v1 和 src/Client；Database 也没有 clientSessions()。但是 Migrator 已保留第 11 号客户端会话迁移，并继续扩展到第 14 号链接绑定迁移。

这属于“部分基础已预留、服务尚未接入”，不能通过设置 CLIENT_API_ENABLED=1 自动补齐。

方案：移植 API 入口、ClientApi、ClientChallenge、ClientSessionManager、ClientSessionRepository 及配置；适配当前 HttpException、Passwords 和会员业务。**保留现有迁移 1～14，新增结构使用 15 及之后的编号。** 不复制旧 Migrator 覆盖当前版本。

### P0-2：旧 /me 返回共用链接，会与当前设备链接模式冲突

已有 ClientApi::profile() 调用 Web::subscriptionTokenUrl()，返回父子订阅的共用地址；没有为当前安装选择 device_link。当前后台新建的部分订阅默认停用共用链接。

实际后果：用户可以成功登录并看到 active，但拉取到的是“共用链接已停用”的提示配置。SubscriptionPull 的部分失效状态会返回 HTTP 200 的提示配置，所以仅检查状态码不能判定服务可用。

方案：登录会话绑定安装实例；显式激活设备后，/me 仅返回该安装已授权的专属链接。套餐有效、设备已授权、订阅配置可用分别建模，不用一个 active 代替全部状态。

### P0-3：设备会话、设备链接和旧设备指纹尚未统一

当前 client_sessions 的唯一键是会员与设备 ID，只处理登录令牌；DeviceLinks 限制的是已签发链接数量；共用链接又按旧设备登记规则限额。单纯增加 client_sessions 不会占用或约束套餐设备名额。

特别需要处理预生成链接：后台可能已经按套餐上限生成了全部链接。客户端首次登录再 add() 会直接报满；也不能把“没拉取过的链接”视为无人持有并自动抢占。

方案：增加安装与链接关联，支持管理员明确保留给 AuraClash 的空闲名额；已有对外分发链接保持原归属。额度检查、选取/创建链接、写入关联必须在同一数据库事务内完成，并保证重复请求幂等。

### P0-4：客户端识别和换网策略需要适配

AuraClash 当前订阅 UA 为 clash.meta mihomo/1.19 AuraClash/0.2.0。实际调用当前 DeviceInfo::clientIdentity() 得到 clash.meta|，没有平台。

仅改成当前 X-Aura-Client 文本也不完整：AuraClash/0.2.0 (macos; aarch64) 被解析为 auraclash|，而 Windows 文本可以被识别。建议统一为包含明确 Platform/macos 等标记的订阅 UA，同时保持 ClientDetector 正确选择 Mihomo 配置。

UA 和 X-Aura-Device 都可伪造，只能作为标识。已认证接口必须把会话中的设备 ID 与请求对应；托管订阅拉取还应使用专属拉取凭据与安装关联校验，不能把 32 位 ID 当作认证秘密。

建议首版对托管链接仍保留现有网络约束，并提供明确的换网放行入口和错误提示；后续可按产品策略增加经认证的移动设备换网方式。不要为所有设备链接全局关闭现有绑定规则。

### P1-1：设备 ID 按域名派生，跨域会成为两台设备

AuraClash 的 derive_device_id() 使用本机随机密钥与 URL 主机名。账号域名和订阅域名相同可保持一致；若分别使用 api.example.com 与 sub.example.com，或以后切备用域名，就会得到不同 ID。

首版建议同一 HTTPS 主机部署 API、订阅和上报。协议增加稳定 operatorId，为未来切域名保留空间。切换派生算法时必须迁移既有安装关联，不能突然启用新 ID 导致用户重复占位；不同运营方仍应使用不同 ID。

### P1-2：上报入口没有保留设备链接的完整授权上下文

aura_report.php 能解析设备链接令牌，但解析后只保留 user，未继续校验该 link 与安装实例的关联。当前小时数据按整小时快照覆盖；重复上报不会简单累加，但旧请求晚到可能覆盖新快照。

方案：保留 link/session/installation 上下文；兼容原面板协议，同时为新客户端引入受限上报凭据、快照序号和凭据吊销。校验归属后再接受数据，乱序快照不能回退；按 basic 降级时继续清除该设备的历史域名维度。

用量报告是客户端自报，适合统计、诊断和运营观察，不能作为可信计费或强制流量封禁的唯一依据。严控配额需要节点侧的认证、计量和凭据吊销能力。

### P1-3：退出账号、封禁设备与节点断流是不同操作

当前后台注销只吊销账号会话。AuraClash 主动退出会停止内核、关闭系统代理并移除托管订阅；检测到会话失效时则要求重登，但正在运行的代理继续运行。

设备链接被吊销也只能阻止后续拉配置，已经下载的共享节点凭据未必失效。对接验收必须分别验证：账号令牌、订阅链接、本机代理状态、节点侧凭据。

首版建议：普通退出保留设备登记和名额；“移除此设备”同时吊销其会话、托管链接及上报凭据并释放名额。离线保留最后有效配置；明确到期、停用和封禁时按统一产品策略处理本机运行状态。客户端停机只能约束本应用，不等于节点侧强制断流。

### P1-4：后台的几种“流量”含义不同，不能合并成套餐实际用量

SubscriptionPull 记录的 bytes 是配置响应正文长度，304 为 0，属于订阅文件下发量；Aura 上报才是该客户端观察到的代理用量。Subscription-Userinfo 还可能来自上游账号共享流量，或按上游使用比例展示子订阅额度，也可能被隐藏。

当前 SubscriptionAccessPolicy 明确将流量额度、每日下载量、每小时/每日次数作为参考，不据此拦截；主要执行有效期、启停、设备和防失控频率检查。首版应按“时长 + 设备数”表达服务权益，不承诺已经具备每会员真实流量计费。

客户端展示时分别标明本机统计、后台汇总和上游额度，不能把共享上游剩余量当作该会员专享剩余量。若以后售卖严格按 GB 扣费的套餐，应单列节点侧计量与授权改造项目。

## 4. 推荐架构

    AuraClash UI
        → Rust AccountClient → /api/v1 → 会员 / 登录会话 / 套餐权益
        → Rust 配置拉取     → /s.php   → 安装授权 / 设备链接 → SubscriptionPull
        → AuraCore          → 实际代理连接
        → 独立上报授权      → aura_report.php → 用量观察数据

    浏览器 → 会员中心 / 商店 / 卡密兑换 / 订单
                     → 现有 GrantService → 原子更新子订阅和权益

三种凭据分别承担不同职责：

| 凭据 | 用途 | 首版处理 |
| --- | --- | --- |
| 账号 Bearer | /me、设备管理等账号操作 | 复用 nbc_ 随机令牌，后台只存哈希，客户端原生安全存储 |
| 设备订阅凭据 | 拉取某一设备的配置 | 复用专属设备链接并关联安装；新托管设备增加拉取凭据校验 |
| 上报凭据 | 写该安装的用量数据 | 先兼容设备链接协议，再增加独立 scope 与吊销策略 |

已有账号令牌是 90 天滑动有效期，同一会员同一设备重新登录会替换旧令牌，修改密码可使旧令牌失效。首版可以沿用，不必为对接先改成 JWT 或完整 OAuth 系统；需要补充的是设备授权和生命周期。

## 5. 接口方案

### 5.1 复用的 v1 接口

| 方法与路径 | 用途 | 适配要求 |
| --- | --- | --- |
| GET /api/v1/config.php | 品牌、注册规则 | 增加 operatorId、capabilities、最低客户端版本 |
| GET /api/v1/auth/challenge.php | ALTCHA 工作量证明 | 保留一次性使用、过期和限流；不是硬件可信证明 |
| POST /api/v1/auth/register.php | 注册 | 复用当前邀请、邮件和会员规则；无套餐时不分配设备名额 |
| POST /api/v1/auth/login.php | 登录 | 账号会话不等同于订阅设备授权；返回设备状态 |
| POST /api/v1/auth/forgot.php | 找回密码 | 保持统一响应、限流与现有邮件配置 |
| GET /api/v1/me.php | 会员、订阅、设备、公告 | 读取已绑定链接；刷新不得新建链接或消耗名额 |
| POST /api/v1/logout.php | 注销当前会话 | 保留安装关联；允许用户随后重新登录 |

### 5.2 建议增加的接口

以下均为待实现设计，当前代码中不存在。

| 方法与路径 | 用途 | 关键约束 |
| --- | --- | --- |
| POST /api/v1/devices/activate.php | 激活当前安装，领取托管订阅 | 账号认证；同设备幂等；事务内检查套餐及名额 |
| GET /api/v1/devices/index.php | 查看本账号设备和链接占位 | 只返回本人数据；不暴露其他设备的订阅凭据 |
| POST /api/v1/devices/revoke.php | 移除本人设备 | 校验归属；吊销关联凭据；释放托管名额 |
| POST /api/v1/devices/network-grant.php | 申请本设备换网机会 | 复用现有自助次数、冷却和审计规则 |

首版购买、卡密兑换、订单和工单仍打开现有网页。普通网页链接不会自动获得原生账号登录态，首版允许用户在网页登录；若后续要单点登录，使用短期一次性票据，不能将 nbc_、密码或订阅令牌拼入商店 URL。

### 5.3 /me 的增量响应示例

保留现有 member、subscription、entitlements、links、notices 字段；以下为建议扩展：

    {
      "ok": true,
      "operatorId": "stable-operator-id",
      "member": { "id": "m_1", "username": "alice", "emailVerified": true },
      "subscription": {
        "status": "active",
        "url": "https://sub.example.com/s.php?t=<this-device-token>",
        "expiresAt": 1798761600,
        "revision": "opaque-revision",
        "plan": { "id": "plan_1", "name": "标准版" }
      },
      "device": {
        "id": "<operator-scoped-install-id>",
        "status": "active",
        "linkId": "link_1",
        "used": 1,
        "limit": 2,
        "activationRequired": false
      },
      "entitlements": { "ads": false, "proxyAllowed": true },
      "links": { "member": "https://sub.example.com/member.php", "shop": "https://sub.example.com/shop.php" },
      "notices": []
    }

subscription.status 继续使用 none / active / expiring / expired / disabled。设备状态单独表达 activation_required / active / revoked / limit_reached / network_blocked，避免破坏现有套餐状态枚举。

proxyAllowed 表示后台授权结论，不保证本机已成功取得配置或节点可连接。ads 沿用现有广告权益含义，不用它判断能否连接。

无订阅或待激活时 url 为 null。现有客户端遇到 null 会移除托管订阅，因此必须先适配新状态机，再开启该响应；不能把“待激活”“临时网络错误”“确实撤销授权”混为同一种状态。

错误约定：401/session_invalid 仅表示账号会话失效；403 表示停用、设备撤销或换网受限等业务拒绝；409/device_limit 表示无名额；429 带 Retry-After；网络失败及 5xx 保留已知状态。登录错误的 401/invalid_credentials 只在登录场景展示，不误触发全局会话清理。

托管配置响应建议增加明确的订阅状态和原因元数据，并由客户端检查；保留通用客户端现有提示配置行为。新增头名称、枚举和 304 下的行为需写入双方协议，不能各自约定。

## 6. 数据模型与设备分配

建议新增独立 client_installations 关联，字段至少包括：id、member_id、user_id、device_id、device_link_id、status、created_at、last_seen_at；需要独立拉取/上报凭据时只保存其哈希。

约束建议：同一子订阅与 device_id 至多一条有效关联；同一 device_link_id 至多归属一个安装。登录会话继续保留自己的过期和撤销记录，不把所有状态塞进 client_sessions。

激活事务按顺序执行：

1. 用 Bearer 取得会员与会话绑定 device_id，检查会员、订阅、有效期和归属。
2. 如果该安装已有有效关联，返回现有链接，不新增占位、不重置绑定。
3. 只选取明确保留给托管客户端的未分配名额；已分发的第三方链接不得被自动领取。
4. 没有可用预留名额时，仅在总链接额度允许的情况下创建；否则返回 device_limit。
5. 同一写事务提交链接和关联，依靠唯一约束解决并发重复激活；请求重试返回同一结果。

当前 DeviceLinks::add() 的额度查询在 insert() 事务之外。新增激活服务不能照搬这个顺序，应将“检查额度 + 分配 + 关联”纳入同一事务；既有管理入口也应共用该服务防止并发超配。

max_devices=0 不代表无限创建链接，现有 DeviceLinks 还有最多 50 条的保护上限。API 必须返回有效额度及其语义，不能直接让客户端把 0 当作无限。

套餐降级仍按现有规则先处理多余设备，不自动随机踢掉正在用的设备；套餐升级、续期保持安装关联与专属链接稳定。节点池切换仅更新配置来源，不能重新占设备位。

## 7. 客户端改造清单

| 文件/模块 | 需要改动的内容 |
| --- | --- |
| src-tauri/src/account.rs | 解析能力与设备状态；登录后激活；/me 同步；区分会话、套餐、设备、离线状态；处理订阅 revision |
| src-tauri/src/panel.rs | 账号与订阅统一安装身份；兼容 operatorId 迁移；上报凭据和序号；保留独立授权及撤销保护 |
| src-tauri/src/profiles.rs | UA 平台识别；托管拉取凭据；校验订阅状态元数据；正确处理 304 和凭据轮换 |
| src-tauri/src/commands.rs | 托管配置更新先验证再替换；失败回滚；撤销授权与停止运行按统一策略处理 |
| 账号页面与配置页面 | 展示无套餐、待激活、名额已满、被撤销、换网受限、离线；提供设备管理和会员中心入口 |
| 构建配置/发布脚本 | 运营版必须显式提供 AURA_API_BASE；检查 HTTPS、operatorId、能力版本；避免漏配后静默变成免登录版 |
| docs/ACCOUNT_API.md、docs/PANEL_PROTOCOL.md | 写清新版状态、错误、凭据、隐私授权、退出和迁移约定 |

账号令牌继续留在 Rust 层。账号 Bearer 不能随着订阅 URL、重定向或备用域名发送给任意主机。跨主机订阅使用该资源自身的授权凭据，并受运营方配置约束。

当前 macOS/Windows 已有系统凭据存储；Linux/Android 仍存在文件存储路径。若首版只面向桌面，应明确平台范围；Android 正式运营前还需补 Keystore 与实际 VPN/TUN 验收。

用量授权继续独立：登录和下载订阅不代表同意流量明细上报。当前后台即使未收到用量报告，也可因订阅拉取记录设备、IP、UA 等访问元数据，产品说明应与实际行为一致。

此前优化已将授权起点限制在授权后的下一个完整小时，后台已允许 hours=[]，两者兼容。无需为了兼容而恢复上传授权前的整点数据。

## 8. 后台移植清单

| 处理 | 来源/目标 | 注意事项 |
| --- | --- | --- |
| 复用 | public/api/v1 下的 7 个入口 | 使用当前 bootstrap 与安全响应约定 |
| 复用并适配 | src/Client/ClientApi.php | 用当前会员服务，按会话设备返回专属链接 |
| 复用并适配 | ClientChallenge.php、ClientSessionManager.php | 保留一次性挑战、哈希存储、密码变更失效；补设备关联 |
| 复用 | ClientSessionRepository.php、Database 注册 | 第 11 号表已在当前迁移中，不重复重编号 |
| 适配 | AccountService、Api、ApiError | ApiError 接入当前 HttpException 体系；不恢复按任意 RuntimeException code 对外暴露错误的旧约定 |
| 适配 | MemberAuth、CaptchaService | 旧实现依赖 credentialStamp 和 ALTCHA_LEVELS 的公共访问；当前为 private，需抽共享服务或受控接口 |
| 新增 | 安装/激活服务、关联仓库与迁移 >=15 | 所有分配入口共用事务、配额与归属检查 |
| 增强 | SubscriptionPull、DeviceLinks、LinkBinding | 托管安装凭据、UA 兼容、统一错误和轮换策略 |
| 增强 | aura_report.php、PanelService、AuraUsageRepository | 保留设备链接上下文；上报归属、乱序、撤销和隐私降级 |
| 保留 | 当前会员网页、密码哈希、订单/库存/发放流程 | 不为了 API 接入回退现有网页和安全优化 |
| 不移植 | 旧 SubscriptionClaim 和凭链接自助认领相关行为 | 当前后台已明确禁止该模式，拥有链接不证明订阅所有权 |

现有注册/找回密码共享逻辑可以逐步抽取，但必须与网页进行同一套回归验证。对接不要求把整个商业系统重新分层。

## 9. 实施阶段和交付物

以下为单人开发的粗估，不含真实支付通道开发、节点侧计量改造及移动端 VPN 工程，实际取决于现有未提交变更的稳定程度。

| 阶段 | 工作内容 | 交付与完成条件 | 粗估 |
| --- | --- | --- | --- |
| S0 基线固定 | 保存当前两个项目变更快照；确定同域、设备政策、兼容策略 | 可还原快照、接口约定、隔离集成环境 | 0.5～1 天 |
| S1 账号 API | 在最新后台移植并适配已有 API | 网页与 API 注册/登录/改密/找回回归通过 | 1～2 天 |
| S2 设备授权 | 关联模型、激活/查询/撤销、事务配额、专属链接 | 并发不超额；无共用链接泄漏；不抢第三方设备位 | 2～3 天 |
| S3 客户端联调 | 身份、状态机、UA、托管拉取、配置回滚、续期同步 | 真实客户端完成注册至连接和续期；错误状态可恢复 | 2～3 天 |
| S4 上报与生命周期 | 上报授权上下文、乱序、撤销、换网、域名兼容 | 独立授权、降级清理、撤销和重试验收 | 1～2 天 |
| S5 灰度发布 | 部署、历史账号绑定、测试账号灰度、回滚演练 | 公网 HTTPS 与真实设备验收，形成发布记录 | 1～2 天 |

完整首版约 7.5～13 个工作日；已有代码和本地测试可以减少探索成本，不能抵扣设备授权与真实环境验收。

推荐先交付 S1～S3。支付继续复用现有网页人工对账，节点池管理继续留在后台；等真实账号和设备闭环稳定后，再扩展原生交易或更严格的节点侧授权。

## 10. 验收矩阵

| 场景 | 必须验证的结果 |
| --- | --- |
| 新注册，无套餐 | 能登录看公告和购买入口；不占设备链接名额，不显示为可连接 |
| 购买/兑卡开通 | 现有 GrantService 发放后 /me 更新；本机激活拿到专属链接 |
| 重复登录、重复激活、频繁 /me | 同设备不重复占位；旧会话按既有规则失效；/me 不创建链接 |
| 并发激活最后一个名额 | 多进程真实 SQLite 测试；最多一个新安装成功，总额不超限 |
| 预生成链接已满 | 不自动抢占已分发链接；明确提示管理员预留或用户释放名额 |
| 越权操作 | 不能枚举、撤销或取得别人的设备链接和上报凭据 |
| 换网、IPv6、客户端升级 | UA 识别正确；按预期放行/拒绝；换网机会有次数和审计 |
| 链接轮换、设备撤销 | 旧 URL/会话/上报凭据分别失效；客户端同步恢复或停止 |
| 到期、停用、续费、套餐降级 | 状态准确；HTTP 200 提示配置不误判可用；续费不重复占位 |
| 后台超时、5xx、304 | 不清空有效账号状态；配置原子更新；304 元数据与凭据一致 |
| 密码变更和注销 | 旧会话失效；普通注销与移除设备的额度行为符合约定 |
| 用量未授权/撤销/基础授权 | 无未经许可的用量明细；空小时正常；基础授权无域名；撤销不接受在途结果 |
| 重复、乱序、伪造上报 | 不重复累加，不回退新快照，不能写其他安装数据 |
| 历史第三方客户端 | 原设备链接、绑定、二维码、换网、转换、ETag 行为不回退 |
| 公网与真实节点 | 从真实客户端验证 DNS、TLS、PHP-FPM、Bearer 转发、订阅、连接和上报；单独记录节点侧封禁边界 |

## 11. 本次已完成的验证及证据

### 11.1 定向单元测试

- 当前 Netboard：AuraUsageTest、DeviceLinksTest、LinkBindingTest、SubscriptionPullTest、AltchaCaptchaTest，共 **72 tests / 383 assertions，通过**。
- 现有 API 工作区：ClientApiTest，共 **20 tests / 126 assertions，通过**。
- 以上是两个不同工作区的定向测试，不是“合并后整套系统全部通过”。

执行命令分别为：

    php vendor/bin/phpunit --colors=never --cache-directory /private/tmp/netboard-integration-review-cache --do-not-cache-result --filter 'AuraUsageTest|DeviceLinksTest|LinkBindingTest|SubscriptionPullTest|AltchaCaptchaTest'
    php vendor/bin/phpunit --colors=never --cache-directory /private/tmp/netboard-api-review-cache --do-not-cache-result --filter ClientApiTest

### 11.2 两条真实本地集成链路

仅复制 src/config/bin/public/templates/vendor 和 composer 文件到临时目录；不复制 .env、数据库或业务数据。使用测试独立 SQLite，MAIL_ENABLED=0，Telegram 禁用，所有服务仅运行于回环地址，未修改系统代理。

| 测试 | 使用的后台快照 | 结果 | 证明范围 |
| --- | --- | --- | --- |
| account_e2e | 干净的 aura-client-api 工作区代码 | 1 passed，16.90s | 真实 PHP + Rust：挑战、注册、登录、会话替换、取订阅、注销、改密码失效、网络错误 |
| panel_e2e | 用户指定当前后台的工作区代码 | 1 passed，5.11s | 真实 AuraCore 环回代理流量 → 配置拉取/发现上报地址 → PHP 接收 → SQLite 核对；基础授权不落域名 |

日志：[账号集成](netboard-integration-2026-11-14/account-e2e.log.txt)、[当前后台面板集成](netboard-integration-2026-11-14/panel-e2e.log.txt)。

首次受限环境因禁止监听回环端口而失败；在允许本机回环监听的环境中复测通过。不是跳过测试，也不是连接线上后台。

**尚未验证：** 账号 API 移植到最新后台后的整合链路、真实应用 WebView 与最新后台的完整交互、公网部署、真实付费、真实远端代理节点、节点侧强制封禁。当前本地通过不能代替这些验收。

### 11.3 关键代码定位

- 当前后台：src/Subscription/SubscriptionPull.php:52、:95、:195、:245；src/Subscription/DeviceLinks.php:72；src/Subscription/LinkBinding.php:89；src/Subscription/DeviceInfo.php:180。
- 当前后台：src/Storage/Migrator.php:567、:599、:627、:640；src/Http/HttpException.php:19；public/aura_report.php；src/Aura/PanelService.php:64；src/Storage/AuraUsageRepository.php:18。
- 计量语义：src/Subscription/SubscriptionPull.php:167；src/Subscription/SubscriptionAccessPolicy.php:17；src/Subscription/SubscriptionUserinfo.php 的 forClient()。
- API 工作区：src/Client/ClientApi.php:174；src/Client/ClientSessionManager.php:19、:34、:66；src/Http/Api.php:61；tests/Unit/ClientApiTest.php。
- AuraClash：src-tauri/src/account.rs:188、:471、:500；src-tauri/src/panel.rs:119；src-tauri/src/profiles.rs:9；src-tauri/tests/account_e2e.rs；src-tauri/tests/panel_e2e.rs。

## 12. 发布与回滚约束

先固定最新工作区快照，再在隔离集成目录开发，保留第三方客户端回归环境。API 默认关闭，设备激活使用单独功能开关；新增结构采取兼容性增加，旧字段和旧入口保持可用。

上线前用当前数据库副本验证迁移 11～14 到新增版本，不在正式库上试错。备份应采用能保证 SQLite/WAL 一致性的现有备份流程，并验证恢复。

灰度时先启用支持新能力的测试客户端和少量账号；最低版本与 capabilities 配套校验，不允许旧客户端继续取得错误的共用链接。账号与订阅首版使用同域 HTTPS；Web 根目录只指向 public，验证 PHP-FPM 能取得 Authorization 头，日志脱敏订阅令牌和账号凭据。

出现问题时关闭新设备激活和新 API 功能，保留既有第三方链接服务；代码回滚到与新增结构兼容的版本，不用旧迁移器改写数据库版本。若必须恢复数据库，应先停止写入并单独处理上线后新增订单、设备关联等数据，不能直接覆盖丢失业务。
