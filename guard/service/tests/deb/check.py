#!/usr/bin/env python3
"""在容器里核对安装好的服务"""
import json, os, socket, subprocess, sys, time, uuid

SOCK, HELPER, TABLE = '/run/aura-isolation/control.sock', '/usr/libexec/aura-isolation/aura-isolation', 'aura_isolation'
fails = []


def sh(cmd, check=True):
    r = subprocess.run(['bash', '-c', cmd], capture_output=True, text=True)
    if check and r.returncode:
        raise AssertionError(f'{cmd}\n{r.stdout}{r.stderr}')
    return r.stdout.strip()


def call(action):
    s = socket.socket(socket.AF_UNIX)
    s.settimeout(30)
    s.connect(SOCK)
    s.sendall(json.dumps({'version': 1, 'operationId': uuid.uuid4().hex, 'action': action}).encode() + b'\n')
    return json.loads(s.makefile().readline())


def do(op, **kw):
    r = call({'op': op, **kw})
    assert r['ok'], r['error']
    return r


def test(name):
    def wrap(fn):
        try:
            fn()
            print('  ✓', name, flush=True)
        except Exception as e:
            fails.append(name)
            print('  ✗', name, '\n     ', e, flush=True)
    return wrap


def until(fn, seconds, what):
    end = time.time() + seconds
    while time.time() < end:
        try:
            if fn():
                return
        except Exception:
            pass
        time.sleep(0.2)
    raise AssertionError(what)


def table():
    return subprocess.run(['nft', 'list', 'table', 'inet', TABLE], capture_output=True).returncode == 0


def online():
    return subprocess.run(['curl', '-s', '--max-time', '5', '-o', '/dev/null', 'http://deb.debian.org/'], capture_output=True).returncode == 0


NODE = {'type': 'trojan', 'server': '8.8.8.8', 'port': 443, 'password': 'p', 'sni': 'node.example.com'}


def arm():
    plan = do('prepare', nodes=[NODE], lan={'ports': [22]})['plan']
    do('arm', planId=plan['planId'], policyVersion=plan['policyVersion'], consent=True)


@test('程序、内核、依赖都在')
def _():
    sh('/usr/bin/aura-core -v && test -x /usr/bin/auraclash')
    assert 'not found' not in sh('ldd /usr/bin/auraclash')
    assert sh(f'stat -c "%U %a" {HELPER}') == 'root 755', sh(f'stat -c "%U %a" {HELPER}')


@test('服务装好就在运行，开机自启；没开隔离时不动网络')
def _():
    until(lambda: sh('systemctl is-active aura-isolation') == 'active', 20, sh('systemctl status aura-isolation --no-pager | tail -20', False))
    assert sh('systemctl is-enabled aura-isolation') == 'enabled'
    s = call({'op': 'status'})['status']
    assert s['supported'] and s['phase'] == 'idle', s
    assert not table() and online()


@test('隔离用户没有登录能力')
def _():
    assert 'nologin' in sh('getent passwd aura-isolation')


@test('普通用户默认没有授权，授权后记在名单里')
def _():
    sh('id tester >/dev/null 2>&1 || useradd -m tester')
    code = f"import socket,json;s=socket.socket(socket.AF_UNIX);s.connect('{SOCK}');s.sendall(b'{{\"version\":1,\"action\":{{\"op\":\"status\"}}}}\\n');print(json.loads(s.makefile().readline())['status']['authorized'])"
    out = subprocess.run(['setpriv', '--reuid', 'tester', '--clear-groups', 'python3', '-c', code], capture_output=True, text=True).stdout.strip()
    assert out == 'False', out
    uid = sh('id -u tester')
    sh(f'PKEXEC_UID={uid} {HELPER} authorize')
    assert uid in open('/etc/aura-isolation/users').read()
    # 用户和程序都对，才算授权：用授权用户跑安装好的程序没法在这里模拟界面，只核对名单
    assert sh('stat -c "%U %a" /etc/aura-isolation/users') == 'root 644'


@test('授权窗口的说明装好了')
def _():
    sh('test -s /usr/share/polkit-1/actions/io.github.auraclash.isolation.policy')


@test('阻断后公网断开；重启服务、强杀服务，阻断一直在')
def _():
    arm()
    assert table() and not online()
    sh('systemctl restart aura-isolation')
    assert table() and not online()
    assert call({'op': 'status'})['status']['phase'] == 'blocked'
    sh('systemctl kill -s KILL aura-isolation')
    assert table() and not online()
    until(lambda: call({'op': 'status'})['status']['guard'] == 'confirmed', 20, '服务没有自动回来')


@test('停掉服务，阻断还在')
def _():
    sh('systemctl stop aura-isolation')
    assert table() and not online()


@test('开机：服务起来之前先装静态阻断（模拟规则丢失）')
def _():
    sh(f'nft delete table inet {TABLE}')
    sh('systemctl start aura-isolation')
    assert table() and not online()
    assert 'network-pre.target' in sh('systemctl show -p Before aura-isolation')


@test('程序坏了也不放开：静态阻断顶上')
def _():
    sh(f'systemctl stop aura-isolation; nft delete table inet {TABLE}; mv {HELPER} {HELPER}.bak')
    sh('systemctl start aura-isolation', False)
    assert table() and not online()
    sh(f'mv {HELPER}.bak {HELPER}; systemctl reset-failed aura-isolation; systemctl start aura-isolation')
    assert table()


@test('升级（重装）时隔离不解除')
def _():
    sh('dpkg -i /app.deb')
    until(lambda: call({'op': 'status'})['status']['guard'] == 'confirmed', 20, '升级后服务没有回来')
    assert table() and not online()


@test('离线恢复命令')
def _():
    assert '已恢复普通网络' in sh(f'{HELPER} recover')
    assert not table()
    until(online, 10, '网络没有恢复')


@test('隔离开着时卸载：先恢复网络再卸')
def _():
    arm()
    assert not online()
    pkg = sh("dpkg -S /usr/bin/auraclash").split(':')[0]
    sh(f'DEBIAN_FRONTEND=noninteractive apt-get remove -y -q {pkg}')
    assert not table() and not os.path.exists('/var/lib/aura-isolation/journal.json')
    until(online, 10, '卸载后网络没有恢复')
    assert sh('systemctl is-active aura-isolation', False) != 'active'
    sh(f'apt-get purge -y -q {pkg}')
    assert not os.path.exists('/etc/aura-isolation') and not os.path.exists('/var/lib/aura-isolation')


print(f'\n失败 {len(fails)}')
sys.exit(1 if fails else 0)
