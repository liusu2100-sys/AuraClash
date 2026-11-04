# Mac 版对应优化说明

这份说明对应 Windows 调试程序上已经做过的优化。源码是同一份。Mac 用这份代码编译时，共用部分会直接带上。Windows 专有的部分不要照搬，Mac 用下面写的对应做法。

纯净度、滥用库和可信分按现有决定先不做。没有滥用记录时，体检里的信誉显示「无依据」。

## Mac 会直接带上

这些改动没有写成 Windows 专用。Mac 编出来就应该有。

### 内核没启动时也能看节点

订阅已经导入、内核还没起来时，概览不再一直停在「暂无出口」，会显示「正在读取节点」。节点和策略组从当前配置读出来。这个阶段的测速只做到节点服务器的 TCP 连接耗时，连不上记为 0，不走代理协议。配置里已经有节点时，不再为了打开界面去下载代理集合。

相关代码：`src-tauri/src/commands.rs` 里的 `profile_proxies`、`profile_delay`，以及 `src/store/app.ts`、`src/pages/Dashboard.tsx`。

### 网络体检

打开体检页或切换出口时，自动查询当前出口 IP。可以改查指定的公网 IP。结果分成网络类型、代理与匿名、IP 信誉、地区一致性、网络注册、环境，以及场景参考（推荐、谨慎、不建议）。没有滥用记录时，信誉显示「无依据」，不用别的分数冒充。内网和回环地址不参与出口质量评分。

相关代码：`core/aura/doctor.go` 的 `ScoreQuality`，`src/pages/Doctor.tsx`。

### 系统代理

停止内核时，如果系统代理是本程序设的，会一并清掉。Mac 仍走 `networksetup`。绕过列表仍是逗号分隔的网段，不是 Windows 那套分号加 `<local>`。

相关代码：`src-tauri/src/sysproxy.rs`、`src-tauri/src/system.rs`、`src-tauri/src/settings.rs` 里的 `default_bypass`。

### 界面

顶栏有内核电源按钮，可以看运行状态并重启。命令面板在 Mac 上显示 ⌘K。侧栏给红绿灯留出左侧空白。设置里的 Redir / TProxy 端口在 Mac 上保留，只在 Windows 上隐藏。

相关代码：`src/components/layout/Shell.tsx`、`src/pages/Settings.tsx`。

### 桌面和手机分开

托盘、全局快捷键、系统代理、PAC 和内核启动只在桌面端。Mac 属于桌面端，这些都要保留。安卓才不启动内核，并提示虚拟网卡还没接入。

相关代码：`src-tauri/src/lib.rs`。托盘和快捷键在桌面用 `tray.rs`、`hotkeys.rs`，手机用对应的 `*_mobile.rs`。

### 订阅下载的证书

改用内置 Mozilla 根证书只发生在安卓，为的是避免平台证书校验器在没有 JVM 时把导入订阅卡死。Mac 继续用系统证书校验，不要改成那套内置根证书。

相关代码：`src-tauri/src/profiles.rs` 的 `mozilla_tls_config`，仅在 `target_os = "android"` 时接入。

## Windows 专有，Mac 不要照搬

### 界面被强杀后，内核跟着退出

Windows 做了两层：

- 把内核放进带 `KILL_ON_JOB_CLOSE` 的 Job。界面进程退出，包括被强杀，句柄关闭，内核随之结束。
- 内核再用进程句柄等待父进程。Windows 不会把孤儿进程交给 PID 1，轮询父进程号发现不了界面已经退出。

Mac 没有 Job Object。对应做法已经在 Unix 代码里：内核启动参数带 `-watch-parent`。父进程退出或被 PID 1 收养后，内核自己退出。Mac 上要确认的是强杀界面后 `aura-core` 会退出，而不是再做一个 Job。

相关代码：`src-tauri/src/core.rs` 里 Windows 的 Job；`core/parent_unix.go`（Mac 走这个文件）；`core/parent_windows.go`（不要编进 Mac）。

### 虚拟网卡提权

Windows 没有 setuid。未提权时打开 TUN，或点「以管理员重启」，会弹出 UAC。当前进程先退出，再以管理员身份打开整个程序。用户拒绝授权时，按普通权限重新打开，并且不带着 TUN 启动内核，避免内核直接启动失败。是否已提权用访问令牌判断，不再调用 `net session`。

Mac 不要把整个程序以 root 重新打开。Mac 继续用现有的「授权」按钮：通过系统密码框执行 `chown root:admin` 和 `chmod u+s`，只给内核 setuid。界面上只有 Windows 显示「以管理员重启」，Mac 和 Linux 仍显示「授权」。

相关代码：`src-tauri/src/core.rs` 的 `grant_tun_permission`、`spawn_elevated_restarter`（后者仅 Windows）；`src/pages/Settings.tsx` 里的 `isWin` 分支。

### 顶栏右边距

Windows 为系统标题按钮留了 148 像素。Mac 只留左侧红绿灯，不要加这 148 像素。

相关代码：`src/components/layout/Shell.tsx`。`platform === 'windows'` 才设置 `paddingRight: 148`，`platform === 'macos'` 使用左侧 `pl-[84px]`。

## Mac 上建议核对

用同一份源码编出 Mac 程序后，核对这几项：

- 未授权时点「授权」，输入密码后 TUN 能创建。不必把整个程序以 root 重新打开。
- 强制退出界面后，内核进程消失。
- 没订阅时概览是「暂无出口」。有订阅但内核未就绪时是「正在读取节点」。
- 体检页能查出出口 IP。没有滥用数据时显示「无依据」。
- 系统代理开关能改 Mac 的网络服务。退出或停止内核后，本程序设过的代理能恢复。
- 顶栏命令面板显示 ⌘K。窗口按钮不和红绿灯或右侧内容重叠。
- 设置里能看到 Redir / TProxy。绕过列表是 Mac 那套逗号分隔的地址。
