// 安全工具页的“严格隔离”：开启、状态、换节点、关闭和恢复

import { useEffect, useMemo, useState } from 'react';
import { AlertTriangle, CheckCircle2, CircleDashed, Loader2, Lock, RotateCcw, Search, ShieldCheck, XCircle } from 'lucide-react';
import { useApp } from '../../store/app';
import { Badge, Button, cn, Dialog, Input } from '../ui';
import { NodeName } from '../common';
import { connectionDuration } from '../ProxyConnection';
import { formatBytes } from '../../lib/format';
import { captureLine, formatMs, guardLine, parsePorts, proxyLine, summary, unverified, useIsolation, type Line } from '../../lib/isolation';
import type { IsolationCandidate, IsolationStatus } from '../../lib/types';

const ICON = { good: CheckCircle2, warn: CircleDashed, bad: XCircle, neutral: CircleDashed } as const;
const COLOR = { good: 'text-good', warn: 'text-warn', bad: 'text-bad', neutral: 'text-subtle' } as const;

function State({ label, line, hint }: { label: string; line: Line; hint: string }) {
  const Icon = ICON[line.tone];
  return (
    <div className="min-w-0">
      <dt className="text-xs text-muted">{label}</dt>
      <dd className="mt-1 flex items-center gap-1.5 text-sm">
        <Icon className={cn('size-3.5 shrink-0', COLOR[line.tone])} />
        <span className="min-w-0 break-words">{line.text}</span>
      </dd>
      <dd className="mt-0.5 text-[11px] leading-4 text-subtle">{hint}</dd>
    </div>
  );
}

function NodePicker({ candidates, selected, onChange, max, disabled }: { candidates: IsolationCandidate[]; selected: string[]; onChange: (v: string[]) => void; max: number; disabled?: boolean }) {
  const [keyword, setKeyword] = useState('');
  const shown = useMemo(() => {
    const k = keyword.trim().toLowerCase();
    const list = k ? candidates.filter((c) => c.name.toLowerCase().includes(k)) : candidates;
    // 能用的在前，不能用的留着并说明原因
    return [...list].sort((a, b) => Number(b.ok) - Number(a.ok));
  }, [candidates, keyword]);
  const toggle = (name: string) => onChange(selected.includes(name) ? selected.filter((n) => n !== name) : [...selected, name]);
  const usable = candidates.filter((c) => c.ok).length;
  return (
    <div className="min-w-0">
      <div className="flex items-center justify-between gap-3 text-xs">
        <span className="text-muted">
          隔离节点<span className="num ml-1.5 text-subtle">{selected.length}/{max}</span>
        </span>
        <span className="num text-subtle">{usable} 个可用，共 {candidates.length} 个</span>
      </div>
      {candidates.length > 8 && <Input icon={<Search className="size-3.5" />} aria-label="搜索节点" placeholder="搜索节点" value={keyword} onChange={(e) => setKeyword(e.target.value)} className="mt-1.5" />}
      <ul aria-label="隔离节点" className="mt-1.5 max-h-56 overflow-auto rounded-md border border-line">
        {shown.map((c, i) => {
          const checked = selected.includes(c.name);
          return (
            <li key={`${c.name}-${i}`} className="border-b border-line last:border-b-0">
              <label className={cn('flex items-center gap-2.5 px-3 py-2 text-sm', c.ok ? 'cursor-pointer hover:bg-surface-2' : 'opacity-60')}>
                <input type="checkbox" aria-label={c.name} checked={checked} disabled={disabled || !c.ok || (!checked && selected.length >= max)} onChange={() => toggle(c.name)} className="shrink-0 accent-[var(--accent)]" />
                <NodeName name={c.name} className="min-w-0 truncate" />
                {c.reason && <span className="ml-auto min-w-0 shrink truncate text-right text-xs text-subtle" title={c.reason}>{c.reason}</span>}
              </label>
            </li>
          );
        })}
        {!shown.length && <li className="px-3 py-6 text-center text-xs text-subtle">{candidates.length ? '没有匹配的节点' : '当前订阅里没有能单独使用的节点'}</li>}
      </ul>
    </div>
  );
}

function PortField({ value, onChange, disabled }: { value: string; onChange: (v: string) => void; disabled?: boolean }) {
  const bad = parsePorts(value) === null;
  return (
    <label className="block text-xs text-muted">
      局域网远程端口
      <Input aria-label="局域网远程端口" aria-invalid={bad} value={value} disabled={disabled} placeholder="留空则不放行" onChange={(e) => onChange(e.target.value)} className={cn('mt-1.5', bad && 'border-bad')} />
      <span className={cn('mt-1 block text-[11px] leading-4', bad ? 'text-bad' : 'text-subtle')}>{bad ? '端口要写成 22, 3389 这样' : '局域网设备可以连本机这些端口（如远程桌面）；本机不能主动连局域网。'}</span>
    </label>
  );
}

function Uptime({ status }: { status: IsolationStatus }) {
  const at = useApp((s) => s.isolationAt);
  const [now, setNow] = useState(Date.now());
  useEffect(() => {
    const timer = setInterval(() => setNow(Date.now()), 1000);
    return () => clearInterval(timer);
  }, []);
  return <span className="num font-mono tabular-nums">{connectionDuration(status.uptimeSeconds + Math.max(0, (now - at) / 1000))}</span>;
}

/** 正在进行的步骤，或者最近一次操作用了多久 */
function Steps({ status }: { status: IsolationStatus }) {
  if (status.running) {
    return (
      <p role="status" className="mt-4 flex items-center gap-2 rounded-md bg-surface-2 px-3 py-2 text-xs text-muted">
        <Loader2 className="size-3.5 shrink-0 spin text-accent" />
        <span className="min-w-0 break-words">{status.running.label || '处理中'}</span>
        <span className="num ml-auto shrink-0 text-subtle">{status.running.elapsedSeconds} 秒</span>
      </p>
    );
  }
  if (!status.last) return null;
  const { op, ok, ms, steps } = status.last;
  const name = { enable: '开启', disable: '关闭', retry: '重试', nodes: '换节点', lan: '改局域网端口', recover: '恢复', authorize: '授权' }[op] ?? '操作';
  return (
    <details className="mt-4 text-xs text-muted">
      <summary className="cursor-pointer">
        最近一次{name}{ok ? '成功' : '失败'}，用了 {formatMs(ms)}
      </summary>
      <ol className="mt-2 space-y-1 border-l border-line pl-3">
        {steps.map((s, i) => (
          <li key={i} className="flex justify-between gap-4">
            <span className="min-w-0 break-words">{s.label}</span>
            <span className="num shrink-0 text-subtle">{formatMs(s.ms)}</span>
          </li>
        ))}
      </ol>
    </details>
  );
}

const REGION = '只用出口在美国的节点：开启前经每个节点向 Cloudflare 与 ipapi 查询出口地区，两家都说是美国才开启。查询服务会看到节点的出口 IP。';

/** 用不了的原因之后，告诉用户怎么办 */
function nextStep(status: IsolationStatus): string {
  if (status.reason === '隔离服务没有安装') return '开发版不带隔离服务。请使用正式打包的安装包：macOS、Windows 第一次使用时由程序安装服务，Linux 要用 deb 安装包。';
  if (status.reason === '联系不上隔离服务') return '服务可能没有运行。macOS、Windows 可以重新安装 AuraClash 后再试，Linux 可以运行 systemctl status aura-isolation 查看。';
  if (status.reason === '这个系统不支持严格隔离') return '系统缺少需要的组件，或者没有隔离内核用的专用用户。重新安装隔离服务通常能解决。';
  return '';
}

const CONSENT = '我确认：开启后，这台电脑的公网流量只能经所选节点。代理不可用、流量用完或到期时公网保持阻断，退出程序、重启电脑也一样，直到在这里关闭。';

export function IsolationPanel() {
  const { status, busy, error, perform } = useIsolation();
  const backend = useApp((s) => s.backend);
  const configRevision = useApp((s) => s.configRevision);
  // 美国出口选项、不可用时的说明只在 macOS 上有，别的系统的界面保持原样
  const isMac = useApp((s) => s.info?.platform === 'macos');
  const [candidates, setCandidates] = useState<IsolationCandidate[]>([]);
  const [selected, setSelected] = useState<string[]>([]);
  const [ports, setPorts] = useState<string | null>(null);
  const [consent, setConsent] = useState(false);
  const [requireUs, setRequireUs] = useState(false);
  const [dialog, setDialog] = useState<'nodes' | 'lan' | 'disable' | 'recover' | null>(null);
  const visible = !!status && (status.available || status.enabled || status.installable || status.needsAuthorization);
  // 还不能选节点
  const setup = !!status && !status.enabled && (status.installable || status.needsAuthorization);

  useEffect(() => {
    if (!visible || setup) return;
    let live = true;
    void backend?.isolationCandidates().then((list) => {
      if (!live) return;
      setCandidates(list);
      const ok = new Set(list.filter((c) => c.ok).map((c) => c.name));
      setSelected((old) => old.filter((n) => ok.has(n)));
    }).catch(() => { if (live) setCandidates([]); });
    return () => { live = false; };
  }, [backend, configRevision, visible, setup]);

  if (!status) return null;
  // 别的系统：服务没装、平台不支持时不出现
  if (!visible && !isMac) return null;
  // macOS：用不了的时候也要说清原因，不能让功能悄悄消失
  if (!visible) {
    return (
      <section aria-labelledby="isolation-title" data-testid="isolation-panel" className="min-w-0 border-b border-line py-5">
        <h2 id="isolation-title" className="flex flex-wrap items-center gap-2 text-sm font-semibold">
          <Lock className="size-4 text-muted" />
          严格隔离
          <Badge tone="neutral">暂不可用</Badge>
        </h2>
        <p role="status" data-testid="isolation-summary" className="mt-1 text-xs text-muted">{status.reason ?? '隔离服务暂不可用'}</p>
        {nextStep(status) && <p className="mt-2 text-xs leading-5 text-subtle">{nextStep(status)}</p>}
      </section>
    );
  }

  const line = summary(status);
  const portText = ports ?? (status.enabled ? status.lanPorts : status.defaultLanPorts).join(', ');
  const portList = parsePorts(portText);
  const missing = status.enabled && candidates.length ? status.nodes.filter((n) => !candidates.some((c) => c.name === n)) : [];
  const canManage = status.enabled && !status.unknown && !status.otherOwner && !status.needsAuthorization;
  const problem = error || status.error;
  const recoverable = status.unknown || (status.enabled && !status.otherOwner && (status.guard === 'unconfirmed' || status.phase === 'arming' || status.phase === 'removing'));
  const untested = unverified(status);
  const close = () => setDialog(null);
  const enable = async () => {
    if (!portList) return;
    if (await perform((b) => (isMac ? b.isolationEnable(selected, portList, consent, requireUs) : b.isolationEnable(selected, portList, consent)))) {
      setConsent(false);
      setPorts(null);
    }
  };

  return (
    <section aria-labelledby="isolation-title" data-testid="isolation-panel" className="min-w-0 border-b border-line py-5">
      <div className="flex flex-wrap items-center justify-between gap-3">
        <div className="min-w-0">
          <h2 id="isolation-title" className="flex flex-wrap items-center gap-2 text-sm font-semibold">
            <Lock className="size-4 text-muted" />
            严格隔离
            <Badge tone={line.tone === 'neutral' ? 'neutral' : line.tone}>{status.unknown ? '状态未确认' : status.enabled ? '已开启' : '未开启'}</Badge>
          </h2>
          <p role="status" data-testid="isolation-summary" className={cn('mt-1 text-xs', COLOR[line.tone])}>{line.text}</p>
        </div>
        <div className="flex flex-wrap gap-2">
          {canManage && status.phase === 'blocked' && !status.suspended && <Button size="sm" variant="primary" loading={busy} onClick={() => void perform((b) => b.isolationRetry())}>重试</Button>}
          {canManage && status.phase !== 'arming' && status.phase !== 'removing' && <Button size="sm" icon={<RotateCcw className="size-3.5" />} disabled={busy} onClick={() => setDialog('disable')}>关闭隔离</Button>}
          {recoverable && <Button size="sm" variant="danger" disabled={busy} onClick={() => setDialog('recover')}>管理员恢复</Button>}
        </div>
      </div>

      {status.enabled ? (
        <>
          <dl className="mt-5 grid min-w-0 grid-cols-3 gap-4 border-t border-line pt-4 max-sm:grid-cols-1">
            <State label="防直连" line={guardLine(status)} hint="读回系统规则核对" />
            <State label="接管" line={captureLine(status)} hint="路由和 DNS 走隔离内核" />
            <State label="代理" line={proxyLine(status)} hint="经节点访问外网" />
          </dl>
          {status.suspended && (
            <p className="mt-4 rounded-md border border-warn/30 bg-warn-soft px-3 py-2 text-xs leading-5 text-warn">
              {status.suspendReason}。公网保持阻断，{status.suspended === 'traffic' ? '到重置时间自动恢复代理。要现在就上网，请关闭隔离。' : '这时连不上账号服务。请先关闭隔离，处理好以后再开启。'}
            </p>
          )}
          <dl className="mt-4 grid gap-x-6 gap-y-3 text-xs sm:grid-cols-2">
            <div className="min-w-0 sm:col-span-2">
              <dt className="text-muted">节点</dt>
              <dd className="mt-1.5 flex flex-wrap items-center gap-1.5">
                {status.nodes.map((n) => <Badge key={n} tone={missing.includes(n) ? 'warn' : 'neutral'}><NodeName name={n} />{missing.includes(n) && '（订阅里已没有）'}</Badge>)}
                {!status.nodes.length && <span className="text-subtle">未知</span>}
                {canManage && !status.region && (status.phase === 'active' || status.phase === 'blocked') && <Button size="xs" variant="ghost" disabled={busy} onClick={() => { setSelected(status.nodes.filter((n) => candidates.some((c) => c.name === n && c.ok))); setDialog('nodes'); }}>更换</Button>}
              </dd>
            </div>
            {status.region && (
              <div className="sm:col-span-2">
                <dt className="text-muted">出口地区</dt>
                <dd className="mt-1">
                  {status.region.country === 'US' ? '美国' : status.region.country}
                  <span className="ml-1.5 text-subtle">开启前核验于 {new Date(status.region.verifiedAt * 1000).toLocaleString('zh-CN', { hour12: false })}。隔离中没法核验新节点，要换节点请先关闭隔离。</span>
                </dd>
              </div>
            )}
            <div>
              <dt className="text-muted">局域网远程端口</dt>
              <dd className="num mt-1 flex items-center gap-1.5">
                {status.lanPorts.length ? status.lanPorts.join('、') : '不放行'}
                {canManage && (status.phase === 'active' || status.phase === 'blocked') && <Button size="xs" variant="ghost" disabled={busy} onClick={() => { setPorts(status.lanPorts.join(', ')); setDialog('lan'); }}>修改</Button>}
              </dd>
            </div>
            <div>
              <dt className="text-muted">已运行 / 本次流量</dt>
              <dd className="mt-1">
                {status.phase === 'active' && !status.unknown ? <Uptime status={status} /> : '—'}
                <span className="num ml-2 text-subtle">↑ {formatBytes(status.usageUp)}　↓ {formatBytes(status.usageDown)}</span>
              </dd>
            </div>
            {status.notAfter && (
              <div>
                <dt className="text-muted">最晚可用到</dt>
                <dd className="num mt-1">{new Date(status.notAfter * 1000).toLocaleString('zh-CN', { hour12: false })}<span className="ml-1.5 text-subtle">之后停代理、保持阻断</span></dd>
              </div>
            )}
          </dl>
        </>
      ) : setup ? (
        <div className="mt-4 space-y-3">
          <p className="text-xs leading-5 text-muted">
            {status.installable ? '严格隔离由一个系统服务执行，第一次使用要安装它，并授权当前用户。会弹出系统的管理员确认窗口。' : '严格隔离会限制整台电脑的网络，要由管理员授权当前用户和这个版本的程序。会弹出系统的管理员确认窗口。'}
          </p>
          <Button variant="primary" icon={<ShieldCheck className="size-4" />} loading={busy} onClick={() => void perform((b) => b.isolationAuthorize())}>{status.installable ? '安装隔离服务' : '授权使用'}</Button>
        </div>
      ) : (
        <div className="mt-4 space-y-4">
          <p className="text-xs leading-5 text-muted">全机公网只走所选节点，由系统服务强制执行：代理断了就断网，不会悄悄直连。平时不需要开；开着的时候普通代理不可用。</p>
          <NodePicker candidates={candidates} selected={selected} onChange={setSelected} max={status.maxNodes} disabled={busy} />
          <PortField value={portText} onChange={setPorts} disabled={busy} />
          {isMac && (
            <label className="flex items-start gap-2 text-xs leading-5 text-muted">
              <input type="checkbox" aria-label="只用出口在美国的节点" checked={requireUs} disabled={busy} onChange={(e) => setRequireUs(e.target.checked)} className="mt-1 shrink-0 accent-[var(--accent)]" />
              <span>{REGION}</span>
            </label>
          )}
          <label className="flex items-start gap-2 text-xs leading-5 text-muted">
            <input type="checkbox" aria-label="确认严格隔离的影响" checked={consent} disabled={busy} onChange={(e) => setConsent(e.target.checked)} className="mt-1 shrink-0 accent-[var(--accent)]" />
            <span>{CONSENT}</span>
          </label>
          <Button variant="primary" icon={<ShieldCheck className="size-4" />} loading={busy} disabled={!selected.length || !consent || !portList || !status.available} onClick={() => void enable()}>开启严格隔离</Button>
        </div>
      )}

      <Steps status={status} />
      {problem && !busy && (
        <div role="alert" className="mt-4 flex items-start gap-2 rounded-md border border-bad/30 bg-bad-soft p-3 text-xs leading-5 text-bad">
          <AlertTriangle className="mt-0.5 size-4 shrink-0" />
          <span className="min-w-0 break-words">{problem}</span>
        </div>
      )}
      {untested.length > 0 && <p className="mt-3 text-[11px] text-subtle">这台电脑的系统上还没有验收：{untested.join('、')}。</p>}

      <Dialog open={dialog === 'nodes'} onOpenChange={close} title="更换隔离节点" desc="先同时放行新旧节点，新的连通后再收回旧的；连不通会退回原来的节点。"
        footer={<><Button onClick={close}>取消</Button><Button variant="primary" loading={busy} disabled={!selected.length} onClick={() => void perform((b) => b.isolationSetNodes(selected)).then((ok) => ok && close())}>切换</Button></>}>
        <NodePicker candidates={candidates} selected={selected} onChange={setSelected} max={status.maxNodes} disabled={busy} />
        {error && <p role="alert" className="mt-3 text-xs text-bad">{error}</p>}
      </Dialog>
      <Dialog open={dialog === 'lan'} onOpenChange={(v) => { if (!v) { close(); setPorts(null); } }} title="局域网远程端口"
        footer={<><Button onClick={() => { close(); setPorts(null); }}>取消</Button><Button variant="primary" loading={busy} disabled={!portList} onClick={() => portList && void perform((b) => b.isolationSetLan(portList)).then((ok) => { if (ok) { close(); setPorts(null); } })}>保存</Button></>}>
        <PortField value={portText} onChange={setPorts} disabled={busy} />
        {error && <p role="alert" className="mt-3 text-xs text-bad">{error}</p>}
      </Dialog>
      <Dialog open={dialog === 'disable'} onOpenChange={close} title="关闭严格隔离？"
        footer={<><Button onClick={close}>取消</Button><Button variant="danger" loading={busy} onClick={() => { close(); void perform((b) => b.isolationDisable()); }}>关闭隔离</Button></>}>
        <p className="text-sm leading-6 text-muted">先停隔离代理、还原路由和 DNS，最后移除阻断规则。之后这台电脑恢复普通网络，流量会直连；普通代理不会自动连接，需要时请到概览页连接。</p>
      </Dialog>
      <Dialog open={dialog === 'recover'} onOpenChange={close} title="用管理员身份恢复？"
        footer={<><Button onClick={close}>取消</Button><Button variant="danger" loading={busy} onClick={() => { close(); void perform((b) => b.isolationRecover()); }}>恢复网络</Button></>}>
        <p className="text-sm leading-6 text-muted">不管隔离服务现在是什么状态，都移除它装的阻断规则，尽量还原路由和 DNS，恢复普通网络。只在正常关闭不了的时候用，需要管理员密码。</p>
      </Dialog>
    </section>
  );
}
