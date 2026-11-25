#!/usr/bin/env python3
"""Windows 隔离服务的系统测试：真实的过滤平台、虚拟网卡、路由和隔离内核。要管理员，会短暂断网，只在测试机上跑。

跑完自己恢复：网络、加的地址、网卡设置、测试账户、C:\\iso-test。已经装了隔离服务的机器不跑，免得动到正在用的。

用法：run.py <aura-isolation.exe（带 test-hooks）> <aura-core.exe>
节点是另一个内核进程，挂在本机网卡的一个额外地址上，出网绑定物理网卡；被隔离的是这台机器上别的所有程序。
"""
import atexit, ctypes, json, os, re, secrets, shutil, socket, subprocess, sys, threading, time, uuid

sys.stdout.reconfigure(encoding='utf-8')
sys.stderr.reconfigure(encoding='utf-8')
SRC_SERVICE, SRC_CORE = os.path.abspath(sys.argv[1]), os.path.abspath(sys.argv[2])
WORK = r'C:\iso-test'
SERVICE, CORE, NODE_EXE = WORK + r'\aura-isolation.exe', WORK + r'\aura-core.exe', WORK + r'\ss-node.exe'
PIPE = r'\\.\pipe\aura-isolation'
DATA = os.environ['ProgramData'] + r'\AuraClash Isolation'
PROGRAM = os.environ['ProgramFiles'] + r'\AuraClash Isolation'
NODE, SITE = '45.76.10.10', '93.184.216.34'
ok_count, failures = 0, []


def sh(cmd, check=True, timeout=60):
    r = subprocess.run(cmd, shell=isinstance(cmd, str), capture_output=True, timeout=timeout)
    out = r.stdout.decode('utf-8', 'replace') + r.stderr.decode('utf-8', 'replace')
    if check and r.returncode:
        raise AssertionError(f'{cmd}\n{out}')
    return out


def ps(script, **kw):
    return sh(['powershell', '-NoProfile', '-Command', script], **kw).strip()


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
            try:
                s = status()
                print('      状态', {k: s.get(k) for k in ('phase', 'guard', 'capture', 'proxyProbe', 'suspended', 'error')}, '过滤器', filters(), '虚拟网卡', tun(), '内核', core_pids(), flush=True)
            except Exception as x:
                print('      状态读不到', x, flush=True)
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
        time.sleep(0.2)
    raise AssertionError(f'{what}（等了 {seconds} 秒{"：" + str(last) if last else ""}）')


def eq(a, b, msg=''):
    if a != b:
        raise AssertionError(f'{msg}：实际 {a!r}，期望 {b!r}')


procs = {}


def start_service():
    env = {**os.environ, 'AURA_ISOLATION_TEST_CORE': CORE, 'AURA_ISOLATION_TEST_PERMIT': NODE_EXE}
    procs['service'] = subprocess.Popen([SERVICE, 'console'], env=env, stdout=open(WORK + r'\service.log', 'ab'), stderr=subprocess.STDOUT)
    until(lambda: call({'op': 'status'})['ok'], 20, '服务没有应答')


def stop(name):
    p = procs.pop(name, None)
    if p:
        p.kill()
        p.wait(10)


def call(action):
    for _ in range(40):
        try:
            f = open(PIPE, 'r+b', buffering=0)
            break
        except OSError as e:
            if e.winerror == 231 if hasattr(e, 'winerror') else False:
                time.sleep(0.1)
                continue
            raise
    with f:
        f.write(json.dumps({'version': 1, 'operationId': uuid.uuid4().hex, 'action': action}).encode() + b'\n')
        buf = b''
        while not buf.endswith(b'\n'):
            d = f.read(65536)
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


def node():
    return {'type': 'ss', 'server': NODE, 'port': 8388, 'cipher': 'aes-256-gcm', 'password': 'e2e-ss-password', 'udp': True}


def arm(ports=(3389,)):
    plan = do('prepare', nodes=[node()], lan={'ports': list(ports)})['plan']
    do('arm', planId=plan['planId'], policyVersion=plan['policyVersion'], consent=True)


def enable():
    arm()
    do('activate', policyVersion=version())
    until(lambda: status()['proxyProbe'] == 'ok', 60, '代理没有通')


def filters():
    return int(sh([SERVICE, 'filters']).strip())


def curl(url, *extra, t=8):
    r = subprocess.run(['curl.exe', '-s', '-o', 'NUL', '-w', '%{http_code}', '--max-time', str(t), *extra, url], capture_output=True, text=True)
    return r.stdout.strip() if r.returncode == 0 else None


def tcp(ip, port, source=None, t=4):
    try:
        s = socket.create_connection((ip, port), t, source_address=(source, 0) if source else None)
        s.close()
        return True
    except OSError:
        return False


def online():
    return curl('https://www.cloudflare.com/cdn-cgi/trace') == '200'


def core_connected(ip, port):
    """从物理网卡地址连上过这个地址。别的程序去公网都从虚拟网卡的地址走，所以只可能是隔离内核。
    对面不认这个协议会马上断开，所以断开中的也算连上过，只有还在握手的不算"""
    lines = [l.split() for l in sh('netstat -ano -p tcp', check=False).splitlines() if f'{ip}:{port} ' in l and f' {ETH}:' in l]
    core_connected.seen = lines or getattr(core_connected, 'seen', [])
    return any(l[3] not in ('SYN_SENT', 'SYN_RECEIVED') for l in lines if len(l) > 3)


REMOTE = {'type': 'trojan', 'server': '1.0.0.1', 'port': 443, 'password': 'p', 'sni': 'cloudflare-dns.com'}


def arm_remote():
    """用一个真实的公网地址当节点：不会真的能代理，只看谁能连上它"""
    plan = do('prepare', nodes=[REMOTE], lan={'ports': []})['plan']
    do('arm', planId=plan['planId'], policyVersion=plan['policyVersion'], consent=True)


def tun():
    return 'AuraIsolation' in ps("(Get-NetAdapter -IncludeHidden -ErrorAction SilentlyContinue).Name -join ','", check=False)


def core_pids():
    return ps(f"(Get-Process aura-core -ErrorAction SilentlyContinue).Id -join ','", check=False)


# —— 抓包：物理网卡上有没有发往标记端口的包 ——
class Capture:
    def __enter__(self):
        sh('pktmon stop', check=False)
        sh('pktmon filter remove', check=False)
        sh('pktmon filter add leak -p 9999')
        if os.path.exists(WORK + r'\cap.etl'):
            os.remove(WORK + r'\cap.etl')
        sh(rf'pktmon start --capture --pkt-size 96 -f {WORK}\cap.etl')
        return self

    def __exit__(self, *a):
        sh('pktmon stop', check=False)
        sh(rf'pktmon etl2txt {WORK}\cap.etl -o {WORK}\cap.txt', check=False)
        sh('pktmon filter remove', check=False)
        raw = open(WORK + r'\cap.txt', 'rb').read() if os.path.exists(WORK + r'\cap.txt') else b''
        text = raw.decode('utf-16' if raw[:2] in (b'\xff\xfe', b'\xfe\xff') else 'utf-8', 'replace')
        # 虚拟网卡上的包不算，它是要进隔离内核的：只看源地址是物理网卡地址的
        self.text = text
        self.lines = [l for l in text.splitlines() if '9999' in l]
        # 抓包工具把被过滤平台丢弃的包也记下来（Drop），那是拦住了的
        self.drops = [l for l in self.lines if 'Drop' in l]
        self.leaks = [l for l in self.lines if ETH in l and 'Drop' not in l]


class Noise:
    def __enter__(self):
        self.stop = False
        def run():
            socks = []
            for source in (None, ETH):
                s = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
                if source:
                    s.bind((source, 0))
                s.setblocking(False)
                socks.append(s)
            while not self.stop:
                for s in socks:
                    for ip in (SITE, '1.1.1.1', GATEWAY):
                        try:
                            s.sendto(b'leak', (ip, 9999))
                        except OSError:
                            pass
                time.sleep(0.002)
        self.t = threading.Thread(target=run, daemon=True)
        self.t.start()
        return self

    def __exit__(self, *a):
        self.stop = True
        self.t.join(3)


# —— 准备 ——
def refuse(why):
    print('没有开始，什么都没改：' + why)
    sys.exit(2)


if not ctypes.windll.shell32.IsUserAnAdmin():
    refuse('要管理员身份')
if '1060' not in sh('sc query AuraIsolation', check=False) or os.path.exists(DATA) or os.path.exists(PROGRAM):
    refuse('这台机器装着隔离服务。先关闭隔离，再用管理员终端运行 "%s" uninstall' % (PROGRAM + r'\aura-isolation.exe'))
if any(sys.executable.lower().startswith(d.lower()) for d in (os.environ['USERPROFILE'], os.environ['ProgramFiles'] + r'\WindowsApps')):
    refuse('有一项要换普通用户来跑，需要为所有用户安装的 Python：winget install Python.Python.3.13 --scope machine')

blocked = [f'{ip}:{port}' for ip, port in (('1.1.1.1', 443), ('1.0.0.1', 443), (SITE, 80)) if not tcp(ip, port)] + ([] if online() else ['www.cloudflare.com'])
if blocked:
    refuse('节点就在本机、直接出网，所以要求这条网络能直连这些地址，现在连不上：' + '、'.join(blocked))


def cleanup():
    # 开始时这台机器没装隔离服务，所以现在有的都是测试自己的
    subprocess.run([SERVICE, 'recover'], capture_output=True)
    for n in list(procs):
        stop(n)
    subprocess.run([SERVICE, 'uninstall'], capture_output=True)
    sh(f'netsh interface ipv4 delete address "{IFACE}" {NODE}', check=False)
    if coexistence:
        sh(f'netsh interface ipv4 set interface interface="{IFACE}" dhcpstaticipcoexistence=disabled', check=False)
    ps('Remove-LocalUser isotester -ErrorAction SilentlyContinue', check=False)
    if not failures:
        shutil.rmtree(WORK, ignore_errors=True)


shutil.rmtree(WORK, ignore_errors=True)
os.makedirs(WORK)
shutil.copy(SRC_SERVICE, SERVICE)
shutil.copy(SRC_CORE, CORE)
shutil.copy(SRC_CORE, NODE_EXE)


def emergency():
    """不管测到哪一步，到点都恢复网络"""
    time.sleep(1200)
    failures.append('超时')
    cleanup()
    print('超时，已强制恢复网络', flush=True)
    os._exit(3)


route = json.loads(ps("Get-NetRoute -DestinationPrefix 0.0.0.0/0 | Sort-Object RouteMetric | Select-Object -First 1 InterfaceAlias,InterfaceIndex,NextHop | ConvertTo-Json"))
IFACE, GATEWAY = route['InterfaceAlias'], route['NextHop']
ETH = ps(f"(Get-NetIPAddress -InterfaceIndex {route['InterfaceIndex']} -AddressFamily IPv4)[0].IPAddress")
print(f'网卡 {IFACE}，地址 {ETH}，网关 {GATEWAY}', flush=True)
coexistence = False
atexit.register(cleanup)
threading.Thread(target=emergency, daemon=True).start()


# 不设这个，给自动获取地址的网卡加静态地址会丢掉自动获取的那个。原来就开着的，收尾时不关
def dhcp():
    return [l for l in sh(f'netsh interface ipv4 show interface "{IFACE}"', check=False).splitlines() if 'DHCP' in l]


before = dhcp()
sh(f'netsh interface ipv4 set interface interface="{IFACE}" dhcpstaticipcoexistence=enabled', check=False)
coexistence = dhcp() != before
sh(f'netsh interface ipv4 add address "{IFACE}" {NODE} 255.255.255.255', check=False)
until(lambda: 'Preferred' in ps(f'(Get-NetIPAddress -IPAddress {NODE}).AddressState'), 30, '节点地址没加上')
os.makedirs(WORK + r'\node')
with open(WORK + r'\node\config.yaml', 'w') as f:
    f.write(f'mode: rule\nlog-level: error\nipv6: false\ninterface-name: {json.dumps(IFACE)}\ndns: {{enable: true, ipv6: false, nameserver: ["https://1.1.1.1/dns-query"], default-nameserver: [1.1.1.1]}}\n'
            f'listeners:\n  - {{name: n, type: shadowsocks, listen: {NODE}, port: 8388, cipher: aes-256-gcm, password: e2e-ss-password, udp: true}}\nrules:\n  - MATCH,DIRECT\n')
procs['node'] = subprocess.Popen([NODE_EXE, '-d', WORK + r'\node', '-f', WORK + r'\node\config.yaml'], stdout=open(WORK + r'\node.log', 'wb'), stderr=subprocess.STDOUT)
try:
    until(lambda: tcp(NODE, 8388), 40, '节点没有起来')
except AssertionError:
    print(open(WORK + r'\node.log', encoding='utf-8', errors='replace').read()[-1500:], procs['node'].poll())
    print(sh('netstat -ano -p tcp | findstr 8388', check=False), ps('Get-NetIPAddress -AddressFamily IPv4 | Format-Table IPAddress,InterfaceAlias,AddressState,PrefixOrigin | Out-String'))
    raise
start_service()

print('=== 平时', flush=True)


@test('没开隔离：网络正常，没有过滤器')
def _():
    assert online()
    s = status()
    eq((s['supported'], s['phase'], s['guard'], s['authorized']), (True, 'idle', 'off', True), '状态')
    eq(filters(), 0, '过滤器')


@test('抓包看得到直连')
def _():
    with Capture() as c, Noise():
        time.sleep(2)
    assert c.leaks, f'抓包没看到 {c.lines[:3]} 共 {len(c.text.splitlines())} 行 {c.text[:1500]}'


print('=== 阻断', flush=True)


@test('装上规则后公网全断，本机回环照常')
def _():
    arm()
    s = status()
    eq((s['phase'], s['guard']), ('blocked', 'confirmed'), '状态')
    with Capture() as c, Noise():
        assert not tcp('1.1.1.1', 443) and not tcp(SITE, 80) and curl('https://www.cloudflare.com/', t=4) is None
        assert not tcp('1.1.1.1', 443, ETH), '绑定网卡也不该通'
        time.sleep(1)
    assert not c.leaks, f'泄漏 {c.leaks[:2]}'
    assert c.drops, '没有看到拦截'
    srv = socket.create_server(('127.0.0.1', 0))
    assert tcp('127.0.0.1', srv.getsockname()[1]), '回环不通'
    return f'{filters()} 条过滤器，拦下 {len(c.drops)} 个乱发的包'


@test('数据目录只有系统和管理员能进')
def _():
    out = sh(f'icacls "{DATA}"')
    assert 'SYSTEM:(OI)(CI)(F)' in out and 'Administrators:(OI)(CI)(F)' in out, out
    assert not re.search(r'(Users|Everyone|Authenticated)', out), out


print('=== 开启', flush=True)


@test('启动后公网经节点，绑定物理网卡也出不去')
def _():
    with Capture() as c, Noise():
        do('activate', policyVersion=version())
        until(lambda: status()['proxyProbe'] == 'ok', 60, '代理没有通')
        until(online, 20, '网站打不开')
        assert not tcp('1.1.1.1', 443, ETH), '绑定物理网卡也不该通'
        time.sleep(1)
    assert not c.leaks, f'泄漏 {len(c.leaks)} 个，例如 {c.leaks[:2]}'
    s = status()
    eq((s['phase'], s['guard'], s['capture']), ('active', 'confirmed', 'ready'), '状态')
    assert tun(), '没有虚拟网卡'


@test('域名解析走隔离内核')
def _():
    out = ps('Clear-DnsClientCache; (Resolve-DnsName www.example.com -Type A -ErrorAction Stop | Select-Object -First 1).Name')
    assert 'example' in out, out
    # 直接问网关、绑定物理网卡问公网 DNS，都问不到
    for server in (GATEWAY, '8.8.8.8'):
        s = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
        s.bind((ETH, 0))
        s.settimeout(2)
        q = b'\x12\x34\x01\x00\x00\x01\x00\x00\x00\x00\x00\x00\x07example\x03com\x00\x00\x01\x00\x01'
        try:
            s.sendto(q, (server, 53))
            s.recv(500)
            raise AssertionError(f'{server} 答了')
        except OSError:
            pass


@test('流量计得到')
def _():
    before = status()['usage']['down']
    curl('https://speed.cloudflare.com/__down?bytes=3000000', t=30)
    until(lambda: status()['usage']['down'] > before + 2_500_000, 15, '没计到')


@test('开启请求处理完以后，隔离内核一直是同一个进程')
def _():
    a = core_pids()
    time.sleep(4)
    eq(core_pids(), a, '内核换过')
    assert not status().get('error')


print('=== 出故障', flush=True)


@test('隔离内核被杀：先收紧，再自动恢复，没有泄漏')
def _():
    with Capture() as c, Noise():
        ps('Stop-Process -Name aura-core -Force')
        until(lambda: status()['phase'] == 'blocked', 10, '没有收紧')
        assert not tcp('1.1.1.1', 443, ETH)
        until(lambda: status()['phase'] == 'active', 60, '没有恢复')
    assert not c.leaks, f'泄漏 {len(c.leaks)} 个'
    until(online, 20, '恢复后打不开')


@test('有人删掉一条阻断：马上发现并补回')
def _():
    n = filters()
    sh([SERVICE, 'sabotage'])
    t = time.time()
    until(lambda: status()['phase'] == 'blocked', 5, '没有发现')
    took = time.time() - t
    until(lambda: status()['phase'] == 'active', 75, '没有恢复')
    eq(filters(), n, '过滤器条数')
    return f'{took:.1f} 秒内发现'


@test('服务被强杀：阻断还在，内核跟着退出；重启后自动恢复')
def _():
    with Capture() as c, Noise():
        stop('service')
        time.sleep(2)
        eq(core_pids(), '', '内核没有跟着退出')
        assert not tcp('1.1.1.1', 443) and not tcp('1.1.1.1', 443, ETH)
        start_service()
        until(lambda: status()['phase'] == 'active', 75, '没有恢复')
    assert not c.leaks, f'泄漏 {len(c.leaks)} 个'
    until(online, 20, '恢复后打不开')


@test('暂停：停代理、保持阻断；恢复后自动好')
def _():
    with Capture() as c, Noise():
        do('update', policyVersion=version(), change={'kind': 'suspend', 'reason': 'traffic'})
        assert not tcp('1.1.1.1', 443) and not tcp('1.1.1.1', 443, ETH)
        do('update', policyVersion=version(), change={'kind': 'resume'})
        until(online, 40, '没有恢复')
    assert not c.leaks, f'泄漏 {len(c.leaks)} 个'


print('=== 节点规则', flush=True)


@test('不是系统身份运行的内核，程序对也连不上节点')
def _():
    do('beginDisable', policyVersion=version())
    do('finishDisable', policyVersion=version(), restored=True)
    arm_remote()
    call({'op': 'activate', 'policyVersion': version()})
    for _ in range(10):
        assert not core_connected('1.0.0.1', 443), '连上了'
        time.sleep(1)
    do('beginDisable', policyVersion=version())
    do('finishDisable', policyVersion=version(), restored=True)
    enable()
    until(online, 20, '网站打不开')


print('=== 关闭', flush=True)


@test('关闭分两步，第二步才放开；什么都不留')
def _():
    do('beginDisable', policyVersion=version())
    assert not tcp('1.1.1.1', 443)
    eq(call({'op': 'finishDisable', 'policyVersion': version(), 'restored': False})['error']['code'], 'RESTORE_UNCONFIRMED', '没恢复不放开')
    do('finishDisable', policyVersion=version(), restored=True)
    eq(filters(), 0, '过滤器')
    assert not tun() and not os.path.exists(DATA + r'\journal.json') and core_pids() == ''
    until(online, 20, '网络没有恢复')


@test('反复开关 3 次都干净')
def _():
    for _ in range(3):
        enable()
        do('beginDisable', policyVersion=version())
        do('finishDisable', policyVersion=version(), restored=True)
        eq(filters(), 0, '过滤器')
    until(online, 20, '网络没有恢复')


@test('服务死掉时，管理员离线恢复')
def _():
    arm()
    stop('service')
    assert not tcp('1.1.1.1', 443)
    assert '已恢复普通网络' in sh([SERVICE, 'recover'])
    eq(filters(), 0, '过滤器')
    until(online, 20, '网络没有恢复')


@test('记录损坏：保持阻断，管理员能恢复')
def _():
    start_service()
    arm()
    stop('service')
    with open(DATA + r'\journal.json', 'w') as f:
        f.write('{"broken')
    start_service()
    s = status()
    eq((s['error']['code'], s['phase']), ('JOURNAL_CORRUPT', 'blocked'), '状态')
    assert not tcp('1.1.1.1', 443)
    sh([SERVICE, 'recover'], check=False)
    eq(filters(), 0, '过滤器')
    until(online, 20, '网络没有恢复')
    stop('service')


def ordinary_user():
    """换一个普通用户来连：只能查状态，动不了隔离，建不了同名管道，读不了数据目录"""
    script = WORK + r'\user.py'
    out = WORK + r'\user.txt'
    with open(script, 'w', encoding='utf-8') as f:
        f.write("""
import ctypes, json, os, sys
def call(a):
    with open(r'%s', 'r+b', buffering=0) as f:
        f.write(json.dumps({'version': 1, 'operationId': 'a' * 32, 'action': a}).encode() + b'\\n')
        b = b''
        while not b.endswith(b'\\n'):
            d = f.read(65536)
            if not d: break
            b += d
    return json.loads(b)
r = {}
try:
    s = call({'op': 'status'}); r['status'] = s['ok']; r['authorized'] = s['status']['authorized']
    r['write'] = call({'op': 'beginDisable', 'policyVersion': 1})['error']['code']
    k = ctypes.WinDLL('kernel32', use_last_error=True); k.CreateNamedPipeW.restype = ctypes.c_void_p
    h = k.CreateNamedPipeW(r'%s', 3, 8, 16, 65536, 65536, 0, None); r['squat'] = ctypes.get_last_error() if h == ctypes.c_void_p(-1).value else 'created'
except Exception as e:
    r['error'] = str(e)
for path in (r'%s', r'%s'):
    try: os.listdir(path); r[path[-8:]] = 'readable'
    except OSError as e: r[path[-8:]] = 'denied'
open(r'%s', 'w').write(json.dumps(r))
""" % (PIPE, PIPE, DATA, DATA + r'\core', out))
    open(out, 'w').close()
    sh(f'icacls {WORK} /grant *S-1-1-0:(OI)(CI)F')
    sh(f'icacls {out} /grant *S-1-1-0:F')
    password = 'Iso-9!' + secrets.token_hex(8)
    ps('Remove-LocalUser isotester -ErrorAction SilentlyContinue', check=False)
    ps(f"$p = ConvertTo-SecureString '{password}' -AsPlainText -Force; if (-not (Get-LocalUser isotester -ErrorAction SilentlyContinue)) {{ New-LocalUser isotester -Password $p | Out-Null; Add-LocalGroupMember -SID S-1-5-32-545 -Member isotester }}")
    ps(f"$c = New-Object System.Management.Automation.PSCredential('isotester', (ConvertTo-SecureString '{password}' -AsPlainText -Force)); Start-Process '{sys.executable}' -ArgumentList '{script}' -Credential $c -WorkingDirectory '{WORK}' -Wait -WindowStyle Hidden")
    r = json.loads(open(out).read() or '{}')
    eq((r.get('status'), r.get('authorized'), r.get('write'), r.get('squat')), (True, False, 'CALLER_DENIED', 5), str(r))
    assert 'readable' not in r.values(), r
    ps('Remove-LocalUser isotester', check=False)
    return r


print('=== 安装', flush=True)


@test('装成系统服务：自动启动、文件受保护；卸载时先恢复网络')
def _():
    shutil.rmtree(DATA, ignore_errors=True)
    sid = ps('[System.Security.Principal.WindowsIdentity]::GetCurrent().User.Value')
    print('     ', sh([SERVICE, 'install', '--client', sys.executable, '--user', sid, '--core', CORE]).strip())
    out = sh('sc query AuraIsolation') + sh('sc qc AuraIsolation')
    assert 'RUNNING' in out and 'AUTO_START' in out and 'LocalSystem' in out and 'BFE' in out, out
    acl = sh(f'icacls "{PROGRAM}"')
    assert not re.search(r'(Users|Everyone|Authenticated Users)[^\n]*\((F|M|W)', acl), acl
    allowed = json.load(open(DATA + r'\allowed.json'))
    assert sid in allowed['users'] and len(allowed['programs']) == 1, allowed
    until(lambda: call({'op': 'status'})['status']['supported'], 20, '服务没有应答')
    # 真正的系统身份：隔离内核连得上节点，别的程序连不上
    arm_remote()
    assert not tcp('1.1.1.1', 443)
    call({'op': 'activate', 'policyVersion': version()})
    try:
        until(lambda: core_connected('1.0.0.1', 443), 60, '隔离内核连不上节点')
    except AssertionError as e:
        raise AssertionError(f'{e} {core_connected.seen} {sh(chr(34) + SERVICE + chr(34) + " dump", check=False)[-1500:]}')
    assert not tcp('1.0.0.1', 443, ETH), '别的程序也能连节点'
    print('      普通用户：', ordinary_user())
    do('update', policyVersion=version(), change={'kind': 'suspend', 'reason': 'traffic'})
    assert not tcp('1.1.1.1', 443)
    sh('net stop AuraIsolation')
    assert not tcp('1.1.1.1', 443), '停服务不该放开'
    sh('net start AuraIsolation')
    until(lambda: status()['guard'] == 'confirmed', 20, '重启后没确认')
    sh([SERVICE, 'uninstall'])
    eq(filters(), 0, '过滤器')
    until(online, 20, '网络没有恢复')
    assert 'AuraIsolation' not in sh('sc query AuraIsolation', check=False).split('FAILED')[0] or '1060' in sh('sc query AuraIsolation', check=False)
    assert not os.path.exists(DATA) and not os.path.exists(PROGRAM), '文件没删干净'


print(f'\n总计 {ok_count + len(failures)}，通过 {ok_count}，失败 {len(failures)}')
for f in failures:
    print('  ✗', f)
if failures:
    for f in (WORK + r'\service.log', DATA + r'\core.log'):
        if os.path.exists(f):
            print('---', f)
            print(open(f, encoding='utf-8', errors='replace').read()[-2000:])
sys.exit(1 if failures else 0)
