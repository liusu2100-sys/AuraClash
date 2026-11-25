// 概览页的账号引导：没有套餐、名额已满、导入失败时，告诉用户下一步做什么

import { useState } from 'react';
import { Gift, MonitorSmartphone, RefreshCw, ShoppingBag } from 'lucide-react';
import { useApp } from '../../store/app';
import { Button, Card, Input } from '../ui';
import { FormMessage } from './fields';
import { useRedeem } from './dialogs';
import { ReplaceLinkDialog, useFeature, useWebPage } from './section';
import { commandError, formatRemaining } from '../../lib/account';
import type { AccountLink } from '../../lib/types';

export function AccountOnboarding({ className }: { className?: string }) {
  const account = useApp((s) => s.account);
  if (!account?.enabled || !account.loggedIn || !account.me) return null;
  const { subscription, device } = account.me;
  if (['none', 'expired'].includes(subscription.status)) return <NoPlan className={className} expired={subscription.status === 'expired'} />;
  if (device?.status === 'limit_reached') return <SlotsFull className={className} />;
  if (account.syncError) return <SyncFailed className={className} reason={account.syncError} />;
  return null;
}

function NoPlan({ className, expired }: { className?: string; expired: boolean }) {
  const canRedeem = useFeature('redeem');
  const redeem = useRedeem();
  const [opening, openPage] = useWebPage();
  const [refreshing, refresh] = useRefresh();
  return (
    <Card className={`px-4 py-4 ${className ?? ''}`} data-testid="account-onboarding">
      <div className="text-[13px] font-semibold">{expired ? '套餐已到期' : '还没有套餐'}</div>
      <p className="mt-0.5 text-xs text-muted">{expired ? '续费或兑换卡密后，订阅会自动恢复，不用重新导入。' : '购买套餐或兑换卡密后，本设备会自动激活并导入订阅。'}</p>
      <div className="mt-3 flex flex-wrap items-center gap-2">
        {canRedeem && (
          <form
            className="flex min-w-0 flex-1 basis-64 gap-2"
            onSubmit={(e) => {
              e.preventDefault();
              if (!redeem.form.busy && !redeem.form.left) redeem.submit();
            }}
          >
            <Input icon={<Gift className="size-3.5" />} value={redeem.code} onChange={(e) => redeem.setCode(e.target.value)} placeholder="输入卡密" aria-label="卡密" autoCapitalize="characters" autoCorrect="off" autoComplete="off" spellCheck={false} className="min-w-0 flex-1 font-mono" />
            <Button type="submit" loading={redeem.form.busy} disabled={redeem.form.left > 0}>{redeem.form.left > 0 ? formatRemaining(redeem.form.left) : '兑换'}</Button>
          </form>
        )}
        <Button variant="primary" icon={<ShoppingBag className="size-3.5" />} loading={opening === 'shop'} onClick={() => void openPage('shop')}>{expired ? '去续费' : '购买套餐'}</Button>
        <Button variant="ghost" icon={<RefreshCw className="size-3.5" />} loading={refreshing} onClick={() => void refresh()}>我已付款，刷新</Button>
      </div>
      {redeem.form.error && <div className="mt-2"><FormMessage tone="error">{redeem.form.error}</FormMessage></div>}
    </Card>
  );
}

function SlotsFull({ className }: { className?: string }) {
  const backend = useApp((s) => s.backend);
  const toast = useApp((s) => s.toast);
  const device = useApp((s) => s.account?.me?.device);
  const canReplace = useFeature('device_replace');
  const openAccount = useApp((s) => s.openAccountSettings);
  const [links, setLinks] = useState<AccountLink[] | null>(null);
  const choose = async () => {
    try {
      setLinks((await backend!.accountDevices()).links ?? []);
    } catch (e) {
      toast('error', commandError(e).message);
    }
  };
  return (
    <Card className={`flex flex-wrap items-center gap-3 px-4 py-4 ${className ?? ''}`} data-testid="account-onboarding">
      <MonitorSmartphone className="size-5 shrink-0 text-warn" />
      <div className="min-w-0 flex-1 basis-56">
        <div className="text-[13px] font-semibold">设备名额已满（{device?.used}/{device?.limit}）</div>
        <p className="mt-0.5 text-xs text-muted">本设备还不能用账号订阅。可以让一条给其他客户端用的链接让出名额，或者移除不用的设备。</p>
      </div>
      {canReplace && <Button variant="primary" onClick={() => void choose()}>选择让出名额</Button>}
      <Button variant="ghost" onClick={openAccount}>管理设备</Button>
      <ReplaceLinkDialog open={links !== null} onClose={() => setLinks(null)} links={links ?? []} />
    </Card>
  );
}

function SyncFailed({ className, reason }: { className?: string; reason: string }) {
  const [refreshing, refresh] = useRefresh();
  const openAccount = useApp((s) => s.openAccountSettings);
  return (
    <Card className={`flex flex-wrap items-center gap-3 px-4 py-4 ${className ?? ''}`} data-testid="account-onboarding">
      <div className="min-w-0 flex-1 basis-56">
        <div className="text-[13px] font-semibold">账号订阅没有导入</div>
        <p className="mt-0.5 text-xs break-words text-bad">{reason}</p>
      </div>
      <Button variant="primary" icon={<RefreshCw className="size-3.5" />} loading={refreshing} onClick={() => void refresh()}>重试</Button>
      <Button variant="ghost" onClick={openAccount}>账号设置</Button>
    </Card>
  );
}

function useRefresh(): [boolean, () => Promise<void>] {
  const backend = useApp((s) => s.backend);
  const setAccount = useApp((s) => s.setAccount);
  const toast = useApp((s) => s.toast);
  const [busy, setBusy] = useState(false);
  const run = async () => {
    if (!backend) return;
    setBusy(true);
    try {
      const status = await backend.accountRefresh();
      setAccount(status);
      if (status.lastError) toast('error', status.lastError);
      else if (['none', 'expired'].includes(status.me?.subscription.status ?? '')) toast('info', '还没有查到新的套餐，付款确认后再试');
    } catch (e) {
      toast('error', commandError(e).message);
    } finally {
      setBusy(false);
    }
  };
  return [busy, run];
}
