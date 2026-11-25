// 真实后端：Rust 命令走 Tauri IPC，内核数据直连本机 mihomo 控制器与 AuraCore 扩展 API

import { invoke } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';
import type { Backend, Unsubscribe } from './backend';
import type { ConnectionsSnapshot, LogEntry, RuntimeInfo, Traffic } from './types';

class ApiError extends Error {}

/** 自动重连的 WebSocket 订阅 */
function stream<T>(urlFn: () => string, onMessage: (data: T) => void): Unsubscribe {
  let ws: WebSocket | null = null;
  let closed = false;
  let retry = 0;
  let timer: ReturnType<typeof setTimeout> | undefined;
  const connect = () => {
    if (closed) return;
    ws = new WebSocket(urlFn());
    ws.onopen = () => {
      retry = 0;
    };
    ws.onmessage = (ev) => {
      try {
        onMessage(JSON.parse(ev.data));
      } catch {
        // 忽略非 JSON 消息
      }
    };
    ws.onclose = () => {
      if (closed) return;
      retry = Math.min(retry + 1, 6);
      timer = setTimeout(connect, 300 * 2 ** retry);
    };
    ws.onerror = () => ws?.close();
  };
  connect();
  return () => {
    closed = true;
    clearTimeout(timer);
    ws?.close();
  };
}

export async function createTauriBackend(): Promise<Backend> {
  let info: RuntimeInfo = await invoke('get_runtime_info');
  const refreshInfo = async () => {
    info = await invoke('get_runtime_info');
  };
  // 设置变化（端口/密钥）时刷新连接信息
  listen('settings-changed', () => void refreshInfo());

  const req = async <T>(base: 'controller' | 'aura', path: string, init: RequestInit = {}): Promise<T> => {
    const resp = await fetch(`${info[base]}${path}`, {
      ...init,
      headers: { Authorization: `Bearer ${info.secret}`, 'Content-Type': 'application/json', ...(init.headers ?? {}) },
    });
    if (!resp.ok) {
      let msg = `HTTP ${resp.status}`;
      try {
        const body = await resp.json();
        msg = body.message ?? msg;
      } catch {
        // 无响应体
      }
      throw new ApiError(msg);
    }
    if (resp.status === 204) return undefined as T;
    const text = await resp.text();
    return (text ? JSON.parse(text) : undefined) as T;
  };
  const ctl = <T>(path: string, init?: RequestInit) => req<T>('controller', path, init);
  const aura = <T>(path: string, body: unknown) => req<T>('aura', path, { method: 'POST', body: JSON.stringify(body) });
  const wsUrl = (path: string, query = '') =>
    `${info.controller.replace(/^http/, 'ws')}${path}?token=${encodeURIComponent(info.secret)}${query}`;
  const enc = encodeURIComponent;

  return {
    kind: 'tauri',
    runtimeInfo: async () => {
      await refreshInfo();
      return info;
    },
    getSettings: () => invoke('get_settings'),
    patchSettings: (patch) => invoke('patch_settings', { patch }),
    coreStatus: () => invoke('get_core_status'),
    connectionStatus: () => invoke('connection_status'),
    protectionStatus: () => invoke('protection_status'),
    protectionCandidates: () => invoke('protection_candidates'),
    enableProtection: (node, strict, resetConnections) => invoke('enable_protection', { node, strict, resetConnections }),
    disableStrictProtection: () => invoke('disable_strict_protection'),
    guardServiceStatus: () => invoke('guard_service_status'),
    installGuardService: () => invoke('install_guard_service'),
    recoverGuardService: () => invoke('recover_guard_service'),
    uninstallGuardService: () => invoke('uninstall_guard_service'),
    disableProtection: () => invoke('disable_protection'),
    isolationStatus: () => invoke('isolation_status'),
    isolationCandidates: () => invoke('isolation_candidates'),
    isolationEnable: (nodes, lanPorts, consent) => invoke('isolation_enable', { nodes, lanPorts, consent }),
    isolationDisable: () => invoke('isolation_disable'),
    isolationAuthorize: () => invoke('isolation_authorize'),
    isolationRetry: () => invoke('isolation_retry'),
    isolationSetNodes: (nodes) => invoke('isolation_set_nodes', { nodes }),
    isolationSetLan: (ports) => invoke('isolation_set_lan', { ports }),
    isolationRecover: () => invoke('isolation_recover'),
    connectProxy: () => invoke('connect_proxy'),
    disconnectProxy: () => invoke('disconnect_proxy'),
    restartCore: () => invoke('restart_core'),
    stopCore: () => invoke('stop_core'),
    coreLog: () => invoke('get_core_log'),
    listProfiles: () => invoke('list_profiles'),
    importProfile: (url, name, allowInsecure) => invoke('import_profile', { url, name, allowInsecure }),
    updateProfileOptions: (id, patch) => invoke('update_profile_options', { id, patch }),
    reorderProfiles: (ids) => invoke('reorder_profiles', { ids }),
    getExtend: (scope, kind) => invoke('get_extend', { scope, kind }),
    saveExtend: (scope, kind, content) => invoke('save_extend', { scope, kind, content }),
    notices: () => invoke('get_notices'),
    runtimeConfig: () => invoke('get_runtime_config'),
    networkInterfaces: () => invoke('network_interfaces'),
    envCommand: (shell) => invoke('env_command', { shell }),
    hotkeyActions: () => invoke('hotkey_actions'),
    openDir: (which) => invoke('open_dir', { which }),
    writeTextFile: (path, content) => invoke('write_text_file', { path, content }),
    readTextFile: (path) => invoke('read_text_file', { path }),
    backupLocal: (path) => invoke('backup_local', { path }),
    restoreLocal: (path) => invoke('restore_local', { path }),
    webdavBackup: () => invoke('webdav_backup'),
    webdavList: () => invoke('webdav_list'),
    webdavRestore: (name) => invoke('webdav_restore', { name }),
    webdavDelete: (name) => invoke('webdav_delete', { name }),
    refreshTray: () => invoke('refresh_tray'),
    setRelayChain: (name, proxies) => invoke('set_relay_chain', { name, proxies }),
    accountStatus: () => invoke('account_status'),
    accountConfig: () => invoke('account_config'),
    accountLogin: (account, password) => invoke('account_login', { account, password }),
    accountRegister: (username, password, email, inviteCode) => invoke('account_register', { username, password, email, inviteCode }),
    accountForgot: (account) => invoke('account_forgot', { account }),
    accountRefresh: () => invoke('account_refresh'),
    accountDevices: () => invoke('account_devices'),
    accountActivate: (replaceLink) => invoke('account_activate', { replaceLink }),
    accountChangePassword: (currentPassword, newPassword) => invoke('account_change_password', { currentPassword, newPassword }),
    accountChangeEmail: (email, currentPassword) => invoke('account_change_email', { email, currentPassword }),
    accountSendVerifyMail: () => invoke('account_send_verify_mail'),
    accountRedeem: (code) => invoke('account_redeem', { code }),
    accountWebUrl: (target) => invoke('account_web_url', { target }),
    accountNetworkGrant: () => invoke('account_network_grant'),
    accountRevokeDevice: (id) => invoke('account_revoke_device', { id }),
    accountLogout: () => invoke('account_logout'),
    accountDismissNotice: (id) => invoke('account_dismiss_notice', { id }),
    checkAppUpdate: () => invoke('check_app_update'),
    installAppUpdate: () => invoke('install_app_update'),
    setPanelConsent: (id, level) => invoke('set_panel_consent', { id, level }),
    reportPanel: (id) => invoke('report_panel', { id }),
    dismissPanelNotice: (id, noticeId) => invoke('dismiss_panel_notice', { id, noticeId }),
    createLocalProfile: (name, content) => invoke('create_local_profile', { name, content }),
    updateProfile: (id) => invoke('update_profile', { id }),
    deleteProfile: (id) => invoke('delete_profile', { id }),
    activateProfile: (id) => invoke('activate_profile', { id }),
    readProfile: (id) => invoke('read_profile', { id }),
    saveProfile: (id, content, name) => invoke('save_profile', { id, content, name }),
    aurasubGet: () => invoke('aurasub_get'),
    aurasubSave: (config) => invoke('aurasub_save', { config }),
    aurasubPreview: (config) => invoke('aurasub_preview', { config }),
    aurasubApply: (config) => invoke('aurasub_apply', { config }),
    listMixins: () => invoke('list_mixins'),
    ruleSources: () => invoke('get_rule_sources'),
    addUserRule: (rule) => invoke('add_user_rule', { rule }),
    setUserRules: (rules) => invoke('set_user_rules', { rules }),
    grantTunPermission: () => invoke('grant_tun_permission'),
    restartAsAdmin: () => invoke('restart_as_admin'),
    openDataDir: () => invoke('open_data_dir'),
    onEvent: (name, cb) => {
      let un: (() => void) | null = null;
      let cancelled = false;
      listen(name, (e) => cb(e.payload as never)).then((f) => {
        if (cancelled) f();
        else un = f;
      });
      return () => {
        cancelled = true;
        un?.();
      };
    },

    getProxies: async () => (await ctl<{ proxies: Record<string, never> }>('/proxies')).proxies,
    profileProxies: () => invoke('profile_proxies'),
    profileDelay: (name, timeoutMs) => invoke('profile_delay', { name, timeoutMs }),
    // 由 Rust 切换：负责自动断开旧连接并刷新托盘菜单
    selectProxy: (group, name) => invoke('select_proxy', { group, node: name }),
    testDelay: async (name, url, timeout = 5000) => {
      try {
        const r = await ctl<{ delay: number }>(`/proxies/${enc(name)}/delay?url=${enc(url)}&timeout=${timeout}`);
        return r.delay;
      } catch {
        return 0;
      }
    },
    testGroup: async (group, url, timeout = 5000) => {
      try {
        return await ctl<Record<string, number>>(`/group/${enc(group)}/delay?url=${enc(url)}&timeout=${timeout}`);
      } catch {
        return {};
      }
    },
    getRules: async () => (await ctl<{ rules: never[] }>('/rules')).rules,
    proxyProviders: async () => Object.values((await ctl<{ providers: Record<string, never> }>('/providers/proxies')).providers ?? {}).filter((p: { vehicleType: string }) => p.vehicleType !== 'Compatible'),
    ruleProviders: async () => Object.values((await ctl<{ providers: Record<string, never> }>('/providers/rules')).providers ?? {}),
    updateProvider: (kind, name) => ctl(`/providers/${kind}/${enc(name)}`, { method: 'PUT' }),
    healthcheckProvider: (name) => ctl(`/providers/proxies/${enc(name)}/healthcheck`),
    closeConnection: (id) => ctl(`/connections/${enc(id)}`, { method: 'DELETE' }),
    closeAllConnections: () => ctl('/connections', { method: 'DELETE' }),
    flushFakeIP: () => ctl('/cache/fakeip/flush', { method: 'POST' }),
    updateGeo: () => ctl('/configs/geo', { method: 'POST', body: '{}' }),
    subscribeTraffic: (cb) => stream<Traffic>(() => wsUrl('/traffic'), cb),
    subscribeConnections: (cb) => stream<ConnectionsSnapshot>(() => wsUrl('/connections', '&interval=1000'), cb),
    subscribeLogs: (level, cb) =>
      stream<Omit<LogEntry, 'time'>>(() => wsUrl('/logs', `&level=${level}`), (l) => cb({ ...l, time: Date.now() })),
    subscribeMemory: (cb) => stream<{ inuse: number }>(() => wsUrl('/memory'), (m) => cb(m.inuse)),

    simulate: (target, opts = {}) => aura('/aura/simulate', { target, ...opts }),
    probe: (proxies, services) => aura('/aura/probe', { proxies, services, timeoutMs: 6000 }),
    ipInfo: (proxy, ip) => aura('/aura/ipinfo', { proxy, ...(ip ? { ip } : {}) }),
    nat: (proxy) => aura('/aura/nat', { proxy }),
    siteTest: (urls, timeoutMs) => aura('/aura/sitetest', { urls, timeoutMs }),
    usageQuery: (q) => {
      const params = new URLSearchParams();
      for (const [k, v] of Object.entries(q)) if (v !== undefined && v !== '') params.set(k, String(v));
      return req('aura', `/aura/usage?${params}`);
    },
    usageClear: (keep = []) => req('aura', `/aura/usage?${new URLSearchParams(keep.map((id) => ['keep', id]))}`, { method: 'DELETE' }),
  };
}
