# macOS 严格隔离：在另一台 Mac 上拉取、打包、测试

分支：`feat/macos-isolation`（从 `dev` 的 `a4c18a1` 开出，还没合并回 `dev`）。

这个分支做了什么：
- macOS 上的严格隔离改由系统服务 `aura-isolation` 执行，不需要 Developer ID 证书，临时签名的安装包就能装。
- 严格隔离可以勾选“只用出口在美国的节点”（只在 macOS 上显示）。
- 删除了原来要 Developer ID 才能用的“严格防直连”和 Swift 系统助手。
- Windows、Linux、安卓的服务和界面保持原样（“严格防直连”那块灰着的开关在所有平台都去掉了）。

设计细节见 [NETWORK_ISOLATION.md](NETWORK_ISOLATION.md)，完整测试表见 [ISOLATION_TEST_MACOS.md](ISOLATION_TEST_MACOS.md)。

## 1. 准备环境

需要 macOS 13 以上，以及：

| 工具 | 要求 | 检查 |
|---|---|---|
| Xcode 命令行工具 | 有就行 | `xcode-select -p` |
| Node | 22 以上 | `node -v` |
| Go | 和 `core/go.mod` 一致（现在是 1.27.3） | `go version` |
| rustup | 稳定版 | `rustup show` |
| Git | 有就行。仓库 `liusu2100-sys/AuraClash` 是公开的，用 HTTPS 拉取不用登录 | `git --version` |

用 Homebrew 装的 rustup 不在默认路径里，先加上：

```sh
export PATH="/opt/homebrew/opt/rustup/bin:$HOME/.cargo/bin:$PATH"
```

要打 Intel 版再加：`rustup target add x86_64-apple-darwin`。不加的话只打 Apple 芯片版，Intel 版会提示跳过。

## 2. 拉取代码

**这台电脑还没有仓库：**

```sh
git clone -b feat/macos-isolation https://github.com/liusu2100-sys/AuraClash.git
cd AuraClash
```

只拉取不推送，所以不需要配置 SSH 密钥。

**已经有仓库：** 先确认没有没提交的改动，再切过去。

```sh
cd AuraClash
git status                      # 有改动的话先 git stash 或提交
git fetch origin
git switch feat/macos-isolation # 第一次会自动跟踪 origin/feat/macos-isolation
git pull
git log --oneline -1            # 应该是本文所在的提交或更新
```

内核、隔离服务这些编译出来的文件不在仓库里。切过分支以后要重新编（打包脚本会自动做）。

## 3. 打包

```sh
npm ci
npm run pack -- macos
```

第一次大约 10～20 分钟。成功后产物在 `packages/`：

- `AuraClash_0.2.0_aarch64.dmg`（装了 x86_64 目标的话还有 Intel 版）
- `SHA256SUMS`

打的是不需要登录的普通版。要打运营版（连账号服务），打包前设好环境变量 `AURA_API_BASE`、`AURA_LEASE_PUBLIC_KEY`、`AURA_UPDATER_PUBKEY`，见 `scripts/pack.mjs` 开头的说明。

只想在开发模式下看界面：

```sh
npm run core:build && npm run isolation:build && npm run tauri dev
```

开发模式的程序没有 hardened runtime，**装不了隔离服务**，点安装会提示请使用正式打包的版本。测隔离一定要用上面打出来的 dmg。

## 4. 安装前检查

把 dmg 里的 `AuraClash.app` 拖进「应用程序」，然后：

```sh
codesign -dv /Applications/AuraClash.app 2>&1 | grep flags   # 要看到 runtime
ls /Applications/AuraClash.app/Contents/MacOS/                # 要有 aura-isolation
```

临时签名的包第一次打开会被拦：到「系统设置 → 隐私与安全性」点「仍要打开」。

开始测之前：
- 关掉别的 VPN、Clash 的增强模式（TUN），以及 AuraClash 自己的 TUN 模式。
- 订阅里要有 VLESS、Trojan、VMess 或 Shadowsocks 节点（Hysteria2 等不支持）。
- 用别的端口远程这台电脑的，开启前在界面上加上那个端口，默认只放行 22、3389、5900。

## 5. 出问题时怎么恢复（先记下来）

开启隔离后公网只能经所选节点，断网是预期行为。要恢复：

| 情况 | 做法 |
|---|---|
| 界面正常 | 「安全工具 → 严格隔离」点「关闭隔离」 |
| 界面关不了 | `sudo "/Library/Application Support/AuraClash Isolation/aura-isolation" recover` |
| 上面也不行 | `sudo pfctl -a com.apple/000.aura-isolation -F rules`，再到「系统设置 → 网络 → 详细信息 → DNS」删掉 `198.18.0.2` |
| 测完不想留 | `sudo "/Library/Application Support/AuraClash Isolation/aura-isolation" uninstall` |

## 6. 测试

按 [ISOLATION_TEST_MACOS.md](ISOLATION_TEST_MACOS.md) 里的 20 项走。最先测这几项：

1. 「安全工具 → 严格隔离」点「安装隔离服务」，输管理员密码，出现节点列表。
2. 选 1～2 个节点，勾确认，开启：十几秒内“防直连、接管、代理”三项都变绿。
3. `curl https://www.cloudflare.com/cdn-cgi/trace` 里的 `ip=` 是节点的地址。
4. `curl --interface en0 https://www.baidu.com -m 5` 连不上（`en0` 换成你的网卡）。
5. 关闭隔离后恢复直连，`scutil --dns | grep nameserver` 回到原来的 DNS。
6. 勾选“只用出口在美国的节点”：美国节点能开，非美国节点开启前就被拒绝。

自动测试覆盖不到、最需要真机确认的：换 Wi-Fi、睡眠唤醒、重启后不打开 AuraClash、服务被杀后自动拉起。

## 7. 反馈

哪一项不对，把下面的输出贴回来（里面没有节点密码）：

```sh
sudo launchctl print system/io.github.auraclash.isolation | head -30
sudo tail -50 /var/log/aura-isolation.log
sudo pfctl -s info | head -3; sudo pfctl -s rules; sudo pfctl -a com.apple -s Anchors
sudo pfctl -a com.apple/000.aura-isolation -s rules
netstat -rn -f inet | head -20
scutil --dns | grep nameserver
```

再附上界面上的报错原文，和「严格隔离」面板底部“最近一次操作”展开后的步骤耗时。

## 8. 测完以后

- 测试通过：告诉我，再决定怎么合并回 `dev`（`dev` 上有一批别人没提交的改动，和本分支的 `src-tauri/tauri.macos.conf.json`、`package.json` 有冲突，要一起处理）。
- 要在 Windows 上确认没受影响：在 Windows 电脑上拉同一个分支，按 [LOCAL_BUILD.md](LOCAL_BUILD.md) 运行 `npm run pack -- windows`，装上后功能应该和 `dev` 上的完全一样。
