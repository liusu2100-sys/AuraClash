// 全局状态：连接后端、订阅实时流、缓存代理/规则/配置数据

import { create } from 'zustand';
import { getBackend, type Backend, type Unsubscribe } from '../lib/backend';
import { withSpeeds } from '../lib/analytics';
import { scheduleUpdateChecks } from './update';
import type {
  AccountStatus,
  Connection,
  CoreStatus,
  IsolationStatus,
  ProxyConnection,
  LiveConnection,
  LogEntry,
  ProbeResult,
  Profile,
  ProxyItem,
  ProxyMode,
  RuleItem,
  RuleSource,
  RuntimeInfo,
  Settings,
} from '../lib/types';

export type PageId = 'dashboard' | 'proxies' | 'profiles' | 'connections' | 'rules' | 'logs' | 'doctor' | 'usage' | 'safety' | 'settings';

export interface Toast {
  id: number;
  kind: 'success' | 'error' | 'info';
  text: string;
}

const HISTORY = 90;
const PROBE_KEY = 'aura.probes.v1';

function loadProbes(): Record<string, { at: number; results: ProbeResult[] }> {
  try {
    return JSON.parse(localStorage.getItem(PROBE_KEY) ?? '{}');
  } catch {
    return {};
  }
}

function saveProbes(v: Record<string, { at: number; results: ProbeResult[] }>) {
  try {
    localStorage.setItem(PROBE_KEY, JSON.stringify(v));
  } catch {
    // 存储不可用时忽略
  }
}

interface AppStore {
  backend: Backend | null;
  ready: boolean;
  bootError: string | null;
  info: RuntimeInfo | null;
  settings: Settings | null;
  status: CoreStatus;
  connection: ProxyConnection;
  connectionModeBusy: boolean;
  coreBusy: boolean;
  proxyBusy: boolean;
  configRevision: number;
  account: AccountStatus | null;
  isolation: IsolationStatus | null;
  /** 收到隔离状态的时间，用来接着走时长 */
  isolationAt: number;
  setIsolation: (v: IsolationStatus) => void;
  page: PageId;
  settingsFocus: 'net' | 'account' | null;
  paletteOpen: boolean;

  proxies: Record<string, ProxyItem>;
  testing: Set<string>;
  probes: Record<string, { at: number; results: ProbeResult[] }>;
  probing: Set<string>;

  traffic: { up: number[]; down: number[] };
  totals: { up: number; down: number };
  memory: number;
  conns: LiveConnection[];
  closed: LiveConnection[];
  connsPaused: boolean;

  rules: RuleItem[];
  ruleSources: RuleSource[];
  profiles: Profile[];

  logs: LogEntry[];
  logLevel: string;
  logsPaused: boolean;

  toasts: Toast[];
  /** 待确认的 clash://install-config 导入 */
  pendingImport: { url: string; name?: string } | null;
  setPendingImport(v: { url: string; name?: string } | null): void;

  boot(): Promise<void>;
  setAccount(a: AccountStatus): void;
  go(page: PageId): void;
  openNetworkSettings(): void;
  openAccountSettings(): void;
  setPalette(open: boolean): void;
  toast(kind: Toast['kind'], text: string): void;
  dismiss(id: number): void;

  refreshProxies(): Promise<void>;
  toggleCore(): Promise<void>;
  toggleConnection(): Promise<void>;
  setConnectionMode(mode: Settings['connectionMode']): Promise<boolean>;
  acceptConnection(connection: ProxyConnection): void;
  setSystemProxy(enabled: boolean): Promise<boolean>;
  selectProxy(group: string, name: string): Promise<void>;
  testNodes(names: string[]): Promise<void>;
  testGroup(group: string): Promise<void>;
  probe(names: string[]): Promise<void>;

  setMode(mode: ProxyMode): Promise<void>;
  patchSettings(patch: Partial<Settings>): Promise<boolean>;
  refreshProfiles(): Promise<void>;
  refreshRules(): Promise<void>;
  setConnsPaused(v: boolean): void;
  setLogLevel(level: string): void;
  setLogsPaused(v: boolean): void;
  clearLogs(): void;
}

let streams: Unsubscribe[] = [];
let connectionRequest = 0;
let connectionIntent: 'connect' | 'disconnect' | null = null;
let logStream: Unsubscribe | null = null;
let prevConns = new Map<string, Connection>();
let prevAt = 0;
let toastSeq = 0;

export const useApp = create<AppStore>((set, get) => ({
  backend: null,
  ready: false,
  bootError: null,
  account: null,
  isolation: null,
  isolationAt: 0,
  info: null,
  settings: null,
  status: { running: false, starting: true },
  connection: { phase: 'disconnected', revision: 0, node: '', group: '', transport: 'system', elapsedSeconds: 0, latencyMs: 0 },
  connectionModeBusy: false,
  coreBusy: false,
  proxyBusy: false,
  configRevision: 0,
  page: 'dashboard',
  settingsFocus: null,
  paletteOpen: false,

  proxies: {},
  testing: new Set(),
  probes: loadProbes(),
  probing: new Set(),

  traffic: { up: Array(HISTORY).fill(0), down: Array(HISTORY).fill(0) },
  totals: { up: 0, down: 0 },
  memory: 0,
  conns: [],
  closed: [],
  connsPaused: false,

  rules: [],
  ruleSources: [],
  profiles: [],

  logs: [],
  logLevel: 'info',
  logsPaused: false,

  toasts: [],
  pendingImport: null,
  setPendingImport: (v) => set({ pendingImport: v }),

  setAccount(a) {
    set({ account: a });
  },
  setIsolation(v) {
    set({ isolation: v, isolationAt: Date.now() });
  },
  openNetworkSettings() {
    set({ page: 'settings', settingsFocus: 'net' });
  },
  openAccountSettings() {
    set({ page: 'settings', settingsFocus: 'account' });
  },

  async boot() {
    try {
      const b = await getBackend();
      const [info, settings, profiles, account, connection] = await Promise.all([b.runtimeInfo(), b.getSettings(), b.listProfiles(), b.accountStatus(), b.connectionStatus()]);
      set({ backend: b, info, settings, status: info.status, profiles, account, connection, ready: true });
      b.onEvent<ProxyConnection>('connection-changed', (value) => get().acceptConnection(value));

      b.onEvent<AccountStatus>('account-changed', (a) => set({ account: a }));
      b.onEvent<IsolationStatus>('isolation-changed', (v) => get().setIsolation(v));
      void b.isolationStatus?.().then((v) => get().setIsolation(v)).catch(() => undefined);

      b.onEvent<Settings>('settings-changed', (s) => set({ settings: s }));
      b.onEvent('core-config-changed', () => set((s) => ({ configRevision: s.configRevision + 1 })));
      b.onEvent<CoreStatus>('core-status', (st) => {
        const wasRunning = get().status.running;
        set({ status: st });
        if (st.running && !wasRunning) {
          void get().refreshProxies();
          void get().refreshRules();
        } else if (!st.running && wasRunning) {
          // 内核没了，节点改从订阅配置读
          void get().refreshProxies();
        }
      });
      b.onEvent<Profile[]>('profiles-changed', (p) => set({ profiles: p }));
      b.onEvent<string>('core-error', (e) => get().toast('error', String(e)));
      b.onEvent<string>('admin-restart', (e) => get().toast('info', String(e)));
      b.onEvent<string>('core-notice', (e) => get().toast('info', String(e)));
      b.onEvent('proxies-changed', () => void get().refreshProxies());
      b.onEvent<string>('copy-text', (text) => {
        void navigator.clipboard.writeText(text).then(
          () => get().toast('success', '已复制终端代理命令'),
          () => get().toast('info', text),
        );
      });
      b.onEvent<{ url: string; name?: string }>('deep-link-import', (v) => set({ pendingImport: v, page: 'profiles' }));
      b.onEvent('hotkey-test-latency', () => {
        const p = get().proxies;
        const main = Object.values(p).find((g) => g.type === 'Selector' && g.name !== 'GLOBAL');
        if (main?.all) void get().testNodes(main.all.filter((n) => p[n] && !p[n].all));
      });
      b.onEvent('sysproxy-restored', () => get().toast('info', '系统代理被其他程序修改，已自动恢复'));

      startStreams(b);
      // 内核未启动时也要从订阅配置读出节点，否则概览会一直显示「暂无出口」
      void get().refreshProxies();
      // 启动 8 秒后检查更新，之后每 6 小时一次。是否提醒普通更新由「自动提醒」决定，重要和强制更新总会提醒
      if (b.kind === 'tauri' || location.search.includes('update=')) scheduleUpdateChecks(b);
      // 内核可能仍在启动，轮询状态直至就绪
      const poll = async () => {
        const st = await b.coreStatus();
        set({ status: st });
        if (st.running) {
          void get().refreshProxies();
          void get().refreshRules();
        } else if (st.starting) setTimeout(poll, 800);
      };
      void poll();
    } catch (e) {
      set({ bootError: String(e) });
    }
  },

  go: (page) => set({ page, paletteOpen: false }),
  setPalette: (open) => set({ paletteOpen: open }),
  toast(kind, text) {
    const id = ++toastSeq;
    set((s) => ({ toasts: [...s.toasts.slice(-3), { id, kind, text }] }));
    setTimeout(() => get().dismiss(id), kind === 'error' ? 6000 : 3200);
  },
  dismiss: (id) => set((s) => ({ toasts: s.toasts.filter((t) => t.id !== id) })),

  async toggleCore() {
    const b = get().backend;
    if (!b || get().coreBusy || get().proxyBusy || get().status.starting) return;
    const wasRunning = get().status.running;
    set((s) => ({ coreBusy: true, status: { ...s.status, starting: !wasRunning } }));
    try {
      const st = wasRunning ? await b.stopCore() : await b.restartCore();
      set({ status: st });
      if (!wasRunning && !st.running && st.error) get().toast('info', st.error);
      else get().toast('success', st.running ? '内核已启动' : '内核已停止');
      if (st.running) {
        void get().refreshProxies();
        void get().refreshRules();
      }
    } catch (e) {
      set((s) => ({ status: { ...s.status, starting: false } }));
      get().toast('error', String(e));
    } finally {
      set({ coreBusy: false });
    }
  },
  acceptConnection(connection) {
    if (connectionIntent === 'disconnect' && (connection.phase === 'connected' || connection.phase === 'connecting')) return;
    if (connection.revision >= get().connection.revision) set({ connection });
  },
  async toggleConnection() {
    const b = get().backend;
    if (!b || get().connectionModeBusy || get().connection.phase === 'disconnecting') return;
    const current = get().connection;
    const request = ++connectionRequest;
    const disconnect = current.phase === 'connected' || current.phase === 'connecting';
    connectionIntent = disconnect ? 'disconnect' : 'connect';
    set({ connection: { ...current, phase: disconnect ? 'disconnecting' : 'connecting', elapsedSeconds: disconnect ? current.elapsedSeconds : 0, error: null } });
    try {
      const result = await (disconnect ? b.disconnectProxy() : b.connectProxy());
      if (request !== connectionRequest) return;
      connectionIntent = null;
      get().acceptConnection(result);
      const settings = await b.getSettings().catch(() => null);
      if (settings && request === connectionRequest) set({ settings });
    } catch (e) {
      if (request === connectionRequest) {
        connectionIntent = null;
        set((s) => ({ connection: { ...s.connection, phase: 'error', error: String(e) } }));
      }
    }
  },
  async setConnectionMode(mode) {
    const { settings, backend, connection, connectionModeBusy, coreBusy } = get();
    if (!settings || !backend || connectionModeBusy || coreBusy || ['connecting', 'connected', 'disconnecting'].includes(connection.phase)) return false;
    if (mode === settings.connectionMode) return true;
    set({ connectionModeBusy: true });
    try {
      return await get().patchSettings({ connectionMode: mode });
    } finally {
      set({ connectionModeBusy: false });
    }
  },
  async setSystemProxy(enabled) {
    if (get().coreBusy || get().proxyBusy || get().status.starting) return false;
    if (enabled && !get().status.running) {
      get().toast('info', '请先启动内核');
      return false;
    }
    set({ proxyBusy: true });
    try {
      return await get().patchSettings({ systemProxy: enabled });
    } finally {
      set({ proxyBusy: false });
    }
  },
  async refreshProxies() {
    const b = get().backend;
    if (!b) return;
    const fromProfile = !get().status.running;
    try {
      const next = fromProfile ? await b.profileProxies() : await b.getProxies();
      if (fromProfile) {
        const prev = get().proxies;
        for (const [name, item] of Object.entries(next)) {
          const old = prev[name];
          const picked = old?.now;
          if (picked && item.all?.includes(picked)) item.now = picked;
          if (old?.history?.length) item.history = old.history;
        }
      }
      set({ proxies: next });
    } catch {
      if (!fromProfile) {
        try {
          set({ proxies: await b.profileProxies() });
        } catch {
          // 内核未就绪，配置里也没有节点
        }
      }
    }
  },
  async selectProxy(group, name) {
    const b = get().backend;
    if (!b) return;
    set((s) => ({ proxies: { ...s.proxies, [group]: { ...s.proxies[group], now: name } } }));
    if (get().status.running) {
      try {
        await b.selectProxy(group, name);
      } catch (e) {
        get().toast('error', `切换失败：${e}`);
      }
    }
    void get().refreshProxies();
  },
  async testNodes(names) {
    const b = get().backend;
    const url = get().settings?.testUrl ?? 'https://www.gstatic.com/generate_204';
    if (!b) return;
    const offline = !get().status.running;
    set((s) => ({ testing: new Set([...s.testing, ...names]) }));
    const queue = [...names];
    const worker = async () => {
      while (queue.length) {
        const n = queue.shift()!;
        const delay = offline ? await b.profileDelay(n, get().settings?.testTimeoutMs ?? 5000) : await b.testDelay(n, url);
        set((s) => {
          const t = new Set(s.testing);
          t.delete(n);
          const proxies = offline && s.proxies[n]
            ? { ...s.proxies, [n]: { ...s.proxies[n], history: [...s.proxies[n].history, { time: new Date().toISOString(), delay }].slice(-20) } }
            : s.proxies;
          return { testing: t, proxies };
        });
      }
    };
    await Promise.all(Array.from({ length: 8 }, worker));
    if (!offline) await get().refreshProxies();
  },
  async testGroup(group) {
    const b = get().backend;
    const url = get().settings?.testUrl ?? 'https://www.gstatic.com/generate_204';
    if (!b) return;
    const members = get().proxies[group]?.all ?? [];
    set((s) => ({ testing: new Set([...s.testing, ...members]) }));
    await b.testGroup(group, url);
    set({ testing: new Set() });
    await get().refreshProxies();
  },
  async probe(names) {
    const b = get().backend;
    if (!b || names.length === 0) return;
    if (!get().status.running) {
      get().toast('info', '内核未启动，暂时无法检测解锁');
      return;
    }
    set((s) => ({ probing: new Set([...s.probing, ...names]) }));
    try {
      const unique = [...new Set(names)];
      // 与内核单次请求上限一致，大组分批检测，已完成的批次立即保留。
      for (let i = 0; i < unique.length; i += 128) {
        const res = await b.probe(unique.slice(i, i + 128));
        const at = Date.now();
        const probes = { ...get().probes };
        for (const [n, r] of Object.entries(res)) probes[n] = { at, results: r };
        saveProbes(probes);
        set({ probes });
      }
    } catch (e) {
      get().toast('error', `解锁检测失败：${e}`);
    } finally {
      set((s) => {
        const p = new Set(s.probing);
        names.forEach((n) => p.delete(n));
        return { probing: p };
      });
    }
  },

  async setMode(mode) {
    await get().patchSettings({ mode });
  },
  async patchSettings(patch) {
    const b = get().backend;
    if (!b) return false;
    const prev = get().settings;
    if (prev) set({ settings: { ...prev, ...patch } });
    try {
      const s = await b.patchSettings(patch);
      set({ settings: s });
      if ('activeProfile' in patch || 'tunEnabled' in patch || 'mixins' in patch || 'userRules' in patch) {
        void get().refreshProxies();
        void get().refreshRules();
      }
      if ('systemProxy' in patch || 'tunEnabled' in patch) {
        set({ info: await b.runtimeInfo() });
      }
      return true;
    } catch (e) {
      get().toast('error', String(e));
      try {
        set({ settings: await b.getSettings() });
      } catch {
        if (prev) set({ settings: prev });
      }
      return false;
    }
  },
  async refreshProfiles() {
    const b = get().backend;
    if (b) set({ profiles: await b.listProfiles() });
  },
  async refreshRules() {
    const b = get().backend;
    if (!b) return;
    try {
      const [rules, ruleSources] = await Promise.all([b.getRules(), b.ruleSources()]);
      set({ rules, ruleSources });
    } catch {
      // 内核未就绪
    }
  },
  setConnsPaused: (v) => set({ connsPaused: v }),
  setLogLevel(level) {
    set({ logLevel: level, logs: [] });
    const b = get().backend;
    if (b) startLogStream(b, level);
  },
  setLogsPaused: (v) => set({ logsPaused: v }),
  clearLogs: () => set({ logs: [] }),
}));

function startLogStream(b: Backend, level: string) {
  logStream?.();
  logStream = b.subscribeLogs(level, (l) => {
    if (useApp.getState().logsPaused) return;
    useApp.setState((s) => ({ logs: s.logs.length >= 1500 ? [...s.logs.slice(-1200), l] : [...s.logs, l] }));
  });
}

function startStreams(b: Backend) {
  streams.forEach((u) => u());
  streams = [
    b.subscribeTraffic((t) => {
      useApp.setState((s) => ({
        traffic: { up: [...s.traffic.up.slice(1), t.up], down: [...s.traffic.down.slice(1), t.down] },
      }));
    }),
    b.subscribeConnections((snap) => {
      const now = performance.now();
      const list = snap.connections ?? [];
      const live = withSpeeds(list, prevConns, prevAt ? now - prevAt : 1000);
      const ids = new Set(list.map((c) => c.id));
      const ended = [...prevConns.values()].filter((c) => !ids.has(c.id));
      prevConns = new Map(list.map((c) => [c.id, c]));
      prevAt = now;
      useApp.setState((s) => {
        const patch: Partial<AppStore> = { totals: { up: snap.uploadTotal, down: snap.downloadTotal } };
        if (snap.memory) patch.memory = snap.memory;
        if (!s.connsPaused) {
          patch.conns = live;
          if (ended.length) {
            const closed = ended.map((c) => ({ ...c, downloadSpeed: 0, uploadSpeed: 0 }));
            patch.closed = [...closed, ...s.closed].slice(0, 300);
          }
        }
        return patch;
      });
    }),
    b.subscribeMemory((m) => useApp.setState({ memory: m })),
  ];
  startLogStream(b, useApp.getState().logLevel);
}
