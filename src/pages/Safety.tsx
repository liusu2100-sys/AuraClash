import { useEffect, useState } from 'react';
import { AlertTriangle, Check, Loader2, LockKeyhole, RefreshCw, RotateCcw, Shield, ShieldAlert } from 'lucide-react';
import { useApp } from '../store/app';
import { useProtection, protectionPhases as phases } from '../lib/protection';
import { useGuard } from '../lib/guard';
import { Badge, Button, Switch } from '../components/ui';
import { IsolationPanel } from '../components/isolation/panel';

export function Safety() {
  const backend = useApp(s => s.backend);
  const configRevision = useApp(s => s.configRevision);
  const { status, busy, error, refresh, toggle, disableStrict } = useProtection();
  const service = useGuard();
  const [strictConsent, setStrictConsent] = useState(false);
  const [nodes, setNodes] = useState<string[]>([]);
  const [node, setNode] = useState('');
  const [candidateError, setCandidateError] = useState('');
  const [consent, setConsent] = useState(() => {
    try { return localStorage.getItem('aura.claude-routing-disclosure.v1') === 'accepted'; } catch { return false; }
  });
  useEffect(() => {
    let live = true;
    void backend?.protectionCandidates().then(values => {
      if (!live) return;
      setNodes(values); setCandidateError('');
      setNode(old => values.includes(old) ? old : status?.node && values.includes(status.node) ? status.node : values.find(n => /US|美国|美國/i.test(n)) ?? values[0] ?? '');
    }).catch(() => { if (live) { setNodes([]); setCandidateError('无法读取独立节点；动态 provider 和链式节点暂不支持'); } });
    return () => { live = false; };
  }, [backend, configRevision, status?.node]);
  const enabled = !!status?.enabled;
  const changing = busy === 'enabling' ? '正在核验并开启' : busy === 'restoring' ? '正在关闭并恢复' : null;
  const change = (value: boolean) => {
    if (value && !consent && !enabled) return;
    if (value) { try { localStorage.setItem('aura.claude-routing-disclosure.v1', 'accepted'); } catch { /* Consent still applies to this operation. */ } }
    void toggle(node, value);
  };
  const detail = status?.error || candidateError;
  return <div className="mx-auto w-full max-w-4xl min-w-0 px-5 py-5 max-sm:px-3">
    <header className="mb-5 flex items-center justify-between gap-3">
      <h1 className="flex min-w-0 items-center gap-2 text-xl font-semibold"><Shield className="size-5 shrink-0 text-accent" />安全工具{backend?.kind === 'mock' && <Badge tone="warn">模拟</Badge>}</h1>
      <Button size="sm" variant="ghost" icon={<RefreshCw className="size-3.5" />} onClick={() => void refresh()} disabled={!!busy}>刷新</Button>
    </header>
    <section aria-labelledby="claude-routing-title" className="min-w-0 border-y border-line py-5">
      <div className="flex items-center justify-between gap-4">
        <div className="min-w-0">
          <h2 id="claude-routing-title" className="text-sm font-semibold">Claude 专用线路</h2>
          <p role="status" className="mt-1 text-xs text-muted">{changing || (status ? phases[status.phase] : '正在读取状态')}</p>
        </div>
        {busy && <Loader2 className="ml-auto size-4 shrink-0 spin text-accent" aria-label={changing ?? undefined} />}
        <Switch label="Claude 专用线路" checked={enabled} onChange={change} disabled={!status || !!busy || (!enabled && (!node || !consent))} />
      </div>
      <div className="mt-5 grid min-w-0 grid-cols-[minmax(0,1fr)_auto] gap-3 max-sm:grid-cols-1">
        <label className="block min-w-0 text-xs text-muted">核验节点
          <select aria-label="核验节点" value={node} disabled={!!busy || enabled} onChange={e => setNode(e.target.value)}
            className="mt-1.5 h-9 w-full min-w-0 rounded-md border border-line-strong bg-surface px-2 text-sm text-fg disabled:opacity-60">
            {!nodes.length && <option value="">暂无可核验的独立节点</option>}
            {nodes.map(name => <option key={name} value={name}>{name}</option>)}
          </select>
        </label>
        <div className="flex items-end gap-2">
          {enabled && <Button icon={<RefreshCw className="size-3.5" />} disabled={!node} loading={!!busy} onClick={() => change(true)}>重新核验</Button>}
          {enabled && <Button variant="ghost" icon={<RotateCcw className="size-3.5" />} loading={!!busy} onClick={() => change(false)}>关闭并恢复</Button>}
        </div>
      </div>
      {!enabled && <label className="mt-4 flex items-start gap-2 text-xs leading-5 text-muted">
        <input type="checkbox" aria-label="允许查询出口地区" checked={consent} disabled={!!busy} onChange={e => setConsent(e.target.checked)} className="mt-1 shrink-0 accent-[var(--accent)]" />
        <span>允许经所选节点向 Cloudflare 与 ipapi 查询出口；查询服务会看到该节点的出口 IP。</span>
      </label>}
      <dl className="mt-5 grid min-w-0 grid-cols-3 gap-4 border-t border-line pt-4 max-sm:grid-cols-1">
        <div><dt className="text-xs text-muted">规则</dt><dd className="mt-1 flex items-center gap-1.5 text-sm">{status?.rulesLoaded ? <><Check className="size-3.5 text-good" />已加载</> : '未确认加载'}</dd></div>
        <div className="min-w-0"><dt className="text-xs text-muted">出口最近核验</dt><dd className="mt-1 break-all font-mono text-sm">{status?.verifiedAt ? status.ip : '未核验'}</dd></div>
        <div><dt className="text-xs text-muted">代理接管</dt><dd className="mt-1 text-sm">{status?.proxyConnected ? '已连接' : '未连接'}</dd></div>
      </dl>
      {status?.verifiedAt && <p className="mt-3 flex flex-wrap gap-x-3 gap-y-1 text-xs text-muted"><span>核验于 {new Date(status.verifiedAt * 1000).toLocaleString('zh-CN', { hour12: false })}</span><span>有效至 {new Date((status.expiresAt ?? 0) * 1000).toLocaleTimeString('zh-CN', { hour12: false })}</span></p>}
      {detail && <p className="mt-4 flex items-start gap-2 break-words text-xs leading-5 text-warn"><ShieldAlert className="mt-0.5 size-3.5 shrink-0" /><span className="min-w-0">{detail}</span></p>}
    </section>
    <section aria-labelledby="strict-protection-title" className="min-w-0 border-b border-line py-5">
      <div className="flex items-center justify-between gap-4">
      <div className="min-w-0"><h2 id="strict-protection-title" className="flex flex-wrap items-center gap-2 text-sm font-semibold"><LockKeyhole className="size-4 text-muted" />严格防直连<Badge tone={status?.systemGuardVerified ? 'good' : 'warn'}>{status?.systemGuardVerified ? '系统阻断已核验' : status?.strictEnabled ? '系统状态待确认' : service.status?.available ? '服务就绪' : '服务未就绪'}</Badge></h2>
        <p className="mt-2 text-xs leading-5 text-muted">{status?.strictReason ?? '正在读取系统助手状态'}</p>
      </div>
      <Switch label="严格防直连" checked={!!status?.strictEnabled} disabled={!!busy || service.busy || !status || (!status.strictEnabled && (!enabled || !service.status?.available || !strictConsent))}
        onChange={value => value ? void toggle(node, true, true, strictConsent) : void disableStrict()} />
      </div>
      {!status?.strictEnabled && <label className="mt-4 flex items-start gap-2 text-xs leading-5 text-muted">
        <input type="checkbox" aria-label="确认全机公网保护" checked={strictConsent} onChange={e => setStrictConsent(e.target.checked)} disabled={!!busy || service.busy} className="mt-1 shrink-0 accent-[var(--accent)]" />
        <span>我确认：全机公网将仅经所选节点，启用会重置现有防火墙连接状态；退出程序后仍保持阻断。</span>
      </label>}
      <div className="mt-4 flex flex-wrap gap-2" role="group" aria-label="系统助手管理">
        {!service.status?.installed && <Button size="sm" icon={<Shield className="size-3.5" />} loading={service.busy} disabled={!service.status?.canInstall || !!busy}
          onClick={() => void service.perform('install').then(refresh)}>安装系统助手</Button>}
        {(service.status?.installed || status?.strictEnabled) && <Button size="sm" variant="danger" icon={<RotateCcw className="size-3.5" />} loading={service.busy} disabled={!!busy}
          onClick={() => void service.perform('recover').then(refresh)}>紧急恢复网络</Button>}
        {service.status?.installed && <Button size="sm" variant="ghost" loading={service.busy} disabled={!!busy || status?.strictEnabled || service.status.armed}
          onClick={() => void service.perform('uninstall').then(refresh)}>卸载助手</Button>}
      </div>
      {service.error && <p role="alert" className="mt-3 break-words text-xs leading-5 text-bad">{service.error}</p>}
    </section>
    <IsolationPanel />
    {error && <div role="alert" className="mt-4 flex items-start gap-2 rounded-md border border-bad/30 bg-bad-soft p-3 text-xs leading-5 text-bad"><AlertTriangle className="mt-0.5 size-4 shrink-0" /><span className="min-w-0 break-words">{error}</span></div>}
  </div>;
}
