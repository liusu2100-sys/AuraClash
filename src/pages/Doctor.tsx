// 网络体检：出口 IP 画像、AI/流媒体解锁、NAT 类型、DNS 与 WebRTC 泄漏检查

import { useMemo, useState } from 'react';
import { Activity, Building2, Fingerprint, Gauge, Globe2, House, Plus, Radar, ShieldCheck, Stethoscope, Wifi, X } from 'lucide-react';
import { useApp } from '../store/app';
import { Badge, Button, Card, CardHeader, cn, Input, LatencyPill, PageHeader, Select } from '../components/ui';
import { Flag, SERVICE_LABEL, StatusIcon } from '../components/common';
import { orderedGroups, resolveChain } from '../lib/proxies';
import type { IPInfo, NATResult, ProbeResult, SiteTestResult } from '../lib/types';

interface Check {
  level: 'good' | 'warn' | 'bad';
  title: string;
  detail: string;
}

/** 通过 WebRTC 收集 ICE 候选，判断是否会暴露本机公网/局域网 IP */
async function webrtcCandidates(timeout = 4000): Promise<string[]> {
  if (typeof RTCPeerConnection === 'undefined') return [];
  const pc = new RTCPeerConnection({ iceServers: [{ urls: 'stun:stun.l.google.com:19302' }] });
  const ips = new Set<string>();
  pc.createDataChannel('aura');
  pc.onicecandidate = (e) => {
    const m = e.candidate?.candidate.match(/(\d{1,3}(?:\.\d{1,3}){3}|[0-9a-f]{1,4}(?::[0-9a-f]{0,4}){2,7})\s\d+\styp\s(\w+)/i);
    if (m && m[2] !== 'host') ips.add(m[1]);
  };
  await pc.setLocalDescription(await pc.createOffer());
  await new Promise((r) => setTimeout(r, timeout));
  pc.close();
  return [...ips];
}

function ScoreRing({ score }: { score: number }) {
  const r = 34;
  const c = 2 * Math.PI * r;
  const color = score >= 85 ? 'var(--good)' : score >= 60 ? 'var(--warn)' : 'var(--bad)';
  return (
    <svg viewBox="0 0 84 84" className="size-24">
      <circle cx="42" cy="42" r={r} fill="none" stroke="var(--surface-3)" strokeWidth="7" />
      <circle cx="42" cy="42" r={r} fill="none" stroke={color} strokeWidth="7" strokeLinecap="round" strokeDasharray={`${(score / 100) * c} ${c}`} transform="rotate(-90 42 42)" style={{ transition: 'stroke-dasharray .8s var(--ease-out-expo)' }} />
      <text x="42" y="47" textAnchor="middle" className="num fill-[var(--fg)] font-mono text-[20px] font-semibold">
        {score}
      </text>
    </svg>
  );
}

export function Doctor() {
  const proxies = useApp((s) => s.proxies);
  const settings = useApp((s) => s.settings);
  const backend = useApp((s) => s.backend);
  const toast = useApp((s) => s.toast);
  const groups = useMemo(() => orderedGroups(proxies), [proxies]);
  const [target, setTarget] = useState('');
  const exit = target || groups.find((g) => /AI/.test(g.name))?.name || groups[0]?.name || 'GLOBAL';
  const [running, setRunning] = useState(false);
  const [ip, setIp] = useState<IPInfo | null>(null);
  const [unlock, setUnlock] = useState<ProbeResult[] | null>(null);
  const [nat, setNat] = useState<NATResult | null>(null);
  const [rtc, setRtc] = useState<string[] | null>(null);
  const [errors, setErrors] = useState<string[]>([]);

  const run = async () => {
    if (!backend) return;
    setRunning(true);
    setErrors([]);
    setIp(null);
    setUnlock(null);
    setNat(null);
    setRtc(null);
    const errs: string[] = [];
    const leaf = resolveChain(proxies, exit).slice(-1)[0] ?? exit;
    await Promise.all([
      backend.ipInfo(exit).then(setIp, (e) => errs.push(`出口 IP：${e}`)),
      backend.probe([exit]).then((r) => setUnlock(r[exit] ?? r[leaf] ?? []), (e) => errs.push(`解锁检测：${e}`)),
      backend.nat(exit).then(setNat, (e) => errs.push(`NAT：${e}`)),
      webrtcCandidates().then(setRtc, () => setRtc([])),
    ]);
    setErrors(errs);
    setRunning(false);
    if (errs.length) toast('error', `${errs.length} 项检测失败`);
  };

  const checks: Check[] = useMemo(() => {
    const list: Check[] = [];
    if (!settings) return list;
    const dnsGuard = settings.mixins.includes('dns-guard');
    list.push(
      dnsGuard
        ? { level: 'good', title: 'DNS 分流解析', detail: '海外域名经代理解析，运营商看不到你访问了哪些境外网站' }
        : { level: 'warn', title: 'DNS 可能泄漏', detail: '未启用「DNS 防泄漏」覆写，海外域名可能由本地 DNS 解析' },
    );
    list.push(
      settings.tunEnabled
        ? { level: 'good', title: '全局接管', detail: 'TUN 已开启，不遵循系统代理的程序也会被接管' }
        : { level: 'warn', title: '仅系统代理', detail: '部分命令行工具与游戏不读取系统代理，建议开启 TUN' },
    );
    list.push(
      settings.ipv6
        ? { level: 'warn', title: 'IPv6 已开启', detail: '若节点不支持 IPv6，可能出现 IPv6 流量直连泄漏' }
        : { level: 'good', title: 'IPv6 已关闭', detail: '避免 IPv6 绕过代理' },
    );
    if (rtc) {
      const exposed = rtc.filter((x) => x !== ip?.ip);
      list.push(
        settings.mixins.includes('block-stun') || exposed.length === 0
          ? { level: 'good', title: 'WebRTC 无泄漏', detail: rtc.length ? `STUN 观察到的地址与出口一致：${rtc.join('、')}` : 'STUN 请求已被拦截或无公网候选' }
          : { level: 'bad', title: 'WebRTC 暴露了其他 IP', detail: `${exposed.join('、')} 与代理出口不一致，建议开启「WebRTC 防泄漏」` },
      );
    }
    if (ip) {
      const dirty = ip.isDatacenter || ip.type === 'hosting';
      list.push(
        dirty
          ? { level: 'warn', title: '机房 IP', detail: `${ip.org}（${ip.asn}）属于数据中心，部分 AI 服务可能要求额外验证或封号` }
          : { level: 'good', title: '住宅/运营商 IP', detail: `${ip.org}（${ip.asn}）为 ISP 网络，信誉通常较好` },
      );
      if (ip.abuseScore > 0.02) list.push({ level: 'bad', title: '滥用评分偏高', detail: `该 IP 的滥用评分为 ${(ip.abuseScore * 100).toFixed(2)}%，更换出口可降低风控概率` });
    }
    if (unlock) {
      const blocked = unlock.filter((u) => u.status === 'blocked').map((u) => SERVICE_LABEL[u.service] ?? u.service);
      if (blocked.length) list.push({ level: 'warn', title: '部分服务不可用', detail: `${blocked.join('、')} 在该出口不可用` });
    }
    return list;
  }, [settings, rtc, ip, unlock]);

  const score = Math.max(0, 100 - checks.reduce((a, c) => a + (c.level === 'bad' ? 20 : c.level === 'warn' ? 8 : 0), 0));
  const done = ip || unlock || nat;

  return (
    <>
      <PageHeader
        title="网络体检"
        desc="检查指定出口的 IP 信誉、服务解锁、NAT 类型与隐私泄漏"
        actions={
          <>
            <Select value={exit} onChange={(e) => setTarget(e.target.value)} className="w-52">
              {groups.map((g) => (
                <option key={g.name} value={g.name}>
                  {g.name}
                </option>
              ))}
            </Select>
            {(done || running) && (
              <Button variant="primary" loading={running} icon={<Stethoscope className="size-4" />} onClick={() => void run()}>
                重新体检
              </Button>
            )}
          </>
        }
      />
      {!done && !running ? (
        <div className="grid grid-cols-12 gap-4">
          <Card className="col-span-12 p-5 lg:col-span-7">
            <div className="flex items-start gap-4">
              <div className="flex size-11 shrink-0 items-center justify-center rounded-xl bg-accent-soft text-accent">
                <ShieldCheck className="size-5" />
              </div>
              <div>
                <div className="text-[15px] font-semibold">经由「{exit}」进行一次完整体检</div>
                <div className="mt-1 text-xs text-muted">约 5~10 秒，所有请求都通过所选出口发出，不会暴露本机 IP</div>
              </div>
            </div>
            <div className="mt-5 grid grid-cols-2 gap-3 max-sm:grid-cols-1">
              {[
                [Fingerprint, '出口 IP 画像', '位置、ASN、机房还是住宅网络、滥用评分'],
                [Radar, '服务解锁', 'Claude、ChatGPT、Gemini、Netflix 等 7 项'],
                [Wifi, 'NAT 类型', '通过多个 STUN 服务器判断 UDP 映射行为'],
                [Globe2, 'WebRTC 泄漏', '检查浏览器能否探测到代理以外的 IP'],
              ].map(([Icon, title, desc]) => {
                const I = Icon as typeof Radar;
                return (
                  <div key={title as string} className="flex items-start gap-3 rounded-xl bg-surface-2 p-3">
                    <I className="mt-0.5 size-4 shrink-0 text-muted" />
                    <div>
                      <div className="text-[13px] font-medium">{title as string}</div>
                      <div className="text-[11px] text-subtle">{desc as string}</div>
                    </div>
                  </div>
                );
              })}
            </div>
            <Button variant="primary" className="mt-5 w-full" icon={<Stethoscope className="size-4" />} onClick={() => void run()}>
              开始体检
            </Button>
          </Card>
          <Card className="col-span-12 lg:col-span-5">
            <CardHeader icon={<Activity className="size-4" />} title="配置检查" desc="根据当前设置即时得出，无需联网" />
            <div className="divide-y divide-line px-4 pb-2">
              {checks.map((c) => (
                <div key={c.title} className="flex items-start gap-3 py-2.5">
                  <Badge tone={c.level} className="mt-0.5 w-10 justify-center">
                    {{ good: '通过', warn: '建议', bad: '风险' }[c.level]}
                  </Badge>
                  <div>
                    <div className="text-[13px] font-medium">{c.title}</div>
                    <div className="text-xs text-muted">{c.detail}</div>
                  </div>
                </div>
              ))}
            </div>
          </Card>
          <SiteTests />
        </div>
      ) : (
        <div className="grid grid-cols-12 gap-4">
          <Card className="col-span-12 flex items-center gap-5 p-5 lg:col-span-4">
            {running && !done ? <div className="size-24 rounded-full shimmer" /> : <ScoreRing score={score} />}
            <div>
              <div className="text-[13px] font-semibold">综合评分</div>
              <div className="mt-1 text-xs text-muted">
                {checks.filter((c) => c.level === 'good').length} 项通过 · {checks.filter((c) => c.level !== 'good').length} 项建议
              </div>
              <div className="mt-2 text-[11px] text-subtle">出口：{exit}</div>
            </div>
          </Card>

          <Card className="col-span-12 lg:col-span-8">
            <CardHeader icon={<Fingerprint className="size-4" />} title="出口 IP 画像" desc="数据来自 ipapi.is" />
            <div className="grid grid-cols-4 gap-3 px-4 pb-4 max-md:grid-cols-2">
              {ip ? (
                <>
                  <Info label="IP 地址" value={<span className="selectable font-mono">{ip.ip}</span>} />
                  <Info label="位置" value={<span className="flex items-center gap-1.5"><Flag code={ip.countryCode || null} />{[ip.city, ip.country].filter(Boolean).join(', ')}</span>} />
                  <Info label="网络" value={<span className="flex items-center gap-1.5">{ip.isDatacenter || ip.type === 'hosting' ? <Building2 className="size-3.5 text-warn" /> : <House className="size-3.5 text-good" />}{ip.isDatacenter || ip.type === 'hosting' ? '机房' : ip.type === 'isp' ? '住宅/运营商' : ip.type || '未知'}</span>} />
                  <Info label="ASN" value={<span className="truncate" title={ip.org}>{ip.asn} {ip.org}</span>} />
                </>
              ) : (
                Array.from({ length: 4 }).map((_, i) => <div key={i} className="h-14 rounded-lg shimmer" />)
              )}
            </div>
          </Card>

          <Card className="col-span-12 lg:col-span-8">
            <CardHeader icon={<Radar className="size-4" />} title="服务解锁" />
            <div className="grid grid-cols-[repeat(auto-fill,minmax(150px,1fr))] gap-2 px-4 pb-4">
              {unlock
                ? unlock.map((u) => (
                    <div key={u.service} className="flex items-start gap-2.5 rounded-xl border border-line bg-surface-2 p-3">
                      <StatusIcon status={u.status} className="mt-0.5" />
                      <div className="min-w-0">
                        <div className="text-[13px] font-medium">{SERVICE_LABEL[u.service] ?? u.service}</div>
                        <div className="truncate text-[11px] text-subtle">
                          {u.detail ?? { ok: '可用', partial: '部分可用', blocked: '不可用', error: '检测失败' }[u.status]}
                          {u.region && ` · ${u.region}`}
                        </div>
                      </div>
                    </div>
                  ))
                : Array.from({ length: 7 }).map((_, i) => <div key={i} className="h-14 rounded-xl shimmer" />)}
            </div>
          </Card>

          <Card className="col-span-12 lg:col-span-4">
            <CardHeader icon={<Wifi className="size-4" />} title="UDP 与 NAT 类型" desc="影响游戏联机与语音通话" />
            <div className="px-4 pb-4">
              {nat ? (
                <>
                  <div className={cn('text-[17px] font-semibold', nat.type === 'endpoint-independent' ? 'text-good' : nat.type === 'dependent' ? 'text-warn' : 'text-bad')}>{nat.label}</div>
                  <div className="mt-2 space-y-1 text-xs text-muted">
                    {(nat.mapped ?? []).map((m, i) => (
                      <div key={i} className="font-mono">
                        STUN {i + 1} → {m}
                      </div>
                    ))}
                    {nat.detail && <div>{nat.detail}</div>}
                  </div>
                </>
              ) : (
                <div className="h-16 rounded-lg shimmer" />
              )}
            </div>
          </Card>

          <Card className="col-span-12">
            <CardHeader icon={<Activity className="size-4" />} title="检查项" />
            <div className="divide-y divide-line px-4 pb-2">
              {checks.map((c) => (
                <div key={c.title} className="flex items-start gap-3 py-2.5">
                  <Badge tone={c.level} className="mt-0.5 w-12 justify-center">
                    {{ good: '通过', warn: '建议', bad: '风险' }[c.level]}
                  </Badge>
                  <div>
                    <div className="text-[13px] font-medium">{c.title}</div>
                    <div className="text-xs text-muted">{c.detail}</div>
                  </div>
                </div>
              ))}
              {errors.map((e) => (
                <div key={e} className="flex items-start gap-3 py-2.5 text-xs text-bad">
                  <Globe2 className="size-4" />
                  {e}
                </div>
              ))}
            </div>
          </Card>
          <SiteTests />
        </div>
      )}
    </>
  );
}

/** 网站测速：按当前分流规则走实际出口访问各网站 */
function SiteTests() {
  const settings = useApp((s) => s.settings);
  const { backend, toast, patchSettings } = useApp.getState();
  const [results, setResults] = useState<Record<string, SiteTestResult>>({});
  const [running, setRunning] = useState(false);
  const [adding, setAdding] = useState({ name: '', url: '' });
  const sites = settings?.siteTests ?? [];
  const run = async () => {
    setRunning(true);
    try {
      const r = await backend!.siteTest(sites.map((s) => s.url), settings?.testTimeoutMs);
      setResults(Object.fromEntries(r.map((x) => [x.url, x])));
    } catch (e) {
      toast('error', String(e));
    } finally {
      setRunning(false);
    }
  };
  const add = () => {
    if (!/^https?:\/\//.test(adding.url)) return toast('error', '网址需以 http:// 或 https:// 开头');
    void patchSettings({ siteTests: [...sites, { name: adding.name || new URL(adding.url).hostname, url: adding.url }] });
    setAdding({ name: '', url: '' });
  };
  return (
    <Card className="col-span-12">
      <CardHeader
        icon={<Gauge className="size-4" />}
        title="网站测速"
        desc="按当前分流规则自动选择出口，测量访问各网站的响应时间"
        actions={
          <Button size="sm" variant="primary" loading={running} onClick={() => void run()}>
            全部测速
          </Button>
        }
      />
      <div className="grid grid-cols-[repeat(auto-fill,minmax(200px,1fr))] gap-2 px-4 pb-3">
        {sites.map((site) => {
          const r = results[site.url];
          return (
            <div key={site.url} className="group relative rounded-xl border border-line p-3">
              <div className="flex items-center justify-between gap-2">
                <span className="truncate text-[13px] font-medium">{site.name}</span>
                {r ? <LatencyPill ms={r.delayMs} /> : running ? <span className="size-3 rounded-full shimmer" /> : null}
              </div>
              <div className="mt-1 truncate text-[11px] text-subtle">{r ? (r.error ? r.error : `经 ${r.outlet} · HTTP ${r.status}`) : site.url}</div>
              <button
                aria-label="移除"
                onClick={() => void patchSettings({ siteTests: sites.filter((x) => x.url !== site.url) })}
                className="absolute top-1 right-1 rounded p-0.5 text-subtle opacity-0 group-hover:opacity-100 hover:text-bad"
              >
                <X className="size-3" />
              </button>
            </div>
          );
        })}
      </div>
      <form
        className="flex gap-2 border-t border-line px-4 py-3 max-sm:flex-col"
        onSubmit={(e) => {
          e.preventDefault();
          add();
        }}
      >
        <Input value={adding.name} onChange={(e) => setAdding({ ...adding, name: e.target.value })} placeholder="名称" className="w-32 max-sm:w-full" />
        <Input value={adding.url} onChange={(e) => setAdding({ ...adding, url: e.target.value })} placeholder="https://example.com" className="flex-1" />
        <Button type="submit" icon={<Plus className="size-3.5" />} disabled={!adding.url}>
          添加
        </Button>
      </form>
    </Card>
  );
}

function Info({ label, value }: { label: string; value: React.ReactNode }) {
  return (
    <div className="min-w-0 rounded-lg bg-surface-2 p-2.5">
      <div className="text-[11px] text-subtle">{label}</div>
      <div className="mt-0.5 truncate text-[13px] font-medium">{value}</div>
    </div>
  );
}
