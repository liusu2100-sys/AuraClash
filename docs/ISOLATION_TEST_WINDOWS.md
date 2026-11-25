# 严格隔离：Windows 11 测试步骤

适用：Windows 11（x64），测试版安装包 `AuraClash_*_x64-setup.exe`。

**先看恢复方法，再开始测。** 隔离开着时公网是断的，出了问题按这个恢复：

| 情况 | 做法 |
|---|---|
| 界面正常 | 「安全工具」→ 关闭隔离 |
| 界面关不了 | 右键开始菜单 → 终端（管理员），运行 `& "$env:ProgramFiles\AuraClash Isolation\aura-isolation.exe" recover` |
| 想彻底卸掉隔离服务 | 同上，把 `recover` 换成 `uninstall` |
| 卸载 AuraClash | 会弹出确认，先恢复网络再卸掉隔离服务 |

远程桌面（3389）的局域网连接默认放行。**不在同一网段的远程（例如经 VPN、公网）会断。**

## 准备

1. 关掉别的 VPN、Clash 的虚拟网卡（TUN）。
2. 运行安装包。没有代码签名，SmartScreen 会提示“未知发布者”，点“更多信息 → 仍要运行”。
3. 打开 AuraClash，导入订阅。节点要是 VLESS、Trojan、VMess、Shadowsocks，Hysteria2 等用不了。

## 测什么

| # | 做什么 | 应该看到 |
|---|---|---|
| 1 | 「安全工具」→ 安装隔离服务，在系统窗口点“是” | 几秒后出现节点列表；服务列表里有“AuraClash 严格隔离”，正在运行 |
| 2 | 选 1～2 个节点，勾确认，开启 | 半分钟内三种状态都变绿（第一次要装虚拟网卡驱动） |
| 3 | 浏览器打开几个网站；`curl.exe https://www.cloudflare.com/cdn-cgi/trace` | `ip=` 是节点的地址，不是家里的 |
| 4 | `nslookup example.com 192.168.1.1`（换成你的路由器） | 超时 |
| 5 | `curl.exe --interface 本机局域网地址 https://www.baidu.com -m 5` | 连不上 |
| 6 | 局域网另一台电脑远程桌面到本机 | 正常；本机主动连局域网别的机器连不上 |
| 7 | 退出 AuraClash | 网络照旧经节点，隔离不解除 |
| 8 | 管理员终端 `taskkill /f /im aura-core.exe`，马上 `curl.exe -m 5 https://www.baidu.com` | 连不上；几秒后自动恢复 |
| 9 | 换个 Wi-Fi，或拔插网线 | 断一下后自动恢复 |
| 10 | 睡眠 5 分钟再唤醒 | 自动恢复 |
| 11 | 重启电脑，不打开 AuraClash | 开机后网络直接经节点 |
| 12 | 换节点、改局域网端口 | 不断网或只断一两秒 |
| 13 | 关闭隔离 | 恢复直连，网络连接里没有 `AuraIsolation` |

第 9～11 项是自动测试覆盖不到的，最重要。

## 自动测试（可选，建议先做）

`windows-isolation-test` 文件夹是隔离服务的系统测试，18 项，约两分钟。会短暂断网，跑完自己恢复网络、网卡设置和测试账户；最多 20 分钟一定恢复。

1. 装为所有用户安装的 Python 3：管理员终端 `winget install Python.Python.3.13 --scope machine`。
2. 装过隔离服务的，先关闭隔离，再用上面的 `uninstall` 卸掉。没卸的话它会拒绝开始。
3. 网络要能直连 `1.1.1.1`、`1.0.0.1` 和 `www.cloudflare.com`（测试用的节点就在本机、直接出网）。连不上时它会拒绝开始，跳过这一节即可。
4. 右键 `run.cmd` → 以管理员身份运行，最后应显示“总计 18，通过 18，失败 0”。

中途被关掉、网络没恢复的，管理员终端到这个文件夹里运行 `.\aura-isolation.exe uninstall`。

## 反馈

哪一项不对，把下面的输出发来（管理员终端，里面没有节点密码）：

```powershell
sc.exe query AuraIsolation
Get-NetAdapter | Format-Table Name,InterfaceDescription,Status
Get-NetRoute -AddressFamily IPv4 | Where-Object DestinationPrefix -in '0.0.0.0/0','0.0.0.0/1','128.0.0.0/1' | Format-Table
Get-Content "$env:ProgramData\AuraClash Isolation\core.log" -Tail 20
```

## 已知限制

- 隔离时 WSL2、Docker Desktop、Hyper-V 虚拟机没有网络。用外部交换机的 Hyper-V 虚拟机会被检测出来，不让开启。
- 本机不能主动访问局域网设备（打印机、NAS、网络共享等）。
- 程序更新后要再授权一次（系统窗口点“是”）。
- 管理员权限的驱动程序绕过系统过滤层的，拦不住。
