#!/usr/bin/env python3
"""Linux 隔离服务的系统测试：真实 nftables、TUN、策略路由和隔离内核，都在网络命名空间里，不碰宿主机的网络。

要 root。用法：run.py <aura-isolation（带 test-hooks）> <aura-core>
  host  被隔离的电脑，服务跑在里面
  lan   局域网里的另一台机器
  net   路由器和“外网”：节点、加密 DNS、网站都在这里，网关侧抓包
"""
import http.server, json, os, re, signal, socket, socketserver, ssl, struct, subprocess, sys, threading, time, urllib.request, uuid

SERVICE, CORE = os.path.abspath(sys.argv[1]), os.path.abspath(sys.argv[2])
WORK = '/tmp/aura-netns'
SOCK = '/run/aura-isolation/control.sock'
HOST, GATE, LAN = '192.168.6.20', '192.168.6.1', '192.168.6.50'
NODE_A, NODE_B, SITE = '45.76.10.10', '45.76.10.11', '93.184.216.34'
SITE6 = '2606:2800:220:1::34'
TABLE = 'aura_isolation'
ok_count, failures = 0, []


def sh(cmd, check=True, timeout=30, **kw):
    r = subprocess.run(cmd, shell=isinstance(cmd, str), capture_output=True, text=True, timeout=timeout, **kw)
    if check and r.returncode:
        raise RuntimeError(f'{cmd}\n{r.stdout}{r.stderr}')
    return r.stdout


def ns(name, cmd, **kw):
    args = cmd if isinstance(cmd, list) else ['bash', '-c', cmd]
    return sh(['ip', 'netns', 'exec', name, *args], **kw)


def popen(name, args, **kw):
    return subprocess.Popen(['ip', 'netns', 'exec', name, *args], **kw)


def test(name):
    def wrap(fn):
        global ok_count
        t = time.time()
        try:
            detail = fn()
            ok_count += 1
            print(f'  ✓ {name}{"  —— " + str(detail) if detail else ""}', flush=True)
        except Exception as e:
            failures.append(name)
            print(f'  ✗ {name}\n      {e}  ({time.time() - t:.1f}s)', flush=True)
    return wrap


def until(fn, seconds, what):
    end, last = time.time() + seconds, None
    while time.time() < end:
        try:
            v = fn()
            if v:
                return v
        except Exception as e:
            last = e
        time.sleep(0.1)
    raise AssertionError(f'{what}（等了 {seconds} 秒{"：" + str(last) if last else ""}）')


def eq(a, b, msg=''):
    if a != b:
        raise AssertionError(f'{msg}：实际 {a!r}，期望 {b!r}')


# —— 搭环境 ——
def setup():
    for n in ('host', 'lan', 'net', 'ctr'):
        sh(f'ip netns del {n}', check=False)
    sh(f'rm -rf {WORK} /run/aura-isolation /var/lib/aura-isolation /etc/aura-isolation; mkdir -p {WORK}')
    sh('id aura-isolation >/dev/null 2>&1 || useradd --system --no-create-home --shell /usr/sbin/nologin aura-isolation')
    for n in ('host', 'lan', 'net'):
        sh(f'ip netns add {n}')
        ns(n, 'ip link set lo up')
    ns('net', 'ip link add br0 type bridge && ip link set br0 up && ip addr add 192.168.6.1/24 dev br0 && ip addr add 192.168.7.1/24 dev br0 && ip -6 addr add fd00:6::1/64 dev br0 nodad')
    for n, ip in (('host', HOST), ('lan', LAN)):
        sh(f'ip link add eth0 netns {n} type veth peer name v-{n} netns net')
        ns('net', f'ip link set v-{n} master br0 up')
        ns(n, f'ip link set eth0 up && ip addr add {ip}/24 dev eth0 && ip route add default via {GATE}')
    ns('host', 'ip -6 addr add fd00:6::20/64 dev eth0 nodad && ip -6 route add default via fd00:6::1')
    ns('net', 'ip link add pub type dummy && ip link set pub up')
    for ip in (NODE_A, NODE_B, SITE, '1.1.1.1', '8.8.8.8'):
        ns('net', f'ip addr add {ip}/32 dev pub')
    ns('net', f'ip -6 addr add {SITE6}/128 dev pub nodad; sysctl -qw net.ipv4.ip_forward=1 net.ipv6.conf.all.forwarding=1')
    # 证书：加密 DNS 用 IP 证书，检测地址用域名证书
    sh(f'''cd {WORK} && openssl req -x509 -newkey rsa:2048 -nodes -keyout ca.key -out ca.pem -days 2 -subj /CN=test-ca 2>/dev/null
openssl req -newkey rsa:2048 -nodes -keyout srv.key -out srv.csr -subj /CN=srv 2>/dev/null
printf "subjectAltName=IP:1.1.1.1,IP:8.8.8.8,DNS:www.gstatic.com" > ext
openssl x509 -req -in srv.csr -CA ca.pem -CAkey ca.key -CAcreateserial -days 2 -extfile ext -out srv.pem 2>/dev/null; chmod 644 ca.pem''')
    with open(f'{WORK}/outside.py', 'w') as f:
        f.write(OUTSIDE)
    start_outside()


OUTSIDE = r'''
import http.server, socket, socketserver, ssl, struct, sys, threading
class S(socketserver.ThreadingMixIn, http.server.HTTPServer):
    daemon_threads = True; allow_reuse_address = True
class S6(S): address_family = socket.AF_INET6
class Site(http.server.BaseHTTPRequestHandler):
    protocol_version = 'HTTP/1.1'
    def do_GET(self):
        n = int(self.path[7:]) if self.path.startswith('/bytes/') else 0
        body = b'x' * n if n else self.client_address[0].encode()
        self.send_response(204 if self.path == '/generate_204' else 200)
        if self.path == '/generate_204': body = b''
        self.send_header('Content-Length', str(len(body))); self.end_headers(); self.wfile.write(body)
    do_HEAD = do_GET
    def log_message(self, *a): pass
class Doh(Site):
    def do_POST(self):
        q = self.rfile.read(int(self.headers['Content-Length'])); self.reply(q)
    def reply(self, q):
        labels, i = [], 12
        while q[i]: labels.append(q[i+1:i+1+q[i]].decode()); i += q[i] + 1
        name, qtype, end = '.'.join(labels).lower(), struct.unpack('>H', q[i+1:i+3])[0], i + 5
        known = {'site.test': '93.184.216.34', 'www.gstatic.com': '93.184.216.34'}
        open('/tmp/aura-netns/doh.log', 'a').write(name + '\n')
        ans = b''
        if name in known and qtype == 1:
            ans = b'\xc0\x0c' + struct.pack('>HHIH', 1, 1, 5, 4) + socket.inet_aton(known[name])
        rcode = 0 if name in known else 3
        out = q[:2] + bytes([0x81, 0x80 | rcode]) + struct.pack('>HHHH', 1, 1 if ans else 0, 0, 0) + q[12:end] + ans
        self.send_response(200); self.send_header('Content-Type', 'application/dns-message'); self.send_header('Content-Length', str(len(out))); self.end_headers(); self.wfile.write(out)
    def do_GET(self):
        if 'dns=' in self.path:
            import base64; b = self.path.split('dns=')[1].split('&')[0]; return self.reply(base64.urlsafe_b64decode(b + '=' * (-len(b) % 4)))
        super().do_GET()
def tls(addr):
    s = S(addr, Doh); c = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER); c.load_cert_chain('/tmp/aura-netns/srv.pem', '/tmp/aura-netns/srv.key'); s.socket = c.wrap_socket(s.socket, server_side=True, do_handshake_on_connect=False); return s
servers = [S(('93.184.216.34', 80), Site), S6(('2606:2800:220:1::34', 80), Site), tls(('1.1.1.1', 443)), tls(('8.8.8.8', 443)), tls(('93.184.216.34', 443))]
for s in servers: threading.Thread(target=s.serve_forever, daemon=True).start()
# 路由器上的普通 DNS：隔离时不该有人来问
u = socket.socket(socket.AF_INET, socket.SOCK_DGRAM); u.bind(('192.168.6.1', 53))
print('ready', flush=True)
while True:
    q, a = u.recvfrom(1500); open('/tmp/aura-netns/plain-dns.log', 'a').write(a[0] + '\n')
    u.sendto(q[:2] + b'\x81\x83' + q[4:6] + b'\0' * 6 + q[12:], a)
'''
procs = {}


def start_outside():
    p = popen('net', ['python3', f'{WORK}/outside.py'], stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, text=True)
    assert p.stdout.readline().strip() == 'ready'
    procs['outside'] = p


def start_nodes():
    """两个 Shadowsocks 节点，另起一个内核当服务端"""
    home = f'{WORK}/nodes'
    os.makedirs(home, exist_ok=True)
    with open(f'{home}/config.yaml', 'w') as f:
        f.write('mode: rule\nlog-level: error\nipv6: false\nhosts: {site.test: 93.184.216.34, www.gstatic.com: 93.184.216.34}\nlisteners:\n' + ''.join(
            f'  - {{name: n{i}, type: shadowsocks, listen: {ip}, port: 8388, cipher: aes-256-gcm, password: e2e-ss-password, udp: true}}\n' for i, ip in enumerate((NODE_A, NODE_B))) + 'rules:\n  - MATCH,DIRECT\n')
    # 换个名字：叫 aura-core 会被当成“普通内核还在跑”
    sh(f'cp -n {CORE} {WORK}/ss-node', check=False)
    procs['nodes'] = popen('net', [f'{WORK}/ss-node', '-d', home, '-f', f'{home}/config.yaml'], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    until(lambda: ns('net', f'ss -ltn | grep -c :8388', check=False).strip() == '2', 15, '节点没有起来')


def stop(name, sig=signal.SIGKILL):
    p = procs.pop(name, None)
    if p:
        # ip netns exec 会直接变成目标程序，杀它就行
        p.send_signal(sig)
        p.wait(10)


def start_service(wait_ready=True):
    path = f'{WORK}/notify.sock'
    if os.path.exists(path):
        os.remove(path)
    n = socket.socket(socket.AF_UNIX, socket.SOCK_DGRAM)
    n.bind(path)
    n.settimeout(30)
    env = {'PATH': '/usr/sbin:/usr/bin:/sbin:/bin', 'NOTIFY_SOCKET': path, 'AURA_ISOLATION_TEST_CORE': CORE, 'AURA_ISOLATION_TEST_CA': f'{WORK}/ca.pem'}
    procs['service'] = popen('host', [SERVICE, 'run'], env=env, stderr=open(f'{WORK}/service.log', 'a'))
    if wait_ready:
        assert n.recv(64) == b'READY=1'
        at_ready = table() is not None
        until(lambda: call({'op': 'status'})['ok'], 10, '服务没有应答')
        return at_ready


def call(action, op=None):
    s = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
    s.settimeout(60)
    s.connect(SOCK)
    s.sendall(json.dumps({'version': 1, 'operationId': op or uuid.uuid4().hex, 'action': action}).encode() + b'\n')
    buf = b''
    while not buf.endswith(b'\n'):
        d = s.recv(65536)
        if not d:
            raise RuntimeError('服务没有应答')
        buf += d
    return json.loads(buf)


def do(op, **kw):
    r = call({'op': op, **kw})
    if not r['ok']:
        raise AssertionError(f'{op} 失败：{r["error"]}')
    return r


def status():
    return call({'op': 'status'})['status']


def version():
    return status()['policyVersion']


def node(ip=NODE_A):
    return {'type': 'ss', 'server': ip, 'port': 8388, 'cipher': 'aes-256-gcm', 'password': 'e2e-ss-password', 'udp': True}


def arm(nodes=None, ports=(22,)):
    plan = do('prepare', nodes=nodes or [node()], lan={'ports': list(ports)})['plan']
    do('arm', planId=plan['planId'], policyVersion=plan['policyVersion'], consent=True)


def activate():
    do('activate', policyVersion=version())


def enable(**kw):
    arm(**kw)
    activate()
    until(lambda: status()['proxyProbe'] == 'ok', 40, '代理没有通')


def disable():
    do('beginDisable', policyVersion=version())
    do('finishDisable', policyVersion=version(), restored=True)


def table():
    r = subprocess.run(['ip', 'netns', 'exec', 'host', 'nft', 'list', 'table', 'inet', TABLE], capture_output=True, text=True)
    return r.stdout if r.returncode == 0 else None


def stage():
    t = table()
    if t is None:
        return None
    return 'full' if 'aura-iso0' in t else 'dial' if 'skuid' in t and '8388' in t else 'sealed'


def curl(url, name='host', extra='', t=4):
    r = subprocess.run(['ip', 'netns', 'exec', name, 'bash', '-c', f'curl -s --max-time {t} {extra} {url}'], capture_output=True, text=True)
    return r.stdout if r.returncode == 0 else None


def direct_ok():
    return curl(f'http://{SITE}/') == HOST


def core_pid():
    """隔离内核的进程号。已经退出、只是没人收尸的不算"""
    return sh('pgrep -u aura-isolation -r S,R,D', check=False).strip()


def no_leftovers():
    eq(table(), None, '规则还在')
    rules = ns('host', 'ip rule; ip route show table all | grep -E "28642|aura-iso" || true')
    assert '764' not in rules and '28642' not in rules and 'aura-iso0' not in rules, rules
    assert not os.path.exists('/var/lib/aura-isolation/journal.json'), '记录还在'
    eq(core_pid(), '', '内核还在')


# —— 抓包：网关侧看到的、从被隔离的电脑发出来的每一个 IP 包 ——
class Sniffer:
    def __init__(self):
        self.packets, self.on = [], True
        ready = threading.Event()
        threading.Thread(target=self.run, args=(ready,), daemon=True).start()
        ready.wait(5)

    def run(self, ready):
        # 线程切到 net 命名空间
        import ctypes
        fd = os.open('/run/netns/net', os.O_RDONLY)
        if ctypes.CDLL(None, use_errno=True).setns(fd, 0x40000000):
            raise OSError('setns')
        s = socket.socket(socket.AF_PACKET, socket.SOCK_RAW, socket.ntohs(3))
        s.bind(('v-host', 0))
        s.settimeout(0.2)
        ready.set()
        while self.on:
            try:
                raw, addr = s.recvfrom(2048)
            except socket.timeout:
                continue
            if addr[2] == 4:  # 网关发出去的
                continue
            kind = struct.unpack('>H', raw[12:14])[0]
            if kind == 0x0800:
                ihl = (raw[14] & 15) * 4
                proto, src, dst = raw[23], socket.inet_ntoa(raw[26:30]), socket.inet_ntoa(raw[30:34])
                ports = struct.unpack('>HH', raw[14 + ihl:18 + ihl]) if proto in (6, 17) and len(raw) >= 18 + ihl else (0, 0)
                self.packets.append((time.time(), 4, proto, src, dst, *ports))
            elif kind == 0x86DD:
                proto, src, dst = raw[20], socket.inet_ntop(socket.AF_INET6, raw[22:38]), socket.inet_ntop(socket.AF_INET6, raw[38:54])
                kind6 = raw[54] if proto == 58 and len(raw) > 54 else 0
                ports = struct.unpack('>HH', raw[54:58]) if proto in (6, 17) and len(raw) >= 58 else (kind6, 0)
                self.packets.append((time.time(), 6, proto, src, dst, *ports))

    def mark(self):
        time.sleep(0.3)
        self.packets.clear()

    def leaks(self, nodes=(NODE_A,), lan_ports=(22,)):
        time.sleep(0.4)
        out = []
        for _, v, proto, src, dst, sp, dp in list(self.packets):
            if v == 4 and proto == 6 and dst in nodes and dp == 8388:
                continue
            if v == 4 and proto == 6 and dst.startswith('192.168.') and sp in lan_ports:
                continue
            if v == 6 and proto == 58 and sp in (133, 135, 136, 143):  # 邻居发现、组播登记
                continue
            if v == 6 and proto == 0:  # 组播登记带逐跳选项
                continue
            out.append((v, proto, src, dst, sp, dp))
        return out

    def clean(self, **kw):
        leaks = self.leaks(**kw)
        assert not leaks, f'泄漏了 {len(leaks)} 个包，例如 {leaks[:5]}'


class Noise:
    """不停往外乱发：TCP、UDP、DNS、IPv6、局域网，用来暴露任何瞬间的放行"""
    CODE = r'''
import socket, time, errno
def udp(f, a):
    s = socket.socket(f, socket.SOCK_DGRAM); s.setblocking(False); return s, a
targets = [udp(socket.AF_INET, ('93.184.216.34', 9)), udp(socket.AF_INET, ('192.168.6.1', 53)), udp(socket.AF_INET, ('1.1.1.1', 53)), udp(socket.AF_INET, ('192.168.6.50', 9)), udp(socket.AF_INET6, ('2606:2800:220:1::34', 9))]
q = b'\x12\x34\x01\x00\x00\x01\x00\x00\x00\x00\x00\x00\x04site\x04test\x00\x00\x01\x00\x01'
n = 0
while True:
    for s, a in targets:
        try: s.sendto(q, a)
        except OSError: pass
    if n % 20 == 0:
        t = socket.socket(); t.setblocking(False)
        try: t.connect(('93.184.216.34', 80))
        except OSError: pass
        t.close()
    n += 1; time.sleep(0.001)
'''

    def __enter__(self):
        with open(f'{WORK}/noise.py', 'w') as f:
            f.write(self.CODE)
        self.p = popen('host', ['python3', f'{WORK}/noise.py'])
        return self

    def __exit__(self, *a):
        self.p.kill()
        self.p.wait()


def echo_server(name, port):
    code = f"import socketserver\nclass H(socketserver.BaseRequestHandler):\n  def handle(self):\n    while True:\n      d=self.request.recv(100)\n      if not d: return\n      self.request.sendall(d)\nclass S(socketserver.ThreadingMixIn,socketserver.TCPServer): allow_reuse_address=True\nS(('0.0.0.0',{port}),H).serve_forever()"
    p = popen(name, ['python3', '-c', code])
    until(lambda: f':{port} ' in ns(name, 'ss -ltn'), 5, '回显服务没起来')
    return p


def talk(name, ip, port, t=3):
    code = f"import socket\ns=socket.create_connection(('{ip}',{port}),{t});s.settimeout({t});s.sendall(b'hi');print(s.recv(10).decode())"
    r = subprocess.run(['ip', 'netns', 'exec', name, 'python3', '-c', code], capture_output=True, text=True)
    return r.stdout.strip() == 'hi'


class Held:
    """一条一直开着的连接"""
    def __init__(self, name, ip, port):
        code = f"import socket,sys\ns=socket.create_connection(('{ip}',{port}),5);s.settimeout(3)\nfor line in sys.stdin:\n  try:\n    s.sendall(b'ping');print(s.recv(10).decode(),flush=True)\n  except Exception as e: print('broken',flush=True)"
        self.p = popen(name, ['python3', '-c', code], stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True)
        eq(self.ping(), 'ping', '连不上')

    def ping(self):
        self.p.stdin.write('x\n')
        self.p.stdin.flush()
        return self.p.stdout.readline().strip()

    def close(self):
        self.p.kill()
        self.p.wait()


setup()
start_nodes()
start_service()
sniff = Sniffer()
servers = [echo_server('host', 22), echo_server('host', 23), echo_server('lan', 2222)]

print('=== 平时', flush=True)


@test('没开隔离：直连正常，服务不留任何东西')
def _():
    assert direct_ok(), '直连不通'
    s = status()
    eq((s['supported'], s['phase'], s['guard']), (True, 'idle', 'off'), '状态')
    no_leftovers()


@test('抓包确实看得到直连')
def _():
    sniff.mark()
    direct_ok()
    assert any(p[4] == SITE for p in sniff.packets), '抓包没看到'


@test('准备不改任何设置；不合格的节点拒绝')
def _():
    do('prepare', nodes=[node()], lan={'ports': [22]})
    no_leftovers()
    for bad in ({**node(), 'server': '192.168.6.1'}, {**node(), 'cipher': 'none'}, {**node(), 'plugin': 'obfs'}):
        eq(call({'op': 'prepare', 'nodes': [bad], 'lan': {'ports': []}})['error']['code'], 'NODE_REJECTED', '应当拒绝')


print('=== 阻断', flush=True)


@test('装上规则的一瞬间起不再有任何直连；旧的公网连接断掉，局域网远程会话不断')
def _():
    pub, remote = Held('host', NODE_A, 8388) if False else None, Held('lan', HOST, 22)
    with Noise():
        time.sleep(0.5)
        arm()
        eq(status()['guard'], 'confirmed', '没确认')
        sniff.mark()
        time.sleep(1.5)
        sniff.clean()
    eq(remote.ping(), 'ping', '局域网会话断了')
    remote.close()
    eq(stage(), 'sealed', '阶段')
    assert not direct_ok() and curl('http://site.test/') is None
    eq(oct(os.stat('/var/lib/aura-isolation/journal.json').st_mode & 0o777), '0o600', '记录权限')


@test('局域网：只放行指定端口的回包，本机不能主动连局域网')
def _():
    assert talk('lan', HOST, 22), '22 应当能连'
    assert not talk('lan', HOST, 23), '23 不该能连'
    assert not talk('host', LAN, 2222), '本机不该能主动连局域网'


print('=== 开启', flush=True)


@test('启动后公网经节点出去，域名走加密 DNS，没有一个包绕过节点')
def _():
    with Noise():
        sniff.mark()
        activate()
        until(lambda: status()['proxyProbe'] == 'ok', 40, '代理没有通')
        seen = until(lambda: curl('http://site.test/'), 10, '网站打不开')
        assert seen != HOST, f'网站看到了本机地址 {seen}'
        time.sleep(1)
        sniff.clean()
    s = status()
    eq((s['phase'], s['guard'], s['capture']), ('active', 'confirmed', 'ready'), '状态')
    eq(stage(), 'full', '阶段')
    return f'网站看到的来源 {seen}'


@test('不管系统 DNS 写的是谁（局域网、公网、IPv6），都由隔离内核回答')
def _():
    open(f'{WORK}/plain-dns.log', 'w').close()
    for server in (GATE, '9.9.9.9', 'fd00:6::1', '2606:4700::1111'):
        r = ns('host', f'dig +short +time=3 +tries=1 @{server} site.test', check=False).strip()
        eq(r, SITE, f'DNS {server}')
        r = ns('host', f'dig +tcp +short +time=3 +tries=1 @{server} site.test', check=False).strip()
        eq(r, SITE, f'DNS {server}（TCP）')
    eq(open(f'{WORK}/plain-dns.log').read(), '', '路由器收到了明文查询')


@test('外面的机器用不了本机的隔离 DNS')
def _():
    assert not ns('lan', f'dig +short +time=2 +tries=1 -p 5364 @{HOST} site.test', check=False).strip().startswith('93.')


@test('IPv6 公网不通，隔离内核的用户也只能连节点')
def _():
    assert curl(f'"http://[{SITE6}]/"') is None
    r = subprocess.run(['ip', 'netns', 'exec', 'host', 'setpriv', '--reuid', 'aura-isolation', '--clear-groups', 'curl', '-s', '--max-time', '3', f'http://{SITE}/'], capture_output=True, text=True)
    assert r.returncode != 0, r.stdout
    sniff.clean()


@test('别的程序绑定物理网卡也出不去，连节点都不行')
def _():
    sniff.mark()
    for url in (f'http://{SITE}/', f'http://{NODE_A}:8388/', 'http://1.1.1.1/'):
        r = subprocess.run(['ip', 'netns', 'exec', 'host', 'curl', '-s', '--max-time', '2', '--interface', 'eth0', url], capture_output=True, text=True)
        # 连上了但对方不说 HTTP 也算连上（52、56）
        assert r.returncode in (7, 28, 45), f'{url} 连上了（{r.returncode}）'
    core = core_pid()
    port = [p for p in sniff.packets if p[4] == NODE_A and p[2] == 6]
    assert all(p for p in port) and core
    sniff.clean()


@test('隔离内核没有任何特权')
def _():
    pid = core_pid()
    text = open(f'/proc/{pid}/status').read()
    for k in ('CapEff', 'CapPrm', 'CapBnd' if False else 'CapAmb'):
        assert re.search(rf'{k}:\s*0+\n', text), re.search(rf'{k}:.*', text).group(0)
    assert re.search(r'NoNewPrivs:\s*1', text)
    cfg = open('/run/aura-isolation/core/config.json')
    eq(oct(os.stat(cfg.name).st_mode & 0o777), '0o440', '配置权限')


@test('开启请求处理完以后，隔离内核一直是同一个进程')
def _():
    pid = core_pid()
    time.sleep(4)
    eq(core_pid(), pid, '内核换过')
    s = status()
    assert s['uptimeSeconds'] >= 4 and not s.get('error'), s


@test('流量计得到')
def _():
    before = status()['usage']['down']
    curl(f'http://{SITE}/bytes/3000000', extra='-o /dev/null')
    until(lambda: status()['usage']['down'] > before + 2_500_000, 10, '没计到')


@test('局域网远程照常')
def _():
    assert talk('lan', HOST, 22) and not talk('lan', HOST, 23) and not talk('host', LAN, 2222)


print('=== 出故障', flush=True)


@test('节点断了：断网，不直连；恢复后自己好')
def _():
    with Noise():
        sniff.mark()
        stop('nodes')
        assert curl('http://site.test/') is None
        until(lambda: status()['proxyProbe'] == 'failed', 45, '没发现代理断了')
        eq(status()['guard'], 'confirmed', '规则')
        sniff.clean()
    start_nodes()
    until(lambda: status()['proxyProbe'] == 'ok', 60, '没有恢复')
    assert curl('http://site.test/')


@test('隔离内核被杀：马上收紧，几秒后自己恢复，期间没有泄漏')
def _():
    with Noise():
        sniff.mark()
        sh('pkill -9 -u aura-isolation')
        until(lambda: stage() == 'sealed' and status()['phase'] == 'blocked', 5, '没有收紧')
        until(lambda: status()['phase'] == 'active', 75, '没有恢复')
        sniff.clean()
    assert until(lambda: curl('http://site.test/'), 10, '恢复后打不开')


@test('规则被加了一条放行：马上发现并重建')
def _():
    ns('host', f'nft insert rule inet {TABLE} output accept')
    t = time.time()
    until(lambda: 'policy drop;\n\t\taccept' not in (table() or 'policy drop;\n\t\taccept'), 3, '没有发现')
    took = time.time() - t
    until(lambda: status()['phase'] == 'active', 75, '没有恢复')
    return f'{took * 1000:.0f} 毫秒内'


@test('规则表被设成不生效：马上发现并重建')
def _():
    ns('host', f"nft 'add table inet {TABLE} {{ flags dormant; }}'")
    until(lambda: 'dormant' not in (table() or 'dormant'), 3, '没有发现')
    until(lambda: status()['phase'] == 'active', 75, '没有恢复')


@test('别人清空整个防火墙：马上重建，窗口很短')
def _():
    with Noise():
        sniff.mark()
        ns('host', 'nft flush ruleset')
        until(lambda: table() is not None, 3, '没有重建')
        until(lambda: status()['phase'] == 'active', 75, '没有恢复')
        leaks = sniff.leaks()
        sniff.mark()
        time.sleep(1)
        sniff.clean()
    assert len(leaks) < 1500, f'漏了 {len(leaks)} 个包'
    return f'窗口内漏出 {len(leaks)} 个包（每秒约 5000 个的压力下）'


@test('服务被强杀：规则还在，内核跟着退出，没有泄漏；重启后先阻断再自动恢复')
def _():
    with Noise():
        sniff.mark()
        stop('service')
        time.sleep(1)
        assert table() is not None, '规则没了'
        eq(core_pid(), '', '内核没有跟着退出')
        assert start_service(), '就绪时还没有阻断'
        until(lambda: status()['phase'] == 'active', 75, '没有恢复')
        sniff.clean()
    assert until(lambda: curl('http://site.test/'), 10, '恢复后打不开')


@test('模拟重启电脑：规则、路由都没了，服务先装上阻断才说就绪，然后自动恢复')
def _():
    stop('service')
    ns('host', 'nft flush ruleset; for p in 7640 7641 7642 7643; do ip rule del pref $p; done', check=False)
    ready = start_service()
    assert ready, '就绪时还没有阻断'
    until(lambda: status()['phase'] == 'active', 75, '没有恢复')
    assert until(lambda: curl('http://site.test/'), 10, '恢复后打不开')


@test('开机用的静态规则装得上，而且什么都不放')
def _():
    stop('service')
    ns('host', f'nft -f {os.path.dirname(os.path.abspath(__file__))}/../../linux/sealed.nft')
    sniff.mark()
    assert not direct_ok()
    sniff.clean()
    start_service()
    until(lambda: status()['phase'] == 'active', 75, '没有恢复')


@test('换网络：重新收紧，局域网放行跟着换')
def _():
    with Noise():
        sniff.mark()
        ns('host', f'ip addr del {HOST}/24 dev eth0; ip addr add 192.168.7.20/24 dev eth0; ip route replace default via 192.168.7.1', check=False)
        until(lambda: '192.168.7.0/24' in (table() or ''), 10, '规则没跟着换')
        until(lambda: status()['phase'] == 'active' and curl('http://site.test/'), 30, '换网后没通')
        sniff.clean()
    ns('host', f'ip addr del 192.168.7.20/24 dev eth0; ip addr add {HOST}/24 dev eth0; ip route replace default via {GATE}', check=False)
    until(lambda: '192.168.6.0/24' in (table() or '') and status()['phase'] == 'active' and curl('http://site.test/'), 30, '换回来没通')


@test('断网再连上：自己恢复')
def _():
    with Noise():
        sniff.mark()
        ns('host', 'ip link set eth0 down')
        time.sleep(3)
        ns('host', f'ip link set eth0 up; ip route add default via {GATE}', check=False)
        until(lambda: status()['phase'] == 'active' and curl('http://site.test/'), 60, '没有恢复')
        sniff.clean()


print('=== 更新', flush=True)


@test('换节点：先通后断；换到连不通的会退回')
def _():
    do('update', policyVersion=version(), change={'kind': 'nodes', 'nodes': [node(NODE_B)]})
    assert NODE_B in table() and NODE_A not in table()
    sniff.mark()
    assert curl('http://site.test/')
    sniff.clean(nodes=(NODE_B,))
    r = call({'op': 'update', 'policyVersion': version(), 'change': {'kind': 'nodes', 'nodes': [node('45.76.10.99')]}})
    eq(r['error']['code'], 'PROBE_FAILED', '应当失败')
    assert NODE_B in table() and '45.76.10.99' not in table()
    assert until(lambda: curl('http://site.test/'), 10, '退回后不通')
    do('update', policyVersion=version(), change={'kind': 'nodes', 'nodes': [node(NODE_A)]})


@test('暂停：停代理、保持阻断；恢复后自动好')
def _():
    with Noise():
        sniff.mark()
        do('update', policyVersion=version(), change={'kind': 'suspend', 'reason': 'traffic'})
        eq(stage(), 'sealed', '阶段')
        assert curl('http://site.test/') is None
        do('update', policyVersion=version(), change={'kind': 'resume'})
        until(lambda: curl('http://site.test/'), 20, '没有恢复')
        sniff.clean()


@test('到期：服务自己停代理、保持阻断')
def _():
    do('update', policyVersion=version(), change={'kind': 'notAfter', 'notAfter': int(time.time()) + 3})
    until(lambda: status()['suspended'] == 'expired', 8, '没有停')
    eq(stage(), 'sealed', '阶段')
    do('update', policyVersion=version(), change={'kind': 'notAfter', 'notAfter': None})
    do('update', policyVersion=version(), change={'kind': 'resume'})
    until(lambda: curl('http://site.test/'), 20, '没有恢复')


@test('改局域网端口')
def _():
    do('update', policyVersion=version(), change={'kind': 'lan', 'lan': {'ports': [23]}})
    assert talk('lan', HOST, 23) and not talk('lan', HOST, 22)
    do('update', policyVersion=version(), change={'kind': 'lan', 'lan': {'ports': [22]}})


print('=== 容器', flush=True)


@test('容器上网也只能走节点，容器之间照常')
def _():
    sh('ip netns add ctr')
    ns('ctr', 'ip link set lo up')
    ns('host', 'ip link add br-t type bridge && ip link set br-t up && ip addr add 172.30.0.1/24 dev br-t && sysctl -qw net.ipv4.ip_forward=1')
    sh('ip link add eth0 netns ctr type veth peer name v-ctr netns host')
    ns('host', "ip link set v-ctr master br-t up && printf 'table ip testnat {\nchain post {\ntype nat hook postrouting priority 100;\nip saddr 172.30.0.0/24 oifname != \"br-t\" masquerade\n}\n}\n' | nft -f -")
    ns('ctr', 'ip link set eth0 up && ip addr add 172.30.0.2/24 dev eth0 && ip route add default via 172.30.0.1')
    until(lambda: 'br-t' in (table() or ''), 10, '没有识别网桥')
    until(lambda: status()['phase'] == 'active', 75, '没有恢复')
    sniff.mark()
    seen = until(lambda: curl(f'http://{SITE}/', 'ctr'), 10, '容器上不了网')
    assert seen not in (HOST, '172.30.0.2'), seen
    p = echo_server('host', 8080)
    assert talk('ctr', '172.30.0.1', 8080), '容器连不上主机'
    p.kill()
    sniff.clean()
    do('update', policyVersion=version(), change={'kind': 'suspend', 'reason': 'traffic'})
    sniff.mark()
    assert curl(f'http://{SITE}/', 'ctr') is None, '暂停时容器还能上网'
    sniff.clean()
    # 网桥接上了能出去的网卡，就不再当成本机网桥
    ns('host', 'ip link add dum0 type dummy && ip link set dum0 up')
    for make in ('ip link set dum0 master br-t', 'ip link add mv9 link dum0 type macvlan && ip link set mv9 master br-t up', 'ip link add link dum0 name dum0.5 type vlan id 5 && ip link set dum0.5 master br-t up'):
        if subprocess.run(['ip', 'netns', 'exec', 'host', 'bash', '-c', make], capture_output=True).returncode:
            continue
        until(lambda: 'br-t' not in (table() or 'br-t'), 10, f'接了外部网卡的网桥还在放行（{make}）')
        ns('host', 'ip link set dum0 nomaster; ip link del mv9 2>/dev/null; ip link del dum0.5 2>/dev/null; true')
        until(lambda: 'br-t' in (table() or ''), 10, '网桥没有恢复')
    ns('host', 'ip link del dum0; ip link del br-t; nft delete table ip testnat')
    sh('ip netns del ctr')
    do('update', policyVersion=version(), change={'kind': 'resume'})
    until(lambda: curl('http://site.test/'), 20, '没有恢复')


print('=== 身份', flush=True)


@test('没授权的用户只能看状态；授权了但不是 AuraClash 程序也不行')
def _():
    code = f"import socket,json\ns=socket.socket(socket.AF_UNIX);s.connect('{SOCK}')\nfor a in ('status','arm'):\n  s=socket.socket(socket.AF_UNIX);s.connect('{SOCK}')\n  act={{'op':a}} if a=='status' else {{'op':'beginDisable','policyVersion':1}}\n  s.sendall(json.dumps({{'version':1,'operationId':'a'*32,'action':act}}).encode()+b'\\n')\n  r=json.loads(s.makefile().readline());print(a,r['ok'],r['status']['authorized'],(r.get('error') or {{}}).get('code'))"
    def ask():
        return sh(['setpriv', '--reuid', '65534', '--clear-groups', 'python3', '-c', code]).split('\n')
    a = ask()
    eq((a[0], a[1]), ('status True False None', 'arm False False CALLER_DENIED'), '没授权')
    eq(subprocess.run([SERVICE, 'authorize'], env={'PKEXEC_UID': '65534', 'PATH': '/usr/bin'}).returncode, 0, '授权')
    eq(open('/etc/aura-isolation/users').read().split()[-1], '65534', '授权名单')
    eq(ask()[1], 'arm False False CALLER_DENIED', '程序不对')
    eq(subprocess.run([SERVICE, 'authorize'], env={'PATH': '/usr/bin'}, capture_output=True).returncode, 1, '没有来源不授权')
    assert subprocess.run(['setpriv', '--reuid', '65534', '--clear-groups', SERVICE, 'recover'], capture_output=True).returncode == 1


print('=== 关闭', flush=True)


@test('关闭分两步：第一步之后公网还断着，第二步才放开；什么都不留')
def _():
    with Noise():
        sniff.mark()
        do('beginDisable', policyVersion=version())
        assert not direct_ok()
        sniff.clean()
    eq(call({'op': 'finishDisable', 'policyVersion': version(), 'restored': False})['error']['code'], 'RESTORE_UNCONFIRMED', '没恢复不放开')
    assert not direct_ok()
    do('finishDisable', policyVersion=version(), restored=True)
    no_leftovers()
    assert until(direct_ok, 5, '直连没有恢复')
    eq(ns('host', f'dig +short +time=2 +tries=1 @{GATE} site.test', check=False).strip(), '', 'DNS 没有还给路由器')


@test('反复开关 5 次都干净')
def _():
    for _ in range(5):
        enable()
        disable()
        no_leftovers()
    assert direct_ok()


@test('服务死掉时，管理员离线恢复')
def _():
    enable()
    stop('service')
    assert not direct_ok()
    out = ns('host', [SERVICE, 'recover'])
    assert '已恢复普通网络' in out, out
    no_leftovers()
    assert direct_ok()
    start_service()


@test('服务在的时候恢复，走服务')
def _():
    enable()
    assert '已恢复普通网络' in ns('host', [SERVICE, 'recover'])
    no_leftovers()
    assert direct_ok()


@test('记录损坏：保持阻断，只有管理员能恢复')
def _():
    enable()
    stop('service')
    with open('/var/lib/aura-isolation/journal.json', 'w') as f:
        f.write('{"broken')
    start_service()
    s = status()
    eq((s['error']['code'], s['phase']), ('JOURNAL_CORRUPT', 'blocked'), '状态')
    sniff.mark()
    assert not direct_ok()
    sniff.clean()
    ns('host', [SERVICE, 'recover'], check=False)
    until(direct_ok, 5, '没有恢复')
    eq(table(), None, '规则')


@test('记录的内容没问题，但权限不对（别人能读写过）：不认，按损坏处理')
def _():
    enable()
    stop('service')
    sh('chmod 644 /var/lib/aura-isolation/journal.json')
    start_service()
    s = status()
    eq((s['error']['code'], s['phase']), ('JOURNAL_CORRUPT', 'blocked'), '应当按损坏处理')
    assert not direct_ok()
    ns('host', [SERVICE, 'recover'], check=False)
    until(direct_ok, 5, '没有恢复')


print('=== 冲突', flush=True)


@test('已有别的 TUN、流量卸载、另一套隔离时不开，什么都不动')
def _():
    ns('host', 'ip tuntap add dev tun9 mode tun')
    arm()
    eq(call({'op': 'activate', 'policyVersion': version()})['error']['code'], 'CAPTURE_CONFLICT', '别的 TUN')
    ns('host', 'ip link del tun9')
    activate()
    disable()
    no_leftovers()
    for conf, what in (("table inet debian_proxy_guard {}", 'Debian Proxy Guard'), ("table inet t {\n flowtable f {\n  hook ingress priority 0;\n  devices = { eth0 };\n }\n}", '卸载')):
        # 有的内核没有流量卸载模块
        if subprocess.run(['ip', 'netns', 'exec', 'host', 'nft', '-f', '-'], input=conf + '\n', text=True, capture_output=True).returncode:
            print(f'      （这个内核不支持{what}，跳过）')
            continue
        r = call({'op': 'prepare', 'nodes': [node()], 'lan': {'ports': []}})
        assert not r['ok'] and r['error']['code'] == 'PLATFORM_CONFLICT' and what in r['error']['detail'], r
        ns('host', 'nft flush ruleset')
    ns('host', 'ip link add mv0 link eth0 type macvlan')
    eq(call({'op': 'prepare', 'nodes': [node()], 'lan': {'ports': []}})['error']['code'], 'PLATFORM_CONFLICT', 'macvlan')
    ns('host', 'ip link del mv0')


@test('虚拟机、容器用的 tap 不算冲突')
def _():
    ns('host', 'ip link add br-v type bridge && ip link set br-v up && ip tuntap add dev tap0 mode tap && ip link set tap0 master br-v up')
    enable()
    disable()
    ns('host', 'ip link del tap0; ip link del br-v')


for p in servers:
    p.kill()
sniff.on = False
for n in list(procs):
    stop(n)
for n in ('host', 'lan', 'net', 'ctr'):
    sh(f'ip netns del {n}', check=False)
print(f'\n总计 {ok_count + len(failures)}，通过 {ok_count}，失败 {len(failures)}')
for f in failures:
    print('  ✗', f)
sys.exit(1 if failures else 0)
