#!/usr/bin/env python3
"""VPN 通道的系统测试：建一个虚拟网卡，扮演安卓的 VpnService，把描述符交给真实的内核。

在容器里跑，只动容器自己的网络，用法见 docs/ANDROID_PLAN.md 的“内核改动怎么测”。
参数是内核程序（linux 版，打开 with_gvisor）。
"""
import array, fcntl, json, os, signal, socket, struct, subprocess, sys, threading, time, urllib.request

CORE = sys.argv[1]
HOME, SOCK = '/h', '/h/run/vpn.sock'
failed = []
hang = False


def sh(command):
    return subprocess.run(command, shell=True, capture_output=True, text=True)


def check(name, ok, info=''):
    print('  ✓' if ok else '  ✗', name, info, flush=True)
    if not ok:
        failed.append(name)


# —— 网络：别的应用用 uid 1000，走虚拟网卡；内核用 root，和安卓上“把自己排除在外”一样不走 ——
tun = os.open('/dev/net/tun', os.O_RDWR)
fcntl.ioctl(tun, 0x400454CA, struct.pack('16sH22x', b'tun0', 0x1001))
for command in (
    'ip addr add 172.19.0.1/30 dev tun0', 'ip link set tun0 mtu 9000 up', 'ip route del 172.19.0.0/30 dev tun0',
    'ip route add 172.19.0.0/30 dev tun0 table 100', 'ip route add default dev tun0 table 100',
    'ip rule add uidrange 1000-1000 lookup 100 pref 100',
):
    r = sh(command)
    assert r.returncode == 0, command + r.stderr


def node(conn):
    """假节点：SOCKS5，回答它收到的目标"""
    try:
        conn.recv(262)
        conn.sendall(b'\x05\x00')
        head = conn.recv(4)
        dst = socket.inet_ntoa(conn.recv(4)) if head[3] == 1 else conn.recv(conn.recv(1)[0]).decode()
        conn.recv(2)
        conn.sendall(b'\x05\x00\x00\x01\0\0\0\0\0\0')
        conn.recv(4096)
        if hang:
            time.sleep(30)
            return
        body = ('via-node ' + dst).encode()
        conn.sendall(b'HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Length: %d\r\n\r\n' % len(body) + body)
    except Exception:
        pass
    finally:
        conn.close()


def serve():
    server = socket.create_server(('127.0.0.1', 1088))
    while True:
        conn, _ = server.accept()
        threading.Thread(target=node, args=(conn,), daemon=True).start()


threading.Thread(target=serve, daemon=True).start()
os.makedirs(HOME + '/run', mode=0o700)
with open(HOME + '/config.yaml', 'w') as f:
    f.write('''mode: rule
log-level: info
ipv6: false
find-process-mode: off
mixed-port: 7899
authentication: ["aura:pw"]
skip-auth-prefixes: []
dns: {enable: true, enhanced-mode: fake-ip, fake-ip-range: 198.18.0.1/16, nameserver: [1.1.1.1], default-nameserver: [1.1.1.1]}
tun: {enable: false}
proxies: [{name: n, type: socks5, server: 127.0.0.1, port: 1088}]
rules: ["MATCH,n"]
''')


def call(op, fd=None, **kw):
    c = socket.socket(socket.AF_UNIX)
    c.settimeout(20)
    c.connect(SOCK)
    rights = [(socket.SOL_SOCKET, socket.SCM_RIGHTS, array.array('i', [fd]))] if fd is not None else []
    c.sendmsg([json.dumps({'op': op, **kw}).encode() + b'\n'], rights)
    return json.loads(c.makefile().readline())


def attach(stack='gvisor'):
    return call('start', tun, mtu=9000, inet4=['172.19.0.1/30'], stack=stack)


def start_core():
    if os.path.exists(SOCK):
        os.remove(SOCK)
    p = subprocess.Popen(
        [CORE, '-d', HOME, '-f', HOME + '/config.yaml', '-ext-ctl', '127.0.0.1:9191', '-secret', 's', '-vpn-socket', SOCK],
        stdout=open(HOME + '/log', 'ab'), stderr=subprocess.STDOUT)
    for _ in range(100):
        try:
            if call('status')['ok']:
                return p
        except OSError:
            time.sleep(0.1)
    print(open(HOME + '/log').read()[-2000:])
    raise SystemExit('内核没起来')


def app(command):
    return sh('setpriv --reuid 1000 --clear-groups ' + command).stdout.strip()


def get(url, seconds=4):
    return app(f'curl -s -m {seconds} {url}')


def dig(name, server='172.19.0.2'):
    return app(f'dig +short +time=3 +tries=1 @{server} {name}')


def control(method, path, body=None):
    r = urllib.request.Request('http://127.0.0.1:9191' + path, method=method, headers={'Authorization': 'Bearer s'},
                               data=json.dumps(body).encode() if body is not None else None)
    with urllib.request.urlopen(r, timeout=20) as response:
        return response.status, response.read()


def descriptors(pid):
    out = {}
    for name in os.listdir(f'/proc/{pid}/fd'):
        try:
            target = os.readlink(f'/proc/{pid}/fd/{name}')
        except OSError:
            continue
        out[target] = out.get(target, 0) + 1
    return out


print('=== 接上通道')
p = start_core()
check('没给通道之前不通', get('http://203.0.113.5/', 2) == '')
r = attach()
check('接上', r['ok'] and r['running'], r.get('error', ''))
check('别的应用按地址访问，经节点', get('http://203.0.113.5/') == 'via-node 203.0.113.5')
ip = dig('a.example.com')
check('DNS 由内核回答假地址', ip.startswith('198.18.'), ip)
check('按域名访问，节点收到的是域名', get(f'http://{ip}/') == 'via-node a.example.com')
check('指定别的 DNS 服务器也被接管', dig('b.example.com', '203.0.113.53').startswith('198.18.'))
check('内核自己不走虚拟网卡', sh('curl -s -m 2 http://203.0.113.5/').stdout == '')

print('=== 配置')
check('热重载', control('PUT', '/configs?force=true', {'path': HOME + '/config.yaml'})[0] == 204)
check('热重载之后还通', get('http://203.0.113.6/') == 'via-node 203.0.113.6')
check('切换模式', control('PATCH', '/configs', {'mode': 'global'})[0] == 204)
control('PATCH', '/configs', {'mode': 'rule'})

print('=== 内核被杀')
p.send_signal(signal.SIGKILL)
p.wait()
check('网卡还在，流量出不去，也不会直连', get('http://203.0.113.5/', 2) == '' and 'tun0' in sh('ip route get 203.0.113.5 uid 1000').stdout)
p = start_core()
r = attach()
check('重启后接回同一个网卡', r['ok'] and get('http://203.0.113.7/') == 'via-node 203.0.113.7', r.get('error', ''))

print('=== 停和再接')
r = call('stop')
check('停', r['ok'] and not r['running'])
check('停了以后内核不再占着网卡', descriptors(p.pid).get('/dev/net/tun', 0) == 0)
r = attach()
check('停了再接', r['ok'] and get('http://203.0.113.8/') == 'via-node 203.0.113.8')
before = sum(descriptors(p.pid).values())
for _ in range(20):
    attach()
after = descriptors(p.pid)
# gvisor 每次会留一个 eventfd，很小，没有办法释放；网卡的描述符不能多
check('反复接 20 次，网卡的描述符只有一份', after.get('/dev/net/tun', 0) == 1, f'总数 {before} → {sum(after.values())}')
check('不带描述符会报错', not call('start', mtu=9000)['ok'])
check('不认识的操作会报错', not call('nonsense')['ok'])
check('报错之后还通', get('http://203.0.113.9/') == 'via-node 203.0.113.9')

print('=== 切换网络')
for turn in (1, 2):
    hang, done = True, []

    def hold():
        c = subprocess.Popen(['setpriv', '--reuid', '1000', '--clear-groups', 'curl', '-s', '-m', '25', 'http://203.0.113.5/'])
        begin = time.time()
        c.wait()
        done.append(time.time() - begin)

    t = threading.Thread(target=hold)
    t.start()
    time.sleep(2)
    count = len(json.loads(control('GET', '/connections')[1])['connections'] or [])
    hang = False
    r = call('network', dns=['1.1.1.1'])
    t.join(5)
    check(f'第 {turn} 次：挂住的旧连接马上断开', r['ok'] and count >= 1 and bool(done), f'之前 {count} 条')
    check('新连接正常', get('http://203.0.113.10/') == 'via-node 203.0.113.10')
    address = dig(f'n{turn}.example.com')
    check('新域名正常', get(f'http://{address}/') == f'via-node n{turn}.example.com')

print('=== 本机端口')
code = sh('curl -s -m 4 -o /dev/null -w "%{http_code}" -x http://127.0.0.1:7899 http://203.0.113.5/').stdout
check('代理端口没带密码不能用', code == '407', code)
check('带密码能用', sh('curl -s -m 4 -x http://aura:pw@127.0.0.1:7899 http://203.0.113.5/').stdout == 'via-node 203.0.113.5')
check('SOCKS 没带密码不能用', sh('curl -s -m 4 -x socks5://127.0.0.1:7899 http://203.0.113.5/').stdout == '')
check('控制接口没带密钥不能用', sh('curl -s -m 4 -o /dev/null -w "%{http_code}" http://127.0.0.1:9191/configs').stdout == '401')
check('套接字只有自己能连', oct(os.stat(SOCK).st_mode)[-3:] == '600')

print('=== 为什么只能用 gvisor')
for stack in ('mixed', 'system'):
    r = attach(stack)
    check(f'{stack}：内核排除在外时不通（所以不用它）', r['ok'] and get('http://203.0.113.5/', 3) == '')
r = attach()
check('换回 gvisor 又通了', r['ok'] and get('http://203.0.113.11/') == 'via-node 203.0.113.11')

p.terminate()
p.wait()
check('正常退出', p.returncode == 0)
log = open(HOME + '/log', errors='replace').read()
check('没有崩溃日志', 'panic' not in log and 'fatal error' not in log)
print(f'\n失败 {len(failed)}', failed or '')
sys.exit(1 if failed else 0)
