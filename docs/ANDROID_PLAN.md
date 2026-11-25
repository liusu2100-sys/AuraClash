# 安卓版开发方案

写给在 Windows 上开发安卓版的人（包括 Claude Code 新会话）。参考代码在 [android/](android/)，核对日期 2026-11-25，基于 `dev` 分支 `ad5a597`。

## 1. 要做成什么

| | |
|---|---|
| 目标 | 一个 APK：登录、导入订阅、一键连接、全机走代理、切换节点和模式、流量统计、流量保护、到期停用 |
| 系统 | 安卓 8.0（API 26）及以上，只打 arm64 |
| 分发 | 直接下载 APK，不上架 Google Play |
| 不做 | 严格隔离（普通应用做不到，只引导用户打开系统的“始终开启 VPN”）、iOS、32 位、JS 脚本扩展（安卓没编译 rquickjs） |

**不用推倒重写。** 界面（约 1.2 万行）、Rust 业务（约 1.5 万行）、内核扩展（约 3000 行）共用，新写的主要是 VPN 服务、它和界面的通信、打包和测试。

## 2. 现状和已经验证的事

安卓工程在 `src-tauri/gen/android/`，是 2026-11-04 建的骨架，只有一个 `MainActivity`。点连接只会提示“Android 版尚未接入虚拟网卡”。

| 事项 | 结论 | 怎么验证的 |
|---|---|---|
| 共用的 Rust 代码能不能按安卓编译 | 类型检查 0 错误、3 个警告 | 以 `aarch64-linux-android` 跑 `cargo check --lib`。**C 依赖用的是假编译器，没有真正编译和链接过** |
| 内核能不能编译成安卓 arm64 | 能，不需要 NDK；是 PIE，按 64KB 对齐，满足 16KB 页的要求 | `CGO_ENABLED=0 GOOS=android GOARCH=arm64 go build` |
| 内核能不能编译成安卓 x86_64（模拟器用） | 不用 NDK 编不了，要用 NDK 的 clang 并打开 cgo | 同上，报 `requires external (cgo) linking` |
| 把 VPN 通道交给独立的内核进程 | 可行 | 容器里真实虚拟网卡 + 真实内核，`android/core/vpn_test.py`，35 项全过 |
| 热重载、切换模式之后通道还在不在 | 在 | 同上 |
| 内核被杀时会不会直连 | 不会。网卡还在，流量出不去；重启后能接回同一个网卡 | 同上 |
| `android/rust/vpn.rs` | 能通过安卓目标的类型检查 | 同第一行 |
| `android/kotlin/*.kt` | **没有编译过**（写的时候没有安卓 SDK），当骨架用 | 只对照 Tauri 2.12.5 的源码核对过插件接口 |

## 3. 必须遵守的几条

都是从代码和实测里得出来的，踩了会花很多时间。

1. **内核的编译标签必须是 `with_gvisor,cmfa`。** 不带 `cmfa` 时，mihomo 建虚拟网卡会去读 `/data/system/packages.xml`，没有 root 的手机直接失败。
2. **带 `cmfa` 以后要关掉嵌入模式。** 它会默认禁用 `PUT /configs`（热重载）和 `PATCH /configs`（切换模式），这两个 AuraClash 都要用。`vpn_android.go` 里的 `route.SetEmbedMode(false)` 就是干这个的。
3. **不要用内核配置里的 `tun`。** 热重载时内核会按配置重建虚拟网卡，描述符就丢了。配置里固定 `tun.enable: false`，通道单独建（`vpn.go`）。
4. **协议栈只能用 `gvisor`。** 内核和应用是同一个 uid，要排除在 VPN 之外防止绕回自己；这时 `mixed` 和 `system` 不通（在容器里模拟安卓按 uid 选路由，实测如此）。
5. **`auto-route`、`auto-detect-interface` 必须关。** 安卓 14 起普通应用不能用 netlink。
6. **内核程序要放进安装包，叫 `libauracore.so`。** 面向安卓 10 及以上的应用不能执行数据目录里的文件，只有安装时解压到 `nativeLibraryDir` 的可以，所以还要打开 `useLegacyPackaging`。
7. **不要在界面进程里拉起内核。** WebView 进程里 fork 会把界面卡死。内核由 `:vpn` 进程拉起。
8. **界面进程会被系统冻结或清掉。** 到期停用、流量用完停用、断线恢复都不能只写在 Rust 里，要在服务和内核里也有（第 8 节）。
9. **本机端口要有密码。** 手机上别的应用能连 `127.0.0.1` 的端口。控制接口已有密钥，代理端口要加 `authentication`。
10. **不能在安卓主线程上同步调用 Kotlin 插件**（`run_mobile_plugin`），会把自己锁死，一律用 `run_mobile_plugin_async`。
11. **日志时间是 UTC。** Go 在安卓上拿不到本地时区。用量统计本来就按 UTC 存，不受影响。

## 4. 结构

```
界面进程  io.github.auraclash                    :vpn 进程                       内核进程
┌───────────────────────────┐          ┌──────────────────────┐        ┌─────────────────┐
│ WebView 界面               │          │ AuraVpnService       │ 拉起   │ libauracore.so  │
│   │ 命令                   │          │  · 建虚拟网卡         │──────▶│ (mihomo + aura) │
│ Rust：账号、订阅、生成配置  │  消息通道 │  · 拿着描述符         │ 本机   │                 │
│   │                        │─────────▶│  · 内核崩溃就重启     │ 套接字 │                 │
│ VpnPlugin（Kotlin）        │          │  · 通知、切换网络     │ 描述符 │                 │
└───────────┬───────────────┘          └──────────────────────┘        └────────▲────────┘
            └──────────── HTTP / WebSocket 127.0.0.1（带密钥），和桌面版一样 ───────┘
```

- **连接参数**写在 `files/vpn/launch.json`（`LaunchSpec`）。界面没在运行时，开机自启、系统“始终开启 VPN”、进程被杀后恢复，都只靠它。
- **内核和界面分成两个进程**：内核崩了界面还在，界面被清掉代理不断；以后界面要闭源也留有余地。
- **和桌面版的区别**：桌面版“内核运行”和“连接代理”是两件事，安卓上合成一件，连接就是起内核加建网卡。没连接时节点列表走 `profile_proxies`（界面已有这个退路）。

## 5. 参考代码

| 文件 | 放到哪里 |
|---|---|
| `android/core/vpn.go`、`vpn_android.go`、`vpn_other.go`、`vpn_unsupported.go` | `core/aura/` |
| `android/core/main.go.patch` | `git apply docs/android/core/main.go.patch` |
| `android/core/vpn_test.py` | 留着，改内核后重跑 |
| `android/kotlin/*.kt` | `src-tauri/gen/android/app/src/main/java/io/github/auraclash/vpn/` |
| `android/rust/vpn.rs` | `src-tauri/src/vpn.rs` |

放好内核代码后在 `core/` 跑一次 `go mod tidy`，它会把 `golang.org/x/sys` 从间接依赖改成直接依赖。

### 内核套接字的协议

`-vpn-socket <路径>`，一次请求一条连接，一行 JSON，应答一行 JSON。

| `op` | 附带 | 作用 |
|---|---|---|
| `start` | 一个描述符；`mtu`、`inet4`、`inet6`、`stack` | 接上通道。已经接着就先关旧的 |
| `stop` | | 放开通道 |
| `status` | | 返回 `running` |
| `network` | `dns` 列表 | 切换网络：断开旧连接、清 DNS 缓存、更新系统 DNS |

DNS 地址固定是网卡地址的下一个（`172.19.0.1` → `172.19.0.2`），发往任何地址 53 端口的查询也会被接管。

### 内核改动怎么测

要 Docker Desktop。只动容器自己的网络：

```powershell
mkdir packages -Force | Out-Null
cd core
$env:CGO_ENABLED="0"; $env:GOOS="linux"; $env:GOARCH="amd64"
go build -trimpath -tags with_gvisor -o ..\packages\core-linux .
Remove-Item Env:GOOS, Env:GOARCH, Env:CGO_ENABLED
cd ..
docker run --rm --cap-add NET_ADMIN --device /dev/net/tun `
  -v "${PWD}\packages\core-linux:/core:ro" -v "${PWD}\docs\android\core\vpn_test.py:/t.py:ro" debian:13 `
  bash -c "apt-get update -qq && apt-get install -y -qq --no-install-recommends python3 iproute2 curl bind9-dnsutils util-linux >/dev/null && python3 /t.py /core"
```

应显示“失败 0”。升级 mihomo 以后必须重跑。

## 6. Windows 上的环境

| 工具 | 说明 |
|---|---|
| Git、Node.js 22+、Go（不低于 `core/go.mod`）、Rust（rustup）、VS Build Tools | 同 [LOCAL_BUILD.md](LOCAL_BUILD.md) 的“在 Windows 上” |
| Android Studio | 自带 JDK；Gradle 9.6、AGP 9.3 要 JDK 17 及以上 |
| SDK 组件 | 在 SDK Manager 里装：SDK Platform 36、Platform-Tools、NDK (Side by side) r28 或更新、Build-Tools、Command-line Tools、Emulator |
| Rust 目标 | `rustup target add aarch64-linux-android x86_64-linux-android` |
| Docker Desktop | 跑内核测试 |
| 开发者模式 | 建议在 Windows 设置里打开。打包时要给动态库建符号链接，报没有权限（symbolic link）就是它没开 |
| 硬盘 | SDK、NDK、模拟器、编译缓存共约 30GB |

```powershell
[System.Environment]::SetEnvironmentVariable("JAVA_HOME", "C:\Program Files\Android\Android Studio\jbr", "User")
[System.Environment]::SetEnvironmentVariable("ANDROID_HOME", "$env:LocalAppData\Android\Sdk", "User")
$VERSION = Get-ChildItem -Name "$env:LocalAppData\Android\Sdk\ndk" | Select-Object -Last 1
[System.Environment]::SetEnvironmentVariable("NDK_HOME", "$env:LocalAppData\Android\Sdk\ndk\$VERSION", "User")
```

设完要重开终端。来源：[Tauri 官方准备工作](https://v2.tauri.app/start/prerequisites/)。

- **不要运行 `tauri android init`**：工程已经在仓库里，`buildSrc/BuildTask.kt` 改过，重新生成会覆盖。
- NDK 选 r28 或更新：默认按 16KB 对齐，新手机要求这个。装好后把版本号写进 `app/build.gradle.kts` 的 `ndkVersion`。

## 7. 分阶段做

每个阶段做完都要能演示，通过验收再进下一个。

### 阶段 0：空壳能在手机上打开

1. 搭好环境，`npm ci`。
2. `npx tauri android build --debug --apk --target aarch64`，装到手机上打开，看到登录页或概览页。
3. 修掉 3 个编译警告（`proxy_lease.rs` 的 `json`、`command`，`lib.rs` 的 `Emitter`），加上对应的 `cfg`。

**最可能卡的地方是 `aws-lc-sys`**（TLS 和验签的 C 依赖）。它带了 arm64 安卓的绑定，不需要 bindgen，但要能找到 NDK 的 clang；它报要 CMake 时装 CMake 和 Ninja。实在不行，安卓改用 `ring`：`rustls` 的 provider 和 `lease.rs` 的 Ed25519 验签两处要一起换，换完跑 `cargo test lease`。

账号后台用电脑上的 netboard：构建前设 `$env:AURA_API_BASE="http://127.0.0.1:8010"`，手机插着线运行 `adb reverse tcp:8010 tcp:8010`，手机里的 `127.0.0.1:8010` 就是电脑上的后台。netboard 的环境变量照 `scripts/app-e2e/account.mjs` 里的 `nbEnv`。

**验收**：手机上能打开；登录、注册、找回密码走通；登录后能看到账号和套餐。此时连接按钮仍提示未支持。

### 阶段 1：通道走通

先不管界面，用写死的配置证明“VPN 服务 + 独立内核”这条路在真手机上可行。

1. 按第 5 节放好内核代码。`scripts/build-core.mjs` 加安卓目标：

   | 三元组 | GOOS/GOARCH | 标签 | cgo | 输出 |
   |---|---|---|---|---|
   | `aarch64-linux-android` | android/arm64 | `with_gvisor,cmfa` | 关 | `gen/android/app/src/main/jniLibs/arm64-v8a/libauracore.so` |
   | `x86_64-linux-android` | android/amd64 | `with_gvisor,cmfa` | 开，`CC` 用 NDK 的 `x86_64-linux-android26-clang.cmd` | `jniLibs/x86_64/libauracore.so` |

   `jniLibs/**/*.so` 已经在 `.gitignore` 里。
2. 按第 10 节改 `AndroidManifest.xml`、`build.gradle.kts`，放好 Kotlin。
3. 临时在 `MainActivity` 里写一份配置和 `launch.json`，加个调试按钮启动服务。

**验收**（真手机，arm64）：

- `adb shell ip addr show tun0` 有 `172.19.0.1`；
- 浏览器能上网，`https://www.cloudflare.com/cdn-cgi/trace` 的 `ip=` 是节点的地址；
- 内核进程在跑：`adb shell "ps -A | grep auracore"`；
- 杀掉内核：几秒内自动恢复，期间浏览器打不开网页（没有直连）；
- 断开后 `tun0` 消失，恢复直连。

这一步过不了就看第 12 节的备选方案，不要往下做。

### 阶段 2：接到界面上

1. **Rust**（第 9 节）：`core.rs`、`connection.rs`、`config.rs` 的安卓实现，`vpn.rs` 接上状态通知。
2. **界面**（第 11 节）：隐藏桌面专用项，连接按钮走 VPN，安全区、返回键。
3. **恢复**：应用重开时从服务读状态，接着计时；切换 Wi-Fi 和移动网络；划掉应用后代理不断；“始终开启 VPN”能用。

**验收**：第 13 节“真机清单”里标了 2 的全过。

### 阶段 3：账号、流量、体验

1. 到期和流量用完的停用，写进内核和服务（第 8 节）。**账号版没做这个不能发。**
2. 令牌改用系统 Keystore。
3. 分应用代理、快捷设置磁贴、开机自动连接（默认关）、局域网绕过。
4. 没连接时也能测延迟：服务只起内核不建网卡，界面在前台时绑着服务。

**验收**：清单里标了 3 的全过。

### 阶段 4：打包、更新、测试

1. 签名、`npm run pack -- android`（第 14 节）。
2. 检查更新：下载页和后台（第 15 节）。
3. 模拟器自动测试（第 13 节），真机验收。

## 8. 到期和流量怎么管住

桌面版靠 Rust 每 20 秒看一次流量、每 5 分钟刷新账号。安卓上界面进程不在前台就可能被冻结，所以同样的结论要交给内核执行。

套接字加一个操作，`launch.json` 里也存一份，内核重启、开机自启时照样生效：

```json
{"op": "limits", "notAfter": 1795600000, "floor": 1795500000,
 "traffic": {"tag": "p1", "from": 1795500000, "bytes": 209715200, "until": 1795600000}}
```

| 字段 | 意思 | 到了以后 |
|---|---|---|
| `notAfter` | 最晚能用到什么时候 | `limited: "expired"` |
| `floor` | 见过的最大时间。现在的时间比它早 5 分钟以上，是把时钟往回调了 | `limited: "clock"` |
| `traffic` | 从 `from` 起，订阅 `tag` 的用量到 `bytes` 就停，到 `until` 恢复。`bytes` 是“限额减去其他设备已用的” | `limited: "traffic"` |

- **内核**每 5 秒检查，到了就断开所有连接、放开通道，`status` 返回 `limited`。用量直接用 `Usage` 里已有的按小时统计。没给过 `limits` 时不限制（普通版）。
- **服务**每 15 秒问一次 `status`，有 `limited` 就断开 VPN、恢复直连，发一条说明原因的通知。
- **Rust** 每次刷新账号、算出新的流量结论时重新下发。`account.rs` 的 `isolation_terms` 已经是“能不能用、能用到什么时候、为什么停”的现成判断，可以改名共用；流量起点用 `traffic_day_start`。要求马上停的直接 `vpn::stop()`。

**上报**：内核按小时把用量存在文件里，最长能补报 8 天，界面活着时照旧由 `panel::report` 上报，连接、断开、应用回到前台时各报一次。界面长期不打开，后台看到的用量会滞后，但本机的限额照样由内核执行。

## 9. Rust 要改的地方

| 文件 | 改什么 |
|---|---|
| `lib.rs` | `#[cfg(target_os = "android")] pub mod vpn;`，加 `.plugin(vpn::plugin())`；去掉“尚未接入”的提示；启动时 `vpn::watch`，把服务状态写进 `AppState.status` 和 `connection`，发 `core-status`、`connection-changed`；安卓也要处理深链接 |
| `state.rs` | 安卓的 `app_data_dir` 是整个应用目录，里面还有系统的东西。根目录改用它下面的 `files/aura` |
| `core.rs` | `start`：检查账号 → `write_runtime` → `vpn::prepare`（拒绝就报“没有同意 VPN 授权”）→ `vpn::start` → 等到 `running` 或 `error`，最长 100 秒 → `panel::sync_usage_tag`。`stop`：发停止命令。`is_alive`：看 `watch` 收到的最后状态。`reload`、`patch_configs` 不用改，走 HTTP |
| `connection.rs` | 安卓只有一种方式，`transport` 记 `vpn`。不碰 `proxy_lease`、不查网卡名。顺序：起服务 → 经节点验证（`prove`）→ 已连接；验证不过要断开 VPN，不能让用户断网。取消时 `vpn::stop`。应用重开时服务已在跑，就直接恢复成已连接，计时从 `startedAt` 算；`init` 现在会当成没连接，要改 |
| `config.rs` | 安卓固定：`tun.enable: false`；`find-process-mode: off`（拿不到进程，`PROCESS-NAME` 规则不生效）；`dns.enable: true` 且 `fake-ip`，没有就用 `default_dns`；去掉订阅里的 `interface-name`、`routing-mark`；`allow-lan: false`；`authentication: ["aura:<secret>"]`、`skip-auth-prefixes: []` |
| `account.rs`、`panel.rs`、`profiles.rs` | 三处 `Proxy::all("http://127.0.0.1:…")`，安卓带上账号密码。抽一个共用函数 |
| `secure_store.rs` | 阶段 3：Keystore 生成的密钥加密后再存文件。读不出来（换机、清除锁屏）按没登录处理，不能崩 |
| `commands.rs` | `restart_core`、`stop_core` 走新实现；`spawn_core_monitor` 安卓不用，服务自己会重启 |
| `settings.rs` | 加 `androidApps`（`mode`、`packages`）；端口首次启动时随机选一个空闲的，存下来 |
| `guard.rs`、`protection.rs`、`isolation.rs` | 不用改，安卓上本来就报不支持 |

## 10. 安卓工程要改的地方

`AndroidManifest.xml`：

```xml
<uses-permission android:name="android.permission.INTERNET" />
<uses-permission android:name="android.permission.ACCESS_NETWORK_STATE" />
<uses-permission android:name="android.permission.FOREGROUND_SERVICE" />
<uses-permission android:name="android.permission.FOREGROUND_SERVICE_SYSTEM_EXEMPTED" />
<uses-permission android:name="android.permission.FOREGROUND_SERVICE_SPECIAL_USE" />
<uses-permission android:name="android.permission.POST_NOTIFICATIONS" />

<application
    android:allowBackup="false"
    android:networkSecurityConfig="@xml/network_security" ...>

    <service
        android:name=".vpn.AuraVpnService"
        android:process=":vpn"
        android:exported="false"
        android:permission="android.permission.BIND_VPN_SERVICE"
        android:foregroundServiceType="systemExempted|specialUse">
        <property
            android:name="android.app.PROPERTY_SPECIAL_USE_FGS_SUBTYPE"
            android:value="vpn" />
        <intent-filter>
            <action android:name="android.net.VpnService" />
        </intent-filter>
    </service>
</application>
```

- **`allowBackup="false"` 一定要有**：默认会把应用数据备份到云端，里面有令牌和订阅。
- `exported="false"` 时系统仍能绑定；如果“始终开启 VPN”起不来，改成 `true`（有权限保护，别的应用绑不了）。

`res/xml/network_security.xml`（界面直接连本机的控制接口，发行版默认禁止明文）：

```xml
<network-security-config>
    <domain-config cleartextTrafficPermitted="true">
        <domain includeSubdomains="false">127.0.0.1</domain>
        <domain includeSubdomains="true">localhost</domain>
    </domain-config>
</network-security-config>
```

`app/build.gradle.kts`：

```kotlin
android {
    ndkVersion = "装好的版本号"
    defaultConfig {
        minSdk = 26
        ndk { abiFilters += listOf("arm64-v8a") }   // 模拟器调试时加 "x86_64"
    }
    packaging {
        jniLibs {
            useLegacyPackaging = true               // 安装时解压，内核才能执行
            keepDebugSymbols += "**/libauracore.so" // 不要再处理 Go 程序
        }
    }
}
```

Kotlin 的混淆不用另写规则：Tauri 自带的已经保留 `@TauriPlugin` 和 `@InvokeArg` 的类，服务写在清单里也会保留。

### VPN 服务的几个要点

- **授权**：每次连接前调用 `VpnService.prepare()`，用户可能换过别的 VPN。`onRevoke()` 不一定在主线程。
- **IPv6**：没给网卡加 IPv6 地址时，系统会拦住全部 IPv6，不会漏（官方文档：某个地址族没有地址、路由和 DNS 时，它的出站流量全部被阻止）。
- **分应用**：“只代理”和“排除”两种名单不能混用。排除模式要把自己加进去；只代理模式不能加自己，并且一个应用都没加上时系统会当成全部应用，要报错。
- **前台服务**：安卓 14 起要写明类型。`systemExempted` 只给系统认可的 VPN 应用用，没授权时会被拒绝，骨架里已经有退路。
- **切换网络**：本应用不在 VPN 里，`registerDefaultNetworkCallback` 看到的就是真实网络。变化后通知内核断开旧连接，否则会一直卡到超时。
- **“始终开启 + 屏蔽没有 VPN 的连接”**：VPN 应用自己不受屏蔽，内核能正常出去。
- **私人 DNS**：用户设了指定主机名的私人 DNS 时，域名规则会失效，只能靠嗅探。检测到就在界面上提示。

## 11. 界面要改的地方

`info.platform === 'android'` 时：

| 位置 | 改什么 |
|---|---|
| `ConnectionModeSelector` | 不显示（现在显示“暂不支持”） |
| `Settings.tsx` | 隐藏：接管方式、PAC、系统代理绕过、虚拟网卡三行、局域网共享、“托盘与行为”、“快捷键”、“外部面板”、复制终端代理命令。新增“VPN”：分应用、IPv6、始终开启 VPN（跳系统设置）、通知权限、电池优化 |
| `Shell.tsx` 的 `TopBar` | 加 `padding-top: env(safe-area-inset-top)`，现在会被状态栏挡住。底部栏已经处理了 |
| 返回键 | `onBackButtonPress`（`@tauri-apps/api/app`，2.9 起）：先关弹窗，再回概览，最后退到后台。不要调用 `exit`，界面进程退了要重新加载 |
| 按进程的功能 | 应用流量、按进程加规则：拿不到进程，隐藏 |
| 文件 | `backup_local`、`restore_local` 收的是路径，安卓的文件选择给的是 `content://` 地址，要在 Kotlin 里读写，或者先只留 WebDAV 备份 |
| 深链接 | 按 deep-link 插件的文档在 `tauri.android.conf.json` 配 `mobile`，接收 `clash://`、`auraclash://` |

界面用 `fetch` 和 WebSocket 直接连 `http://127.0.0.1`，来源是 `http://tauri.localhost`，和 Windows 桌面版一样。新版 WebView 可能限制网页访问本机地址，连不上时改成经 Rust 命令转发。

## 12. 风险和备选

| 风险 | 怎么发现 | 备选 |
|---|---|---|
| 某些系统不让执行 `libauracore.so` | 阶段 1 起不来，日志有 `Permission denied` | 内核编成动态库（`-buildmode=c-shared`，要 NDK），在 `:vpn` 进程里用 JNI 加载，停的时候结束整个 `:vpn` 进程 |
| `gvisor` 太慢或太费电 | 阶段 2 测速、看电量统计 | 改用 `system`：内核的套接字逐个 `protect()`，不再排除自己。mihomo 有 `dialer.DefaultSocketHook`，要在内核和服务之间再加一条传描述符的通道 |
| 厂商系统杀后台 | 锁屏一晚后断了 | 引导关电池优化；`START_STICKY` 会重启；“始终开启 VPN” |
| 每次重新接通道留一个 eventfd | 反复接几千次才有影响 | 只在换网卡时重接；切换网络用 `network`，不重接 |
| 内核每 250 毫秒扫描一次连接表，费电 | 电量统计 | 熄屏时降低频率（`usage.go` 的 `usageSampleInterval`，服务收到熄屏广播后通知内核） |

## 13. 测试

### 模拟器自动测试（阶段 4）

Windows x64 上用 x86_64 的系统镜像，要同时打 x86_64。思路和 `scripts/app-e2e/` 一样，写成 `scripts/app-e2e/android.mjs`：

- **后台和节点在电脑上**：netboard 用 `php -S 127.0.0.1:8010`，`adb reverse tcp:8010 tcp:8010` 后手机里的 `127.0.0.1:8010` 就是它，`AURA_API_BASE=http://127.0.0.1:8010`。节点用电脑上的内核开一个 Shadowsocks 监听，模拟器里用 `10.0.2.2` 连。
- **免点授权**（只在测试机上）：`adb shell appops set <包名> ACTIVATE_VPN allow`，`adb shell pm grant <包名> android.permission.POST_NOTIFICATIONS`。
- **驱动界面**：调试包的 WebView 能远程调试，`adb forward tcp:9222 localabstract:webview_devtools_remote_<进程号>`，再用 Playwright 的 `connectOverCDP`。
- **查泄漏**：用 `emulator -tcpdump out.pcap` 启动，连接后除了到节点和 DNS 引导的包，别的出站包都算泄漏。

### 真机清单

| # | 阶段 | 做什么 | 应该看到 |
|---|---|---|---|
| 1 | 2 | 第一次连接 | 弹系统授权；同意后连上，状态栏有钥匙图标和通知 |
| 2 | 2 | 拒绝授权 | 提示没有同意，不闪退，网络正常 |
| 3 | 2 | 打开几个网站和应用；查出口地址 | 是节点的地址 |
| 4 | 2 | 切节点、切规则/全局/直连 | 马上生效，VPN 不断 |
| 5 | 2 | Wi-Fi 和流量来回切，开关飞行模式 | 5 秒内恢复 |
| 6 | 2 | 划掉应用，用半小时 | 代理一直在；再打开，计时接着走 |
| 7 | 2 | 锁屏放一晚 | 早上还连着；看耗电 |
| 8 | 2 | 通知栏点“断开” | 断开，钥匙图标消失，恢复直连 |
| 9 | 2 | 打开别的 VPN | 本应用显示已被断开，不抢回来 |
| 10 | 2 | 系统里设“始终开启”并屏蔽其他连接，重启手机 | 开机后自动连上，不用打开应用 |
| 11 | 2 | 节点失效 | 有提示；能断开恢复上网 |
| 12 | 2 | IPv6 网络下查 IPv6 泄漏 | 没有本地的 IPv6 地址 |
| 13 | 3 | 套餐到期（后台改短），划掉应用等到点 | 自动断开，通知说明原因 |
| 14 | 3 | 用完流量限额，划掉应用 | 同上 |
| 15 | 3 | 把手机时间往回调 | 停用并说明 |
| 16 | 3 | 后台移除这台设备 | 打开应用后停用 |
| 17 | 3 | 分应用：只代理一个浏览器 | 别的应用是直连 |
| 18 | 3 | 快捷磁贴开关 | 状态一致 |
| 19 | 4 | 装新版覆盖旧版 | 登录和设置都在，连着时升级后能重新连上 |
| 20 | 4 | 卸载重装 | 要重新登录，占用的设备名额能在后台移除 |

至少测三类：原生或类原生、小米或 vivo/OPPO、华为或荣耀（杀后台最严的）。系统版本覆盖安卓 8～10、12～13、14 以上各一台。

## 14. 签名和打包

生成签名密钥（只做一次，**丢了就不能给老用户升级**，密钥和密码要在别处另存一份，不进仓库）：

```powershell
keytool -genkey -v -keystore $env:USERPROFILE\.tauri\auraclash-android.jks -storetype JKS -keyalg RSA -keysize 2048 -validity 10000 -alias auraclash
```

`src-tauri/gen/android/keystore.properties`（已经在 `.gitignore` 里）：

```
password=密钥密码
keyAlias=auraclash
storeFile=C:\\Users\\用户名\\.tauri\\auraclash-android.jks
```

`build.gradle.kts` 按 [Tauri 的签名说明](https://v2.tauri.app/distribute/sign/android/)加 `signingConfigs`。文件不存在时要跳过，别让调试包也编不了。

`scripts/pack.mjs` 加 `android`：编内核 → `tauri android build --apk --target aarch64` → `apksigner verify` → 复制成 `packages/AuraClash_<版本>_arm64.apk`。运营版照旧用环境变量，`option_env!` 会编进去：

```powershell
$env:AURA_API_BASE = "https://第一个域名,https://第二个域名"
$env:AURA_LEASE_PUBLIC_KEY = "后台公钥"
npm run pack -- android
```

`versionCode` 每次发布都要变大，从版本号算：`主*1000000 + 次*1000 + 修订`。发布前用 `zipalign -c -P 16 -v 4` 检查 16KB 对齐。

## 15. 后台（netboard）要改的地方

账号、设备、订阅、上报接口通用，不用改。阶段 4 改版本管理：

- `src/Client/ReleaseManager.php` 的 `PLATFORM_PATTERN` 和 `PLATFORM_LABELS` 加 `android-aarch64`。
- 安卓包没有 Tauri 签名，改用 SHA-256：导入时填，`api/v1/client/update.php` 对安卓返回版本、下载地址、SHA-256、说明。
- 客户端第一版只提示并打开下载页；以后再做应用内下载，校验 SHA-256 后交给系统安装器（系统会核对签名）。

## 16. 开始前要定的

| 事项 | 建议 |
|---|---|
| 应用标识 | 安卓发布后不能改。现在是 `io.github.auraclash`，建议换成自己域名的。只改 `build.gradle.kts` 的 `applicationId`，`namespace` 和 Kotlin 包名不动；改完 `tauri android dev` 可能找不到要启动的应用，用 `adb shell monkey -p <包名> 1` 手动打开 |
| 测试手机 | 至少一台 arm64 真机，从阶段 1 开始就要用 |
| 分支 | 从 `dev` 拉 `android`，阶段 2 验收后合回 `dev` |

## 17. 项目约定

- 回复、注释、文档、提交信息都用简体中文；变量名和函数名用英文。
- **不要在 GitHub 上构建**：提交标题带 `[skip ci]`，不打 `v*` 标签，不推 `main`。
- 没有明确要求不提交、不推送。提交信息结尾 `Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>`。
- 密钥、令牌、订阅地址不打印、不进仓库。
- 如实汇报：没跑的写没跑，没真机验收的写没验收。
- 不要为了让测试通过改弱安全边界（第 3 节的 8、9 条，第 8 节）。

改完桌面也会用到的代码（Rust、界面、内核），要把桌面的测试一起跑一遍，命令见 [LOCAL_BUILD.md](LOCAL_BUILD.md) 的“在 Windows 上”。

## 18. 给 Claude Code 的开场白

在 Windows 上打开仓库后，可以直接发：

> 读 `docs/ANDROID_PLAN.md` 和 `docs/android/` 下的参考代码，按方案开发安卓版。先做阶段 0，做完按验收标准自己验证，把结果、没验证的和要我做的（装软件、插手机、点授权）分开告诉我，我确认后再做下一阶段。遵守第 3 节和第 17 节。

## 19. 资料

- 安卓：[VPN 开发指南](https://developer.android.com/develop/connectivity/vpn)、[VpnService.Builder](https://developer.android.com/reference/android/net/VpnService.Builder)、[前台服务类型](https://developer.android.com/develop/background-work/services/fgs/service-types)、[安卓 10 对执行文件的限制](https://developer.android.com/about/versions/10/behavior-changes-10)
- Tauri：[准备工作](https://v2.tauri.app/start/prerequisites/)、[移动插件](https://v2.tauri.app/develop/plugins/develop-mobile/)、[安卓签名](https://v2.tauri.app/distribute/sign/android/)
- 仓库里：[账号接口](ACCOUNT_API.md)、[面板协议](PANEL_PROTOCOL.md)、[本机构建](LOCAL_BUILD.md)、[连接流程](CONNECTION_SERVICE.md)
