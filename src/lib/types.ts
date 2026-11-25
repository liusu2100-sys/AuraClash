// mihomo 控制器 API 与 AuraClash 后端的数据类型

export type ProxyMode = 'rule' | 'global' | 'direct';

export interface GuardStatus {
  installed: boolean; available: boolean; armed: boolean; blocked: boolean;
  phase: string; transaction: string | null; error: string | null; canInstall: boolean;
}

export interface ProtectionStatus {
  enabled: boolean;
  phase: 'disabled' | 'configured' | 'active' | 'blocked' | 'recovery-needed';
  node: string | null;
  ip: string | null;
  verifiedAt: number | null;
  expiresAt: number | null;
  rulesLoaded: boolean;
  proxyConnected: boolean;
  strictAvailable: boolean;
  strictEnabled: boolean;
  systemGuardVerified: boolean;
  strictReason: string;
  error: string | null;
}

/** 严格隔离：由系统服务强制全机公网只走所选节点 */
export interface IsolationStatus {
  available: boolean;
  reason: string | null;
  enabled: boolean;
  /** 上次知道是开着的，现在联系不上服务 */
  unknown: boolean;
  otherOwner: boolean;
  /** 服务在，但当前用户还没有得到管理员授权 */
  needsAuthorization: boolean;
  /** 服务还没装，可以请管理员安装 */
  installable: boolean;
  phase: 'idle' | 'arming' | 'blocked' | 'activating' | 'active' | 'disabling' | 'removing';
  guard: 'off' | 'confirmed' | 'unconfirmed';
  capture: 'off' | 'ready' | 'broken';
  proxy: 'unknown' | 'ok' | 'failed';
  uptimeSeconds: number;
  nodes: string[];
  lanPorts: number[];
  notAfter: number | null;
  suspended: 'traffic' | 'expired' | 'outdated' | null;
  suspendReason: string | null;
  running: { op: string; label: string; elapsedSeconds: number } | null;
  last: { op: string; ok: boolean; ms: number; steps: { label: string; ms: number }[] } | null;
  error: string | null;
  usageUp: number;
  usageDown: number;
  /** 这些能力在这台电脑的系统上验收过没有 */
  coverage: { runtime: boolean; boot: boolean; networkChange: boolean; sleep: boolean };
  maxNodes: number;
  defaultLanPorts: number[];
}
export interface IsolationCandidate {
  name: string;
  ok: boolean;
  reason: string | null;
}

export interface DelayHistory {
  time: string;
  delay: number;
}

/** /proxies 返回的单个代理或策略组 */
export interface ProxyItem {
  name: string;
  type: string;
  udp?: boolean;
  xudp?: boolean;
  tfo?: boolean;
  history: DelayHistory[];
  alive?: boolean;
  now?: string;
  all?: string[];
  hidden?: boolean;
  icon?: string;
  'dialer-proxy'?: string;
  'provider-name'?: string;
  testUrl?: string;
}

export interface ConnectionMeta {
  network: string;
  type: string;
  sourceIP: string;
  destinationIP: string;
  sourcePort: string;
  destinationPort: string;
  host: string;
  sniffHost?: string;
  process?: string;
  processPath?: string;
  uid?: number;
  dnsMode?: string;
  remoteDestination?: string;
}

export interface Connection {
  id: string;
  metadata: ConnectionMeta;
  upload: number;
  download: number;
  start: string;
  chains: string[];
  rule: string;
  rulePayload: string;
}

/** 前端计算得到的带速率连接 */
export interface LiveConnection extends Connection {
  downloadSpeed: number;
  uploadSpeed: number;
}

export interface ConnectionsSnapshot {
  downloadTotal: number;
  uploadTotal: number;
  connections: Connection[] | null;
  memory?: number;
}

export interface Traffic {
  up: number;
  down: number;
}

export interface LogEntry {
  type: 'debug' | 'info' | 'warning' | 'error' | 'silent';
  payload: string;
  time: number;
}

export interface RuleItem {
  index: number;
  type: string;
  payload: string;
  proxy: string;
  size: number;
  extra?: { disabled: boolean; hitCount: number; hitAt: string; missCount: number };
}

// ===== AuraClash 后端 =====

export interface CoreStatus {
  running: boolean;
  starting: boolean;
  error?: string | null;
  version?: string | null;
}

export interface ProxyConnection {
  phase: 'disconnected' | 'connecting' | 'connected' | 'disconnecting' | 'error';
  revision: number;
  node: string;
  group: string;
  transport: 'system' | 'tun';
  elapsedSeconds: number;
  latencyMs: number;
  error?: string | null;
}

export interface RuntimeInfo {
  controller: string;
  aura: string;
  secret: string;
  status: CoreStatus;
  platform: string;
  dataDir: string;
  coreBinary: string;
  tunPermission: boolean;
  systemProxyActive: boolean;
  appVersion: string;
}

export interface Settings {
  mixedPort: number;
  allowLan: boolean;
  ipv6: boolean;
  mode: ProxyMode;
  logLevel: string;
  processLookup: boolean;
  controllerPort: number;
  auraPort: number;
  secret: string;
  tunEnabled: boolean;
  tunStack: string;
  systemProxy: boolean;
  connectionMode: 'system' | 'tun';
  proxyBypass: string;
  activeProfile: string | null;
  mixins: string[];
  userRules: string[];
  profileUpdateMinutes: number;
  theme: 'system' | 'dark' | 'light';
  language: 'zh-CN' | 'en';
  autoLaunch: boolean;
  silentStart: boolean;
  closeToTray: boolean;
  testUrl: string;
  socksPort: number;
  httpPort: number;
  redirPort: number;
  tproxyPort: number;
  unifiedDelay: boolean;
  tcpConcurrent: boolean;
  tun: TunOptions;
  dns: DnsOverride;
  sysproxyGuard: boolean;
  pacEnabled: boolean;
  pacScript: string;
  hotkeys: Record<string, string>;
  lightweight: boolean;
  hideDock: boolean;
  autoCloseConnections: boolean;
  testTimeoutMs: number;
  subUserAgent: string;
  accent: string;
  customCss: string;
  traySpeed: boolean;
  trayIcon: string;
  trayProxyGroups: boolean;
  webdav: { url: string; username: string; password: string };
  webUis: string[];
  siteTests: { name: string; url: string }[];
  autoCheckUpdate: boolean;
  chains: { name: string; proxies: string[] }[];
}

export interface TunOptions {
  device: string;
  autoRoute: boolean;
  strictRoute: boolean;
  autoDetectInterface: boolean;
  mtu: number;
  dnsHijack: string[];
  routeExcludeAddress: string[];
}

export interface DnsOverride {
  enabled: boolean;
  enhancedMode: string;
  fakeIpRange: string;
  fakeIpRange6: string;
  fakeIpFilter: string[];
  defaultNameserver: string[];
  nameserver: string[];
  fallback: string[];
  proxyServerNameserver: string[];
  directNameserver: string[];
  nameserverPolicy: Record<string, string[]>;
  respectRules: boolean;
  useHosts: boolean;
  useSystemHosts: boolean;
}

export interface Notice {
  scope: string;
  level: 'info' | 'warn' | 'error';
  message: string;
}

export interface NetInterface {
  name: string;
  address: string;
  ipv6: boolean;
  loopback: boolean;
}

export interface SiteTestResult {
  url: string;
  delayMs: number;
  status: number;
  outlet: string;
  error?: string;
}

/** /providers/proxies 与 /providers/rules 中的单项 */
export interface ProviderInfo {
  name: string;
  type: string;
  vehicleType: string;
  updatedAt?: string;
  behavior?: string;
  ruleCount?: number;
  proxies?: ProxyItem[];
  subscriptionInfo?: { Upload: number; Download: number; Total: number; Expire: number };
  testUrl?: string;
}

export interface UserInfo {
  upload: number;
  download: number;
  total: number;
  expire: number;
}

export interface Profile {
  id: string;
  name: string;
  kind: 'remote' | 'local' | 'aura';
  url: string;
  updatedAt: number;
  userinfo?: UserInfo | null;
  nodeCount: number;
  groupCount: number;
  ruleCount: number;
  lastError?: string | null;
  updateMinutes: number;
  updateVia: '' | 'auto' | 'direct' | 'proxy';
  allowInsecure: boolean;
  userAgent: string;
  homeUrl: string;
  /** 支持面板协议的订阅（服务商可接收用量上报） */
  panel?: PanelLink | null;
  /** 账号自动导入的订阅：不能手动删除，退出登录时移除 */
  managed?: boolean;
}

/** 面板上报授权：'' 未选择 / denied 拒绝 / total 仅流量合计（只有账号订阅能选）/ basic 基础 / full 含主域名 */
export type PanelConsent = '' | 'denied' | 'total' | 'basic' | 'full';

export interface PanelNotice {
  id: string;
  title: string;
  body: string;
  level: 'info' | 'warn' | 'error' | string;
  url: string;
  createdAt: number;
  /** 后台要求弹窗提醒（只弹一次） */
  popup?: boolean;
}

export interface PanelLink {
  reportUrl: string;
  host: string;
  interval: number;
  consent: PanelConsent;
  consentedAt: number;
  cursor: number;
  lastReportAt: number;
  nextAt: number;
  lastError?: string | null;
  paused: boolean;
  notices: PanelNotice[];
  dismissed: string[];
}

export interface AccountMember {
  id: string;
  username: string;
  email: string;
  emailVerified: boolean;
}

export interface AccountSubscription {
  revision?: string;
  status: 'none' | 'active' | 'expiring' | 'expired' | 'disabled' | string;
  url?: string | null;
  expiresAt?: number | null;
  plan?: { id: string; name: string } | null;
}

export interface AccountMe {
  operatorId?: string;
  device?: { id: string; installationId?: string | null; status: string; used: number; limit: number; reserved: number; credentialVersion: number };
  member: AccountMember;
  subscription: AccountSubscription;
  entitlements: { ads: boolean; proxyAllowed?: boolean };
  /** notices：网页公告页，旧后台没有 */
  links: { member: string; shop: string; notices?: string };
  notices: PanelNotice[];
  /** 后台支持的功能，旧后台为空 */
  features?: string[];
}

export type TrafficState = 'off' | 'ok' | 'near' | 'over';

export interface TrafficPeriod {
  used: number;
  /** 0 表示不限 */
  limit: number;
  resetAt: number;
  state: TrafficState;
}

/** 账号的流量用量和限额：所有设备合计，已加上本机还没上报的部分 */
export interface AccountTraffic {
  /** 后台开了流量保护，账号订阅至少上报流量合计 */
  enabled: boolean;
  /** notice 只提醒 / pause 暂停到下一个周期 */
  action: 'notice' | 'pause' | string;
  state: TrafficState;
  paused: boolean;
  resumeAt?: number | null;
  /** 管理员临时放行到什么时候 */
  passUntil?: number | null;
  day: TrafficPeriod;
  month: TrafficPeriod;
}

export interface AccountResult {
  status: AccountStatus;
  message: string;
}

/** 网页里需要登录的页面 */
export type WebTarget = 'member' | 'shop' | 'ticket';

export interface AccountDevice {
  id: string;
  deviceId: string;
  status: string;
  createdAt: number;
  lastSeenAt: number;
  /** 以下旧后台没有 */
  name?: string;
  os?: string;
  app?: string;
  /** 本月上报的流量 */
  monthBytes?: number;
}

/** 发给其他客户端用的设备链接，名额满时可以选一条让给本机 */
export interface AccountLink {
  id: string;
  name: string;
  device: string;
  lastSeenAt?: number | null;
  used: boolean;
}

export interface AccountDevices {
  devices: AccountDevice[];
  links?: AccountLink[];
}

/** 账号状态。不含令牌，令牌只在 Rust 侧。 */
export interface AccountStatus {
  /** 这个版本是否需要登录 */
  enabled: boolean;
  loggedIn: boolean;
  me?: AccountMe | null;
  dismissed: string[];
  offline: boolean;
  lastError?: string | null;
  syncError?: string | null;
  /** 托管订阅现在不能用的原因（到期、停用、离线太久、系统时间被往回调）；为空表示可以用 */
  accessBlock?: string | null;
  /** 凭有效期凭证，托管订阅最晚能用到什么时候（Unix 秒） */
  usableUntil?: number | null;
  /** 现在连的账号服务地址；域名被封时会自动换成备用地址 */
  endpoint?: string | null;
  traffic?: AccountTraffic | null;
  /** 上次登录的用户名 */
  lastAccount?: string | null;
}

export interface AccountConfig {
  version: number;
  brand: string;
  registrationEnabled: boolean;
  inviteRequired: boolean;
  /** 旧后台没有：按能发邮件处理 */
  mailEnabled?: boolean | null;
  trafficGuard?: boolean;
}

export interface UsageValue {
  up: number;
  down: number;
  conns: number;
}

export type UsageDimension = 'hour' | 'day' | 'node' | 'group' | 'rule' | 'category' | 'process' | 'domain' | 'tag' | 'kind';

export interface UsageQuery {
  from: number;
  to: number;
  tag?: string;
  kind?: 'proxy' | 'direct' | 'reject' | 'unknown' | '';
  by?: UsageDimension;
  tz?: number;
  limit?: number;
}

export interface UsageResult {
  total: UsageValue;
  byKind: Record<string, UsageValue>;
  groups: (UsageValue & { key: string })[];
}

export interface SubSource {
  id: string;
  name: string;
  kind: 'remote' | 'manual';
  url: string;
  content: string;
  enabled: boolean;
  prefix: string;
  landing: boolean;
  userinfo?: UserInfo | null;
  updatedAt: number;
}

export interface PipelineOptions {
  exclude: string;
  rename: boolean;
  dedupe: boolean;
  relayGroup: string;
  regionGroups: boolean;
}

export interface AuraSubConfig {
  sources: SubSource[];
  options: PipelineOptions;
}

export interface SourceReport {
  id: string;
  name: string;
  fetched: number;
  filtered: number;
  duplicated: number;
  kept: number;
  error?: string | null;
  filteredNames: string[];
}

export interface NodeSummary {
  name: string;
  original: string;
  type: string;
  server: string;
  port: number;
  region?: string | null;
  source: string;
  landing: boolean;
  multiplier?: number | null;
}

export interface PipelineReport {
  sources: SourceReport[];
  total: number;
  filtered: number;
  duplicated: number;
  landing: number;
  regions: Record<string, number>;
  nodes: NodeSummary[];
}

export interface MixinInfo {
  id: string;
  name: string;
  description: string;
  category: string;
}

export interface RuleSource {
  origin: 'protection' | 'user' | 'mixin' | 'profile' | 'extend' | 'script';
  label: string;
  line?: number | null;
  userIndex?: number | null;
}

// ===== AuraCore 扩展 API =====

export interface SimulateStep {
  kind: string;
  title: string;
  detail: string;
}

export interface SimulateResult {
  host: string;
  ip: string;
  port: number;
  network: string;
  mode: string;
  rule: { index: number; type: string; payload: string; proxy: string } | null;
  chain: string[];
  dialer: string[] | null;
  checked: number;
  steps: SimulateStep[];
  durationMs: number;
}

export type ProbeStatus = 'ok' | 'partial' | 'blocked' | 'error';

export interface ProbeResult {
  service: string;
  status: ProbeStatus;
  region?: string;
  detail?: string;
  latencyMs: number;
}

export interface IPQualityFactor {
  label: string;
  delta: number;
  detail: string;
}

export interface IPQualityScene {
  name: string;
  fit: 'good' | 'warn' | 'bad';
  detail: string;
}

/** 本机根据公开字段估算的纯净度，不是平台官方风控结论 */
export interface IPQuality {
  score: number;
  risk?: number;
  riskLabel?: string;
  level: 'good' | 'warn' | 'bad';
  label: string;
  typeLabel: string;
  factors: IPQualityFactor[];
  scenes: IPQualityScene[];
}

export interface IPInfo {
  ip: string;
  country: string;
  countryCode: string;
  city: string;
  latitude?: number;
  longitude?: number;
  asn: string;
  org: string;
  company?: string;
  network?: string;
  rir?: string;
  timezone?: string;
  asnDomain?: string;
  companyDomain?: string;
  registeredCountry?: string;
  type: string;
  isDatacenter: boolean;
  isProxy: boolean;
  isVpn: boolean;
  isTor?: boolean;
  isAbuser?: boolean;
  /** 数据源是否返回了滥用评分。没有这个字段时不能把风险当成 0 */
  abuseKnown?: boolean;
  isMobile?: boolean;
  isResidential?: boolean;
  isNative?: boolean;
  abuseScore: number;
  latencyMs: number;
  quality?: IPQuality;
}

export interface NATResult {
  type: 'endpoint-independent' | 'dependent' | 'blocked' | 'unsupported' | 'unknown';
  label: string;
  mapped: string[] | null;
  udp: boolean;
  latencyMs: number;
  detail?: string;
}

/** 客户端更新（运营版走账号服务的更新接口） */
export interface AppUpdate {
  version: string;
  currentVersion: string;
  notes: string;
  date?: string | null;
  /** normal 可跳过；important 每次启动提醒；forced 低于最低版本且过了强制时间，必须更新 */
  importance: 'normal' | 'important' | 'forced';
  minimumVersion?: string | null;
  /** 强制更新的时间（Unix 秒） */
  enforceAt?: number | null;
  /** 在线更新失败时手动下载的网页 */
  downloadPage?: string | null;
}
