// 设置页的账号部分：套餐、流量、登录信息、设备

import { useEffect, useState, type ReactNode } from 'react';
import { ExternalLink, Gift, KeyRound, LogOut, Mail, MonitorSmartphone, Network, Plus, RefreshCw, Trash2 } from 'lucide-react';
import { useApp } from '../../store/app';
import { Badge, Button, cn, Dialog, IconButton } from '../ui';
import { formatBytes, formatRelative } from '../../lib/format';
import { openExternal } from '../../lib/external';
import { commandError, osLabel } from '../../lib/account';
import { EmailDialog, PasswordDialog, RedeemDialog } from './dialogs';
import { hasQuota, QuotaBar } from './traffic';
import type { AccountDevice, AccountLink, AccountStatus, WebTarget } from '../../lib/types';

export const SUBSCRIPTION_LABEL: Record<string, string> = {
  none: '没有套餐',
  active: '使用中',
  expiring: '即将到期',
  expired: '已到期',
  disabled: '已停用',
};

export const useFeature = (name: string) => useApp((s) => !!s.account?.me?.features?.includes(name));

/** 打开用户中心、购买页：后台支持时打开就是登录状态 */
export function useWebPage(): [WebTarget | null, (target: WebTarget) => Promise<void>] {
  const backend = useApp((s) => s.backend);
  const toast = useApp((s) => s.toast);
  const [busy, setBusy] = useState<WebTarget | null>(null);
  const open = async (target: WebTarget) => {
    if (!backend || busy) return;
    setBusy(target);
    try {
      await openExternal(await backend.accountWebUrl(target));
    } catch (e) {
      toast('error', commandError(e).message);
    } finally {
      setBusy(null);
    }
  };
  return [busy, open];
}

export function endpointHost(endpoint?: string | null): string {
  if (!endpoint) return '';
  try {
    return new URL(endpoint).host;
  } catch {
    return '';
  }
}

function Row({ title, desc, children }: { title: ReactNode; desc?: ReactNode; children?: ReactNode }) {
  return (
    <div className="flex items-center justify-between gap-6 px-4 py-3 max-sm:flex-col max-sm:items-stretch max-sm:gap-2">
      <div className="min-w-0">
        <div className="text-[13px]">{title}</div>
        {desc && <div className="mt-0.5 text-xs text-muted">{desc}</div>}
      </div>
      {children && <div className="flex shrink-0 flex-wrap items-center gap-2">{children}</div>}
    </div>
  );
}

const date = (at: number) => new Date(at * 1000).toLocaleDateString();

function subscriptionDesc(account: AccountStatus): string {
  const sub = account.me!.subscription;
  const expiry = sub.expiresAt ? `到期 ${date(sub.expiresAt)}` : sub.status === 'none' ? '购买或兑换后，订阅会自动导入' : '不限到期时间';
  if (!account.offline) return expiry;
  return ['暂时连不上账号服务，显示的是上次的数据', sub.expiresAt ? expiry : '', account.usableUntil ? `离线可用至 ${new Date(account.usableUntil * 1000).toLocaleString()}` : ''].filter(Boolean).join(' · ');
}

export function AccountRows() {
  const account = useApp((s) => s.account);
  const backend = useApp((s) => s.backend);
  const setAccount = useApp((s) => s.setAccount);
  const toast = useApp((s) => s.toast);
  const canPassword = useFeature('password');
  const canEmail = useFeature('email');
  const canRedeem = useFeature('redeem');
  const [opening, openPage] = useWebPage();
  const [dialog, setDialog] = useState<'logout' | 'password' | 'email' | 'redeem' | null>(null);
  const [busy, setBusy] = useState<'refresh' | 'logout' | 'verify' | null>(null);
  const me = account?.me;
  if (!me || !backend) return null;
  const sub = me.subscription;
  const close = () => setDialog(null);
  const refresh = async () => {
    setBusy('refresh');
    try {
      const status = await backend.accountRefresh();
      setAccount(status);
      if (status.loggedIn && status.lastError) toast('error', status.lastError);
    } catch (e) {
      toast('error', commandError(e).message);
    } finally {
      setBusy(null);
    }
  };
  const logout = async () => {
    setBusy('logout');
    try {
      setAccount(await backend.accountLogout());
    } catch (e) {
      toast('error', commandError(e).message);
      setBusy(null);
    }
  };
  const verify = async () => {
    setBusy('verify');
    try {
      toast('success', await backend.accountSendVerifyMail());
    } catch (e) {
      toast('error', commandError(e).message);
    } finally {
      setBusy(null);
    }
  };
  const host = endpointHost(account.endpoint);
  return (
    <>
      <Row title={<span className="flex items-center gap-2"><span className="font-medium">{me.member.username}</span>{host && <span className="text-xs font-normal text-subtle">{host}</span>}</span>} desc={account.offline ? '离线' : '已登录'}>
        <Button size="sm" variant="ghost" icon={<ExternalLink className="size-3.5" />} loading={opening === 'member'} onClick={() => void openPage('member')}>用户中心</Button>
        <Button size="sm" variant="ghost" icon={<LogOut className="size-3.5" />} onClick={() => setDialog('logout')}>退出登录</Button>
      </Row>
      <Row
        title={<span className="flex items-center gap-2">{sub.plan?.name || '订阅'}<Badge tone={sub.status === 'active' ? 'good' : sub.status === 'none' ? 'neutral' : 'warn'}>{SUBSCRIPTION_LABEL[sub.status] ?? sub.status}</Badge></span>}
        desc={subscriptionDesc(account)}
      >
        <Button size="sm" variant="ghost" icon={<RefreshCw className="size-3.5" />} loading={busy === 'refresh'} onClick={() => void refresh()}>刷新</Button>
        {canRedeem && <Button size="sm" variant="ghost" icon={<Gift className="size-3.5" />} onClick={() => setDialog('redeem')}>兑换卡密</Button>}
        <Button size="sm" loading={opening === 'shop'} onClick={() => void openPage('shop')}>{sub.status === 'none' ? '购买套餐' : '续费'}</Button>
      </Row>
      {/* 名额满、没激活时下面的设备一行会说明，不重复 */}
      {account.accessBlock && !['limit_reached', 'activation_required'].includes(me.device?.status ?? '') && <div role="alert" className="px-4 py-2.5 text-xs text-bad">账号订阅现在不能用：{account.accessBlock}</div>}
      {account.syncError && me.device?.status !== 'limit_reached' && <div role="alert" className="px-4 py-2.5 text-xs text-bad">订阅导入失败：{account.syncError}</div>}
      {hasQuota(account.traffic) && (
        <div className="grid gap-x-8 gap-y-3 px-4 py-3 sm:grid-cols-2">
          <QuotaBar label="今日流量" period={account.traffic.day} />
          <QuotaBar label="本月流量" period={account.traffic.month} />
        </div>
      )}
      {(canEmail || me.member.email) && (
        <Row
          title={<span className="flex items-center gap-2">邮箱{me.member.email && <Badge tone={me.member.emailVerified ? 'good' : 'warn'}>{me.member.emailVerified ? '已验证' : '未验证'}</Badge>}</span>}
          desc={me.member.email || '没有绑定，忘记密码时无法自助找回'}
        >
          {canEmail && me.member.email && !me.member.emailVerified && <Button size="sm" variant="ghost" loading={busy === 'verify'} onClick={() => void verify()}>重发验证邮件</Button>}
          {canEmail && <Button size="sm" variant="ghost" icon={<Mail className="size-3.5" />} onClick={() => setDialog('email')}>{me.member.email ? '更换' : '绑定邮箱'}</Button>}
        </Row>
      )}
      {canPassword && (
        <Row title="密码" desc="修改后，其他设备和网页上的登录会全部退出">
          <Button size="sm" variant="ghost" icon={<KeyRound className="size-3.5" />} onClick={() => setDialog('password')}>修改密码</Button>
        </Row>
      )}
      {me.device && <AccountDevices />}
      <PasswordDialog open={dialog === 'password'} onClose={close} />
      <EmailDialog open={dialog === 'email'} onClose={close} />
      <RedeemDialog open={dialog === 'redeem'} onClose={close} />
      <Dialog
        open={dialog === 'logout'}
        onOpenChange={(v) => !v && close()}
        title="退出登录？"
        desc="会停止内核、关闭系统代理，并移除这个账号的订阅。之后重新登录即可恢复。"
        footer={
          <>
            <Button onClick={close}>取消</Button>
            <Button variant="danger" loading={busy === 'logout'} onClick={() => void logout()}>退出登录</Button>
          </>
        }
      >
        <p className="text-[13px] text-muted">账号本身、已购买的套餐和设备名额不受影响。</p>
      </Dialog>
    </>
  );
}

const DEVICE_LABEL: Record<string, string> = { active: '已激活', activation_required: '待激活', limit_reached: '设备名额已满', revoked: '已移除' };

function deviceName(d: AccountDevice): string {
  return d.name || (d.os ? `${osLabel(d.os)} 设备` : d.deviceId.slice(0, 12));
}

/** 名额满时选一条发给其他客户端的设备链接，让给本机 */
export function ReplaceLinkDialog({ open, onClose, links }: { open: boolean; onClose: () => void; links: AccountLink[] }) {
  const backend = useApp((s) => s.backend);
  const setAccount = useApp((s) => s.setAccount);
  const toast = useApp((s) => s.toast);
  const [choice, setChoice] = useState('');
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState('');
  useEffect(() => {
    if (!open) return;
    setError('');
    setChoice(links.find((l) => !l.used)?.id ?? '');
  }, [open]); // eslint-disable-line react-hooks/exhaustive-deps
  const submit = async () => {
    if (!backend || !choice) return;
    setBusy(true);
    setError('');
    try {
      setAccount(await backend.accountActivate(choice));
      toast('success', '本设备已激活');
      onClose();
    } catch (e) {
      setError(commandError(e).message);
    } finally {
      setBusy(false);
    }
  };
  const picked = links.find((l) => l.id === choice);
  return (
    <Dialog
      open={open}
      onOpenChange={(v) => !v && onClose()}
      title="设备名额已满"
      desc="选一条给其他客户端用的设备链接，让给本设备"
      footer={
        <>
          <Button variant="ghost" onClick={onClose}>取消</Button>
          <Button variant="primary" loading={busy} disabled={!choice} onClick={() => void submit()}>让给本设备</Button>
        </>
      }
    >
      {links.length === 0 ? (
        <p className="text-[13px] text-muted">名额都被其他 AuraClash 设备占用了。请在下面的设备列表里移除不用的设备，或者联系客服增加设备数。</p>
      ) : (
        <div className="space-y-2">
          {links.map((l) => (
            <label key={l.id} className={cn('flex cursor-pointer gap-3 rounded-xl border p-3 transition-colors', choice === l.id ? 'border-accent bg-accent-soft' : 'border-line hover:bg-surface-2')}>
              <input type="radio" name="replace-link" className="mt-1 accent-[var(--accent)]" checked={choice === l.id} onChange={() => setChoice(l.id)} />
              <div className="min-w-0">
                <div className="text-[13px] font-medium">{l.name}</div>
                <div className="mt-0.5 text-xs text-muted">{l.used ? [l.device || '有设备在用', l.lastSeenAt ? `${formatRelative(l.lastSeenAt)}更新过` : ''].filter(Boolean).join(' · ') : '还没有设备用过'}</div>
              </div>
            </label>
          ))}
          {picked?.used && <p className="text-xs text-warn">这条链接现在的设备会马上停用，需要重新导入别的链接。24 小时内只能这样换一次。</p>}
          {picked && !picked.used && <p className="text-xs text-muted">原来的链接会失效。如果已经发给别人但还没导入，需要换一条给对方。</p>}
        </div>
      )}
      {error && <p role="alert" className="mt-3 text-xs text-bad">{error}</p>}
    </Dialog>
  );
}

export function AccountDevices() {
  const backend = useApp((s) => s.backend);
  const account = useApp((s) => s.account);
  const setAccount = useApp((s) => s.setAccount);
  const toast = useApp((s) => s.toast);
  const canReplace = useFeature('device_replace');
  const [devices, setDevices] = useState<AccountDevice[]>([]);
  const [links, setLinks] = useState<AccountLink[]>([]);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState('');
  const [selected, setSelected] = useState<AccountDevice | null>(null);
  const [replacing, setReplacing] = useState(false);
  const device = account?.me?.device;
  const load = async () => {
    if (!backend) return;
    const r = await backend.accountDevices();
    setDevices(r.devices);
    setLinks(r.links ?? []);
    setError('');
  };
  useEffect(() => {
    let cancelled = false;
    load().catch((e) => !cancelled && setError(commandError(e).message));
    return () => {
      cancelled = true;
    };
  }, [backend, device?.installationId, device?.status, device?.used]); // eslint-disable-line react-hooks/exhaustive-deps
  if (!backend || !device) return null;
  const run = async (action: () => Promise<AccountStatus>, done?: string) => {
    setBusy(true);
    try {
      const status = await action();
      setAccount(status);
      setSelected(null);
      if (done) toast('success', done);
      if (status.loggedIn) await load();
    } catch (e) {
      toast('error', commandError(e).message);
    } finally {
      setBusy(false);
    }
  };
  const full = device.status === 'limit_reached';
  const noPlan = !['active', 'expiring'].includes(account.me!.subscription.status);
  return (
    <>
      <Row title={`设备 ${device.used}/${device.limit}`} desc={full ? '名额已满，本设备还不能用账号订阅' : noPlan ? '开通套餐后会自动激活本设备' : (DEVICE_LABEL[device.status] ?? device.status)}>
        {full && canReplace && <Button size="sm" variant="primary" icon={<MonitorSmartphone className="size-3.5" />} onClick={() => setReplacing(true)}>选择让出名额</Button>}
        {device.status !== 'active' && !full && !noPlan && <Button size="sm" icon={<Plus className="size-3.5" />} loading={busy} onClick={() => void run(() => backend.accountActivate(), '本设备已激活')}>激活本设备</Button>}
        {/* 新后台的账号订阅不限制网络，不需要申请换网；旧后台保留 */}
        {device.status === 'active' && !canReplace && <Button size="sm" variant="ghost" icon={<Network className="size-3.5" />} loading={busy} onClick={() => void run(() => backend.accountNetworkGrant(), '已申请换网')}>申请换网</Button>}
      </Row>
      {error && <div role="alert" className="px-4 py-2 text-xs text-bad">{error}</div>}
      {devices.map((d) => (
        <Row
          key={d.id}
          title={
            <span className="flex flex-wrap items-center gap-2">
              <span className="truncate">{deviceName(d)}</span>
              {d.id === device.installationId && <Badge tone="accent">本设备</Badge>}
              {d.status !== 'active' && <Badge>{DEVICE_LABEL[d.status] ?? d.status}</Badge>}
            </span>
          }
          desc={[d.os ? osLabel(d.os) : '', d.app ? `AuraClash ${d.app}` : '', `${formatRelative(d.lastSeenAt)}活跃`, d.monthBytes ? `本月 ${formatBytes(d.monthBytes)}` : ''].filter(Boolean).join(' · ')}
        >
          {d.status === 'active' && <IconButton label="移除设备" disabled={busy} onClick={() => setSelected(d)}><Trash2 className="size-4" /></IconButton>}
        </Row>
      ))}
      <ReplaceLinkDialog open={replacing} onClose={() => setReplacing(false)} links={links} />
      <Dialog
        open={selected !== null}
        onOpenChange={(open) => !open && setSelected(null)}
        title="移除设备？"
        desc={selected?.id === device.installationId ? '会退出本设备的登录，并释放设备名额。' : '那台设备会退出登录、不能再更新订阅，并释放设备名额。'}
        footer={
          <>
            <Button onClick={() => setSelected(null)}>取消</Button>
            <Button variant="danger" loading={busy} onClick={() => selected && void run(() => backend.accountRevokeDevice(selected.id), '设备已移除')}>移除设备</Button>
          </>
        }
      >
        <p className="text-[13px] text-muted">{selected ? deviceName(selected) : ''}</p>
      </Dialog>
    </>
  );
}
