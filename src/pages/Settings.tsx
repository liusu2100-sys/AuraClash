// 设置：网络接管、内核、DNS、订阅与测速、外观、托盘与行为、快捷键、外部面板、备份、关于

import { lazy, Suspense, useEffect, useState, type ReactNode } from 'react';
import {
  Cloud,
  Copy,
  Download,
  ExternalLink,
  FolderOpen,
  KeyRound,
  Network,
  Plus,
  RefreshCw,
  RotateCcw,
  ScrollText,
  ShieldAlert,
  SlidersHorizontal,
  Trash2,
  Upload,
} from 'lucide-react';
import { useApp } from '../store/app';
import { ConnectionModeSelector } from '../components/ConnectionModeSelector';
import { Badge, Button, Card, cn, Dialog, Field, IconButton, Input, PageHeader, Segmented, Select, Switch, Textarea } from '../components/ui';
import type { AccountDevice, DnsOverride, NetInterface, Settings as S, TunOptions } from '../lib/types';

const CodeEditor = lazy(() => import('../components/YamlEditor'));

const SECTIONS = [
  ['account', '账号'],
  ['net', '网络接管'],
  ['core', '内核与端口'],
  ['sub', '订阅与测速'],
  ['ui', '外观'],
  ['tray', '托盘与行为'],
  ['keys', '快捷键'],
  ['webui', '外部面板'],
  ['backup', '备份与同步'],
  ['about', '关于'],
] as const;

const ACCENTS = ['', '#6366f1', '#0ea5e9', '#14b8a6', '#22c55e', '#f59e0b', '#f43f5e', '#a855f7'];

function Section({ id, title, children }: { id: string; title: string; children: ReactNode }) {
  return (
    <section id={`settings-${id}`} className="scroll-mt-4">
      <h2 className="mb-2 px-1 text-xs font-medium text-subtle">{title}</h2>
      <Card className="divide-y divide-line">{children}</Card>
    </section>
  );
}

const SUBSCRIPTION_LABEL: Record<string, string> = {
  none: '没有套餐',
  active: '使用中',
  expiring: '即将到期',
  expired: '已到期',
  disabled: '已停用',
};

function AccountRows() {
  const account = useApp((s) => s.account);
  const backend = useApp((s) => s.backend);
  const setAccount = useApp((s) => s.setAccount);
  const toast = useApp((s) => s.toast);
  const [confirm, setConfirm] = useState(false);
  const [busy, setBusy] = useState(false);
  const me = account?.me;
  if (!me) return null;
  const sub = me.subscription;
  const open = (url: string) => void window.open(url, '_blank');
  const refresh = async () => {
    setBusy(true);
    try {
      const status = await backend!.accountRefresh();
      setAccount(status);
      if (status.loggedIn && status.lastError) toast('error', status.lastError);
    } catch (e) {
      toast('error', String(e));
    } finally {
      setBusy(false);
    }
  };
  const logout = async () => {
    setBusy(true);
    try {
      setAccount(await backend!.accountLogout());
    } catch (e) {
      toast('error', String(e));
      setBusy(false);
    }
  };
  return (
    <>
      <Row title={me.member.username} desc={me.member.email || '未绑定邮箱，无法自助找回密码'}>
        <Button size="sm" variant="ghost" onClick={() => open(me.links.member)}>用户中心</Button>
        <Button size="sm" variant="ghost" onClick={() => setConfirm(true)}>退出登录</Button>
      </Row>
      <Row
        title={<span className="flex items-center gap-2">{sub.plan?.name || '订阅'}<Badge tone={sub.status === 'active' ? 'good' : sub.status === 'none' ? 'neutral' : 'warn'}>{SUBSCRIPTION_LABEL[sub.status] ?? sub.status}</Badge></span>}
        desc={account.offline ? `暂时连不上账号服务，显示的是上次的数据${sub.expiresAt ? ` · 到期 ${new Date(sub.expiresAt * 1000).toLocaleDateString()}` : ''}` : sub.expiresAt ? `到期 ${new Date(sub.expiresAt * 1000).toLocaleDateString()}` : sub.status === 'none' ? '购买或兑换后，订阅会自动导入' : '不限到期时间'}
      >
        <Button size="sm" variant="ghost" icon={<RefreshCw className="size-3.5" />} loading={busy} onClick={() => void refresh()}>刷新</Button>
        <Button size="sm" onClick={() => open(me.links.shop)}>{sub.status === 'none' ? '购买套餐' : '续费'}</Button>
      </Row>
      {account.syncError && <div className="px-4 py-2.5 text-xs text-bad">订阅导入失败：{account.syncError}</div>}
      {me.device && <AccountDevices />}
      <Dialog
        open={confirm}
        onOpenChange={setConfirm}
        title="退出登录？"
        desc="会停止内核、关闭系统代理，并移除这个账号的订阅。之后重新登录即可恢复。"
        footer={
          <>
            <Button onClick={() => setConfirm(false)}>取消</Button>
            <Button variant="danger" loading={busy} onClick={() => void logout()}>退出登录</Button>
          </>
        }
      >
        <p className="text-[13px] text-muted">账号本身和已购买的套餐不受影响。</p>
      </Dialog>
    </>
  );
}

function AccountDevices() {
  const backend = useApp((s) => s.backend);
  const account = useApp((s) => s.account);
  const setAccount = useApp((s) => s.setAccount);
  const toast = useApp((s) => s.toast);
  const [devices, setDevices] = useState<AccountDevice[]>([]);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState('');
  const [selected, setSelected] = useState<AccountDevice | null>(null);
  const device = account?.me?.device;
  useEffect(() => {
    let cancelled = false;
    void backend?.accountDevices().then((r) => { if (!cancelled) { setDevices(r.devices); setError(''); } }).catch((e) => { if (!cancelled) setError(String(e)); });
    return () => { cancelled = true; };
  }, [backend, device?.installationId, device?.status, device?.used]);
  if (!backend || !device) return null;
  const run = async (action: () => Promise<NonNullable<typeof account>>) => {
    setBusy(true);
    try {
      const status = await action();
      setAccount(status);
      setSelected(null);
      setDevices(status.loggedIn ? (await backend.accountDevices()).devices : []);
    } catch (e) { toast('error', String(e)); } finally { setBusy(false); }
  };
  const labels: Record<string, string> = { active: '已激活', activation_required: '待激活', limit_reached: '设备名额已满', revoked: '已移除' };
  return <>
    <Row title={`设备 ${device.used}/${device.limit}`} desc={labels[device.status] ?? device.status}>
      {device.status !== 'active' && <Button size="sm" icon={<Plus className="size-3.5" />} loading={busy} onClick={() => void run(() => backend.accountActivate())}>激活本设备</Button>}
      {device.status === 'active' && <Button size="sm" variant="ghost" icon={<Network className="size-3.5" />} loading={busy} onClick={() => void run(() => backend.accountNetworkGrant())}>申请换网</Button>}
    </Row>
    {error && <div role="alert" className="px-4 py-2 text-xs text-bad">{error}</div>}
    {devices.map((d) => <Row key={d.id} title={<span className="flex items-center gap-2"><span className="font-mono text-xs">{d.deviceId.slice(0, 12)}</span>{d.id === device.installationId && <Badge>本设备</Badge>}<Badge tone={d.status === 'active' ? 'good' : 'neutral'}>{labels[d.status] ?? d.status}</Badge></span>} desc={`最近更新 ${new Date(d.lastSeenAt * 1000).toLocaleString()}`}>
      {d.status === 'active' && <IconButton label="移除设备" disabled={busy} onClick={() => setSelected(d)}><Trash2 className="size-4" /></IconButton>}
    </Row>)}
    <Dialog open={selected !== null} onOpenChange={(open) => { if (!open) setSelected(null); }} title="移除设备？" desc="会吊销该设备的登录、订阅和上报凭据，并释放设备名额。移除本设备会同时退出登录。" footer={<><Button onClick={() => setSelected(null)}>取消</Button><Button variant="danger" loading={busy} onClick={() => selected && void run(() => backend.accountRevokeDevice(selected.id))}>移除设备</Button></>}><p className="font-mono text-xs text-muted">{selected?.deviceId}</p></Dialog>
  </>;
}

function Row({ title, desc, children }: { title: ReactNode; desc?: ReactNode; children: ReactNode }) {
  return (
    <div className="flex items-center justify-between gap-6 px-4 py-3 max-sm:flex-col max-sm:items-stretch max-sm:gap-2">
      <div className="min-w-0">
        <div className="text-[13px]">{title}</div>
        {desc && <div className="mt-0.5 text-xs text-muted">{desc}</div>}
      </div>
      <div className="flex shrink-0 flex-wrap items-center gap-2">{children}</div>
    </div>
  );
}

/** 失焦或回车时才提交的输入框，避免每次按键触发重载 */
function CommitInput({ value, onCommit, type = 'text', className, validate, placeholder }: { value: string | number; onCommit: (v: string) => void; type?: string; className?: string; validate?: (v: string) => boolean; placeholder?: string }) {
  const [v, setV] = useState(String(value));
  useEffect(() => setV(String(value)), [value]);
  const commit = () => {
    if (v === String(value)) return;
    if (validate && !validate(v)) {
      setV(String(value));
      useApp.getState().toast('error', '输入无效，已恢复原值');
      return;
    }
    onCommit(v);
  };
  return <Input type={type} value={v} placeholder={placeholder} onChange={(e) => setV(e.target.value)} onBlur={commit} onKeyDown={(e) => e.key === 'Enter' && (e.target as HTMLInputElement).blur()} className={className} />;
}

const port = (v: string) => /^\d+$/.test(v) && +v > 0 && +v < 65536;
const portOrZero = (v: string) => /^\d+$/.test(v) && +v >= 0 && +v < 65536;
const lines = (v: string) => v.split('\n').map((x) => x.trim()).filter(Boolean);

// ===== 快捷键录制 =====
function toAccelerator(e: React.KeyboardEvent, isMac: boolean): string | null {
  const key = e.code.startsWith('Key') ? e.code.slice(3) : e.code.startsWith('Digit') ? e.code.slice(5) : /^F\d+$/.test(e.code) ? e.code : { Space: 'Space', ArrowUp: 'Up', ArrowDown: 'Down', ArrowLeft: 'Left', ArrowRight: 'Right', Backquote: '`', Minus: '-', Equal: '=', Comma: ',', Period: '.', Slash: '/' }[e.code];
  if (!key) return null;
  const mods: string[] = [];
  if (isMac ? e.metaKey : e.ctrlKey) mods.push('CommandOrControl');
  if (isMac && e.ctrlKey) mods.push('Control');
  if (e.altKey) mods.push('Alt');
  if (e.shiftKey) mods.push('Shift');
  if (mods.length === 0 && !/^F\d+$/.test(key)) return null;
  return [...mods, key].join('+');
}

function prettyAccel(a: string, isMac: boolean) {
  return a
    .split('+')
    .map((p) => (p === 'CommandOrControl' ? (isMac ? '⌘' : 'Ctrl') : p === 'Shift' ? (isMac ? '⇧' : 'Shift') : p === 'Alt' ? (isMac ? '⌥' : 'Alt') : p === 'Control' ? '⌃' : p))
    .join(isMac ? '' : '+');
}

function Hotkeys({ settings }: { settings: S }) {
  const backend = useApp((s) => s.backend);
  const isMac = useApp((s) => s.info?.platform === 'macos');
  const [actions, setActions] = useState<[string, string][]>([]);
  const [recording, setRecording] = useState<string | null>(null);
  useEffect(() => {
    void backend?.hotkeyActions().then(setActions);
  }, [backend]);
  const set = (action: string, accel: string) => {
    const next = { ...settings.hotkeys };
    if (accel) next[action] = accel;
    else delete next[action];
    for (const [k, v] of Object.entries(next)) if (k !== action && v === accel && accel) delete next[k];
    void useApp.getState().patchSettings({ hotkeys: next });
  };
  return (
    <>
      {actions.map(([id, label]) => (
        <Row key={id} title={label}>
          <button
            onFocus={() => setRecording(id)}
            onBlur={() => setRecording(null)}
            onKeyDown={(e) => {
              e.preventDefault();
              if (e.key === 'Escape') return (e.target as HTMLElement).blur();
              if (e.key === 'Backspace' || e.key === 'Delete') {
                set(id, '');
                return (e.target as HTMLElement).blur();
              }
              const a = toAccelerator(e, isMac);
              if (a) {
                set(id, a);
                (e.target as HTMLElement).blur();
              }
            }}
            className={cn('h-8 min-w-36 rounded-lg border px-3 font-mono text-xs transition-colors', recording === id ? 'border-accent bg-accent-soft text-accent' : 'border-line-strong text-muted hover:border-accent')}
          >
            {recording === id ? '按下组合键…' : settings.hotkeys[id] ? prettyAccel(settings.hotkeys[id], isMac) : '未设置'}
          </button>
          {settings.hotkeys[id] && (
            <IconButton label="清除" onClick={() => set(id, '')}>
              <Trash2 className="size-3.5" />
            </IconButton>
          )}
        </Row>
      ))}
      <div className="px-4 py-2.5 text-[11px] text-subtle">点击后按下组合键录制；Backspace 清除，Esc 取消。快捷键在应用后台运行时也有效。</div>
    </>
  );
}

// ===== TUN 与 DNS 高级设置 =====
function TunDialog({ open, onOpenChange, value }: { open: boolean; onOpenChange: (v: boolean) => void; value: TunOptions }) {
  const [d, setD] = useState(value);
  useEffect(() => setD(value), [value, open]);
  return (
    <Dialog
      open={open}
      onOpenChange={onOpenChange}
      title="TUN 高级设置"
      footer={
        <>
          <Button onClick={() => onOpenChange(false)}>取消</Button>
          <Button
            variant="primary"
            onClick={() => {
              void useApp.getState().patchSettings({ tun: d });
              onOpenChange(false);
            }}
          >
            保存并应用
          </Button>
        </>
      }
    >
      <div className="space-y-3">
        <div className="grid grid-cols-2 gap-3">
          <Field label="网卡名称" hint="留空自动分配">
            <Input value={d.device} onChange={(e) => setD({ ...d, device: e.target.value })} placeholder="utun1024" />
          </Field>
          <Field label="MTU" hint="0 表示使用内核默认（9000）">
            <Input type="number" value={d.mtu} onChange={(e) => setD({ ...d, mtu: Math.max(0, +e.target.value) })} />
          </Field>
        </div>
        {(
          [
            ['autoRoute', '自动设置路由', '自动把全局流量路由到虚拟网卡'],
            ['strictRoute', '严格路由', '防止流量绕过 TUN 泄漏，但可能导致局域网设备无法访问本机'],
            ['autoDetectInterface', '自动选择出口网卡', '切换 Wi-Fi/有线后自动跟随'],
          ] as const
        ).map(([k, t, desc]) => (
          <label key={k} className="flex items-center justify-between gap-4 rounded-xl border border-line p-3">
            <div>
              <div className="text-[13px]">{t}</div>
              <div className="text-xs text-muted">{desc}</div>
            </div>
            <Switch checked={d[k]} onChange={(v) => setD({ ...d, [k]: v })} />
          </label>
        ))}
        <Field label="DNS 劫持" hint="每行一个，如 any:53、tcp://any:53">
          <Textarea rows={2} value={d.dnsHijack.join('\n')} onChange={(e) => setD({ ...d, dnsHijack: lines(e.target.value) })} />
        </Field>
        <Field label="排除路由" hint="这些网段不经过 TUN，每行一个 CIDR">
          <Textarea rows={3} value={d.routeExcludeAddress.join('\n')} onChange={(e) => setD({ ...d, routeExcludeAddress: lines(e.target.value) })} placeholder="192.168.0.0/16" />
        </Field>
      </div>
    </Dialog>
  );
}

function DnsDialog({ open, onOpenChange, value }: { open: boolean; onOpenChange: (v: boolean) => void; value: DnsOverride }) {
  const [d, setD] = useState(value);
  const [policy, setPolicy] = useState('');
  useEffect(() => {
    setD(value);
    setPolicy(
      Object.entries(value.nameserverPolicy)
        .map(([k, v]) => `${k} = ${v.join(', ')}`)
        .join('\n'),
    );
  }, [value, open]);
  const list = (k: keyof DnsOverride, label: string, hint?: string) => (
    <Field label={label} hint={hint}>
      <Textarea rows={2} value={(d[k] as string[]).join('\n')} onChange={(e) => setD({ ...d, [k]: lines(e.target.value) })} />
    </Field>
  );
  const save = () => {
    const nameserverPolicy: Record<string, string[]> = {};
    for (const l of lines(policy)) {
      const [k, v] = l.split('=').map((x) => x.trim());
      if (k && v) nameserverPolicy[k] = v.split(',').map((x) => x.trim()).filter(Boolean);
    }
    void useApp.getState().patchSettings({ dns: { ...d, nameserverPolicy } });
    onOpenChange(false);
  };
  return (
    <Dialog
      open={open}
      onOpenChange={onOpenChange}
      wide
      title="DNS 覆写"
      desc="开启后用以下设置整体替换订阅中的 dns 段；关闭则沿用订阅自带的 DNS（或「DNS 防泄漏」覆写模块）"
      footer={
        <>
          <Button onClick={() => setD({ ...d, ...{ fakeIpRange: '198.18.0.1/16', enhancedMode: 'fake-ip' } })} icon={<RotateCcw className="size-3.5" />}>
            重置模式
          </Button>
          <Button onClick={() => onOpenChange(false)}>取消</Button>
          <Button variant="primary" onClick={save}>
            保存并应用
          </Button>
        </>
      }
    >
      <div className="space-y-4">
        <label className="flex items-center justify-between rounded-xl border border-line p-3">
          <span className="text-[13px] font-medium">启用 DNS 覆写</span>
          <Switch checked={d.enabled} onChange={(v) => setD({ ...d, enabled: v })} />
        </label>
        <div className={cn('grid grid-cols-2 gap-3 max-md:grid-cols-1', !d.enabled && 'pointer-events-none opacity-50')}>
          <Field label="增强模式">
            <Segmented value={d.enhancedMode} onChange={(v) => setD({ ...d, enhancedMode: v })} options={[{ value: 'fake-ip', label: 'Fake-IP' }, { value: 'redir-host', label: 'Redir-Host' }, { value: 'normal', label: '普通' }]} />
          </Field>
          <div className="grid grid-cols-2 gap-3">
            <Field label="Fake-IP 网段">
              <Input value={d.fakeIpRange} onChange={(e) => setD({ ...d, fakeIpRange: e.target.value })} />
            </Field>
            <Field label="Fake-IP 网段（IPv6）">
              <Input value={d.fakeIpRange6} onChange={(e) => setD({ ...d, fakeIpRange6: e.target.value })} placeholder="fdfe:dcba:9876::1/64" />
            </Field>
          </div>
          {list('nameserver', '主 DNS', '每行一个，支持 DoH / DoT / DoQ')}
          {list('defaultNameserver', '默认 DNS', '用于解析上方 DoH 地址本身，必须是 IP')}
          {list('proxyServerNameserver', '代理节点域名解析')}
          {list('directNameserver', '直连域名解析', '留空则使用主 DNS')}
          {list('fallback', '后备 DNS', '一般无需填写')}
          {list('fakeIpFilter', 'Fake-IP 过滤', '这些域名返回真实 IP')}
          <Field label="按域名指定 DNS" hint="每行一条：geosite:cn = 223.5.5.5, 119.29.29.29" className="col-span-2 max-md:col-span-1">
            <Textarea rows={3} value={policy} onChange={(e) => setPolicy(e.target.value)} />
          </Field>
          <div className="col-span-2 flex flex-wrap gap-5 max-md:col-span-1">
            {(
              [
                ['respectRules', '遵循分流规则解析'],
                ['useHosts', '使用 hosts'],
                ['useSystemHosts', '使用系统 hosts'],
              ] as const
            ).map(([k, t]) => (
              <label key={k} className="flex items-center gap-2 text-[13px]">
                <Switch checked={d[k]} onChange={(v) => setD({ ...d, [k]: v })} />
                {t}
              </label>
            ))}
          </div>
        </div>
      </div>
    </Dialog>
  );
}

// ===== 备份 =====
function Backup({ settings }: { settings: S }) {
  const { backend, toast, patchSettings } = useApp.getState();
  const [files, setFiles] = useState<string[] | null>(null);
  const [busy, setBusy] = useState('');
  const [confirm, setConfirm] = useState<string | null>(null);
  const tauri = backend?.kind === 'tauri';
  const run = async (key: string, fn: () => Promise<unknown>, ok: string) => {
    setBusy(key);
    try {
      await fn();
      toast('success', ok);
    } catch (e) {
      toast('error', String(e));
    } finally {
      setBusy('');
    }
  };
  const list = () => run('list', async () => setFiles(await backend!.webdavList()), '已刷新备份列表');
  const fmt = (n: string) => {
    const t = +(n.match(/auraclash-(\d+)/)?.[1] ?? 0);
    return t ? new Date(t * 1000).toLocaleString('zh-CN', { hour12: false }) : n;
  };
  return (
    <>
      <div className="grid grid-cols-3 gap-2 px-4 py-3 max-md:grid-cols-1">
        <Field label="WebDAV 地址">
          <CommitInput value={settings.webdav.url} placeholder="https://dav.jianguoyun.com/dav/" onCommit={(v) => void patchSettings({ webdav: { ...settings.webdav, url: v.trim() } })} />
        </Field>
        <Field label="用户名">
          <CommitInput value={settings.webdav.username} onCommit={(v) => void patchSettings({ webdav: { ...settings.webdav, username: v } })} />
        </Field>
        <Field label="密码 / 应用密码">
          <CommitInput type="password" value={settings.webdav.password} onCommit={(v) => void patchSettings({ webdav: { ...settings.webdav, password: v } })} />
        </Field>
      </div>
      <Row title="云端备份" desc="备份订阅、扩展、AuraSub 与全部设置到 WebDAV 的 auraclash/ 目录">
        <Button size="sm" icon={<Cloud className="size-3.5" />} loading={busy === 'up'} disabled={!settings.webdav.url} onClick={() => void run('up', async () => toast('info', `已上传 ${await backend!.webdavBackup()}`), '备份完成').then(list)}>
          立即备份
        </Button>
        <Button size="sm" variant="ghost" icon={<RefreshCw className="size-3.5" />} loading={busy === 'list'} disabled={!settings.webdav.url} onClick={() => void list()}>
          查看备份
        </Button>
      </Row>
      {files && (
        <div className="space-y-1 px-4 py-3">
          {files.length === 0 && <div className="text-center text-xs text-subtle">云端还没有备份</div>}
          {files.map((f) => (
            <div key={f} className="flex items-center gap-2 rounded-lg bg-surface-2 px-3 py-1.5 text-xs">
              <span className="min-w-0 flex-1 truncate">
                {fmt(f)} <span className="text-subtle">· {f.replace(/^auraclash-\d+-|\.zip$/g, '')}</span>
              </span>
              <Button size="xs" variant="soft" onClick={() => setConfirm(f)}>
                恢复
              </Button>
              <IconButton label="删除" className="size-6 hover:text-bad" onClick={() => void run('del', () => backend!.webdavDelete(f), '已删除').then(list)}>
                <Trash2 className="size-3" />
              </IconButton>
            </div>
          ))}
        </div>
      )}
      <Row title="本地备份" desc="导出为 .zip 文件，或从 .zip 恢复">
        <Button
          size="sm"
          icon={<Download className="size-3.5" />}
          disabled={!tauri}
          onClick={async () => {
            const { save } = await import('@tauri-apps/plugin-dialog');
            const path = await save({ defaultPath: `auraclash-backup-${new Date().toISOString().slice(0, 10)}.zip`, filters: [{ name: '备份', extensions: ['zip'] }] });
            if (path) void run('local', () => backend!.backupLocal(path), '本地备份已保存');
          }}
        >
          导出
        </Button>
        <Button
          size="sm"
          icon={<Upload className="size-3.5" />}
          disabled={!tauri}
          onClick={async () => {
            const { open } = await import('@tauri-apps/plugin-dialog');
            const path = await open({ multiple: false, filters: [{ name: '备份', extensions: ['zip'] }] });
            if (typeof path === 'string') setConfirm(`local:${path}`);
          }}
        >
          导入
        </Button>
      </Row>
      <Dialog
        open={!!confirm}
        onOpenChange={(v) => !v && setConfirm(null)}
        title="恢复备份？"
        desc="当前的订阅、扩展与设置会被备份内容覆盖，内核将自动重启"
        footer={
          <>
            <Button onClick={() => setConfirm(null)}>取消</Button>
            <Button
              variant="primary"
              loading={busy === 'restore'}
              onClick={() => {
                const c = confirm!;
                setConfirm(null);
                void run('restore', () => (c.startsWith('local:') ? backend!.restoreLocal(c.slice(6)) : backend!.webdavRestore(c)), '已恢复备份').then(() => {
                  void useApp.getState().refreshProfiles();
                  void useApp.getState().refreshProxies();
                });
              }}
            >
              恢复
            </Button>
          </>
        }
      >
        <p className="text-[13px] text-muted">{confirm?.startsWith('local:') ? confirm.slice(6) : confirm && fmt(confirm)}</p>
      </Dialog>
    </>
  );
}

// ===== 检查更新 =====
function UpdateRow() {
  const info = useApp((s) => s.info);
  const settings = useApp((s) => s.settings);
  const { backend, toast, patchSettings } = useApp.getState();
  const [state, setState] = useState<{ phase: 'idle' | 'checking' | 'available' | 'downloading'; version?: string; notes?: string; progress?: number }>({ phase: 'idle' });
  const check = async () => {
    if (backend?.kind !== 'tauri') return toast('info', '浏览器预览不支持在线更新');
    setState({ phase: 'checking' });
    try {
      const { check } = await import('@tauri-apps/plugin-updater');
      const u = await check();
      if (!u) {
        toast('success', '已是最新版本');
        setState({ phase: 'idle' });
        return;
      }
      setState({ phase: 'available', version: u.version, notes: u.body });
    } catch (e) {
      toast('error', `检查更新失败：${e}`);
      setState({ phase: 'idle' });
    }
  };
  const install = async () => {
    const { check } = await import('@tauri-apps/plugin-updater');
    const { relaunch } = await import('@tauri-apps/plugin-process');
    const u = await check();
    if (!u) return;
    let total = 0;
    let got = 0;
    setState((s) => ({ ...s, phase: 'downloading', progress: 0 }));
    await u.downloadAndInstall((e) => {
      if (e.event === 'Started') total = e.data.contentLength ?? 0;
      if (e.event === 'Progress') {
        got += e.data.chunkLength;
        setState((s) => ({ ...s, progress: total ? got / total : 0 }));
      }
    });
    await relaunch();
  };
  return (
    <>
      <Row title={`AuraClash ${info?.appVersion ?? ''}`} desc="基于 mihomo 内核的开源代理客户端 · GPL-3.0">
        <label className="flex items-center gap-2 text-xs text-muted">
          <Switch checked={!!settings?.autoCheckUpdate} onChange={(v) => void patchSettings({ autoCheckUpdate: v })} />
          自动检查
        </label>
        <Button size="sm" loading={state.phase === 'checking'} icon={<RefreshCw className="size-3.5" />} onClick={() => void check()}>
          检查更新
        </Button>
      </Row>
      {state.phase === 'available' || state.phase === 'downloading' ? (
        <div className="space-y-2 px-4 py-3">
          <div className="text-[13px] font-medium">新版本 {state.version}</div>
          {state.notes && <div className="max-h-32 overflow-auto text-xs whitespace-pre-wrap text-muted">{state.notes}</div>}
          <Button size="sm" variant="primary" loading={state.phase === 'downloading'} onClick={() => void install()}>
            {state.phase === 'downloading' ? `下载中 ${Math.round((state.progress ?? 0) * 100)}%` : '下载并重启安装'}
          </Button>
        </div>
      ) : null}
    </>
  );
}

export function Settings() {
  const settings = useApp((s) => s.settings);
  const info = useApp((s) => s.info);
  const status = useApp((s) => s.status);
  const coreBusy = useApp((s) => s.coreBusy);
  const focus = useApp((s) => s.settingsFocus);
  useEffect(() => {
    if (focus !== 'net' || !settings || !info) return;
    document.getElementById('settings-net')?.scrollIntoView({ block: 'start' });
    useApp.setState({ settingsFocus: null });
  }, [focus, settings, info]);
  const { patchSettings, backend, toast } = useApp.getState();
  const [restarting, setRestarting] = useState(false);
  const [log, setLog] = useState<string | null>(null);
  const [granting, setGranting] = useState(false);
  const [dialog, setDialog] = useState<'' | 'tun' | 'dns' | 'pac' | 'css' | 'nic'>('');
  const [pac, setPac] = useState('');
  const [css, setCss] = useState('');
  const [nics, setNics] = useState<NetInterface[]>([]);
  const [newUi, setNewUi] = useState('');
  const account = useApp((s) => s.account);
  if (!settings || !info) return null;
  const set = (patch: Partial<S>) => void patchSettings(patch);
  const isMac = info.platform === 'macos';
  const isWin = info.platform === 'windows';
  const copyEnv = async (shell: string) => {
    const cmd = await backend!.envCommand(shell);
    await navigator.clipboard.writeText(cmd);
    toast('success', '已复制到剪贴板');
  };
  const openUi = (tpl: string) => {
    const url = tpl.replace(/%host/g, '127.0.0.1').replace(/%port/g, String(settings.controllerPort)).replace(/%secret/g, encodeURIComponent(info.secret));
    window.open(url, '_blank');
  };

  return (
    <>
      <PageHeader title="设置" />
      <div className="flex gap-8">
        <nav className="sticky top-0 hidden w-36 shrink-0 self-start lg:block" aria-label="设置分区">
          {SECTIONS.filter(([id]) => id !== 'account' || account?.enabled).map(([id, label]) => (
            <button key={id} onClick={() => document.getElementById(`settings-${id}`)?.scrollIntoView({ behavior: 'smooth' })} className="block h-8 w-full rounded-lg px-2.5 text-left text-[13px] text-muted transition-colors hover:bg-surface-2 hover:text-fg">
              {label}
            </button>
          ))}
        </nav>
        <div className="min-w-0 max-w-3xl flex-1 space-y-6">
          {account?.enabled && (
            <Section id="account" title="账号">
              <AccountRows />
            </Section>
          )}
          <Section id="net" title="网络接管">
            <Row title="接管方式" desc="系统代理仅接管支持代理的应用；TUN 通过虚拟网卡接管流量">
              <ConnectionModeSelector compact className="w-80 max-sm:w-full" />
            </Row>
            <Row title="连接状态监测">
              <Badge tone="good">自动监测</Badge>
            </Row>
            <Row title="PAC 模式" desc="系统代理改为自动配置脚本（PAC），由脚本决定哪些网址走代理">
              <Button size="sm" variant="ghost" onClick={() => { setPac(settings.pacScript); setDialog('pac'); }}>
                编辑脚本
              </Button>
              <Switch checked={settings.pacEnabled} onChange={(v) => set({ pacEnabled: v })} />
            </Row>
            <Row title="系统代理绕过" desc="这些地址不经过代理，用逗号或分号分隔">
              <CommitInput value={settings.proxyBypass} onCommit={(v) => set({ proxyBypass: v })} className="w-80 font-mono text-xs max-sm:w-full" />
            </Row>
            <Row
              title={<span className="flex items-center gap-2">虚拟网卡（TUN）{!info.tunPermission && info.platform !== 'android' && <Badge tone="warn">未授权</Badge>}</span>}
              desc={
                isWin && !info.tunPermission
                  ? '需要管理员权限，请以管理员身份重启后连接'
                  : isWin
                    ? '当前已是管理员，虚拟网卡可以接管全部流量'
                    : '创建虚拟网卡接管全部流量，需要管理员权限'
              }
            >
              {!info.tunPermission && info.platform !== 'android' && isWin && (
                <Button
                  size="sm"
                  variant="soft"
                  loading={granting}
                  icon={<ShieldAlert className="size-3.5" />}
                  onClick={async () => {
                    setGranting(true);
                    try {
                      await backend!.restartAsAdmin();
                    } catch (e) {
                      toast('error', String(e));
                      setGranting(false);
                    }
                  }}
                >
                  以管理员重启
                </Button>
              )}
              {!info.tunPermission && info.platform !== 'android' && !isWin && (
                <Button
                  size="sm"
                  variant="soft"
                  loading={granting}
                  icon={<ShieldAlert className="size-3.5" />}
                  onClick={async () => {
                    setGranting(true);
                    try {
                      const ok = await backend!.grantTunPermission();
                      toast(ok ? 'success' : 'error', ok ? '已授权，TUN 可以使用了' : '授权未生效');
                      useApp.setState({ info: await backend!.runtimeInfo() });
                    } catch (e) {
                      toast('error', String(e));
                    } finally {
                      setGranting(false);
                    }
                  }}
                >
                  授权
                </Button>
              )}
              <IconButton label="TUN 高级设置" onClick={() => setDialog('tun')}>
                <SlidersHorizontal className="size-4" />
              </IconButton>
            </Row>
            <Row title="TUN 协议栈" desc="Mixed 兼顾性能与兼容性；遇到问题可尝试 gVisor">
              <Segmented size="sm" value={settings.tunStack} onChange={(v) => set({ tunStack: v })} options={[{ value: 'mixed', label: 'Mixed' }, { value: 'system', label: 'System' }, { value: 'gvisor', label: 'gVisor' }]} />
            </Row>
            <Row title="局域网共享" desc="允许同一局域网的其他设备使用本机代理">
              <Button size="sm" variant="ghost" icon={<Network className="size-3.5" />} onClick={async () => { setNics(await backend!.networkInterfaces()); setDialog('nic'); }}>
                本机网卡
              </Button>
              <Switch checked={settings.allowLan} onChange={(v) => set({ allowLan: v })} />
            </Row>
            <Row title="IPv6">
              <Switch checked={settings.ipv6} onChange={(v) => set({ ipv6: v })} />
            </Row>
          </Section>

          <Section id="core" title="内核与端口">
            <Row
              title={<span className="flex items-center gap-2">mihomo {status.version ?? ''}<Badge tone={status.running ? 'good' : 'bad'}>{status.running ? '运行中' : status.starting ? '启动中' : '已停止'}</Badge></span>}
              desc={status.error ? <span className="text-bad">{status.error}</span> : 'AuraCore = mihomo + AuraClash 扩展 API'}
            >
              <Switch checked={status.running} disabled={coreBusy || status.starting} label="内核运行" onChange={() => void useApp.getState().toggleCore()} />
              <Button size="sm" icon={<ScrollText className="size-3.5" />} onClick={async () => setLog(await backend!.coreLog())}>
                内核日志
              </Button>
              <Button
                size="sm"
                loading={restarting}
                icon={<RefreshCw className="size-3.5" />}
                onClick={async () => {
                  setRestarting(true);
                  try {
                    useApp.setState({ status: await backend!.restartCore() });
                    toast('success', '内核已重启');
                    void useApp.getState().refreshProxies();
                  } catch (e) {
                    toast('error', String(e));
                  } finally {
                    setRestarting(false);
                  }
                }}
              >
                重启
              </Button>
            </Row>
            <Row title="混合代理端口" desc="HTTP 与 SOCKS5 共用；端口被占用时启动会自动换到附近可用端口">
              <CommitInput value={settings.mixedPort} onCommit={(v) => set({ mixedPort: +v })} validate={port} className="w-24 font-mono" />
            </Row>
            <Row title="独立端口" desc="0 表示不开启。Redir / TProxy 仅用于 Linux/macOS 透明代理">
              {(
                [
                  ['socksPort', 'SOCKS'],
                  ['httpPort', 'HTTP'],
                  ...(isWin ? [] : ([['redirPort', 'Redir'], ['tproxyPort', 'TProxy']] as const)),
                ] as const
              ).map(([k, l]) => (
                <label key={k} className="flex items-center gap-1.5 text-xs text-muted">
                  {l}
                  <CommitInput value={settings[k]} onCommit={(v) => set({ [k]: +v } as Partial<S>)} validate={portOrZero} className="w-20 font-mono" />
                </label>
              ))}
            </Row>
            <Row title="控制器端口" desc="仅监听 127.0.0.1，带随机密钥鉴权（左：mihomo 控制器，右：AuraCore 扩展 API）">
              <CommitInput value={settings.controllerPort} onCommit={(v) => set({ controllerPort: +v })} validate={port} className="w-24 font-mono" />
              <CommitInput value={settings.auraPort} onCommit={(v) => set({ auraPort: +v })} validate={port} className="w-24 font-mono" />
            </Row>
            <Row title="统一延迟" desc="测速时去掉握手耗时，不同协议的延迟可直接比较">
              <Switch checked={settings.unifiedDelay} onChange={(v) => set({ unifiedDelay: v })} />
            </Row>
            <Row title="TCP 并发" desc="域名解析出多个 IP 时并发连接，取最快者">
              <Switch checked={settings.tcpConcurrent} onChange={(v) => set({ tcpConcurrent: v })} />
            </Row>
            <Row title="进程识别" desc="记录每个连接的发起进程，用于应用流量统计与按进程分流">
              <Switch checked={settings.processLookup} onChange={(v) => set({ processLookup: v })} />
            </Row>
            <Row title={<span className="flex items-center gap-2">DNS 覆写{settings.dns.enabled && <Badge tone="accent">已启用</Badge>}</span>} desc="用自定义 DNS 设置替换订阅中的 dns 段">
              <Button size="sm" onClick={() => setDialog('dns')}>
                配置
              </Button>
            </Row>
            <Row title="日志级别">
              <Select value={settings.logLevel} onChange={(e) => set({ logLevel: e.target.value })} className="w-32">
                {['debug', 'info', 'warning', 'error', 'silent'].map((l) => (
                  <option key={l}>{l}</option>
                ))}
              </Select>
            </Row>
            <Row title="GEO 数据库" desc="GeoIP / GeoSite 规则数据">
              <Button size="sm" onClick={async () => { try { await backend!.updateGeo(); toast('success', 'GEO 数据库已更新'); } catch (e) { toast('error', String(e)); } }}>
                立即更新
              </Button>
              <Button size="sm" variant="ghost" onClick={async () => { await backend!.flushFakeIP(); toast('success', '已清空 Fake-IP 缓存'); }}>
                清空 Fake-IP
              </Button>
            </Row>
          </Section>

          <Section id="sub" title="订阅与测速">
            <Row title="自动更新间隔" desc="单个订阅可在「订阅选项」中单独设置">
              <Select value={settings.profileUpdateMinutes} onChange={(e) => set({ profileUpdateMinutes: +e.target.value })} className="w-32">
                {[[0, '不自动更新'], [180, '3 小时'], [360, '6 小时'], [720, '12 小时'], [1440, '24 小时']].map(([v, l]) => (
                  <option key={v} value={v}>{l}</option>
                ))}
              </Select>
            </Row>
            <Row title="订阅 User-Agent" desc="留空使用默认值（clash.meta mihomo）">
              <CommitInput value={settings.subUserAgent} onCommit={(v) => set({ subUserAgent: v.trim() })} placeholder="clash.meta" className="w-64 font-mono text-xs max-sm:w-full" />
            </Row>
            <Row title="测速地址">
              <CommitInput value={settings.testUrl} onCommit={(v) => set({ testUrl: v })} validate={(v) => /^https?:\/\//.test(v)} className="w-72 font-mono text-xs max-sm:w-full" />
            </Row>
            <Row title="测速超时" desc="毫秒">
              <CommitInput value={settings.testTimeoutMs} onCommit={(v) => set({ testTimeoutMs: +v })} validate={(v) => /^\d+$/.test(v) && +v >= 500 && +v <= 30000} className="w-24 font-mono" />
            </Row>
            <Row title="切换节点后断开旧连接" desc="让已建立的连接立即改走新节点（如正在下载的文件会中断）">
              <Switch checked={settings.autoCloseConnections} onChange={(v) => set({ autoCloseConnections: v })} />
            </Row>
          </Section>

          <Section id="ui" title="外观">
            <Row title="主题">
              <Segmented size="sm" value={settings.theme} onChange={(v) => set({ theme: v })} options={[{ value: 'system', label: '跟随系统' }, { value: 'light', label: '浅色' }, { value: 'dark', label: '深色' }]} />
            </Row>
            <Row title="强调色">
              <div className="flex items-center gap-1.5">
                {ACCENTS.map((c) => (
                  <button
                    key={c || 'default'}
                    aria-label={c || '默认'}
                    onClick={() => set({ accent: c })}
                    className={cn('size-6 rounded-full border-2 transition-transform hover:scale-110', settings.accent === c ? 'border-fg' : 'border-transparent')}
                    style={{ background: c || 'conic-gradient(#8b8af9, #2dd4bf, #b49bfa, #8b8af9)' }}
                  />
                ))}
                <input type="color" aria-label="自定义颜色" value={settings.accent || '#6366f1'} onChange={(e) => set({ accent: e.target.value })} className="size-6 cursor-pointer rounded-full border-0 bg-transparent p-0" />
              </div>
            </Row>
            <Row title="自定义 CSS" desc="注入到界面的样式，可覆盖任意颜色、字体与布局">
              <Button size="sm" onClick={() => { setCss(settings.customCss); setDialog('css'); }}>
                编辑
              </Button>
            </Row>
          </Section>

          <Section id="tray" title="托盘与行为">
            {isMac && (
              <Row title="菜单栏显示网速">
                <Switch checked={settings.traySpeed} onChange={(v) => set({ traySpeed: v })} />
              </Row>
            )}
            <Row title="托盘显示策略组" desc="在托盘菜单中直接切换各策略组的节点并测速">
              <Switch checked={settings.trayProxyGroups} onChange={(v) => set({ trayProxyGroups: v })} />
            </Row>
            <Row title="托盘图标" desc={settings.trayIcon || '默认图标'}>
              <Button
                size="sm"
                disabled={backend?.kind !== 'tauri'}
                onClick={async () => {
                  const { open } = await import('@tauri-apps/plugin-dialog');
                  const path = await open({ multiple: false, filters: [{ name: '图片', extensions: ['png', 'ico'] }] });
                  if (typeof path === 'string') set({ trayIcon: path });
                }}
              >
                选择图片
              </Button>
              {settings.trayIcon && (
                <Button size="sm" variant="ghost" onClick={() => set({ trayIcon: '' })}>
                  恢复默认
                </Button>
              )}
            </Row>
            <Row title="开机自启">
              <Switch checked={settings.autoLaunch} onChange={(v) => set({ autoLaunch: v })} />
            </Row>
            <Row title="静默启动" desc="启动时不显示主窗口，只在托盘运行">
              <Switch checked={settings.silentStart} onChange={(v) => set({ silentStart: v })} />
            </Row>
            <Row title="关闭窗口时最小化到托盘">
              <Switch checked={settings.closeToTray} onChange={(v) => set({ closeToTray: v })} />
            </Row>
            <Row title="轻量模式" desc="关闭窗口时销毁界面以释放内存，内核与托盘继续运行；再次打开需要约 1 秒">
              <Switch checked={settings.lightweight} onChange={(v) => set({ lightweight: v })} />
            </Row>
            {isMac && (
              <Row title="隐藏 Dock 图标" desc="窗口隐藏时不在 Dock 中显示">
                <Switch checked={settings.hideDock} onChange={(v) => set({ hideDock: v })} />
              </Row>
            )}
          </Section>

          <Section id="keys" title="全局快捷键">
            <Hotkeys settings={settings} />
          </Section>

          <Section id="webui" title="外部面板">
            {settings.webUis.map((u) => (
              <div key={u} className="flex items-center gap-2 px-4 py-2.5">
                <span className="min-w-0 flex-1 truncate font-mono text-xs text-muted">{u}</span>
                <IconButton label="打开" onClick={() => openUi(u)}>
                  <ExternalLink className="size-3.5" />
                </IconButton>
                <IconButton label="删除" className="hover:text-bad" onClick={() => set({ webUis: settings.webUis.filter((x) => x !== u) })}>
                  <Trash2 className="size-3.5" />
                </IconButton>
              </div>
            ))}
            <form
              className="flex gap-2 px-4 py-3"
              onSubmit={(e) => {
                e.preventDefault();
                if (!/^https?:\/\//.test(newUi)) return toast('error', '地址需以 http(s):// 开头');
                set({ webUis: [...settings.webUis, newUi] });
                setNewUi('');
              }}
            >
              <Input value={newUi} onChange={(e) => setNewUi(e.target.value)} placeholder="https://…?hostname=%host&port=%port&secret=%secret" className="flex-1 font-mono text-xs" />
              <Button type="submit" icon={<Plus className="size-3.5" />} disabled={!newUi}>
                添加
              </Button>
            </form>
          </Section>

          <Section id="backup" title="备份与同步">
            <Backup settings={settings} />
          </Section>

          <Section id="about" title="关于">
            <UpdateRow />
            <Row title="终端代理命令" desc="复制后粘贴到终端，让命令行工具走代理">
              <Button size="sm" icon={<Copy className="size-3.5" />} onClick={() => void copyEnv(isWin ? 'powershell' : 'bash')}>
                {isWin ? 'PowerShell' : 'Bash / Zsh'}
              </Button>
              <Button size="sm" variant="ghost" onClick={() => void copyEnv(isWin ? 'cmd' : 'fish')}>
                {isWin ? 'CMD' : 'Fish'}
              </Button>
            </Row>
            <Row title="打开目录">
              {(
                [
                  ['root', '数据'],
                  ['profiles', '订阅'],
                  ['core', '内核'],
                  ['logs', '日志'],
                ] as const
              ).map(([w, l]) => (
                <Button key={w} size="sm" variant="ghost" icon={<FolderOpen className="size-3.5" />} onClick={() => void backend!.openDir(w)}>
                  {l}
                </Button>
              ))}
            </Row>
            <Row title="控制器密钥" desc="外部面板连接时使用">
              <Button size="sm" variant="ghost" icon={<KeyRound className="size-3.5" />} onClick={() => { void navigator.clipboard.writeText(info.secret); toast('info', '已复制密钥'); }}>
                复制
              </Button>
            </Row>
            <div className="px-4 py-3 font-mono text-[11px] break-all text-subtle">{info.dataDir}</div>
          </Section>
        </div>
      </div>

      <Dialog open={log !== null} onOpenChange={(v) => !v && setLog(null)} title="内核日志" wide>
        <pre className="selectable max-h-[60vh] overflow-auto rounded-lg bg-surface-2 p-3 font-mono text-[11px] leading-relaxed whitespace-pre-wrap">{log || '（空）'}</pre>
      </Dialog>
      <TunDialog open={dialog === 'tun'} onOpenChange={(v) => !v && setDialog('')} value={settings.tun} />
      <DnsDialog open={dialog === 'dns'} onOpenChange={(v) => !v && setDialog('')} value={settings.dns} />
      <Dialog
        open={dialog === 'pac' || dialog === 'css'}
        onOpenChange={(v) => !v && setDialog('')}
        wide
        title={dialog === 'pac' ? 'PAC 脚本' : '自定义 CSS'}
        desc={dialog === 'pac' ? '可用占位符：%proxy_host%、%mixed_port%；保存后系统通过 http://127.0.0.1:' + (settings.controllerPort + 2) + '/pac 读取' : '例如 :root { --radius-card: 6px } 或 .dark { --bg: #000 }'}
        footer={
          <>
            {dialog === 'pac' && (
              <Button icon={<RotateCcw className="size-3.5" />} onClick={() => setPac('function FindProxyForURL(url, host) {\n  return "PROXY %proxy_host%:%mixed_port%; SOCKS5 %proxy_host%:%mixed_port%; DIRECT;";\n}\n')}>
                恢复默认
              </Button>
            )}
            <Button onClick={() => setDialog('')}>取消</Button>
            <Button
              variant="primary"
              onClick={() => {
                set(dialog === 'pac' ? { pacScript: pac } : { customCss: css });
                setDialog('');
              }}
            >
              保存
            </Button>
          </>
        }
      >
        <div className="h-[44vh] overflow-hidden rounded-lg border border-line-strong">
          <Suspense fallback={null}>
            <CodeEditor value={dialog === 'pac' ? pac : css} onChange={dialog === 'pac' ? setPac : setCss} language="javascript" />
          </Suspense>
        </div>
      </Dialog>
      <Dialog open={dialog === 'nic'} onOpenChange={(v) => !v && setDialog('')} title="本机网卡" desc="局域网设备可通过以下地址与混合端口使用代理（需开启局域网共享）">
        <div className="space-y-1">
          {nics.map((n, i) => (
            <div key={i} className="flex items-center gap-3 rounded-lg bg-surface-2 px-3 py-2 text-xs">
              <span className="w-16 shrink-0 font-mono text-muted">{n.name}</span>
              <span className="selectable min-w-0 flex-1 truncate font-mono">{n.address}</span>
              {n.loopback && <Badge>回环</Badge>}
              {n.ipv6 && <Badge>IPv6</Badge>}
              <IconButton label="复制代理地址" className="size-6" onClick={() => { void navigator.clipboard.writeText(n.ipv6 ? `[${n.address}]:${settings.mixedPort}` : `${n.address}:${settings.mixedPort}`); toast('info', '已复制'); }}>
                <Copy className="size-3" />
              </IconButton>
            </div>
          ))}
        </div>
      </Dialog>
    </>
  );
}
