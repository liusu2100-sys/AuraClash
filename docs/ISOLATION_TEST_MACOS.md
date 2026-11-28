# 严格隔离：macOS 测试步骤

适用：macOS 13 及以上（Apple 芯片或 Intel），用 `npm run pack -- macos` 打出的安装包。不需要 Developer ID 证书，临时签名的包就能装隔离服务。

**先看恢复方法，再开始测。** 隔离开着时公网是断的，出了问题按这个恢复：

| 情况 | 做法 |
|---|---|
| 界面正常 | 「安全工具」→ 关闭隔离 |
| 界面关不了 | 终端运行 `sudo "/Library/Application Support/AuraClash Isolation/aura-isolation" recover` |
| 上面也不行 | `sudo pfctl -a com.apple/000.aura-isolation -F rules`，再到「系统设置 → 网络 → 详细信息 → DNS」把 `198.18.0.2` 删掉 |
| 不想要了 | `sudo "/Library/Application Support/AuraClash Isolation/aura-isolation" uninstall`，会先恢复网络再删服务 |

远程登录（SSH、屏幕共享、远程桌面）默认放行 22、3389、5900 三个端口的局域网连接。**用别的端口远程的，开启前先在界面上加上，否则会断开。** 不在同一网段的远程（例如经 VPN、公网）也会断。

## 准备

1. 关掉别的 VPN、Clash 的增强模式（TUN），以及 AuraClash 自己的 TUN 模式。有别的程序在接管公网时会拒绝开启。
2. 把 `AuraClash.app` 拖进「应用程序」再打开。临时签名的包第一次打开要在「系统设置 → 隐私与安全性」里点「仍要打开」。
3. 确认主程序开了 hardened runtime（服务要求这一项）：

    ```sh
    codesign -dv /Applications/AuraClash.app 2>&1 | grep flags   # 要有 runtime
    ls /Applications/AuraClash.app/Contents/MacOS/                # 要有 aura-isolation
    ```

4. 导入订阅。节点要是 VLESS、Trojan、VMess、Shadowsocks，Hysteria2 等用不了。

## 测什么

| # | 做什么 | 应该看到 |
|---|---|---|
| 1 | 「安全工具」→ 安装隔离服务，输管理员密码 | 出现节点列表；`sudo launchctl print system/io.github.auraclash.isolation` 里是 running |
| 2 | 选 1～2 个节点，勾确认，开启 | 十几秒内三种状态都变绿 |
| 3 | 浏览器打开几个网站；`curl https://www.cloudflare.com/cdn-cgi/trace` | `ip=` 是节点的地址，不是家里的 |
| 4 | `scutil --dns \| grep nameserver` | 只有 `198.18.0.2` |
| 5 | `dig @192.168.1.1 example.com +time=3`（换成你的路由器） | 查不到：直接问局域网 DNS 的请求被拒绝，只有经 `198.18.0.2` 的能查 |
| 6 | `curl --interface en0 https://www.baidu.com -m 5`（换成你的网卡） | 连不上 |
| 7 | `curl -6 https://ipv6.google.com -m 5` | 连不上 |
| 8 | 局域网另一台电脑 SSH 或屏幕共享到本机 | 正常；本机主动连局域网别的机器连不上 |
| 9 | 退出 AuraClash | 网络照旧经节点，隔离不解除 |
| 10 | `sudo launchctl kill SIGKILL system/io.github.auraclash.isolation`，马上 `curl -m 5 https://www.baidu.com` | 连不上（规则还在 PF 里）；几秒后服务被拉起，自动恢复 |
| 11 | `sudo pfctl -a com.apple/000.aura-isolation -F rules`（模拟别人清规则） | 一两秒内规则被补回，`sudo pfctl -a com.apple/000.aura-isolation -s rules` 不为空 |
| 12 | 换个 Wi-Fi，或插拔网线、USB 网卡 | 断一下后自动恢复；新网卡的 DNS 也被设成 `198.18.0.2` |
| 13 | 合盖睡眠 5 分钟再打开 | 自动恢复 |
| 14 | 重启电脑，不打开 AuraClash | 开机后网络经节点；服务起来之前的几秒可能有空隙，记下来 |
| 15 | 有 Parallels、VMware 共享网络的：在虚拟机里 `curl https://www.cloudflare.com/cdn-cgi/trace` | `ip=` 是节点的地址，或者连不上；不能是家里的地址 |
| 16 | 换节点、改局域网端口 | 不断网或只断一两秒 |
| 17 | 勾选“只用出口在美国的节点”后开启：选一个美国节点，再试一个非美国节点 | 美国节点能开启并显示“出口地区 美国”；非美国节点开启前就被拒绝，网络不受影响 |
| 18 | 关闭隔离 | 恢复直连；`scutil --dns` 回到原来的 DNS；`sudo pfctl -a com.apple/000.aura-isolation -s rules` 为空 |
| 19 | 更新 AuraClash（换一个新打的包）后打开 | 提示重新授权；授权后照常使用 |
| 20 | 隔离开着时卸载：`sudo ".../aura-isolation" uninstall` | 先恢复网络（DNS、规则都还原），再删服务和专用用户 `_auraisolation` |

第 12～15 项是自动测试覆盖不到的，最重要。

## 反馈

哪一项不对，把下面的输出发来（里面没有节点密码）：

```sh
sudo launchctl print system/io.github.auraclash.isolation | head -30
sudo tail -50 /var/log/aura-isolation.log
sudo pfctl -s info | head -3; sudo pfctl -s rules; sudo pfctl -a com.apple -s Anchors
sudo pfctl -a com.apple/000.aura-isolation -s rules
netstat -rn -f inet | head -20
scutil --dns | grep nameserver
```

## 已知限制

- 本机不能主动访问局域网设备（打印机、NAS、AirPlay 等），隔离期间 AirDrop 也用不了。
- 开启时会清掉 PF 里所有已有的连接状态，别的用 PF 的程序（例如 Internet 共享）已有的连接会断一次。
- 隔离期间系统 DNS 被设成 `198.18.0.2`。关闭、恢复时按开启前的记录还原；隔离期间手动改过的 DNS 会被覆盖。
- 开机时服务由 launchd 尽早启动，但不保证早于所有联网的程序，开机最初几秒可能有空隙（第 14 项）。
- 有人用管理员身份执行 `pfctl -d`、`pfctl -F all` 时会有不到一秒的空隙，然后自动重建。
- 绕过系统防火墙的程序（管理员权限、内核扩展、网络扩展）拦不住。
