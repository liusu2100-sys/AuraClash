# 本机构建和检查

安装包和自动检查都在自己的电脑上做，不用 GitHub 的自动构建。

`.github/workflows/` 里的流程还在：只要没停用，推送 `main`、`v*` 标签或开合并请求仍会触发。不想触发就停用：

```sh
gh workflow list --all                  # 查编号
gh workflow disable <编号>               # 恢复用 gh workflow enable
```

## 准备

macOS（Apple 芯片）上：Node 22+、Go（版本以 `core/go.mod` 为准）、rustup、Docker Desktop。`npm ci` 装好依赖即可，编译环境由脚本建成 Docker 镜像。

Apple 芯片上编 x64 的 Linux 包要靠 Docker 的 x64 模拟，在 Docker Desktop 设置里打开 Rosetta 会快很多。

## 打包

```sh
npm run pack                    # linux、windows、macos 全打
npm run pack -- windows         # 只打一个
```

| 平台 | 产物 | 在哪里编译 |
|---|---|---|
| `linux` | `AuraClash_*_amd64.deb`，含隔离服务 | Docker（Ubuntu 22.04，x64） |
| `linux-arm64` | `AuraClash_*_arm64.deb`，给安装包测试用，也能装 | Docker（Ubuntu 22.04，arm64） |
| `windows` | `AuraClash_*_x64-setup.exe`，含隔离服务 | Windows 上直接编译；别的系统在 Docker 里交叉编译（cargo-xwin、NSIS） |
| `macos` | `AuraClash_*_aarch64.dmg`，装了 `x86_64-apple-darwin` 目标时另有 x64 | 本机 |
| `windows-test` | `packages/windows-isolation-test/`，Windows 隔离服务的系统测试包 | 同 `windows` |

产物在 `packages/`，附 `SHA256SUMS`，不进 Git。第一次要建镜像、下载依赖，之后走缓存。

时间参考（M 系列、8 核）：Linux x64 约 8 分钟，Windows 约 6 分钟（改了代码再打约 3 分钟），macOS 约 4 分钟。

### 运营版

照旧用环境变量，脚本会带进容器：`AURA_API_BASE`、`AURA_LEASE_PUBLIC_KEY`、`AURA_UPDATER_PUBKEY`。
要生成更新包，再设 `TAURI_SIGNING_PRIVATE_KEY`（私钥内容或文件路径）和 `TAURI_SIGNING_PRIVATE_KEY_PASSWORD`。

### 在 Windows 上

Windows 10/11 x64，装好：

| 工具 | 说明 |
|---|---|
| Git、Node.js 22+ | — |
| Go | 不低于 `core/go.mod` 里的版本 |
| Rust | 用 rustup 安装，默认工具链 `stable-x86_64-pc-windows-msvc` |
| Visual Studio Build Tools 2022 | 勾选“使用 C++ 的桌面开发” |

不用装 CMake、NASM 和 NSIS：前两个用不到，NSIS 由打包工具第一次打包时自动下载（从 GitHub 下，要能访问）。不用 Docker。

```powershell
git clone -b dev git@github.com:liusu2100-sys/AuraClash.git
cd AuraClash
npm ci
npm run pack
```

运营版在 `npm run pack` 之前先设环境变量，只对当前窗口有效：

```powershell
$env:AURA_API_BASE = "https://第一个域名,https://第二个域名"
$env:AURA_LEASE_PUBLIC_KEY = "后台公钥"
npm run pack
```

环境变量改了以后重新打包即可，会自动重新编译。产物同样在 `packages\`。`npm run pack -- windows-test` 打出系统测试包，可以直接在这台机器上跑。

装了 Docker Desktop 的话，Windows 上也能打 Linux x64 的包，不用模拟，比在 Apple 芯片上快：`npm run pack -- linux`。macOS 的包只能在 macOS 上打。

`npm run check` 要 bash，Windows 上改为逐条运行：

```powershell
cd core; go vet ./...; go test ./...; cd ..
npm run typecheck; npm test
cd guard; cargo test --locked --features fake; cd service; cargo test --locked; cd ..\..
npm run core:build; cd src-tauri; cargo test --locked; cd ..
```

### 签名

- Windows：没有代码签名证书，安装时 SmartScreen 提示“未知发布者”，点“更多信息 → 仍要运行”。
- macOS：没有 Developer ID 证书，用临时签名，别人下载后第一次要在“系统设置 → 隐私与安全性”里点“仍要打开”。有证书时设 `APPLE_SIGNING_IDENTITY`。
  严格隔离服务（`aura-isolation`）随包一起打，临时签名也能装：服务按主程序的签名摘要认人，要求开启 hardened runtime，打包脚本已经打开。开发时 `tauri dev` 之前先运行 `npm run isolation:build`；开发版的程序没有 hardened runtime，装不了服务，界面会说明。

## 检查

```sh
npm run check                   # 全部
npm run check -- go web         # 只跑几组
```

| 组 | 内容 |
|---|---|
| `go` | 内核：格式、静态检查、测试（带竞态检测），三个系统都能编译 |
| `web` | 界面：类型检查、测试、构建 |
| `mac` | 客户端（macOS）：测试、静态检查 |
| `guard` | 隔离引擎和服务：测试、故障穷举、静态检查 |
| `linux` | Docker 里：客户端和隔离服务的测试、静态检查，真实 nftables、TUN、路由的系统测试 |
| `deb` | 带 systemd 的 Debian 13 容器里装、升级、授权、断网时卸载。先打同架构的 deb（Apple 芯片用 `linux-arm64`） |
| `windows` | Docker 里：客户端和隔离服务的静态检查，单元测试用 Wine 跑 |

输出在 `packages/check/`。`linux`、`windows` 两组用打包的镜像，要先打过一次对应的包。环境不具备的项会单独列成“没跑”，不算通过。

还有两样单独跑：

- `npm run test:app`、`npm run test:app:account`、`npm run test:app:isolation`：驱动真实应用，会打开窗口。
- `packages/windows-isolation-test/run.cmd`：Windows 隔离服务的系统测试，要真的 Windows 和 Python 3，以管理员身份运行，会短暂断网，跑完自己恢复。只在测试机上跑。

## 常见问题

**`exec format error`**：Docker 里的 x64 模拟没在运行，重启 Docker Desktop 就好。模拟的登记整个虚拟机共用，特权容器里跑 systemd 会把它清掉；这里的安装包测试已经屏蔽了相关单元，跑完还会核对。

**想从头编译**：`docker volume rm aura-pack-linux-work aura-pack-windows-work`。
