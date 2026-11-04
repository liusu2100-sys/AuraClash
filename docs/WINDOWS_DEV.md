# Windows 开发说明

这份说明写给在 Windows 上接手开发的人（包括 Claude Code 新会话）。它说明怎么搭环境、怎么跑测试，以及 Windows 版还剩哪些工作。

## 分支与版本

| 分支 / 标签 | 内容 |
| --- | --- |
| `v0.1.0` 标签（`main`） | 基础版本 |
| `dev` | 进阶版本 0.2.0：本机流量统计 + 面板用量上报，见 [PANEL_PROTOCOL.md](PANEL_PROTOCOL.md) |

Windows 适配在 `dev` 上继续开发。

## 环境

| 工具 | 说明 |
| --- | --- |
| Git | — |
| Node.js 22 | — |
| Go | 版本以 `core/go.mod` 为准 |
| Rust | 用 rustup 安装，默认工具链选 `stable-x86_64-pc-windows-msvc` |
| Visual Studio Build Tools | 安装时勾选「使用 C++ 的桌面开发」 |
| WebView2 | Windows 10/11 一般自带 |
| PHP 8.1+ | 可选，只有运行 netboard 端到端测试时才需要 |

## 运行

```powershell
git clone git@github.com:liusu2100-sys/AuraClash.git
cd AuraClash
git checkout dev
npm ci
npm run core:build     # 生成 src-tauri/binaries/aura-core-x86_64-pc-windows-msvc.exe
npm run tauri dev
```

- 开发时 `tauri dev` 需要 1420 端口空闲。
- 只调界面、不想启动内核时，可以运行 `npx vite --port 1420`，然后在浏览器里打开 `http://localhost:1420/?mock`。

## 测试

```powershell
cd core; go vet ./...; go test ./...; cd ..
npm run typecheck; npm test
cd src-tauri; cargo test; cd ..                 # 含内核端到端测试，需先 core:build
npx playwright install chromium
node scripts/ui-e2e.mjs                         # 需要先在 1420 端口运行 vite
```

如果要连同 netboard 一起测上报，先设置 `$env:NETBOARD_DIR="<netboard 目录>"`，再运行 `cargo test --test panel_e2e`。

## Windows 上已有的实现

| 功能 | 位置 | 实现方式 |
| --- | --- | --- |
| 启动内核时不弹控制台窗口 | `src-tauri/src/core.rs` | `CREATE_NO_WINDOW` |
| 清理残留的内核进程 | `core.rs` 中的 `kill_stale` | `tasklist` / `taskkill` |
| 判断 TUN 所需权限 | `core.rs` 中的 `tun_permission` | 能执行 `net session` 就视为管理员 |
| TUN 授权 | `core.rs` 中的 `grant_tun_permission` | 暂不支持，只提示「请以管理员身份运行」 |
| 系统代理（全局） | `sysproxy` crate | — |
| 系统代理（PAC） | `src-tauri/src/system.rs` 中的 `set_pac` | 写入注册表 `AutoConfigURL` |
| 默认绕过列表 | `src-tauri/src/settings.rs` 中的 `default_bypass` | Windows 专用格式（`;` 分隔，含 `<local>`） |
| 内核构建 | `scripts/build-core.mjs` | 支持 x64 与 ARM64 目标 |

## 待办（按优先级）

1. **实机验证并修复问题。** 以下各项都还没有在 Windows 上实际运行过，需要逐项测试：
   - 启动、关闭、托盘、开机自启；
   - 全局与 PAC 两种系统代理；
   - 以管理员身份运行时的 TUN（wintun）；
   - 订阅导入、流量统计页、面板上报；
   - 单实例与深链接；
   - 自动更新。
2. **PAC 设置需要通知系统刷新。** 现在只写了注册表，已经打开的程序可能不会立即生效。需要调用 `InternetSetOption`，传入 `INTERNET_OPTION_SETTINGS_CHANGED` 和 `INTERNET_OPTION_REFRESH`。
3. **服务模式。** 把内核注册为 Windows 服务，普通权限运行界面也能开启 TUN；同时需要添加防火墙规则。macOS 和 Linux 目前用 setuid 方案，也计划改成服务模式。
4. **安装包。** 目前生成 NSIS 和 MSI 两种。还有两项需要决定：
   - 是否内置固定版本的 WebView2，以兼容没有 WebView2 的系统；
   - 是否在 CI 中增加 ARM64 安装包。
5. **进程识别。** 「流量统计」里的应用排行依赖 mihomo 的进程识别（`find-process-mode`）。需要确认 Windows 上能拿到正确的进程名。

## 真实应用实测

`npm run test:app` 用独立 identifier 编译应用，隔离 HOME 后驱动真实界面、真实 Rust 命令和真实内核，不改系统代理、不开 TUN。脚本里的 `pgrep`、`scutil`、`unzip` 目前只在 macOS 上可用，要在 Windows 上跑需要先替换。

内核现在通过 `POST /aura/shutdown` 优雅退出（`core::stop`），Windows 上也走这条路，正常退出时统计不会丢。界面被强杀时 Job 会直接结束内核，最多丢 30 秒统计。

## CI 发版

推送 `v*` 标签后，`.github/workflows/build.yml` 会为四个平台打包，并生成一个草稿 Release。

开始之前需要做两件事：

- **配置签名私钥。** 在仓库 Secrets 里添加 `TAURI_SIGNING_PRIVATE_KEY`，内容是 `~/.tauri/auraclash.key`。没有它，生成更新包那一步会失败。
- **改更新地址。** `src-tauri/tauri.conf.json` 里的 `plugins.updater.endpoints` 还是占位的 `auraclash/auraclash`，要改成实际的仓库地址。另外，私有仓库的 Release 不能匿名下载，所以仓库保持私有期间，自动更新用不了。
