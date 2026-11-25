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
| `windows` | `AuraClash_*_x64-setup.exe`，含隔离服务 | Docker 里交叉编译（cargo-xwin、NSIS） |
| `macos` | `AuraClash_*_aarch64.dmg`，装了 `x86_64-apple-darwin` 目标时另有 x64 | 本机 |
| `windows-test` | `packages/windows-isolation-test/`，Windows 隔离服务的系统测试包 | 同 `windows` |

产物在 `packages/`，附 `SHA256SUMS`，不进 Git。第一次要建镜像、下载依赖，之后走缓存。

时间参考（M 系列、8 核）：Linux x64 约 8 分钟，Windows 约 6 分钟（改了代码再打约 3 分钟），macOS 约 4 分钟。

### 运营版

照旧用环境变量，脚本会带进容器：`AURA_API_BASE`、`AURA_LEASE_PUBLIC_KEY`、`AURA_UPDATER_PUBKEY`。
要生成更新包，再设 `TAURI_SIGNING_PRIVATE_KEY`（私钥内容或文件路径）和 `TAURI_SIGNING_PRIVATE_KEY_PASSWORD`。

### 签名

- Windows：没有代码签名证书，安装时 SmartScreen 提示“未知发布者”，点“更多信息 → 仍要运行”。
- macOS：没有 Developer ID 证书，用临时签名，别人下载后第一次要在“系统设置 → 隐私与安全性”里点“仍要打开”。有证书时设 `APPLE_SIGNING_IDENTITY`。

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
