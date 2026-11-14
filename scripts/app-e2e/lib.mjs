// 真实应用实测的公共设施：隔离启动真实应用、注入驱动、本地节点/订阅/WebDAV 服务
import http from 'node:http';
import https from 'node:https';
import net from 'node:net';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { spawn, execFile, execFileSync } from 'node:child_process';

export const PROJECT = path.resolve(path.dirname(new URL(import.meta.url).pathname), '../..');
// 工作目录：编译产物、隔离 HOME、测试日志都放这里，不碰真实数据
// macOS 的临时目录在 /var 下，/var 是符号链接。程序路径含符号链接时 Tauri 拒绝重启自己，这里要取真实路径
export const FT = process.env.AURA_E2E_DIR || path.join(fs.realpathSync(os.tmpdir()), 'auraclash-app-e2e');
export const HOME = path.join(FT, 'home');
export const TMP = path.join(FT, 'tmp');
export const IS_MAC = process.platform === 'darwin';
// AURA_E2E_RELEASE=1 时测发布配置（LTO、strip）编译出的程序
export const RELEASE = process.env.AURA_E2E_RELEASE === '1';
/** 可显式复用已有构建缓存，数据目录和应用 identifier 仍保持隔离。勿与其他 Cargo 构建并行。 */
export const TARGET = path.resolve(process.env.AURA_E2E_TARGET_DIR || path.join(FT, 'target'));
const dataRoot = (home) => path.join(home, IS_MAC ? 'Library/Application Support' : '.local/share');
export const DATA = path.join(dataRoot(HOME), 'io.github.auraclash.ft');
/** 用户正在使用的数据目录（只读取，用于复用 GEO 数据和真实节点用例） */
export const REAL_DATA = path.join(dataRoot(process.env.HOME), 'io.github.auraclash');
/** 开机自启文件所在目录（隔离 HOME 内） */
export const AUTOSTART = path.join(HOME, IS_MAC ? 'Library/LaunchAgents' : '.config/autostart');
export const APP = path.join(TARGET, RELEASE ? 'release/auraclash' : 'debug/auraclash');
/** 当前系统代理设置的快照，用来确认测试全程没有改动它 */
export function proxySnapshot() {
  if (IS_MAC) return execFileSync('scutil', ['--proxy']).toString();
  try {
    return execFileSync('gsettings', ['list-recursively', 'org.gnome.system.proxy'], { stdio: ['ignore', 'pipe', 'ignore'] }).toString();
  } catch {
    return ''; // 没有 GNOME 配置的环境（容器、CI）
  }
}
export const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

// —— 结果记录 ——
fs.mkdirSync(FT, { recursive: true });
export const results = [];
let section = '';
export const sec = (s) => {
  section = s;
  console.log(`\n=== ${s}`);
};
export async function t(name, fn) {
  const t0 = Date.now();
  try {
    const detail = await fn();
    results.push({ section, name, ok: true, detail: detail ?? '' });
    console.log(`  ✓ ${name}${detail ? `  —— ${String(detail).slice(0, 160)}` : ''}`);
  } catch (e) {
    results.push({ section, name, ok: false, detail: String(e?.message ?? e) });
    console.log(`  ✗ ${name}\n      ${String(e?.message ?? e).slice(0, 400)}  (${Date.now() - t0}ms)`);
  }
}
export function ok(cond, msg) {
  if (!cond) throw new Error(msg ?? '断言失败');
}
export function eq(a, b, msg) {
  if (JSON.stringify(a) !== JSON.stringify(b)) throw new Error(`${msg ?? '不相等'}：实际 ${JSON.stringify(a)}，期望 ${JSON.stringify(b)}`);
}
export async function rejects(p, re) {
  let v;
  try {
    v = await p;
  } catch (e) {
    const m = String(e?.message ?? e);
    if (re && !re.test(m)) throw new Error(`错误信息不符：${m}`);
    return m;
  }
  throw new Error(`应当失败，实际成功：${JSON.stringify(v)?.slice(0, 200)}`);
}
export async function until(fn, ms = 8000, msg = '等待超时') {
  const end = Date.now() + ms;
  let last;
  while (Date.now() < end) {
    try {
      const v = await fn();
      if (v) return v;
    } catch (e) {
      last = e;
    }
    await sleep(150);
  }
  throw new Error(`${msg}${last ? `：${last.message}` : ''}`);
}

// —— 驱动：在真实页面里执行代码 ——
const pending = new Map();
let queue = [];
let waiters = [];
let seq = 0;
export const driver = { lastSeen: 0, loads: 0 };
function nextJob(res) {
  driver.lastSeen = Date.now();
  if (queue.length) return res.end(JSON.stringify(queue.shift()));
  const w = { res, timer: setTimeout(() => {
    waiters = waiters.filter((x) => x !== w);
    res.end('null');
  }, 5000) };
  waiters.push(w);
  // 页面被杀或刷新后，不能再把任务派给已断开的连接
  res.on('close', () => {
    clearTimeout(w.timer);
    waiters = waiters.filter((x) => x !== w);
  });
}
export function js(code, timeoutMs = 120000) {
  return new Promise((resolve, reject) => {
    const id = ++seq;
    const timer = setTimeout(() => {
      pending.delete(id);
      reject(new Error(`页面执行超时：${code.slice(0, 80)}`));
    }, timeoutMs);
    pending.set(id, { resolve, reject, timer });
    const job = { id, code };
    const w = waiters.shift();
    if (w) {
      clearTimeout(w.timer);
      w.res.end(JSON.stringify(job));
    } else queue.push(job);
  });
}
export const inv = (cmd, args = {}, timeoutMs) => js(`return await window.__TAURI_INTERNALS__.invoke(${JSON.stringify(cmd)}, ${JSON.stringify(args)})`, timeoutMs);

const DRIVER = `(function(){
  window.__ftErrors = [];
  const push = (m) => window.__ftErrors.push(String(m).slice(0, 400));
  window.addEventListener('error', (e) => push('error: ' + e.message));
  window.addEventListener('unhandledrejection', (e) => push('rejection: ' + (e.reason && e.reason.message || e.reason)));
  const ce = console.error; console.error = (...a) => { push('console: ' + a.join(' ')); ce(...a); };
  fetch('/__loaded', { method: 'POST' });
  (async function loop(){
    for(;;){
      try {
        const r = await fetch('/__next'); const job = await r.json();
        if (job) {
          let res;
          try { const v = await new Function('return (async()=>{' + job.code + '})()')(); res = { id: job.id, value: v === undefined ? null : v }; }
          catch (e) { res = { id: job.id, error: String(e && e.message || e) }; }
          await fetch('/__result', { method: 'POST', body: JSON.stringify(res) });
        }
      } catch (e) { await new Promise(r => setTimeout(r, 300)); }
    }
  })();
})();`;

export async function startVite() {
  const { createServer } = await import(path.join(PROJECT, 'node_modules/vite/dist/node/index.js'));
  const plugin = {
    name: 'ft-driver',
    transformIndexHtml: () => [{ tag: 'script', injectTo: 'head-prepend', children: DRIVER }],
    configureServer(server) {
      server.middlewares.use((req, res, next) => {
        if (req.url === '/__next') return nextJob(res);
        if (req.url === '/__loaded') {
          driver.loads++;
          return res.end('ok');
        }
        if (req.url === '/__result') {
          let b = '';
          req.on('data', (d) => (b += d));
          req.on('end', () => {
            const r = JSON.parse(b);
            const p = pending.get(r.id);
            if (p) {
              clearTimeout(p.timer);
              pending.delete(r.id);
              r.error !== undefined ? p.reject(new Error(r.error)) : p.resolve(r.value);
            }
            res.end('ok');
          });
          return;
        }
        next();
      });
    },
  };
  const server = await createServer({ configFile: path.join(PROJECT, 'vite.config.ts'), root: PROJECT, cacheDir: path.join(FT, 'vitecache'), server: { port: Number(process.env.AURA_E2E_PORT || 1420) }, plugins: [plugin], logLevel: 'error' });
  await server.listen();
  return server;
}

// —— 应用进程 ——
export const env = () => ({
  ...process.env,
  HOME,
  TMPDIR: TMP + '/',
  CFFIXED_USER_HOME: HOME,
  XDG_DATA_HOME: path.join(HOME, '.local/share'),
  XDG_CONFIG_HOME: path.join(HOME, '.config'),
  XDG_CACHE_HOME: path.join(HOME, '.cache'),
  RUST_BACKTRACE: '1',
});
export function appPids() {
  try {
    return execFileSync('pgrep', ['-f', `^${APP}`]).toString().trim().split('\n').filter(Boolean).map(Number);
  } catch {
    return [];
  }
}
const appLog = () => fs.openSync(path.join(FT, 'app.log'), 'a');
export async function launch(args = []) {
  const loads = driver.loads;
  const fd = appLog();
  const p = spawn(APP, args, { env: env(), stdio: ['ignore', fd, fd], detached: true });
  p.unref();
  await until(() => driver.loads > loads, 40000, '页面未加载');
  return p;
}
export function killApp(sig = 'SIGTERM') {
  for (const pid of appPids()) {
    try {
      process.kill(pid, sig);
    } catch {}
  }
}
export function corePid() {
  const f = path.join(DATA, 'core/aura-core.pid');
  return fs.existsSync(f) ? Number(fs.readFileSync(f, 'utf8').trim()) : 0;
}
export const alive = (pid) => {
  try {
    process.kill(pid, 0);
    return true;
  } catch {
    return false;
  }
};

// —— 本地 SOCKS5 节点：任意域名都解析到本机，并记录经过的字节与目标 ——
export function socksNode(name) {
  const node = { name, up: 0, down: 0, conns: 0, targets: [], port: 0 };
  const srv = net.createServer((c) => {
    c.on('error', () => {});
    let stage = 0;
    let buf = Buffer.alloc(0);
    const onData = (d) => {
      buf = Buffer.concat([buf, d]);
      if (stage === 0) {
        if (buf.length < 2 || buf.length < 2 + buf[1]) return;
        buf = buf.subarray(2 + buf[1]);
        c.write(Buffer.from([5, 0]));
        stage = 1;
      }
      if (stage === 1) {
        if (buf.length < 5) return;
        const atyp = buf[3];
        let host, off;
        if (atyp === 1) {
          if (buf.length < 10) return;
          host = [...buf.subarray(4, 8)].join('.');
          off = 8;
        } else if (atyp === 3) {
          if (buf.length < 5 + buf[4] + 2) return;
          host = buf.subarray(5, 5 + buf[4]).toString();
          off = 5 + buf[4];
        } else return c.destroy();
        const port = buf.readUInt16BE(off);
        const rest = buf.subarray(off + 2);
        stage = 2;
        c.removeListener('data', onData);
        node.conns++;
        node.targets.push(`${host}:${port}`);
        const up = net.connect(port, '127.0.0.1', () => {
          c.write(Buffer.from([5, 0, 0, 1, 0, 0, 0, 0, 0, 0]));
          if (rest.length) {
            node.up += rest.length;
            up.write(rest);
          }
          c.on('data', (x) => {
            node.up += x.length;
            up.write(x);
          });
          up.on('data', (x) => {
            node.down += x.length;
            c.write(x);
          });
          c.on('close', () => up.destroy());
          up.on('close', () => c.destroy());
        });
        up.on('error', () => c.destroy());
      }
    };
    c.on('data', onData);
  });
  return new Promise((resolve) => srv.listen(0, '127.0.0.1', () => {
    node.port = srv.address().port;
    node.close = () => srv.close();
    resolve(node);
  }));
}

// —— 目标站点 + 订阅 + WebDAV ——
export const hub = {
  port: 0,
  tlsPort: 0,
  subs: {}, // 路径 → { status, body, headers }
  subReqs: [],
  routes: {}, // 路径 → 处理函数，供分支专有用例注册
  dav: new Map(),
  holds: new Set(),
};
export function setSub(p, body, headers = {}, status = 200) {
  hub.subs[p] = { body, headers, status };
}
function handler(req, res) {
  const u = new URL(req.url, 'http://x');
  const send = (s, b = '', h = {}) => {
    res.writeHead(s, h);
    res.end(b);
  };
  if (u.pathname.startsWith('/bytes/')) {
    const n = Number(u.pathname.split('/')[2]);
    res.writeHead(200, { 'Content-Length': n, 'Content-Type': 'application/octet-stream' });
    const delay = Number(u.searchParams.get('delay') ?? 0);
    setTimeout(() => res.end(Buffer.alloc(n, 97)), delay);
    return;
  }
  if (u.pathname === '/204') return send(204);
  if (u.pathname === '/hold') {
    res.writeHead(200, { 'Content-Length': 10 });
    res.write('hello');
    hub.holds.add(res);
    res.on('close', () => hub.holds.delete(res));
    return;
  }
  if (hub.routes[u.pathname]) return hub.routes[u.pathname](req, res, send);
  if (u.pathname.startsWith('/dav')) return dav(req, res, u, send);
  const s = hub.subs[u.pathname];
  if (s) {
    hub.subReqs.push({ path: u.pathname, headers: req.headers, at: Date.now() });
    return send(s.status, s.body, s.headers);
  }
  send(404, 'not found');
}
function dav(req, res, u, send) {
  const want = 'Basic ' + Buffer.from('ftuser:ftpass').toString('base64');
  if (req.headers.authorization !== want) return send(401, 'unauth', { 'WWW-Authenticate': 'Basic realm="ft"' });
  const name = decodeURIComponent(u.pathname);
  const chunks = [];
  req.on('data', (d) => chunks.push(d));
  req.on('end', () => {
    if (req.method === 'MKCOL') return send(201);
    if (req.method === 'PUT') {
      hub.dav.set(name, Buffer.concat(chunks));
      return send(201);
    }
    if (req.method === 'GET') return hub.dav.has(name) ? send(200, hub.dav.get(name)) : send(404);
    if (req.method === 'DELETE') return hub.dav.delete(name) ? send(204) : send(404);
    if (req.method === 'PROPFIND') {
      const dir = name.endsWith('/') ? name : name + '/';
      const items = [...hub.dav.keys()].filter((k) => k.startsWith(dir));
      const xml = `<?xml version="1.0"?><D:multistatus xmlns:D="DAV:"><D:response><D:href>${dir}</D:href></D:response>${items.map((k) => `<D:response><D:href>${encodeURI(k)}</D:href></D:response>`).join('')}</D:multistatus>`;
      return send(207, xml, { 'Content-Type': 'application/xml' });
    }
    send(405);
  });
}
export async function startHub() {
  const srv = http.createServer(handler);
  await new Promise((r) => srv.listen(0, '127.0.0.1', r));
  hub.port = srv.address().port;
  const key = path.join(FT, 'tls.key');
  const crt = path.join(FT, 'tls.crt');
  execFileSync('openssl', ['req', '-x509', '-newkey', 'rsa:2048', '-nodes', '-keyout', key, '-out', crt, '-days', '2', '-subj', '/CN=localhost'], { stdio: 'ignore' });
  const tls = https.createServer({ key: fs.readFileSync(key), cert: fs.readFileSync(crt) }, handler);
  await new Promise((r) => tls.listen(0, '127.0.0.1', r));
  hub.tlsPort = tls.address().port;
}

// —— 客户端工具 ——
export function curl(url, { proxy, socks, max = 15, extra = [] } = {}) {
  const args = ['-s', '-o', '/dev/null', '-w', '%{http_code} %{size_download}', '--max-time', String(max), ...extra];
  if (proxy) args.push('-x', `http://127.0.0.1:${proxy}`);
  else if (socks) args.push('--socks5-hostname', `127.0.0.1:${socks}`);
  else args.push('--noproxy', '*');
  args.push(url);
  return new Promise((resolve) => {
    execFile('curl', args, { env: { PATH: process.env.PATH } }, (err, stdout) => {
      const [code, size] = String(stdout).trim().split(' ');
      resolve({ code: Number(code || 0), size: Number(size || 0), failed: !!err });
    });
  });
}
export function occupy(port) {
  const s = net.createServer();
  return new Promise((resolve, reject) => {
    s.once('error', reject);
    s.listen(port, '127.0.0.1', () => resolve(s));
  });
}
export function portOpen(port) {
  return new Promise((resolve) => {
    const c = net.connect(port, '127.0.0.1');
    c.once('connect', () => {
      c.destroy();
      resolve(true);
    });
    c.once('error', () => resolve(false));
  });
}
