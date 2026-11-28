# 严格隔离

开启后，这台电脑的公网流量只能经所选节点，由系统服务强制执行：代理断了就断网，不会悄悄直连。
来源方案是《Mihomo 跨平台网络隔离集成方案》，本文说明 AuraClash 里怎么实现、做到了哪一步。

## 现在的状态

| 部分 | 状态 |
|---|---|
| 共用引擎、客户端协议、界面 | 已完成 |
| Linux 服务（nftables、TUN、策略路由，随 deb 安装） | 已完成，自动测试通过，等真机验收 |
| Windows 服务（过滤平台 WFP，由程序请求提权后安装） | 已完成，自动测试通过，等真机验收 |
| macOS 服务（PF、utun，用管理员密码安装，不需要 Developer ID 证书） | 已完成，自动测试通过，等真机验收 |

没有服务时界面写明原因（开发版不带服务、服务没运行等），不改任何系统设置。Linux 上只有装了 deb 才有；Windows、macOS 上第一次用时点“安装隔离服务”。
打开 `isolation-test` 编译选项的隔离测试版会去连测试用的假服务。

以前 macOS 上另有一套“严格防直连”（Swift 写的系统助手，要 Developer ID 证书才能装），已经删除，全机保护统一由严格隔离负责。
“Claude 专用线路”还在，它只把 Claude 的域名转给核验过的美国节点，不是全机保护；它和严格隔离不能同时开。

## 分工

- `guard/`：独立的 Rust 库，不依赖界面。启停事务、节点准入、规则和内核配置的生成、协议都在这里，各平台的服务共用。
- `guard/src/fake.rs`：内存里的假平台，给每一次系统调用编号，可以指定第几次出错、出错前还是出错后生效、或者服务当场崩溃。
- `guard/src/bin/fake_service.rs`：用假平台跑起来的服务，给真实应用实测用，不进安装包。
- `guard/service/`：真正的系统服务 `aura-isolation`，有 Linux、Windows 和 macOS。
- `src-tauri/src/isolation.rs`：客户端。选节点、核验地址、走完开关流程、按账号状态暂停和恢复。
- `core/aura/isolation.go`：`POST /aura/isolation/pin`，经指定节点完成一次访问，返回实际拨号的 IPv4:端口。
- `src/components/isolation/`、`src/lib/isolation.ts`：界面。

## 承诺

1. `arm` 成功之后，直到用户关闭（`finishDisable`）或管理员恢复（`recover`）确认移除，阻断规则一直在。中间任何失败只会收紧，不会放开。
2. 动系统之前先写恢复记录。任何时刻崩溃，服务重启后都能接着走或退回去。
3. 不拿“开关开着”当证据。每次都读回系统规则，对不上就显示“防直连未确认”。
4. `arm` 没成功时把规则撤干净并确认；撤不干净才保留记录并如实说明。
5. 流量用完、到期、版本过旧只停代理，公网保持阻断。放开只有用户主动关闭这一条路。
6. 联系不上服务时按“仍在隔离”处理，普通代理不可用。

## 协议

一次请求一条本地连接，一行一个 JSON，最大 256 KB。写操作都带 32 位编号，应答丢了用同一个编号重发，服务只执行一次。
除 `prepare` 和 `recover` 外都带 `policyVersion`，和服务手上的不一致就拒绝。

| 操作 | 作用 |
|---|---|
| `status` | 脱敏状态：没有节点地址、凭据和名称。写操作进行中也能马上答 |
| `prepare` | 校验节点和系统能力，返回 120 秒内有效的 `planId`，不改任何设置 |
| `arm` | 写恢复记录，装上全断公网的规则，切断旧连接 |
| `activate` | 启动隔离内核，接管路由和 DNS，放行节点和 TUN，检测出网 |
| `update` | 换节点、改局域网端口、改期限、暂停、恢复 |
| `beginDisable` | 收紧，停隔离内核，还原路由和 DNS，规则还在 |
| `finishDisable` | 客户端确认普通设置已恢复后，移除规则 |
| `recover` | 离线恢复，不管状态如何都移除本功能的规则。要管理员身份 |

规则分三段：`sealed` 公网全断 → `dial` 只许隔离内核连批准的地址 → `full` 再允许普通程序走 TUN。局域网只放行本机指定端口发出的回包，不许主动连局域网。

## 节点准入

单跳、固定到一个公网 IPv4、TCP 系传输（tcp/ws/grpc），VLESS、Trojan、VMess（AEAD）、Shadowsocks（AEAD），1～8 个。
VLESS、Trojan 必须 TLS 并校验证书。字段按协议列白名单，不认识的字段直接拒绝：悄悄丢掉可能把“要走 ECH”的节点变成普通节点。
订阅里写域名的，先经这个节点成功访问一次，固定到那次实际拨号的地址，并补上内核原来靠域名推出来的主机名（SNI、WebSocket 的 Host）。

## 出口地区

开启时可以勾选“只用出口在美国的节点”。开启前经普通内核里的每个节点，向 Cloudflare 和 ipapi 查询出口地区，两家都说是美国才继续（和 Claude 专用线路同一套核验，`POST /aura/protection/verify`）。有一个没通过就不开，网络不受影响。
结果（国家、核验时间）记在客户端的记录里，面板上显示。隔离期间普通内核停着，没法核验新节点，所以勾了这一项时不能直接换节点，要先关闭隔离再重新开启。
节点的出口是开启那一刻的核验结果，不保证之后一直不变；查询服务会看到节点的出口 IP，界面上写明了。

## 账号

隔离节点来自账号订阅时，按签名凭证给服务 `notAfter`：界面关着，服务到点也会停代理。流量用完、到期、退出登录、设备被移除时发 `suspend`，恢复后发 `resume`。
被暂停时公网是断的，客户端连不上账号服务，所以续费以后要先关闭隔离、刷新账号，再重新开启。

## 流量

隔离期间普通内核停着，统计不到。服务报隔离内核的累计值（`status.usage`），客户端按小时算增量，记到所属订阅，和平时的统计合在一起上报，同样参加流量保护。
开启前先把没报的流量报上去，并留下还没报完的小时，免得隔离期间的上报比之前少。
服务崩溃最多少记一分钟。隔离内核必须把字节数交给服务，这是阶段 2 的要求。

## Linux 服务

- **阻断**：自己的一张表 `inet aura_isolation`，输出和转发两个钩子默认丢弃。链一直在，每次在一个事务里只换规则——删表再建会漏包（压力实验每次替换漏几个，保留链一个不漏）。
- **核对**：把“应该是什么样”装进一张不生效的临时表，读出来和现在的逐条比。平时靠内核的 nftables 变动通知，另外每 5 秒完整核对一次。
- **隔离内核**：以专用用户 `aura-isolation` 运行，没有任何特权，禁止提权。TUN 由服务建好，把描述符交给它。出口规则只放行这个用户连批准的节点。
- **路由**：策略路由（优先级 7640～7643，表 28642）。内核的用户走主路由表，别的默认走 TUN。
- **DNS**：不改 `resolv.conf` 和 NetworkManager。发往 53 端口的查询在规则里转给隔离内核，规则移除后自动复原。
- **容器**：只连着本机容器的网桥照常互通，容器上网也只能走 TUN。网桥接上能出去的网卡就不再放行。
- **开机**：服务在网络起来之前先按恢复记录重建阻断，再通知 systemd 就绪。程序起不来时由静态规则 `sealed.nft` 顶上。
- **身份**：管理员用 `pkexec` 授权过的用户，并且是安装好的 `/usr/bin/auraclash` 发起的，才能操作。其他人只能查状态。
- **连通探测**：经 TUN 查一个随机名字的 DNS，由内核经节点上的加密 DNS 回答，能收到应答说明虚拟网卡、内核、节点、证书都通。
- **不兼容时拒绝开启**：别的 TUN 或 WireGuard、macvlan/ipvlan（含 Docker 的）、nftables 流量卸载、Debian Proxy Guard。

真机测试步骤见 [ISOLATION_TEST_LINUX.md](ISOLATION_TEST_LINUX.md)。

## Windows 服务

- **阻断**：自己的子层（权重最高），往外连、别人连进来、替虚拟机转发三处都默认阻断，IPv4、IPv6 都管。阻断、回环、DHCP 是持久的，重启后还在；另有一份开机阶段的，过滤引擎起来之前就生效。带网卡编号、程序的放行重启后作废，由服务重新加。
- **换规则**：在一个事务里增删，阻断的过滤器从不动，没有空隙。过滤器的编号由内容算出来，读回编号、条件数、标记、权重逐条比对；被删时系统会通知，零点几秒内补回。
- **节点放行**：要同时满足装在受保护目录里的 `aura-core.exe`、以系统身份运行、目标是批准的地址。
- **隔离内核**：由服务拉起，放进随服务退出的作业对象。虚拟网卡、路由、网卡上的 DNS 都跟着内核走，内核没了就没了。
- **文件**：程序在 `Program Files\AuraClash Isolation`（普通用户只读），恢复记录和名单在 `ProgramData\AuraClash Isolation`（只有系统和管理员能进）。目录归属不对就不用。
- **身份**：安装时记下用户和 `AuraClash.exe` 的内容摘要，以后只认这个用户用这个程序；程序更新后要再授权一次。管道归管理员组所有，客户端靠这个认服务；普通用户建不了同名管道。
- **不兼容时拒绝开启**：别的 TUN、VPN 网卡，别的程序的全放行规则，Hyper-V 外部交换机。

真机测试步骤见 [ISOLATION_TEST_WINDOWS.md](ISOLATION_TEST_WINDOWS.md)。

## macOS 服务

- **阻断**：PF 的子锚点 `com.apple/000.aura-isolation`。系统自带的 `/etc/pf.conf` 已经有 `anchor "com.apple/*"`，不改主规则和 `/etc/pf.conf`。子锚点按名字顺序执行，我们排第一；每条规则都带 `quick`，命中就结束，后面别的程序的放行盖不过来。只管出站：回环、DHCP、IPv6 邻居发现放行，其余 `block return`（马上回拒绝，不让程序干等）。
- **开关 PF**：用引用计数，`pfctl -E` 拿自己的引用，关闭时 `pfctl -X` 只放自己的，从不执行全局 `pfctl -d`。引用编号存在恢复记录旁边，按开机时间认，重启后作废重拿。
- **换规则**：`pfctl -a 锚点 -f -` 在一个事务里整套替换，没有空隙。加载时关掉优化（`-o none`），保证一条对一条。
- **核对**：先用 `pfctl -nvf -`（只解析不加载）算出“装上以后应该是什么样”，再和 `pfctl -a 锚点 -s rules` 读回的逐条比；还要确认 PF 开着、主规则第一条还是系统锚点、`com.apple` 下没有排在我们前面的子锚点。PF 没有变动通知，每秒完整核对一次。
- **旧连接**：PF 的连接状态会绕过规则，开启时 `pfctl -F states` 清掉全部状态。会影响别的用 PF 的程序已有的连接，界面的确认里写明了。
- **隔离内核**：以专用用户 `_auraisolation` 运行（安装时用 `dscl` 建，编号 280～399，不能登录、不在登录界面出现），没有任何特权。utun 由服务以 root 建好、配上 198.18.0.1/30，把描述符交给它；内核用 `auto-detect-interface` 把连节点的连接绑在物理网卡上。PF 只放行这个用户连批准的节点（`user` 条件）。
- **路由**：两条半边默认路由 `0/1`、`128/1` 指向 utun，比系统默认路由具体，公网都进 utun；系统默认路由不动，内核绑网卡出去不受影响。utun 没了，这两条路由跟着消失。
- **DNS**：DNS 服务器常在局域网里，走直连网段进不了 utun，所以要改：开启前记下每个网络服务的 DNS（快照存在恢复记录里），全设成 `198.18.0.2`（在 utun 里），由内核接住，经节点上的加密 DNS 回答。关闭、恢复时按快照还原；隔离期间新出现的网络服务只要还是我们的地址就清空。
- **身份**：不需要 Developer ID。安装时管理员输入密码，服务记下授权的用户编号和 AuraClash 主程序的签名摘要（cdhash），存在 `/Library/Application Support/AuraClash Isolation/allowed.json`（归 root）。连接时由内核给出对方进程的审计令牌，核对签名有效、摘要一致、开了 hardened runtime、没被调试。程序更新后摘要变了，界面会要求重新授权。客户端这边核对套接字归 root、对面进程也是 root。
- **文件**：服务和内核复制到 `/Library/Application Support/AuraClash Isolation/`（归 root，别人只读），恢复记录在其下的 `state/`（只有 root 能进），运行目录 `/var/run/aura-isolation/`。LaunchDaemon `io.github.auraclash.isolation` 开机启动、意外退出自动拉起，日志 `/var/log/aura-isolation.log`。
- **开机**：服务起来先按恢复记录重建阻断再接受请求。PF 规则不跨重启保存，launchd 启动服务之前有几秒空隙，没有 Linux 那样的静态规则顶上（不想改 `/etc/pf.conf`）。
- **不兼容时拒绝开启**：别的 VPN、TUN 接管了默认路由或半边路由（包括 AuraClash 普通模式的 TUN），主防火墙规则第一条不是系统锚点，`com.apple` 下有排在我们前面的子锚点。

真机测试步骤见 [ISOLATION_TEST_MACOS.md](ISOLATION_TEST_MACOS.md)。

## 测试

```sh
cd guard && cargo test --features fake          # 引擎：单元 + 故障
cd guard/service && cargo test                  # 服务：规则翻译、读回整理；在 macOS 上还有签名核对、系统 pfctl 解析
guard/service/tests/netns/run.sh <服务> <内核>     # Linux 服务：真实 nftables、TUN、路由，在容器的网络命名空间里
guard/service/tests/deb/run.sh <安装包>          # 安装包：带 systemd 的 Debian 13 容器
python guard/service/tests/windows/run.py <服务> <内核>   # Windows 服务：真实过滤平台和系统服务，会短暂断网，只在测试机上跑
cd core && go test ./...                        # 含 /aura/isolation/pin
cd src-tauri && cargo test isolation            # 客户端：重发、状态新旧、联系不上、账号联动、流量账
npm test                                        # 界面
NETBOARD_DIR=<netboard 目录> npm run test:app:isolation   # 真实应用 + 真实内核 + 真实 netboard + 假服务，仅 macOS
```

macOS 服务的单元测试只解析规则、不加载，不碰本机网络；真正装规则、建 utun、改 DNS 要按 [ISOLATION_TEST_MACOS.md](ISOLATION_TEST_MACOS.md) 在真机上测。
除了 Windows 的系统测试和真实应用实测，其余都能用 `npm run check` 在本机一次跑完，见 [LOCAL_BUILD.md](LOCAL_BUILD.md)。
Windows 的系统测试用 `npm run pack -- windows-test` 打成一个文件夹，拿到测试机上右键以管理员身份运行 `run.cmd`。

故障测试里有三个穷举：每一次系统调用都试一遍“出错”和“崩溃”、每个系统接口从某次起一直坏、每一处崩溃后整机重启。任何一种情况都不能出现“用户以为在隔离，规则却没了”，而且最后总能干净地关掉。

Linux 服务的系统测试在网关侧抓包，一边不停乱发 TCP、UDP、DNS、IPv6、局域网流量，凡是没经过节点的出站包都算泄漏。

这些测试都不碰宿主机的网络，**不能代替真机验收**。开机阶段、切换 Wi-Fi、睡眠唤醒要在测试机上验。
