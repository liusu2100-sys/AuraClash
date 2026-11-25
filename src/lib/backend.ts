// 数据源抽象：Tauri 真实后端与浏览器模拟后端实现同一接口

import type {
  AppUpdate,
  ProtectionStatus,
  GuardStatus,
  IsolationCandidate,
  IsolationStatus,
  AccountConfig,
  AccountDevices,
  AccountResult,
  AccountStatus,
  AuraSubConfig,
  ConnectionsSnapshot,
  CoreStatus,
  ProxyConnection,
  IPInfo,
  NetInterface,
  Notice,
  ProviderInfo,
  SiteTestResult,
  LogEntry,
  MixinInfo,
  NATResult,
  PipelineReport,
  ProbeResult,
  PanelConsent,
  Profile,
  UsageQuery,
  UsageResult,
  ProxyItem,
  RuleItem,
  RuleSource,
  RuntimeInfo,
  Settings,
  SimulateResult,
  Traffic,
  WebTarget,
} from './types';

export type Unsubscribe = () => void;

export interface Backend {
  readonly kind: 'tauri' | 'mock';

  // —— 应用后端（Rust）——
  runtimeInfo(): Promise<RuntimeInfo>;
  getSettings(): Promise<Settings>;
  patchSettings(patch: Partial<Settings>): Promise<Settings>;
  coreStatus(): Promise<CoreStatus>;
  connectionStatus(): Promise<ProxyConnection>;
  protectionStatus(): Promise<ProtectionStatus>;
  protectionCandidates(): Promise<string[]>;
  enableProtection(node: string, strict: boolean, resetConnections?: boolean): Promise<ProtectionStatus>;
  disableStrictProtection(): Promise<ProtectionStatus>;
  guardServiceStatus(): Promise<GuardStatus>;
  installGuardService(): Promise<GuardStatus>;
  recoverGuardService(): Promise<GuardStatus>;
  uninstallGuardService(): Promise<GuardStatus>;
  disableProtection(): Promise<ProtectionStatus>;
  isolationStatus(): Promise<IsolationStatus>;
  isolationCandidates(): Promise<IsolationCandidate[]>;
  isolationEnable(nodes: string[], lanPorts: number[], consent: boolean): Promise<IsolationStatus>;
  isolationDisable(): Promise<IsolationStatus>;
  /** 请管理员授权当前用户，会弹出系统的授权窗口 */
  isolationAuthorize(): Promise<IsolationStatus>;
  isolationRetry(): Promise<IsolationStatus>;
  isolationSetNodes(nodes: string[]): Promise<IsolationStatus>;
  isolationSetLan(ports: number[]): Promise<IsolationStatus>;
  /** 离线恢复：不管状态如何都移除隔离的规则，需要管理员身份 */
  isolationRecover(): Promise<IsolationStatus>;
  connectProxy(): Promise<ProxyConnection>;
  disconnectProxy(): Promise<ProxyConnection>;
  restartCore(): Promise<CoreStatus>;
  stopCore(): Promise<CoreStatus>;
  coreLog(): Promise<string>;
  listProfiles(): Promise<Profile[]>;
  importProfile(url: string, name?: string, allowInsecure?: boolean): Promise<Profile>;
  updateProfileOptions(id: string, patch: Partial<Profile>): Promise<Profile>;
  reorderProfiles(ids: string[]): Promise<void>;
  getExtend(scope: string, kind: 'merge' | 'script'): Promise<string>;
  saveExtend(scope: string, kind: 'merge' | 'script', content: string): Promise<Notice[]>;
  notices(): Promise<Notice[]>;
  runtimeConfig(): Promise<string>;
  networkInterfaces(): Promise<NetInterface[]>;
  envCommand(shell: string): Promise<string>;
  hotkeyActions(): Promise<[string, string][]>;
  openDir(which: 'root' | 'core' | 'logs' | 'profiles'): Promise<void>;
  writeTextFile(path: string, content: string): Promise<void>;
  readTextFile(path: string): Promise<string>;
  backupLocal(path: string): Promise<void>;
  restoreLocal(path: string): Promise<number>;
  webdavBackup(): Promise<string>;
  webdavList(): Promise<string[]>;
  webdavRestore(name: string): Promise<number>;
  webdavDelete(name: string): Promise<void>;
  refreshTray(): Promise<void>;
  setRelayChain(name: string, proxies: string[]): Promise<void>;
  createLocalProfile(name: string, content: string): Promise<Profile>;
  updateProfile(id: string): Promise<Profile>;
  deleteProfile(id: string): Promise<void>;
  activateProfile(id: string): Promise<Settings>;
  readProfile(id: string): Promise<string>;
  saveProfile(id: string, content: string, name?: string): Promise<Profile>;
  aurasubGet(): Promise<AuraSubConfig>;
  aurasubSave(config: AuraSubConfig): Promise<void>;
  aurasubPreview(config: AuraSubConfig): Promise<PipelineReport>;
  aurasubApply(config: AuraSubConfig): Promise<[Profile, PipelineReport]>;
  listMixins(): Promise<MixinInfo[]>;
  ruleSources(): Promise<RuleSource[]>;
  addUserRule(rule: string): Promise<Settings>;
  setUserRules(rules: string[]): Promise<Settings>;
  grantTunPermission(): Promise<boolean>;
  /** Windows：请求管理员权限并重启。其他系统会拒绝。 */
  restartAsAdmin(): Promise<void>;
  openDataDir(): Promise<void>;
  accountStatus(): Promise<AccountStatus>;
  accountConfig(): Promise<AccountConfig>;
  accountLogin(account: string, password: string): Promise<AccountStatus>;
  accountRegister(username: string, password: string, email: string, inviteCode: string): Promise<AccountStatus>;
  accountForgot(account: string): Promise<string>;
  accountRefresh(): Promise<AccountStatus>;
  accountDevices(): Promise<AccountDevices>;
  /** replaceLink：名额满时让出名额的设备链接 */
  accountActivate(replaceLink?: string): Promise<AccountStatus>;
  accountChangePassword(currentPassword: string, newPassword: string): Promise<AccountStatus>;
  accountChangeEmail(email: string, currentPassword: string): Promise<AccountResult>;
  accountSendVerifyMail(): Promise<string>;
  accountRedeem(code: string): Promise<AccountResult>;
  /** 用户中心、购买页的地址，后台支持时打开就是登录状态 */
  accountWebUrl(target: WebTarget): Promise<string>;
  accountNetworkGrant(): Promise<AccountStatus>;
  accountRevokeDevice(id: string): Promise<AccountStatus>;
  accountLogout(): Promise<AccountStatus>;
  accountDismissNotice(id: string): Promise<AccountStatus>;
  /** 检查客户端更新；没有更新返回 null */
  checkAppUpdate(): Promise<AppUpdate | null>;
  /** 下载并安装上次检查到的更新，成功后应用会重启 */
  installAppUpdate(): Promise<void>;
  setPanelConsent(id: string, level: Exclude<PanelConsent, ''>): Promise<Profile>;
  reportPanel(id: string): Promise<Profile>;
  dismissPanelNotice(id: string, noticeId: string): Promise<void>;
  onEvent<T>(
    name: 'isolation-changed' | 'guard-changed' | 'protection-changed' | 'connection-changed' | 'account-changed' | 'settings-changed' | 'core-status' | 'core-config-changed' | 'profiles-changed' | 'core-error' | 'proxies-changed' | 'copy-text' | 'deep-link-import' | 'hotkey-test-latency' | 'sysproxy-restored' | 'admin-restart' | 'core-notice' | 'app-update-progress',
    cb: (payload: T) => void,
  ): Unsubscribe;

  // —— mihomo 控制器 ——
  getProxies(): Promise<Record<string, ProxyItem>>;
  /** 内核未启动时，从当前订阅配置读出节点和策略组 */
  profileProxies(): Promise<Record<string, ProxyItem>>;
  /** 内核未启动时，测量到节点服务器的连接耗时。连不上返回 0。 */
  profileDelay(name: string, timeoutMs?: number): Promise<number>;
  selectProxy(group: string, name: string): Promise<void>;
  testDelay(name: string, url: string, timeout?: number): Promise<number>;
  testGroup(group: string, url: string, timeout?: number): Promise<Record<string, number>>;
  getRules(): Promise<RuleItem[]>;
  proxyProviders(): Promise<ProviderInfo[]>;
  ruleProviders(): Promise<ProviderInfo[]>;
  updateProvider(kind: 'proxies' | 'rules', name: string): Promise<void>;
  healthcheckProvider(name: string): Promise<void>;
  closeConnection(id: string): Promise<void>;
  closeAllConnections(): Promise<void>;
  flushFakeIP(): Promise<void>;
  updateGeo(): Promise<void>;
  subscribeTraffic(cb: (t: Traffic) => void): Unsubscribe;
  subscribeConnections(cb: (s: ConnectionsSnapshot) => void): Unsubscribe;
  subscribeLogs(level: string, cb: (l: LogEntry) => void): Unsubscribe;
  subscribeMemory(cb: (inuse: number) => void): Unsubscribe;

  // —— AuraCore 扩展 ——
  simulate(target: string, opts?: { network?: string; process?: string; resolve?: boolean }): Promise<SimulateResult>;
  probe(proxies: string[], services?: string[]): Promise<Record<string, ProbeResult[]>>;
  ipInfo(proxy: string, ip?: string): Promise<IPInfo>;
  nat(proxy: string): Promise<NATResult>;
  siteTest(urls: string[], timeoutMs?: number): Promise<SiteTestResult[]>;
  usageQuery(q: UsageQuery): Promise<UsageResult>;
  /** keep：账号订阅的 ID，清空后保留它们最近 8 天的流量合计（不含明细） */
  usageClear(keep?: string[]): Promise<void>;
}

export function isTauri(): boolean {
  return typeof window !== 'undefined' && '__TAURI_INTERNALS__' in window;
}

let instance: Promise<Backend> | null = null;

export function getBackend(): Promise<Backend> {
  if (!instance) {
    const forceMock = typeof location !== 'undefined' && new URLSearchParams(location.search).has('mock');
    instance = isTauri() && !forceMock
      ? import('./tauri').then((m) => m.createTauriBackend())
      : import('./mock').then((m) => m.createMockBackend());
  }
  return instance;
}
