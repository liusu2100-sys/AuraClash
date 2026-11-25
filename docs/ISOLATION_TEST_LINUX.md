# 严格隔离：Debian 13 测试步骤

适用：Debian 13（x64，带桌面），测试版安装包 `AuraClash_*_amd64.deb`。

**先看恢复方法，再开始测。** 隔离开着时公网是断的，出了问题按这个恢复：

| 情况 | 做法 |
|---|---|
| 界面正常 | 「安全工具」→ 关闭隔离 |
| 界面关不了 | 终端运行 `sudo /usr/libexec/aura-isolation/aura-isolation recover` |
| 上面也不行 | `sudo nft delete table inet aura_isolation`，再 `sudo systemctl disable --now aura-isolation` |
| 不想要了 | `sudo apt remove aura-clash`，卸载时会先恢复网络 |

远程登录（SSH、远程桌面）默认放行 22、3389、5900 三个端口的局域网连接。**用别的端口远程的，开启前先在界面上加上，否则会断开。** 不在同一网段的远程（例如经 VPN、公网）也会断。

## 准备

1. 已经装了 Debian Proxy Guard 的机器，先确认它是关闭状态，两套不能同时开。
2. 关掉别的 VPN、Clash 的虚拟网卡（TUN）。
3. 安装：

    ```sh
    sudo apt install ./AuraClash_*_amd64.deb
    systemctl is-active aura-isolation      # 应显示 active
    ```

4. 打开 AuraClash，导入订阅。节点要是 VLESS、Trojan、VMess、Shadowsocks，Hysteria2 等用不了。

## 测什么

| # | 做什么 | 应该看到 |
|---|---|---|
| 1 | 「安全工具」→ 授权使用，输管理员密码 | 出现节点列表 |
| 2 | 选 1～2 个节点，勾确认，开启 | 十几秒内三种状态都变绿 |
| 3 | 浏览器打开几个网站；`curl https://www.cloudflare.com/cdn-cgi/trace` | `ip=` 是节点的地址，不是家里的 |
| 4 | `dig @192.168.1.1 example.com`（换成你的路由器） | 能查到结果（由隔离内核回答，不是路由器） |
| 5 | `curl --interface 网卡名 https://www.baidu.com -m 5` | 连不上 |
| 6 | `curl -6 https://ipv6.google.com -m 5` | 连不上 |
| 7 | 局域网另一台电脑 SSH 到本机 | 正常；本机主动连局域网别的机器连不上 |
| 8 | 退出 AuraClash | 网络照旧经节点，隔离不解除 |
| 9 | `sudo systemctl kill -s KILL aura-isolation`，马上 `curl -m 5 https://www.baidu.com` | 连不上；几秒后自动恢复 |
| 10 | 换个 Wi-Fi，或拔插网线 | 断一下后自动恢复 |
| 11 | 合盖睡眠 5 分钟再打开 | 自动恢复 |
| 12 | 重启电脑，不打开 AuraClash | 开机后网络直接经节点 |
| 13 | 有 Docker 的：`docker run --rm curlimages/curl -s https://www.cloudflare.com/cdn-cgi/trace` | `ip=` 是节点的地址 |
| 14 | 换节点、改局域网端口 | 不断网或只断一两秒 |
| 15 | 关闭隔离 | 恢复直连，`sudo nft list tables` 里没有 `aura_isolation` |

第 10～12 项是自动测试覆盖不到的，最重要。

## 反馈

哪一项不对，把下面的输出发来（里面没有节点密码）：

```sh
systemctl status aura-isolation --no-pager | tail -20
sudo nft list table inet aura_isolation
ip rule; ip route show table 28642
ip -br link
```

## 已知限制

- 公网、别的网段不能主动连到本机；局域网连本机映射出来的 Docker 端口也不行。
- 本机不能主动访问局域网设备（打印机、NAS 等）。
- 有人用管理员身份执行 `nft flush ruleset` 清空整个防火墙时，会有几毫秒的空隙，然后自动重建。
- 绕过系统防火墙的程序（管理员权限的原始套接字）拦不住。
