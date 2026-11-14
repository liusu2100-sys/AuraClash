# 2026-11-14 验证记录

对应 [完整报告](../AUDIT_2026-11-14.md)，基线 `dev / 71cce4a`。本目录只保存报告附件、模拟截图与合成数据复现工具，没有真实订阅或凭证。

> 本文是修复前的审计记录。当前工作区已有第一轮修复，原崩溃样例会被输入上限拒绝，原去重/监听样例的结果也已改变；最新验证见 [第一轮优化记录](../OPTIMIZATION_2026-11-14.md)。

## 已执行检查

```text
npm test
  6 files passed; 39 tests passed
npm run build
  tsc and vite production build passed
go vet ./...
  exit 0
go test -race ./...
  aura-core: ok; aura-core/aura: ok
cargo test --locked --offline
  library: 57 passed, 1 ignored (native keychain)
cargo test --locked --offline --test pipeline_e2e --test panel_e2e --test account_e2e -- --nocapture
  pipeline: 3 passed, current source core rebuilt first
  panel: local core usage checked; netboard part skipped
  account: NETBOARD_DIR not provided, body skipped
cargo clippy --locked --offline --all-targets -- -D warnings
  exit 0
node scripts/ui-e2e.mjs
  43 passed, 0 failed (mock backend)
```

Rust 命令在本机使用：

```sh
export PATH=/Users/tangjin/.rustup/toolchains/stable-aarch64-apple-darwin/bin:$PATH
```

Go 检查使用 `GOTOOLCHAIN=local GOPROXY=off GOCACHE=/private/tmp/auraclash-audit-go-cache`。本机沙箱默认禁止回环端口监听，网络测试在允许本机临时监听的执行环境复跑。未开启 TUN，未切换系统代理。

## 合成数据问题复现

### 配置、去重与备份

[repro-config.rs](repro-config.rs) 调用当前编译库的公开逻辑。它在 `/private/tmp/auraclash-audit-20261114/synthetic` 写入合成凭证并生成 ZIP。

项目根目录执行：

```sh
cargo_path=/Users/tangjin/.rustup/toolchains/stable-aarch64-apple-darwin/bin
"$cargo_path/rustc" --edition=2021 docs/audit-2026-11-14/repro-config.rs \
  --extern auraclash_lib=src-tauri/target/debug/deps/libauraclash_lib.rlib \
  -L dependency=src-tauri/target/debug/deps \
  -o /private/tmp/auraclash-audit-20261114/repro
/private/tmp/auraclash-audit-20261114/repro
```

前置条件：上述目录存在，且已在 src-tauri 完成相应 cargo test。其他机器需调整 Rust 工具链路径；这份附件保留的是当前本机复现方式。

观察结果：

```text
dedupe: input=2, kept=1, dropped=1
runtime: allow-lan=Some(false), additional-listeners=1

ZIP 中存在：
SYNTHETIC_CONTROLLER_SECRET
SYNTHETIC_WEBDAV_PASSWORD
SYNTHETIC_SUB_TOKEN
SYNTHETIC_NODE_PASSWORD

ZIP 中不存在：SYNTHETIC_ACCOUNT_TOKEN
```

[listener.yaml](listener.yaml) 仅做解析校验：

```sh
src-tauri/binaries/aura-core-aarch64-apple-darwin \
  -d /private/tmp/auraclash-audit-20261114/listener-core \
  -f "$PWD/docs/audit-2026-11-14/listener.yaml" -t
```

输出“配置校验通过”。本次没有启动此监听，未把合成代理暴露到 LAN。

### 授权时间边界

从项目 core 目录运行：

```sh
go run ../docs/audit-2026-11-14/repro-consent.go
```

脚本只在临时目录写入合成小时统计，采用“该小时第 30 分钟授权”的起点公式调用公开 Export。

观察结果：导出含 100 上传字节、900 下载字节和 `before-consent.example`。没有启动上报器或向后台发请求；结论针对授权边界和导出逻辑。

### 探测接口竞态

从项目 core 目录运行：

```sh
GOMAXPROCS=4 go run -race ../docs/audit-2026-11-14/repro-probe-race.go
```

该命令预期以失败结束，用独立辅助进程调用真实 handler；不启动用户客户端或系统代理。使用未知服务名，因此不做真实服务探测。合成配置的 mixed-port 为 0。

本次输出定位到 probe.go 的 L370 与 L382：

```text
WARNING: DATA RACE
fatal error: concurrent map writes
```

详见 [堆栈摘录](probe-race-excerpt.txt)。这与现有 `go test -race ./...` 通过不矛盾，原用例没有覆盖此输入。

## 界面记录

`ui-checks.json` 记录概览、订阅、设置在两个视口的 pageerror 和宽度数据；六个视图均没有页面异常或文档/main 横向溢出。

- 桌面：1360×900、深色。
- 窄屏：390×844、浅色。
- 数据：Mock Backend；截图不作为真实代理、VPN、账户或支付验收证据。

## 未完成的验收

真实 netboard 账号/上报、实际节点联网、完整 Tauri WebView `test:app`、TUN 和系统代理变更、Windows/Linux/Android 真机、自动更新和签名发行。本机钥匙串真实写读测试默认 ignored，本次保持该状态。
