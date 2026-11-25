// 模拟后端：浏览器中或未启动内核时，提供与真实 API 结构一致的动态数据

import type { Backend, Unsubscribe } from './backend';
import { mainGroup, resolveChain } from './proxies';
import type {
  ProtectionStatus,
  GuardStatus,
  IsolationStatus,
  AccountStatus,
  ProxyConnection,
  AuraSubConfig,
  Connection,
  LogEntry,
  NodeSummary,
  PipelineReport,
  ProbeResult,
  Profile,
  ProxyItem,
  RuleItem,
  RuleSource,
  Settings,
  SimulateResult, UsageQuery, UsageResult, UsageValue } from './types';

const sleep = (ms: number) => new Promise<void>((r) => setTimeout(r, ms));
const rand = (min: number, max: number) => min + Math.random() * (max - min);
const pick = <T,>(arr: T[]) => arr[Math.floor(Math.random() * arr.length)];

const NODES: { name: string; type: string; base: number; dialer?: string; provider: string }[] = [
  { name: '🇭🇰 HK-01 IEPL [主力·1.5x]', type: 'Hysteria2', base: 22, provider: '主力' },
  { name: '🇭🇰 HK-02 IEPL [主力·1.5x]', type: 'Hysteria2', base: 26, provider: '主力' },
  { name: '🇭🇰 HK-03 [主力]', type: 'Vless', base: 41, provider: '主力' },
  { name: '🇹🇼 TW-01 [主力]', type: 'Vless', base: 58, provider: '主力' },
  { name: '🇯🇵 JP-01 IPLC [主力·2x]', type: 'Trojan', base: 47, provider: '主力' },
  { name: '🇯🇵 JP-02 [备用]', type: 'Vless', base: 71, provider: '备用' },
  { name: '🇸🇬 SG-01 [主力]', type: 'Tuic', base: 66, provider: '主力' },
  { name: '🇸🇬 SG-02 [备用·0.5x]', type: 'Shadowsocks', base: 92, provider: '备用' },
  { name: '🇺🇸 US-01 [主力]', type: 'Vless', base: 152, provider: '主力' },
  { name: '🇺🇸 US-02 [备用]', type: 'Trojan', base: 188, provider: '备用' },
  { name: '🇰🇷 KR-01 [备用]', type: 'Hysteria2', base: 63, provider: '备用' },
  { name: '🇬🇧 GB-01 [备用]', type: 'Vless', base: 231, provider: '备用' },
  { name: '🇺🇸 US-01 家宽 [家宽]', type: 'Socks5', base: 176, dialer: '🚀 前置跳板', provider: '家宽' },
  { name: '🇬🇧 GB-01 家宽 [家宽]', type: 'Socks5', base: 248, dialer: '🚀 前置跳板', provider: '家宽' },
];

const REGION_GROUPS: [string, string][] = [
  ['🇭🇰 香港节点', 'HK'],
  ['🇹🇼 台湾节点', 'TW'],
  ['🇯🇵 日本节点', 'JP'],
  ['🇸🇬 新加坡节点', 'SG'],
  ['🇺🇸 美国节点', 'US-0'],
  ['🇰🇷 韩国节点', 'KR'],
  ['🇬🇧 英国节点', 'GB-0'],
];

function history(base: number) {
  const now = Date.now();
  return Array.from({ length: 12 }, (_, i) => ({
    time: new Date(now - (11 - i) * 150000).toISOString(),
    delay: Math.random() < 0.04 ? 0 : Math.round(base * rand(0.8, 1.35)),
  }));
}

function buildProxies(): Record<string, ProxyItem> {
  const p: Record<string, ProxyItem> = {};
  const relayNodes = NODES.filter((n) => !n.dialer).map((n) => n.name);
  const landing = NODES.filter((n) => n.dialer).map((n) => n.name);
  for (const n of NODES) {
    p[n.name] = { name: n.name, type: n.type, udp: true, history: history(n.base), alive: true, 'dialer-proxy': n.dialer, 'provider-name': n.provider };
  }
  for (const name of ['DIRECT', 'REJECT']) p[name] = { name, type: name === 'DIRECT' ? 'Direct' : 'Reject', udp: true, history: [] };
  const group = (name: string, type: string, all: string[], now?: string) => {
    p[name] = { name, type, all, now: now ?? all[0], history: [], udp: true };
  };
  const regionNames = REGION_GROUPS.map(([g]) => g);
  for (const [g, key] of REGION_GROUPS) {
    const members = relayNodes.filter((n) => n.includes(key + '-') || n.includes(key));
    group(g, 'URLTest', members);
  }
  group('🚀 节点选择', 'Selector', ['♻️ 自动选择', '🏠 落地家宽', ...regionNames, ...relayNodes, 'DIRECT'], '🇭🇰 香港节点');
  group('♻️ 自动选择', 'URLTest', relayNodes);
  group('🚀 前置跳板', 'Selector', ['♻️ 自动选择', ...regionNames, ...relayNodes], '🇭🇰 香港节点');
  group('🏠 落地家宽', 'Selector', landing);
  group('🤖 AI 服务', 'Selector', ['🏠 落地家宽', '🚀 节点选择', '🇺🇸 美国节点', '🇯🇵 日本节点', '🇸🇬 新加坡节点']);
  group('📺 流媒体', 'Selector', ['🚀 节点选择', ...regionNames]);
  group('🎯 全球直连', 'Selector', ['DIRECT', '🚀 节点选择']);
  group('🐟 漏网之鱼', 'Selector', ['🚀 节点选择', 'DIRECT']);
  group('GLOBAL', 'Selector', ['DIRECT', '🚀 节点选择', '🤖 AI 服务', '📺 流媒体', ...relayNodes, ...landing]);
  return p;
}

const RULES: RuleItem[] = [
  'DOMAIN-SUFFIX,cursor.sh,🤖 AI 服务',
  'DOMAIN-SUFFIX,local,DIRECT',
  'IP-CIDR,192.168.0.0/16,DIRECT',
  'GEOSITE,private,DIRECT',
  'GEOSITE,category-ai-!cn,🤖 AI 服务',
  'GEOSITE,youtube,📺 流媒体',
  'GEOSITE,netflix,📺 流媒体',
  'GEOSITE,github,🚀 节点选择',
  'GEOSITE,google,🚀 节点选择',
  'GEOSITE,telegram,🚀 节点选择',
  'GEOSITE,geolocation-!cn,🚀 节点选择',
  'GEOSITE,cn,🎯 全球直连',
  'GEOIP,CN,🎯 全球直连',
  'MATCH,🐟 漏网之鱼',
].map((r, index) => {
  const [t, a, b] = r.split(',');
  const type = { 'DOMAIN-SUFFIX': 'DomainSuffix', 'IP-CIDR': 'IPCIDR', GEOSITE: 'GeoSite', GEOIP: 'GeoIP', MATCH: 'Match' }[t] ?? t;
  return t === 'MATCH'
    ? { index, type, payload: '', proxy: a, size: -1, extra: { disabled: false, hitCount: Math.round(rand(10, 900)), hitAt: '', missCount: 0 } }
    : { index, type, payload: a, proxy: b, size: -1, extra: { disabled: false, hitCount: Math.round(rand(10, 900)), hitAt: '', missCount: 0 } };
});

const RULE_SOURCES: RuleSource[] = RULES.map((_, i) =>
  i === 0
    ? { origin: 'user', label: '我的规则', userIndex: 0 }
    : i < 3
      ? { origin: 'mixin', label: '局域网直连' }
      : { origin: 'profile', label: 'AuraSub 聚合', line: 140 + i * 2 },
);

interface FlowTemplate {
  process: string;
  path: string;
  host: string;
  port: string;
  network: string;
  rule: number;
  rate: number;
}

const FLOWS: FlowTemplate[] = [
  { process: 'claude', path: '/usr/local/bin/claude', host: 'api.anthropic.com', port: '443', network: 'tcp', rule: 4, rate: 1.2e6 },
  { process: 'claude', path: '/usr/local/bin/claude', host: 'statsig.anthropic.com', port: '443', network: 'tcp', rule: 4, rate: 3e3 },
  { process: 'Google Chrome Helper', path: '/Applications/Google Chrome.app/Contents/Frameworks/Google Chrome Helper', host: 'rr3---sn-i3b7kn6s.googlevideo.com', port: '443', network: 'udp', rule: 5, rate: 9.5e6 },
  { process: 'Google Chrome Helper', path: '/Applications/Google Chrome.app/Contents/Frameworks/Google Chrome Helper', host: 'www.youtube.com', port: '443', network: 'tcp', rule: 5, rate: 4e4 },
  { process: 'Google Chrome Helper', path: '/Applications/Google Chrome.app/Contents/Frameworks/Google Chrome Helper', host: 'github.com', port: '443', network: 'tcp', rule: 7, rate: 6e4 },
  { process: 'Cursor Helper', path: '/Applications/Cursor.app/Contents/Frameworks/Cursor Helper', host: 'api2.cursor.sh', port: '443', network: 'tcp', rule: 0, rate: 2.4e5 },
  { process: 'Telegram', path: '/Applications/Telegram.app/Contents/MacOS/Telegram', host: '149.154.167.91', port: '443', network: 'tcp', rule: 9, rate: 2e4 },
  { process: 'WeChat', path: '/Applications/WeChat.app/Contents/MacOS/WeChat', host: 'szshort.weixin.qq.com', port: '443', network: 'tcp', rule: 11, rate: 8e4 },
  { process: 'Spotify', path: '/Applications/Spotify.app/Contents/MacOS/Spotify', host: 'audio-ak-spotify-com.akamaized.net', port: '443', network: 'tcp', rule: 10, rate: 3.2e5 },
  { process: 'git-remote-https', path: '/usr/libexec/git-core/git-remote-https', host: 'codeload.github.com', port: '443', network: 'tcp', rule: 7, rate: 2.1e6 },
  { process: 'Steam', path: '/Applications/Steam.app/Contents/MacOS/steam_osx', host: 'cdn.steamstatic.com', port: '443', network: 'tcp', rule: 10, rate: 1.4e6 },
  { process: 'NeteaseMusic', path: '/Applications/NeteaseMusic.app/Contents/MacOS/NeteaseMusic', host: 'music.163.com', port: '443', network: 'tcp', rule: 11, rate: 1.1e5 },
  { process: 'mDNSResponder', path: '/usr/sbin/mDNSResponder', host: '192.168.1.1', port: '53', network: 'udp', rule: 2, rate: 2e2 },
];

/** 返回 mihomo 约定的链路顺序：[最终节点, …, 规则指向的策略组] */
function chainFor(rule: RuleItem, proxies: Record<string, ProxyItem>): string[] {
  const chain: string[] = [];
  let name: string | undefined = rule.proxy;
  for (let i = 0; name && i < 6; i++) {
    chain.unshift(name);
    const p: ProxyItem | undefined = proxies[name];
    name = p?.now;
  }
  return chain.length ? chain : ['DIRECT'];
}

const now = () => Math.floor(Date.now() / 1000);

// —— 流量统计模拟数据：按小时确定性生成，聚合方式与内核一致 ——
let usageCleared = false;
const MOCK_DIMS = {
  node: ['🇭🇰 香港 IEPL 01', '🇯🇵 日本 东京 02', '🇺🇸 美国 洛杉矶 01', '🇸🇬 新加坡 03', '🇹🇼 台湾 家宽'],
  category: ['GeoSite:openai', 'GeoSite:youtube', 'GeoSite:github', 'RuleSet:Telegram', 'GeoSite:netflix', 'Match', 'DOMAIN-SUFFIX'],
  process: ['Google Chrome', 'Safari', 'Telegram', 'Code', 'ChatGPT', 'Spotify', ''],
  domain: ['youtube.com', 'googlevideo.com', 'openai.com', 'github.com', 'telegram.org', 'netflix.com', 'anthropic.com', 'spotify.com'],
};
function mockUsage(q: UsageQuery, tags: string[]): UsageResult {
  const res: UsageResult = { total: { up: 0, down: 0, conns: 0 }, byKind: {}, groups: [] };
  if (usageCleared) return res;
  const groups = new Map<string, UsageValue>();
  const add = (m: Map<string, UsageValue> | Record<string, UsageValue>, k: string, up: number, down: number, conns: number) => {
    const cur = (m instanceof Map ? m.get(k) : m[k]) ?? { up: 0, down: 0, conns: 0 };
    const next = { up: cur.up + up, down: cur.down + down, conns: cur.conns + conns };
    if (m instanceof Map) m.set(k, next);
    else m[k] = next;
  };
  const start = Math.max(Math.floor(q.from / 3600) * 3600, now() - 90 * 86400);
  for (let h = start; h < Math.min(q.to, now()); h += 3600) {
    const hourOfDay = new Date(h * 1000).getHours();
    // 晚间高峰、凌晨低谷
    const activity = Math.max(0.05, Math.sin(((hourOfDay - 6) / 24) * Math.PI * 2 - 0.3) * 0.6 + 0.55);
    const seed = Math.abs(Math.sin(h / 3600) * 10000) % 1;
    for (let i = 0; i < 6; i++) {
      const r = (seed * (i + 3) * 7.13) % 1;
      const kind = i === 5 ? 'direct' : i === 4 && r < 0.3 ? 'reject' : 'proxy';
      const down = kind === 'reject' ? 0 : Math.round(activity * (40e6 + r * 220e6) * (i === 0 ? 2.2 : 1));
      const up = Math.round(down * (0.04 + r * 0.06));
      const conns = Math.round(activity * (20 + r * 80));
      const key = {
        hour: String(h),
        day: String(Math.floor((h + (q.tz ?? 0)) / 86400) * 86400 - (q.tz ?? 0)),
        tag: tags[i % 2 === 0 ? 0 : 1] ?? '',
        kind,
        node: kind === 'direct' ? 'DIRECT' : kind === 'reject' ? 'REJECT' : MOCK_DIMS.node[(i + Math.floor(r * 3)) % MOCK_DIMS.node.length],
        group: kind === 'proxy' ? '🚀 节点选择' : '',
        category: MOCK_DIMS.category[(i * 2 + Math.floor(r * 4)) % MOCK_DIMS.category.length],
        rule: '',
        process: MOCK_DIMS.process[(i + hourOfDay) % MOCK_DIMS.process.length],
        domain: MOCK_DIMS.domain[(i * 3 + Math.floor(r * 5)) % MOCK_DIMS.domain.length],
      };
      key.rule = key.category.replace(':', ',');
      if (q.tag && key.tag !== q.tag) continue;
      add(res.byKind, kind, up, down, conns);
      if (q.kind && kind !== q.kind) continue;
      res.total.up += up;
      res.total.down += down;
      res.total.conns += conns;
      if (q.by) add(groups, key[q.by], up, down, conns);
    }
  }
  res.groups = [...groups].map(([key, v]) => ({ key, ...v }));
  if (q.by === 'hour' || q.by === 'day') res.groups.sort((a, b) => Number(a.key) - Number(b.key));
  else {
    res.groups.sort((a, b) => b.up + b.down - (a.up + a.down));
    if (q.limit) res.groups = res.groups.slice(0, q.limit);
  }
  return res;
}

export function createMockBackend(): Backend {
  // 地址带 login 参数时模拟需要登录的版本。测试密码是 password1
  // account=none|limit|near|over 分别预览没有套餐、名额已满、流量快用完、流量用完暂停
  const params = new URLSearchParams(typeof location !== 'undefined' ? location.search : '');
  const scene = params.get('account') ?? '';
  let account: AccountStatus = { enabled: params.has('login') || params.has('account'), loggedIn: false, me: null, dismissed: [], offline: false, lastAccount: null };
  const mockTraffic = (): AccountStatus['traffic'] => {
    const GB = 1024 ** 3;
    const used = scene === 'over' ? 51.2 * GB : scene === 'near' ? 43.6 * GB : 12.4 * GB;
    const state = scene === 'over' ? ('over' as const) : scene === 'near' ? ('near' as const) : ('ok' as const);
    const midnight = new Date();
    midnight.setHours(24, 0, 0, 0);
    const resetAt = Math.floor(midnight.getTime() / 1000);
    return { enabled: true, action: 'pause', state, paused: state === 'over', resumeAt: state === 'over' ? resetAt : null, passUntil: null, day: { used, limit: 50 * GB, resetAt, state }, month: { used: used + 180 * GB, limit: 500 * GB, resetAt: resetAt + 6 * 86400, state: 'ok' } };
  };
  const setMockAccount = (name: string): AccountStatus => {
    const none = scene === 'none';
    account = {
      ...account,
      loggedIn: true,
      lastError: null,
      lastAccount: name,
      traffic: none ? null : mockTraffic(),
      accessBlock: scene === 'over' ? '流量已用完，代理已暂停，约 5 小时后自动恢复' : null,
      me: {
        features: ['password', 'email', 'redeem', 'web_login', 'device_replace', 'traffic'],
        operatorId: 'mock-operator',
        device: { id: 'mock-device', installationId: scene === 'limit' || none ? null : 'mock-installation', status: scene === 'limit' ? 'limit_reached' : none ? 'activation_required' : 'active', used: scene === 'limit' ? 2 : none ? 0 : 1, limit: none ? 0 : 2, reserved: 0, credentialVersion: 1 },
        member: { id: 'm1', username: name, email: none ? '' : `${name.replace(/@.*/, '')}@example.com`, emailVerified: scene !== 'near' },
        subscription: none ? { status: 'none', url: null, expiresAt: null, plan: null } : { status: 'active', url: scene === 'limit' ? null : 'https://sub.example.com/s.php?t=mock', expiresAt: now() + 86400 * 30, plan: { id: 'p1', name: '标准版' } },
        entitlements: { ads: false },
        links: { member: 'https://sub.example.com/member.php', shop: 'https://sub.example.com/shop.php', notices: 'https://sub.example.com/notices.php' },
        notices: [
          { id: 'exp-20261120', title: '订阅即将到期', body: '订阅还剩 3 天（2026-11-20），请及时续费以免中断。', level: 'warn', url: 'https://sub.example.com/shop.php', createdAt: now() },
          { id: 'ann_mock-r1', title: '新增美国原生 IP 线路', body: '适合 Claude、ChatGPT，在代理页选择“美国原生”即可。', level: 'info', url: 'https://sub.example.com/notices.php', createdAt: now() - 7200 },
        ],
      },
    };
    emit('account-changed', account);
    return account;
  };
  if (scene) queueMicrotask(() => setMockAccount('alice'));
  const proxies = buildProxies();
  let settings: Settings = {
    mixedPort: 7899,
    allowLan: false,
    ipv6: false,
    mode: 'rule',
    logLevel: 'info',
    processLookup: true,
    controllerPort: 19097,
    auraPort: 19098,
    secret: 'mock-secret',
    tunEnabled: false,
    tunStack: 'mixed',
    systemProxy: false,
    connectionMode: 'system',
    proxyBypass: '127.0.0.1,192.168.0.0/16,10.0.0.0/8,localhost,*.local',
    activeProfile: 'aurasub',
    mixins: ['sniffer', 'lan-direct', 'geo-mirror', 'dns-guard'],
    userRules: ['DOMAIN-SUFFIX,cursor.sh,🤖 AI 服务'],
    profileUpdateMinutes: 720,
    theme: 'system',
    language: 'zh-CN',
    autoLaunch: false,
    silentStart: false,
    closeToTray: true,
    testUrl: 'https://www.gstatic.com/generate_204',
    socksPort: 0,
    httpPort: 0,
    redirPort: 0,
    tproxyPort: 0,
    unifiedDelay: true,
    tcpConcurrent: true,
    tun: { device: '', autoRoute: true, strictRoute: false, autoDetectInterface: true, mtu: 0, dnsHijack: ['any:53', 'tcp://any:53'], routeExcludeAddress: [] },
    dns: {
      enabled: false,
      enhancedMode: 'fake-ip',
      fakeIpRange: '198.18.0.1/16',
      fakeIpRange6: '',
      fakeIpFilter: ['+.lan', '+.local', '+.msftconnecttest.com', '+.msftncsi.com', 'localhost.ptlogin2.qq.com', '+.stun.*.*'],
      defaultNameserver: ['223.5.5.5', '119.29.29.29'],
      nameserver: ['https://dns.alidns.com/dns-query', 'https://doh.pub/dns-query'],
      fallback: [],
      proxyServerNameserver: ['https://dns.alidns.com/dns-query', 'https://doh.pub/dns-query'],
      directNameserver: [],
      nameserverPolicy: {},
      respectRules: false,
      useHosts: true,
      useSystemHosts: true,
    },
    sysproxyGuard: true,
    pacEnabled: false,
    pacScript: 'function FindProxyForURL(url, host) {\n  return "PROXY %proxy_host%:%mixed_port%; SOCKS5 %proxy_host%:%mixed_port%; DIRECT;";\n}\n',
    hotkeys: { toggle_window: 'CommandOrControl+Shift+A' },
    lightweight: false,
    hideDock: false,
    autoCloseConnections: true,
    testTimeoutMs: 5000,
    subUserAgent: '',
    accent: '',
    customCss: '',
    traySpeed: false,
    trayIcon: '',
    trayProxyGroups: true,
    webdav: { url: '', username: '', password: '' },
    webUis: [
      'https://metacubex.github.io/metacubexd/#/setup?http=true&hostname=%host&port=%port&secret=%secret',
      'https://yacd.metacubex.one/?hostname=%host&port=%port&secret=%secret',
    ],
    siteTests: [
      { name: 'Google', url: 'https://www.google.com/generate_204' },
      { name: 'GitHub', url: 'https://github.com' },
      { name: 'YouTube', url: 'https://www.youtube.com' },
      { name: 'Claude', url: 'https://claude.ai' },
      { name: 'ChatGPT', url: 'https://chatgpt.com' },
      { name: 'Telegram', url: 'https://web.telegram.org' },
      { name: 'Apple', url: 'https://www.apple.com' },
      { name: 'Bilibili', url: 'https://www.bilibili.com' },
    ],
    autoCheckUpdate: true,
    chains: [],
  };
  const extendFiles: Record<string, string> = {};
  let connection: ProxyConnection = { phase: 'disconnected', revision: 0, node: '', group: '', transport: 'system', elapsedSeconds: 0, latencyMs: 0 };
  let connectedAt = 0;
  const connectionView = (): ProxyConnection => ({ ...connection, elapsedSeconds: connection.phase === 'connected' ? Math.floor((Date.now() - connectedAt) / 1000) : connection.elapsedSeconds });
  const publishConnection = () => { emit('connection-changed', connectionView()); };
  const startClock = (revision: number) => {
    const timer = setInterval(() => { if (connection.phase !== 'connected' || connection.revision !== revision) clearInterval(timer); else publishConnection(); }, 1000);
  };
  const P = { updateMinutes: 0, updateVia: '' as const, allowInsecure: false, userAgent: '', homeUrl: '' };
  let profiles: Profile[] = [
    { ...P, id: 'aurasub', name: 'AuraSub 聚合', kind: 'aura', url: '', updatedAt: now() - 480, nodeCount: 14, groupCount: 16, ruleCount: 15, userinfo: { upload: 21e9, download: 318e9, total: 1100e9, expire: now() + 86400 * 23 } },
    { ...P, homeUrl: 'https://airport.example.com', updateMinutes: 720, id: 'p1', name: '主力 IEPL 机场', kind: 'remote', url: 'https://sub.example.com/api/v1/client/subscribe?token=***', updatedAt: now() - 7200, nodeCount: 38, groupCount: 12, ruleCount: 2861, userinfo: { upload: 12e9, download: 146e9, total: 1000e9, expire: now() + 86400 * 12 } },
    {
      ...P, id: 'p2', name: '备用按量 BGP', kind: 'remote', url: 'https://backup.example.net/s.php?t=abc', updatedAt: now() - 86400 * 2, nodeCount: 24, groupCount: 9, ruleCount: 512, userinfo: { upload: 2e9, download: 18e9, total: 200e9, expire: 0 }, lastError: null,
      panel: {
        reportUrl: 'https://backup.example.net/aura_report.php?t=abc', host: 'backup.example.net', interval: 300, consent: 'basic', consentedAt: now(), cursor: 0, lastReportAt: 0, nextAt: 0, lastError: null, paused: false, dismissed: [],
        notices: [
          { id: 'n1', title: '十一月线路维护', body: '11 月 2 日凌晨 2:00–4:00 日本线路升级，期间自动切换到备用节点。', level: 'info', url: '', createdAt: now() - 3600 },
          { id: 'n2', title: '本周六凌晨香港节点维护', body: '维护时间 02:00–04:00，期间请切换到日本节点。\n维护结束后无需操作，节点会自动恢复。', level: 'warn', url: 'https://backup.example.net/notices', createdAt: now() - 1800, popup: true },
        ],
      },
    },
    { ...P, id: 'p3', name: '本地测试配置', kind: 'local', url: '', updatedAt: now() - 86400 * 9, nodeCount: 3, groupCount: 2, ruleCount: 6 },
  ];
  let aurasub: AuraSubConfig = {
    sources: [
      { id: 's1', name: '主力', kind: 'remote', url: 'https://sub.example.com/api/v1/client/subscribe?token=***', content: '', enabled: true, prefix: '', landing: false, userinfo: { upload: 12e9, download: 146e9, total: 1000e9, expire: now() + 86400 * 12 }, updatedAt: now() - 480 },
      { id: 's2', name: '备用', kind: 'remote', url: 'https://backup.example.net/link/abc?clash=1', content: '', enabled: true, prefix: '', landing: false, userinfo: { upload: 2e9, download: 18e9, total: 200e9, expire: 0 }, updatedAt: now() - 480 },
      { id: 's3', name: '家宽', kind: 'manual', url: '', content: 'socks5://user:pass@203.0.113.10:1080#US AT&T Home\nsocks5://user:pass@198.51.100.7:1080#UK Virgin Home', enabled: true, prefix: '', landing: true, userinfo: null, updatedAt: now() - 480 },
    ],
    options: { exclude: '(?i)(官网|剩余|流量|到期|过期|重置|群组|套餐|网址|通知|公告|客服|订阅|telegram|expire|traffic)', rename: true, dedupe: true, relayGroup: '🚀 前置跳板', regionGroups: true },
  };

  const listeners = new Map<string, Set<(p: unknown) => void>>();
  const emit = (name: string, payload: unknown) => listeners.get(name)?.forEach((cb) => cb(payload));

  // 连接池：周期性新增/结束连接，累计字节随模板速率增长
  let conns: Connection[] = [];
  let seq = 0;
  const spawnConn = () => {
    const f = pick(FLOWS);
    const rule = RULES[f.rule];
    conns.push({
      id: `mock-${++seq}`,
      metadata: {
        network: f.network,
        type: settings.tunEnabled ? 'Tun' : 'HTTPS',
        sourceIP: '127.0.0.1',
        destinationIP: /^\d/.test(f.host) ? f.host : `198.18.0.${(seq % 200) + 20}`,
        sourcePort: String(50000 + (seq % 9000)),
        destinationPort: f.port,
        host: /^\d/.test(f.host) ? '' : f.host,
        sniffHost: '',
        process: f.process,
        processPath: f.path,
        dnsMode: 'fakeip',
      },
      upload: 0,
      download: 0,
      start: new Date(Date.now() - rand(0, 600000)).toISOString(),
      chains: chainFor(rule, proxies),
      rule: rule.type,
      rulePayload: rule.payload,
    });
  };
  for (let i = 0; i < 46; i++) spawnConn();
  let totals = { down: 412e9 * 0.0001 * 3600, up: 31e9 * 0.0001 * 3600 };
  let lastTraffic = { up: 0, down: 0 };
  let drift = 0.8;
  const tick = () => {
    if (Math.random() < 0.45) spawnConn();
    if (Math.random() < 0.35 && conns.length > 30) conns.splice(Math.floor(Math.random() * conns.length), 1);
    let down = 0;
    let up = 0;
    // 平滑随机游走，让模拟流量更接近真实曲线
    drift = Math.min(1.25, Math.max(0.35, drift + rand(-0.12, 0.12)));
    for (const c of conns) {
      const f = FLOWS.find((x) => x.host === c.metadata.host || x.host === c.metadata.destinationIP) ?? FLOWS[0];
      const d = (f.rate * drift * rand(0.7, 1.1)) / 3;
      const u = d * rand(0.03, 0.12);
      c.download += d;
      c.upload += u;
      down += d;
      up += u;
    }
    totals = { down: totals.down + down, up: totals.up + up };
    lastTraffic = { up, down };
  };
  setInterval(tick, 1000);
  tick();

  const LOGS: [LogEntry['type'], () => string][] = [
    ['info', () => `[TCP] 127.0.0.1:${50000 + Math.floor(rand(0, 9000))} --> api.anthropic.com:443 match GeoSite(category-ai-!cn) using 🤖 AI 服务[🇺🇸 US-01 家宽 [家宽]]`],
    ['info', () => `[UDP] 127.0.0.1:${50000 + Math.floor(rand(0, 9000))} --> rr3---sn-i3b7kn6s.googlevideo.com:443 match GeoSite(youtube) using 📺 流媒体[🇭🇰 HK-01 IEPL [主力·1.5x]]`],
    ['info', () => `[TCP] 127.0.0.1:${50000 + Math.floor(rand(0, 9000))} --> szshort.weixin.qq.com:443 match GeoSite(cn) using 🎯 全球直连[DIRECT]`],
    ['warning', () => `[TCP] dial 🚀 节点选择 (match GeoSite(geolocation-!cn)) 127.0.0.1:52144 --> www.reddit.com:443 error: dial tcp 203.0.113.9:443: i/o timeout`],
    ['debug', () => `[DNS] www.youtube.com --> 198.18.0.${Math.floor(rand(2, 250))}`],
    ['error', () => `[Provider] 备用 pull error: Get "https://backup.example.net/link/abc": context deadline exceeded`],
  ];

  const sub = (fn: () => void, ms: number): Unsubscribe => {
    fn();
    const t = setInterval(fn, ms);
    return () => clearInterval(t);
  };

  const ruleMatch = (host: string, process: string): number => {
    const h = host.toLowerCase();
    if (process && /cursor/i.test(process)) return 0;
    if (h.endsWith('cursor.sh')) return 0;
    if (h.endsWith('.local')) return 1;
    if (/^192\.168\./.test(h)) return 2;
    if (/anthropic|claude|openai|chatgpt|gemini|perplexity/.test(h)) return 4;
    if (/youtube|googlevideo|ytimg/.test(h)) return 5;
    if (/netflix|nflx/.test(h)) return 6;
    if (/github/.test(h)) return 7;
    if (/google|gstatic/.test(h)) return 8;
    if (/telegram|t\.me/.test(h)) return 9;
    if (/\.cn$|baidu|qq\.com|taobao|163\.com|bilibili|weixin/.test(h)) return 11;
    if (/\.(com|net|org|io|ai|dev)$/.test(h)) return 10;
    return 13;
  };

  const probeFor = (name: string): ProbeResult[] => {
    const isHome = name.includes('家宽');
    const region = name.match(/([A-Z]{2})-\d/)?.[1] ?? 'US';
    const aiOk = isHome || ['US', 'JP', 'SG', 'TW', 'KR', 'GB'].includes(region);
    const r = (service: string, status: ProbeResult['status'], detail?: string): ProbeResult => ({ service, status, region, detail, latencyMs: Math.round(rand(300, 1800)) });
    return [
      r('claude', aiOk ? 'ok' : 'blocked', aiOk ? undefined : '所在地区不受支持'),
      r('openai', aiOk ? 'ok' : 'blocked', aiOk ? undefined : '所在地区不受支持'),
      r('gemini', region === 'HK' ? 'blocked' : 'ok', region === 'HK' ? '所在地区不受支持' : undefined),
      r('netflix', isHome ? 'ok' : region === 'HK' || region === 'JP' ? 'ok' : 'partial', isHome || region === 'HK' || region === 'JP' ? '完整解锁' : '仅自制剧'),
      r('youtube', 'ok'),
      r('disney', region === 'HK' || region === 'US' || isHome ? 'ok' : 'blocked', region === 'HK' || region === 'US' || isHome ? undefined : '所在地区不可用'),
      r('tiktok', region === 'HK' ? 'blocked' : 'ok', region === 'HK' ? '所在地区不可用' : undefined),
    ];
  };

  const previewReport = (cfg: AuraSubConfig): PipelineReport => {
    const nodes: NodeSummary[] = NODES.map((n) => ({
      name: n.name,
      original: n.name.replace(/^\S+\s/, '').replace(/\[.*\]/, '').trim() + ' 原始命名',
      type: n.type.toLowerCase(),
      server: `${n.provider}.example.com`,
      port: 443,
      region: n.name.match(/([A-Z]{2})-/)?.[1] ?? null,
      source: n.provider,
      landing: !!n.dialer,
      multiplier: n.name.includes('1.5x') ? 1.5 : n.name.includes('2x') ? 2 : n.name.includes('0.5x') ? 0.5 : null,
    }));
    const regions: Record<string, number> = {};
    nodes.forEach((n) => n.region && (regions[n.region] = (regions[n.region] ?? 0) + 1));
    return {
      sources: cfg.sources.filter((s) => s.enabled).map((s) => ({
        id: s.id,
        name: s.name,
        fetched: s.landing ? 2 : s.name === '主力' ? 13 : 7,
        filtered: s.landing ? 0 : s.name === '主力' ? 4 : 2,
        duplicated: s.name === '备用' ? 1 : 0,
        kept: s.landing ? 2 : s.name === '主力' ? 9 : 4,
        error: null,
        filteredNames: s.landing ? [] : ['剩余流量：842.3 GB', '距离下次重置剩余：12 天', '套餐到期：2026-11-20', '官网 https://example.com'].slice(0, s.name === '主力' ? 4 : 2),
      })),
      total: nodes.length,
      filtered: 6,
      duplicated: 1,
      landing: nodes.filter((n) => n.landing).length,
      regions,
      nodes,
    };
  };

  let guard: GuardStatus = { installed: false, available: false, armed: false, blocked: false, phase: 'not-installed', transaction: null, error: null, canInstall: true };
  let protection: ProtectionStatus = { enabled: false, phase: 'disabled', node: null, ip: null, verifiedAt: null, expiresAt: null, rulesLoaded: false, proxyConnected: false, strictAvailable: false, strictEnabled: false, systemGuardVerified: false, strictReason: '模拟系统助手尚未安装', error: null };
  let routingPreviousMode = settings.mode;
  let routingOwnedConnection: number | null = null;
  const protectionView = (): ProtectionStatus => ({ ...protection, strictAvailable: guard.available, systemGuardVerified: guard.armed && !guard.blocked && guard.phase === 'armed', strictReason: guard.available ? '模拟系统助手就绪 · 全机公网范围' : '模拟系统助手尚未安装', proxyConnected: connection.phase === 'connected', phase: protection.strictEnabled && (!guard.armed || guard.blocked) ? 'blocked' : protection.enabled && protection.phase !== 'blocked' && protection.phase !== 'recovery-needed' ? connection.phase === 'connected' ? 'active' : 'configured' : protection.phase });
  const publishProtection = () => emit('protection-changed', protectionView());
  // 预览严格隔离的各种状态：地址加 ?mock&isolation=active|failed|blocked|traffic|unconfirmed|unknown
  let isolation: IsolationStatus = {
    available: true, reason: null, enabled: false, unknown: false, otherOwner: false, needsAuthorization: false, installable: false, phase: 'idle', guard: 'off', capture: 'off', proxy: 'unknown', uptimeSeconds: 0,
    nodes: [], lanPorts: [], notAfter: null, suspended: null, suspendReason: null, running: null, last: null, error: null, usageUp: 0, usageDown: 0,
    coverage: { runtime: true, boot: false, networkChange: true, sleep: false }, maxNodes: 8, defaultLanPorts: [22, 3389, 5900],
  };
  let isolatedAt = 0;
  const isolated = (nodes: string[], lanPorts: number[]): Partial<IsolationStatus> => ({ enabled: true, phase: 'active', guard: 'confirmed', capture: 'ready', proxy: 'ok', nodes, lanPorts, usageUp: 3 << 20, usageDown: 47 << 20, error: null });
  const isolationScene = params.get('isolation');
  if (isolationScene) {
    isolatedAt = Date.now() - 4000 * 1000;
    isolation = { ...isolation, ...isolated([NODES[2].name, NODES[3].name], [22, 5900]), notAfter: Math.floor(Date.now() / 1000) + 5 * 86400 };
    if (isolationScene === 'failed') isolation = { ...isolation, proxy: 'failed' };
    if (isolationScene === 'blocked') isolation = { ...isolation, phase: 'blocked', capture: 'broken', proxy: 'unknown', error: '隔离内核没能启动' };
    if (isolationScene === 'traffic') isolation = { ...isolation, phase: 'blocked', capture: 'broken', proxy: 'unknown', suspended: 'traffic', suspendReason: '流量已用完，代理已暂停，约 5 小时后自动恢复' };
    if (isolationScene === 'authorize') isolation = { ...isolation, enabled: false, phase: 'idle', guard: 'off', capture: 'off', proxy: 'unknown', nodes: [], lanPorts: [], notAfter: null, usageUp: 0, usageDown: 0, needsAuthorization: true };
    if (isolationScene === 'install') isolation = { ...isolation, available: false, reason: '隔离服务没有安装', installable: true, enabled: false, phase: 'idle', guard: 'off', capture: 'off', proxy: 'unknown', nodes: [], lanPorts: [], notAfter: null, usageUp: 0, usageDown: 0 };
    if (isolationScene === 'unconfirmed') isolation = { ...isolation, guard: 'unconfirmed', error: '系统规则对不上，防直连未确认' };
    if (isolationScene === 'unknown') isolation = { ...isolation, available: false, reason: '联系不上隔离服务', unknown: true, guard: 'unconfirmed', capture: 'broken', proxy: 'unknown' };
  }
  const isolationView = (): IsolationStatus => ({ ...isolation, uptimeSeconds: isolation.phase === 'active' ? Math.floor((Date.now() - isolatedAt) / 1000) : 0 });
  const setIsolation = (patch: Partial<IsolationStatus>) => {
    isolation = { ...isolation, ...patch };
    emit('isolation-changed', isolationView());
    return isolationView();
  };
  const isolationSteps = async (op: string, steps: string[], done: Partial<IsolationStatus>) => {
    const started = Date.now();
    for (const label of steps) {
      setIsolation({ running: { op, label, elapsedSeconds: Math.floor((Date.now() - started) / 1000) } });
      await sleep(350);
    }
    return setIsolation({ ...done, running: null, last: { op, ok: true, ms: Date.now() - started, steps: steps.map((label) => ({ label, ms: 350 })) } });
  };
  const backend: Backend = {
    kind: 'mock',
    runtimeInfo: async () => ({
      controller: 'http://127.0.0.1:19097',
      aura: 'http://127.0.0.1:19098',
      secret: settings.secret,
      status: { running: true, starting: false, version: 'v1.19.33' },
      platform: /Android/i.test(navigator.userAgent) ? 'android' : /Win/i.test(navigator.platform) ? 'windows' : 'macos',
      dataDir: '~/Library/Application Support/io.github.auraclash',
      coreBinary: 'aura-core',
      tunPermission: false,
      systemProxyActive: settings.systemProxy,
      appVersion: '0.1.0',
    }),
    getSettings: async () => settings,
    patchSettings: async (patch) => {
      if (protection.enabled && patch.mode && patch.mode !== 'rule') throw new Error('PROTECTION_ACTIVE: 请先关闭并恢复 Claude 专用线路');
      await sleep(120);
      settings = { ...settings, ...patch };
      emit('settings-changed', settings);
      return settings;
    },
    coreStatus: async () => ({ running: true, starting: false, version: 'v1.19.33' }),
    connectionStatus: async () => connectionView(),
    protectionStatus: async () => protectionView(),
    protectionCandidates: async () => NODES.filter(n => !n.dialer).map(n => n.name),
    enableProtection: async (node, strict, resetConnections) => {
      if (strict || protection.strictEnabled) {
        if (!guard.available) throw new Error('GUARD_UNAVAILABLE');
        if (!protection.enabled || !resetConnections && !protection.strictEnabled) throw new Error('STRICT_CONSENT_REQUIRED');
        if (settings.connectionMode !== 'tun' || connection.phase !== 'connected') throw new Error('TUN_REQUIRED: 严格模式需要虚拟网卡已连接');
        await sleep(300);
        protection = { ...protection, strictEnabled: true };
        guard = { ...guard, armed: true, blocked: false, phase: 'armed', transaction: 'mock-guard-transaction' };
        emit('guard-changed', guard); publishProtection();
        return protectionView();
      }
      await sleep(350);
      if (!NODES.some(n => n.name === node && !n.dialer && n.name.includes('US-'))) throw new Error('COUNTRY_MISMATCH: 未获得一致的美国出口证据');
      if (!protection.enabled) routingPreviousMode = settings.mode;
      const at = Math.floor(Date.now() / 1000);
      protection = { ...protection, enabled: true, phase: 'configured', node, ip: '8.8.8.8', verifiedAt: at, expiresAt: at + 3600, rulesLoaded: true, error: null };
      settings = { ...settings, mode: 'rule' };
      emit('settings-changed', settings);
      if (connection.phase !== 'connected') {
        const current = await backend.connectProxy();
        if (current.phase === 'connected') routingOwnedConnection = current.revision;
      }
      publishProtection();
      return protectionView();
    },
    isolationStatus: async () => isolationView(),
    isolationCandidates: async () => NODES.map((n) => {
      const reason = n.dialer ? '不支持链式、指定网卡、跳端口和插件节点' : ['Hysteria2', 'TUIC', 'WireGuard', 'Socks5', 'Http'].includes(n.type) ? '只支持 VLESS、Trojan、VMess、Shadowsocks 节点' : null;
      return { name: n.name, ok: !reason, reason };
    }),
    isolationEnable: async (nodes, lanPorts, consent) => {
      if (!consent) throw new Error('需要先确认影响范围');
      if (protection.enabled) throw new Error('请先关闭 Claude 专用线路，再开启严格隔离');
      const view = await isolationSteps('enable', [`核验节点（${nodes.length}/${nodes.length}）`, '装上阻断规则', '停止普通代理', '启动隔离内核', '检测出网'], isolated(nodes, lanPorts));
      isolatedAt = Date.now();
      if (connection.phase === 'connected') await backend.disconnectProxy();
      return view;
    },
    isolationDisable: () => isolationSteps('disable', ['停止隔离代理，还原路由和 DNS', '确认普通设置', '移除阻断规则'], { enabled: false, unknown: false, phase: 'idle', guard: 'off', capture: 'off', proxy: 'unknown', nodes: [], lanPorts: [], suspended: null, suspendReason: null, notAfter: null, error: null }),
    isolationAuthorize: () => isolationSteps('authorize', ['等待管理员授权'], { needsAuthorization: false, installable: false, available: true, reason: null }),
    isolationRetry: () => isolationSteps('retry', ['启动隔离内核', '检测出网'], isolated(isolation.nodes, isolation.lanPorts)),
    isolationSetNodes: (nodes) => isolationSteps('nodes', ['检查节点', '切换节点'], { nodes }),
    isolationSetLan: (ports) => isolationSteps('lan', ['更新局域网放行'], { lanPorts: ports }),
    isolationRecover: () => backend.isolationDisable(),
    disableProtection: async () => {
      if (!protection.enabled) return protectionView();
      if (protection.strictEnabled) await backend.disableStrictProtection();
      await sleep(200);
      if (routingOwnedConnection === connection.revision && connection.phase === 'connected') await backend.disconnectProxy();
      routingOwnedConnection = null;
      if (settings.mode === 'rule') settings = { ...settings, mode: routingPreviousMode };
      protection = { ...protection, enabled: false, phase: 'disabled', node: null, ip: null, verifiedAt: null, expiresAt: null, rulesLoaded: false, error: null };
      emit('settings-changed', settings); publishProtection();
      return protectionView();
    },
    disableStrictProtection: async () => {
      if (!guard.available) throw new Error('GUARD_RECOVERY_REQUIRED');
      await sleep(200);
      protection = { ...protection, strictEnabled: false };
      guard = { ...guard, armed: false, blocked: false, phase: 'idle', transaction: null };
      emit('guard-changed', guard); publishProtection();
      return protectionView();
    },
    guardServiceStatus: async () => guard,
    installGuardService: async () => {
      await sleep(200); guard = { ...guard, installed: true, available: true, phase: 'idle' };
      emit('guard-changed', guard); publishProtection(); return guard;
    },
    recoverGuardService: async () => {
      guard = { ...guard, armed: false, blocked: false, phase: 'idle', transaction: null };
      await backend.disableProtection();
      emit('guard-changed', guard); publishProtection(); return guard;
    },
    uninstallGuardService: async () => {
      if (guard.armed || protection.strictEnabled) throw new Error('RELEASE_BEFORE_UNINSTALL');
      guard = { ...guard, installed: false, available: false, phase: 'not-installed' };
      emit('guard-changed', guard); publishProtection(); return guard;
    },
    connectProxy: async () => {
      if (isolation.enabled) throw new Error('严格隔离已开启，普通代理不可用。要用普通代理，请先到「安全工具」关闭隔离');
      const revision = connection.revision + 1;
      connection = { ...connection, phase: 'connecting', revision, elapsedSeconds: 0, error: null };
      publishConnection();
      await sleep(800);
      if (connection.revision !== revision) return connectionView();
      if (settings.mode === 'direct') {
        connection = { ...connection, phase: 'error', error: '当前为直连模式，请先切换为规则或全局模式' };
      } else {
        const selected = settings.mode === 'global' ? proxies.GLOBAL : mainGroup(proxies);
        const chain = selected ? resolveChain(proxies, selected.name) : [];
        const node = chain.at(-1) ?? '';
        if (!node || ['DIRECT', 'REJECT'].includes(node)) {
          connection = { ...connection, phase: 'error', error: '当前出口不是可用代理节点', elapsedSeconds: 0 };
          publishConnection();
          return connectionView();
        }
        connection = { ...connection, phase: 'connected', transport: settings.connectionMode, node, group: selected?.name ?? '', latencyMs: 28 };
        connectedAt = Date.now();
        settings = { ...settings, systemProxy: settings.connectionMode === 'system', tunEnabled: settings.connectionMode === 'tun' };
        emit('settings-changed', settings);
        startClock(revision);
      }
      publishConnection();
      return connectionView();
    },
    disconnectProxy: async () => {
      connection = { ...connectionView(), phase: 'disconnecting', revision: connection.revision + 1 };
      publishConnection();
      await sleep(200);
      settings = { ...settings, systemProxy: false, tunEnabled: false };
      connection = { ...connection, phase: 'disconnected', elapsedSeconds: 0, error: null };
      emit('settings-changed', settings);
      publishConnection();
      return connectionView();
    },
    restartCore: async () => {
      await sleep(600);
      return { running: true, starting: false, version: 'v1.19.33' };
    },
    stopCore: async () => {
      await sleep(200);
      connection = { ...connectionView(), phase: 'error', revision: connection.revision + 1, error: '内核已停止，请重新连接' };
      connectedAt = 0;
      settings = { ...settings, systemProxy: false, tunEnabled: false };
      publishConnection();
      emit('settings-changed', settings);
      return { running: false, starting: false };
    },
    coreLog: async () => 'time="2026-10-28T09:12:01+08:00" level=info msg="Start initial configuration in progress"\ntime="2026-10-28T09:12:01+08:00" level=info msg="Initial configuration complete, total time: 38ms"\ntime="2026-10-28T09:12:01+08:00" level=info msg="RESTful API listening at: 127.0.0.1:19097"\ntime="2026-10-28T09:12:01+08:00" level=info msg="Mixed(http+socks) proxy listening at: 127.0.0.1:7899"',
    listProfiles: async () => profiles,
    importProfile: async (url, name) => {
      await sleep(900);
      const p: Profile = { ...P, id: `p${Date.now()}`, name: name || new URL(url).host, kind: 'remote', url, updatedAt: now(), nodeCount: Math.round(rand(12, 60)), groupCount: 8, ruleCount: 1200, userinfo: { upload: 0, download: 5e9, total: 500e9, expire: now() + 86400 * 30 } };
      profiles = [...profiles, p];
      emit('profiles-changed', profiles);
      return p;
    },
    updateProfileOptions: async (id, patch) => {
      profiles = profiles.map((p) => (p.id === id ? { ...p, ...patch } : p));
      emit('profiles-changed', profiles);
      return profiles.find((p) => p.id === id)!;
    },
    reorderProfiles: async (ids) => {
      profiles = [...profiles].sort((a, b) => ids.indexOf(a.id) - ids.indexOf(b.id));
      emit('profiles-changed', profiles);
    },
    getExtend: async (scope, kind) =>
      extendFiles[`${scope}.${kind}`] ??
      (kind === 'script'
        ? '// 扩展脚本：在 main 中修改并返回配置\nfunction main(config, profileName) {\n  return config;\n}\n'
        : '# 扩展配置（YAML）\nprepend-rules: []\nappend-rules: []\n'),
    saveExtend: async (scope, kind, content) => {
      await sleep(300);
      if (kind === 'script' && !/function\s+main/.test(content)) throw new Error('订阅扩展脚本执行失败：脚本中没有定义 main(config, profileName) 函数');
      extendFiles[`${scope}.${kind}`] = content;
      return [{ scope: kind === 'script' ? '扩展脚本' : '扩展配置', level: 'info', message: '已应用并热重载' }];
    },
    notices: async () => [{ scope: '全局扩展配置', level: 'warn', message: '字段 mixed-port 由应用设置接管，扩展中的值已忽略' }],
    runtimeConfig: async () => `mixed-port: ${settings.mixedPort}\nallow-lan: ${settings.allowLan}\nmode: ${settings.mode}\nlog-level: ${settings.logLevel}\nunified-delay: ${settings.unifiedDelay}\ntcp-concurrent: ${settings.tcpConcurrent}\ntun:\n  enable: ${settings.tunEnabled}\n  stack: ${settings.tunStack}\nrules:\n${RULES.map((r) => `- ${r.type},${r.payload},${r.proxy}`).join('\n')}\n`,
    networkInterfaces: async () => [
      { name: 'en0', address: '192.168.1.23', ipv6: false, loopback: false },
      { name: 'en0', address: 'fe80::1c2a:3bff:fe4d:5e6f', ipv6: true, loopback: false },
      { name: 'utun4', address: '198.18.0.1', ipv6: false, loopback: false },
      { name: 'lo0', address: '127.0.0.1', ipv6: false, loopback: true },
    ],
    envCommand: async (shell) =>
      shell === 'powershell'
        ? `$env:HTTP_PROXY="http://127.0.0.1:${settings.mixedPort}"; $env:HTTPS_PROXY="http://127.0.0.1:${settings.mixedPort}"`
        : `export http_proxy=http://127.0.0.1:${settings.mixedPort} https_proxy=http://127.0.0.1:${settings.mixedPort} all_proxy=socks5://127.0.0.1:${settings.mixedPort}`,
    hotkeyActions: async () => [
      ['toggle_window', '显示/隐藏主界面'],
      ['toggle_system_proxy', '开关系统代理'],
      ['toggle_tun', '开关虚拟网卡'],
      ['mode_rule', '切换到规则模式'],
      ['mode_global', '切换到全局模式'],
      ['mode_direct', '切换到直连模式'],
      ['test_latency', '测试当前节点延迟'],
    ],
    openDir: async () => {},
    writeTextFile: async () => {},
    readTextFile: async () => '',
    backupLocal: async () => sleep(400),
    restoreLocal: async () => {
      await sleep(600);
      return 7;
    },
    webdavBackup: async () => {
      await sleep(900);
      if (!settings.webdav.url) throw new Error('请先填写 WebDAV 地址');
      return `auraclash-${now()}-mac.zip`;
    },
    webdavList: async () => (settings.webdav.url ? [`auraclash-${now() - 3600}-mac.zip`, `auraclash-${now() - 86400 * 3}-office-pc.zip`] : []),
    webdavRestore: async () => {
      await sleep(900);
      return 7;
    },
    webdavDelete: async () => sleep(200),
    refreshTray: async () => {},
    setPanelConsent: async (id, level) => {
      const p = profiles.find((x) => x.id === id);
      if (!p?.panel) throw new Error('该订阅不支持上报');
      p.panel = { ...p.panel, consent: level, consentedAt: now(), lastReportAt: level === 'denied' ? 0 : now(), lastError: null };
      profiles = [...profiles];
      emit('profiles-changed', profiles);
      return p;
    },
    reportPanel: async (id) => {
      await sleep(400);
      const p = profiles.find((x) => x.id === id);
      if (!p?.panel) throw new Error('该订阅不支持上报');
      p.panel = { ...p.panel, lastReportAt: now(), lastError: null };
      profiles = [...profiles];
      emit('profiles-changed', profiles);
      return p;
    },
    accountStatus: async () => account,
    accountConfig: async () => ({ version: 1, brand: 'AuraClash', registrationEnabled: true, inviteRequired: params.get('invite') === 'required', mailEnabled: params.get('mail') !== 'off', trafficGuard: true }),
    accountLogin: async (name, password) => {
      await sleep(500);
      if (password === 'ratelimit') throw { code: 'rate_limited', message: '登录尝试过于频繁，请稍后再试。', retryAfter: 600 };
      if (password !== 'password1') throw { code: 'invalid_credentials', message: '账号或密码错误。', retryAfter: null };
      return setMockAccount(name);
    },
    accountRegister: async (name) => {
      await sleep(500);
      return setMockAccount(name);
    },
    accountForgot: async () => {
      await sleep(300);
      return '如果账号存在且绑定了邮箱，我们已发送重置邮件。';
    },
    accountRefresh: async () => account,
    accountDevices: async () => ({
      devices: account.loggedIn && account.me?.device?.installationId ? [{ id: 'mock-installation', deviceId: 'mock-device', status: 'active', createdAt: now() - 86400 * 20, lastSeenAt: now(), name: 'Tang 的 MacBook Pro', os: 'macos', app: '0.2.0', monthBytes: 64 * 1024 ** 3 }] : [],
      links:
        scene === 'limit'
          ? [
              { id: 'l1', name: '设备 1', device: 'iPhone 13 Pro · Shadowrocket', lastSeenAt: now() - 3600, used: true },
              { id: 'l2', name: '设备 2', device: '', lastSeenAt: null, used: false },
            ]
          : [{ id: 'l1', name: '设备 1', device: 'iPhone 13 Pro · Shadowrocket', lastSeenAt: now() - 3600, used: true }],
    }),
    accountActivate: async () => {
      await sleep(400);
      if (account.me?.device) account = { ...account, me: { ...account.me, device: { ...account.me.device, installationId: 'mock-installation', status: 'active' } } };
      emit('account-changed', account);
      return account;
    },
    accountChangePassword: async (current) => {
      await sleep(400);
      if (current !== 'password1') throw { code: 'invalid_password', message: '当前密码不正确。', retryAfter: null };
      return account;
    },
    accountChangeEmail: async (email) => {
      await sleep(400);
      if (account.me) account = { ...account, me: { ...account.me, member: { ...account.me.member, email, emailVerified: false } } };
      emit('account-changed', account);
      return { status: account, message: email ? `邮箱已保存，验证邮件已发到 ${email}` : '已解绑邮箱' };
    },
    accountSendVerifyMail: async () => {
      await sleep(400);
      return '验证邮件已发送，请到邮箱里点开链接。';
    },
    accountRedeem: async (code) => {
      await sleep(500);
      if (!/^NB-/i.test(code)) throw { code: 'invalid_request', message: '卡密无效。', retryAfter: null };
      if (account.me) account = { ...account, traffic: mockTraffic(), me: { ...account.me, subscription: { status: 'active', url: 'https://sub.example.com/s.php?t=mock', expiresAt: now() + 86400 * 30, plan: { id: 'p1', name: '标准版' } }, device: { id: 'mock-device', installationId: 'mock-installation', status: 'active', used: 1, limit: 2, reserved: 0, credentialVersion: 1 } } };
      emit('account-changed', account);
      return { status: account, message: '开通成功。' };
    },
    accountWebUrl: async (target) => `https://sub.example.com/client_login.php?to=${target}&k=mock`,
    accountNetworkGrant: async () => account,
    accountRevokeDevice: async () => { account = { ...account, loggedIn: false, me: null }; emit('account-changed', account); return account; },
    accountLogout: async () => {
      account = { enabled: account.enabled, loggedIn: false, me: null, dismissed: [], offline: false, lastAccount: account.lastAccount };
      emit('account-changed', account);
      return account;
    },
    // 预览更新提醒：地址加 ?mock&update=normal|important|forced
    checkAppUpdate: async () => {
      const level = new URLSearchParams(location.search).get('update');
      if (level !== 'normal' && level !== 'important' && level !== 'forced') return null;
      return {
        version: '0.3.0',
        currentVersion: '0.2.0',
        notes: '· 域名被封时自动切换到备用地址\n· 到期提醒和公告显示优化\n· 修复若干问题',
        date: new Date().toISOString(),
        importance: level,
        minimumVersion: level === 'normal' ? null : '0.3.0',
        enforceAt: level === 'normal' ? null : now() + (level === 'forced' ? -60 : 3 * 86400),
        downloadPage: 'https://sub.example.com/download.php',
      };
    },
    installAppUpdate: async () => {
      throw new Error('浏览器预览不支持在线更新');
    },
    accountDismissNotice: async (id) => {
      account = { ...account, dismissed: [...account.dismissed, id] };
      emit('account-changed', account);
      return account;
    },
    dismissPanelNotice: async (id, noticeId) => {
      const p = profiles.find((x) => x.id === id);
      if (p?.panel) p.panel = { ...p.panel, dismissed: [...p.panel.dismissed, noticeId] };
      profiles = [...profiles];
      emit('profiles-changed', profiles);
    },
    usageQuery: async (q) => mockUsage(q, profiles.map((x) => x.id)),
    usageClear: async () => {
      usageCleared = true;
    },
    setRelayChain: async (name, list) => {
      await sleep(300);
      settings = { ...settings, chains: [...settings.chains.filter((c) => c.name !== name), ...(list.length ? [{ name, proxies: list }] : [])] };
      if (list.length === 0) delete proxies[name];
      else {
        const last = `${name} › ${list[list.length - 1]}`;
        proxies[last] = { ...proxies[list[list.length - 1]], name: last, 'dialer-proxy': list.length > 2 ? `${name} › ${list[list.length - 2]}` : list[0] };
        proxies[name] = { name, type: 'Selector', all: [last], now: last, history: [], udp: true };
      }
      const g = proxies.GLOBAL;
      if (g?.all && !g.all.includes(name) && list.length) g.all = [...g.all, name];
      emit('settings-changed', settings);
    },
    createLocalProfile: async (name, content) => {
      const p: Profile = { ...P, id: `l${Date.now()}`, name: name || '本地配置', kind: 'local', url: '', updatedAt: now(), nodeCount: (content.match(/name:/g) ?? []).length, groupCount: 1, ruleCount: 1 };
      profiles = [...profiles, p];
      emit('profiles-changed', profiles);
      return p;
    },
    updateProfile: async (id) => {
      await sleep(1100);
      profiles = profiles.map((p) => (p.id === id ? { ...p, updatedAt: now(), lastError: null } : p));
      emit('profiles-changed', profiles);
      return profiles.find((p) => p.id === id)!;
    },
    deleteProfile: async (id) => {
      profiles = profiles.filter((p) => p.id !== id);
      emit('profiles-changed', profiles);
    },
    activateProfile: async (id) => backend.patchSettings({ activeProfile: id }),
    readProfile: async () =>
      `# 由 AuraClash 生成\nmode: rule\nunified-delay: true\nproxies:\n${NODES.slice(0, 3).map((n) => `  - {name: '${n.name}', type: ${n.type.toLowerCase()}, server: hk.example.com, port: 443}`).join('\n')}\nproxy-groups:\n  - name: 🚀 节点选择\n    type: select\n    proxies: [♻️ 自动选择, DIRECT]\nrules:\n  - GEOSITE,category-ai-!cn,🤖 AI 服务\n  - GEOSITE,cn,DIRECT\n  - MATCH,🚀 节点选择\n`,
    saveProfile: async (id, _content, name) => {
      await sleep(200);
      profiles = profiles.map((p) => (p.id === id ? { ...p, name: name || p.name, updatedAt: now() } : p));
      emit('profiles-changed', profiles);
      return profiles.find((p) => p.id === id)!;
    },
    aurasubGet: async () => aurasub,
    aurasubSave: async (cfg) => {
      aurasub = cfg;
    },
    aurasubPreview: async (cfg) => {
      await sleep(1400);
      aurasub = cfg;
      return previewReport(cfg);
    },
    aurasubApply: async (cfg) => {
      await sleep(1600);
      aurasub = cfg;
      const report = previewReport(cfg);
      const p = profiles.find((x) => x.id === 'aurasub')!;
      p.updatedAt = now();
      emit('profiles-changed', profiles);
      return [p, report];
    },
    listMixins: async () => [
      { id: 'sniffer', name: '域名嗅探', description: '从 TLS/HTTP/QUIC 握手中还原真实域名，让纯 IP 连接也能按域名分流，并在连接列表中显示 SNI', category: '分流' },
      { id: 'dns-guard', name: 'DNS 防泄漏', description: '国内域名走国内 DoH，海外域名经代理解析，配合 Fake-IP 阻止 DNS 请求暴露给本地运营商', category: '隐私' },
      { id: 'block-quic', name: 'QUIC 降级', description: '拒绝 UDP 443，强制浏览器回落到 TCP，规避运营商对 QUIC 的限速与 QoS', category: '性能' },
      { id: 'block-stun', name: 'WebRTC 防泄漏', description: '拦截 STUN 端口（3478/19302），防止网页通过 WebRTC 获取真实 IP', category: '隐私' },
      { id: 'ad-block', name: '广告拦截', description: '使用 GEOSITE category-ads-all 拦截常见广告与追踪域名', category: '隐私' },
      { id: 'lan-direct', name: '局域网直连', description: '私有网段与 .local 域名始终直连，保证投屏、NAS、打印机可用', category: '分流' },
      { id: 'geo-mirror', name: 'GEO 数据镜像', description: 'GeoIP/GeoSite 数据改从 jsDelivr 镜像下载，提升国内首次启动成功率', category: '性能' },
    ],
    ruleSources: async () => RULE_SOURCES,
    addUserRule: async (rule) => {
      settings = { ...settings, userRules: [rule, ...settings.userRules.filter((r) => r !== rule)] };
      emit('settings-changed', settings);
      return settings;
    },
    setUserRules: async (rules) => {
      settings = { ...settings, userRules: rules };
      emit('settings-changed', settings);
      return settings;
    },
    grantTunPermission: async () => {
      await sleep(500);
      return true;
    },
    restartAsAdmin: async () => {
      throw new Error('浏览器预览不能请求管理员权限');
    },
    openDataDir: async () => {},
    onEvent: (name, cb) => {
      const set = listeners.get(name) ?? new Set();
      set.add(cb as (p: unknown) => void);
      listeners.set(name, set);
      return () => set.delete(cb as (p: unknown) => void);
    },

    getProxies: async () => {
      await sleep(80);
      return structuredClone(proxies);
    },
    profileProxies: async () => structuredClone(proxies),
    profileDelay: async (name) => {
      await sleep(rand(40, 180));
      const n = NODES.find((x) => x.name === name);
      return n ? Math.round(n.base * rand(0.85, 1.25)) : 0;
    },
    selectProxy: async (group, name) => {
      if (proxies[group]) proxies[group].now = name;
    },
    testDelay: async (name) => {
      await sleep(rand(150, 900));
      const n = NODES.find((x) => x.name === name);
      const d = Math.random() < 0.05 ? 0 : Math.round((n?.base ?? 80) * rand(0.85, 1.25));
      proxies[name]?.history.push({ time: new Date().toISOString(), delay: d });
      return d;
    },
    testGroup: async (group) => {
      const out: Record<string, number> = {};
      await Promise.all((proxies[group]?.all ?? []).filter((n) => NODES.some((x) => x.name === n)).map(async (n) => {
        const d = await backend.testDelay(n, '');
        if (d) out[n] = d;
      }));
      return out;
    },
    getRules: async () => RULES,
    proxyProviders: async () => [
      { name: '主力', type: 'Proxy', vehicleType: 'HTTP', updatedAt: new Date(Date.now() - 3600e3).toISOString(), proxies: NODES.filter((n) => n.provider === '主力').map((n) => proxies[n.name]), subscriptionInfo: { Upload: 12e9, Download: 146e9, Total: 1000e9, Expire: now() + 86400 * 12 }, testUrl: 'https://www.gstatic.com/generate_204' },
      { name: '备用', type: 'Proxy', vehicleType: 'HTTP', updatedAt: new Date(Date.now() - 86400e3).toISOString(), proxies: NODES.filter((n) => n.provider === '备用').map((n) => proxies[n.name]) },
    ],
    ruleProviders: async () => [
      { name: 'reject', type: 'Rule', vehicleType: 'HTTP', behavior: 'Domain', ruleCount: 112032, updatedAt: new Date(Date.now() - 7200e3).toISOString() },
      { name: 'telegramcidr', type: 'Rule', vehicleType: 'HTTP', behavior: 'IPCIDR', ruleCount: 18, updatedAt: new Date(Date.now() - 7200e3).toISOString() },
      { name: 'applications', type: 'Rule', vehicleType: 'File', behavior: 'Classical', ruleCount: 64, updatedAt: new Date(Date.now() - 86400e3 * 4).toISOString() },
    ],
    updateProvider: async () => sleep(800),
    healthcheckProvider: async () => sleep(1200),
    closeConnection: async (id) => {
      conns = conns.filter((c) => c.id !== id);
    },
    closeAllConnections: async () => {
      conns = [];
    },
    flushFakeIP: async () => { await sleep(200); },
    updateGeo: async () => { await sleep(1200); },
    subscribeTraffic: (cb) => {
      // 预填充最近 90 秒，让预览中的流量图一开始就有数据
      for (let i = 0; i < 90; i++) {
        tick();
        cb({ ...lastTraffic });
      }
      return sub(() => cb({ ...lastTraffic }), 1000);
    },
    subscribeConnections: (cb) => sub(() => cb({ downloadTotal: totals.down, uploadTotal: totals.up, connections: structuredClone(conns), memory: 38e6 }), 1000),
    subscribeLogs: (level, cb) => {
      const order = ['debug', 'info', 'warning', 'error'];
      return sub(() => {
        const [type, msg] = pick(LOGS);
        if (order.indexOf(type) >= order.indexOf(level)) cb({ type, payload: msg(), time: Date.now() });
      }, 700);
    },
    subscribeMemory: (cb) => sub(() => cb(Math.round(rand(36, 44) * 1024 * 1024)), 2000),

    simulate: async (target, opts = {}) => {
      await sleep(140);
      let host = target.trim();
      let port = 443;
      try {
        if (host.includes('://')) {
          const u = new URL(host);
          host = u.hostname;
          port = Number(u.port) || (u.protocol === 'http:' ? 80 : 443);
        } else host = host.split(/[/?#]/)[0];
      } catch {
        // 保持原样
      }
      const isIP = /^[\d.]+$/.test(host) || host.includes(':');
      const idx = ruleMatch(host, opts.process ?? '');
      const rule = RULES[idx];
      // 模拟接口与 AuraCore 一致：从策略组到节点
      const chain = chainFor(rule, proxies).reverse();
      const last = proxies[chain[chain.length - 1]];
      const dialer = last?.['dialer-proxy'] ? chainFor({ ...rule, proxy: last['dialer-proxy'] }, proxies).reverse() : null;
      const steps = [
        { kind: 'input', title: '解析目标', detail: `${host} · 端口 ${port} · ${(opts.network ?? 'tcp').toUpperCase()}` },
        ...(isIP ? [] : [{ kind: 'dns', title: 'DNS 模式', detail: 'Fake-IP：应用拿到 198.18.0.0/16 段的映射地址，真实解析延迟到出口节点完成' }]),
        { kind: 'rule', title: '命中规则', detail: `第 ${idx + 1} 条：${rule.type},${rule.payload},${rule.proxy}（共检查 ${idx + 1} 条）` },
        { kind: 'outbound', title: '最终出口', detail: chain.join(' → ') + (dialer ? `（前置：${dialer.join(' → ')}）` : '') },
      ];
      const res: SimulateResult = { host: isIP ? '' : host, ip: isIP ? host : '', port, network: opts.network ?? 'tcp', mode: settings.mode, rule: { index: idx, type: rule.type, payload: rule.payload, proxy: rule.proxy }, chain, dialer, checked: idx + 1, steps, durationMs: rand(0.05, 0.4) };
      return res;
    },
    probe: async (names) => {
      await sleep(rand(1200, 2400));
      return Object.fromEntries(names.map((n) => [n, probeFor(n)]));
    },
    ipInfo: async (proxy, ip) => {
      await sleep(900);
      const home = !ip && (proxy.includes('家宽') || proxy.includes('AI'));
      return home
        ? {
            ip: ip || '203.0.113.10', country: 'United States', countryCode: 'US', city: 'Dallas', latitude: 32.78, longitude: -96.8,
            asn: 'AS7018', org: 'AT&T Services, Inc.', company: 'AT&T Services', network: '203.0.113.0/24', rir: 'ARIN',
            type: 'isp', isDatacenter: false, isProxy: false, isVpn: false, abuseScore: 0.0008, latencyMs: 612,
            quality: {
              score: 100, level: 'good', label: '纯净', typeLabel: '住宅/运营商', factors: [],
              scenes: [
                { name: 'AI 工具', fit: 'good', detail: '住宅出口，且地区常见于 Claude、ChatGPT 等服务' },
                { name: 'TikTok 直播', fit: 'good', detail: '住宅网络，地区也适合作为直播参考' },
                { name: 'Facebook 运营', fit: 'good', detail: '未见明显代理或机房标记' },
                { name: '流媒体', fit: 'good', detail: '评分足够，实际解锁以体检页实测为准' },
              ],
            },
          }
        : {
            ip: ip || '103.152.220.18', country: 'Hong Kong', countryCode: 'HK', city: 'Hong Kong', latitude: 22.32, longitude: 114.17,
            asn: 'AS9312', org: 'xTom Hong Kong Limited', company: 'xTom Hong Kong Limited', network: '103.152.220.0/24', rir: 'APNIC',
            type: 'hosting', isDatacenter: true, isProxy: false, isVpn: true, abuseScore: 0.0123, latencyMs: 188,
            quality: {
              score: 45, level: 'bad', label: '风险', typeLabel: '机房',
              factors: [
                { label: '存在滥用记录', delta: -15, detail: '滥用评分高于常见住宅网络' },
                { label: '机房 IP', delta: -25, detail: '数据中心地址更容易被识别为非住宅网络' },
                { label: 'VPN 出口', delta: -15, detail: '地址被标记为 VPN' },
              ],
              scenes: [
                { name: 'AI 工具', fit: 'warn', detail: '可能可用，机房、VPN 或地区仍可能要求额外验证' },
                { name: 'TikTok 直播', fit: 'bad', detail: '机房或高风险出口容易被直播风控' },
                { name: 'Facebook 运营', fit: 'bad', detail: '代理、Tor 或高滥用记录不适合运营账号' },
                { name: '流媒体', fit: 'warn', detail: '可能可用，解锁结果以实测为准' },
              ],
            },
          };
    },
    siteTest: async (urls) => {
      await sleep(rand(500, 1300));
      return urls.map((url) => {
        const cn = /bilibili|baidu|qq\.com/.test(url);
        const fail = Math.random() < 0.06;
        return { url, delayMs: fail ? 0 : Math.round(cn ? rand(20, 60) : rand(120, 420)), status: fail ? 0 : 200, outlet: cn ? '🎯 全球直连' : /claude|chatgpt/.test(url) ? '🤖 AI 服务' : '🚀 节点选择', error: fail ? '超时' : undefined };
      });
    },
    nat: async (proxy) => {
      await sleep(1400);
      return proxy.includes('家宽')
        ? { type: 'dependent', label: '对称型 NAT（NAT4）', mapped: ['203.0.113.10:41022', '203.0.113.10:41876'], udp: true, latencyMs: 1320 }
        : { type: 'endpoint-independent', label: '锥型 NAT（NAT1~3，适合联机与语音）', mapped: ['103.152.220.18:52011', '103.152.220.18:52011', '103.152.220.18:52011'], udp: true, latencyMs: 820 };
    },
  };
  return backend;
}
