// 面板协议：上报授权对话框、上报状态与服务商公告

import { useEffect, useState } from 'react';
import { Send, ShieldCheck } from 'lucide-react';
import { useApp } from '../store/app';
import { Badge, Button, cn, Dialog } from './ui';
import { formatRelative } from '../lib/format';
import type { PanelConsent, Profile } from '../lib/types';

export const CONSENT_LABEL: Record<PanelConsent, string> = {
  '': '待选择',
  denied: '已拒绝',
  basic: '基础统计',
  full: '基础统计 + 主域名',
};

const LEVELS: { value: Exclude<PanelConsent, ''>; title: string; desc: string }[] = [
  { value: 'basic', title: '允许基础统计', desc: '每小时流量合计、使用的节点、规则分类（如 GeoSite:youtube）、发起连接的应用名称' },
  { value: 'full', title: '允许基础统计 + 主域名', desc: '在基础统计之外，附带访问最多的主域名（如 youtube.com，不含具体网址）' },
  { value: 'denied', title: '不允许', desc: '不上报任何数据，订阅功能不受影响' },
];

/** 授权说明：列出会发送与不会发送的内容 */
export function ConsentDialog({ profile, open, onOpenChange }: { profile: Profile | null; open: boolean; onOpenChange: (v: boolean) => void }) {
  const { backend, toast } = useApp.getState();
  const link = profile?.panel;
  const [choice, setChoice] = useState<Exclude<PanelConsent, ''>>('basic');
  const [busy, setBusy] = useState(false);
  useEffect(() => {
    if (link && link.consent) setChoice(link.consent as Exclude<PanelConsent, ''>);
  }, [link?.consent]); // eslint-disable-line react-hooks/exhaustive-deps
  if (!profile || !link) return null;

  const submit = async () => {
    if (!backend) return;
    setBusy(true);
    try {
      const p = await backend.setPanelConsent(profile.id, choice);
      onOpenChange(false);
      toast(choice === 'denied' || !p.panel?.lastError ? 'success' : 'error', choice === 'denied' ? '已拒绝上报' : p.panel?.lastError ? `已授权，但首次上报失败：${p.panel.lastError}` : '已授权上报');
    } catch (e) {
      toast('error', String(e));
    } finally {
      setBusy(false);
    }
  };

  return (
    <Dialog
      open={open}
      onOpenChange={onOpenChange}
      title="用量统计设置"
      desc={<>「{profile.name}」 · {link.host}</>}
      footer={
        <>
          <Button variant="ghost" onClick={() => onOpenChange(false)}>取消</Button>
          <Button variant="primary" loading={busy} onClick={submit}>保存</Button>
        </>
      }
    >
      <div className="space-y-2">
        {LEVELS.map((l) => (
          <label
            key={l.value}
            className={cn('flex cursor-pointer gap-3 rounded-xl border p-3 transition-colors', choice === l.value ? 'border-accent bg-accent-soft' : 'border-line hover:bg-surface-2')}
          >
            <input type="radio" name="consent" className="mt-1 accent-[var(--accent)]" checked={choice === l.value} onChange={() => setChoice(l.value)} />
            <div>
              <div className="text-[13px] font-medium">{l.title}</div>
              <div className="mt-0.5 text-xs text-muted">{l.desc}</div>
            </div>
          </label>
        ))}
      </div>
      <div className="mt-3 rounded-xl bg-surface-2 p-3 text-xs leading-relaxed text-muted">
        <div className="mb-1 flex items-center gap-1.5 font-medium text-fg"><ShieldCheck className="size-3.5 text-good" />始终不会发送</div>
        具体网址与页面内容、目标 IP、直连与被拦截的流量、其他订阅的流量、本机文件与账号信息。
        <div className="mt-1.5">从授权后的下一个整点开始上报经该订阅节点的流量，本小时不补报。更改授权级别后重新起算；设备 ID 按服务商单独生成。随时可在订阅卡片或「流量统计」中更改。</div>
      </div>
    </Dialog>
  );
}

/** 订阅卡片上的上报状态行 */
export function PanelStatus({ profile, onManage }: { profile: Profile; onManage: () => void }) {
  const link = profile.panel;
  const [busy, setBusy] = useState(false);
  if (!link) return null;
  const { backend, toast } = useApp.getState();
  const reporting = (link.consent === 'basic' || link.consent === 'full') && !link.paused;
  const reportNow = async () => {
    if (!backend) return;
    setBusy(true);
    try {
      await backend.reportPanel(profile.id);
      toast('success', '上报成功');
    } catch (e) {
      toast('error', String(e));
    } finally {
      setBusy(false);
    }
  };
  return (
    <div className="flex flex-wrap items-center gap-1.5 text-xs text-muted" data-testid="panel-status">
      <Send className="size-3.5" />
      <span>用量上报</span>
      <Badge tone={link.consent === '' ? 'warn' : reporting ? 'good' : 'neutral'}>{link.paused ? '已暂停' : CONSENT_LABEL[link.consent]}</Badge>
      {reporting && <span>{link.lastReportAt ? `上次 ${formatRelative(link.lastReportAt)}` : '等待首次上报'}</span>}
      {link.lastError && <span className="basis-full break-all text-bad" title={link.lastError}>· {link.lastError.slice(0, 40)}</span>}
      <div className="flex basis-full flex-wrap items-center justify-end gap-1.5">
        {reporting && <Button size="xs" variant="ghost" loading={busy} onClick={reportNow}>立即上报</Button>}
        <Button size="xs" variant="ghost" onClick={onManage}>{link.consent === '' ? '去选择' : '更改'}</Button>
      </div>
    </div>
  );
}

