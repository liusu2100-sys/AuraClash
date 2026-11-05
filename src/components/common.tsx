// 业务通用组件：国旗、节点名、延迟迷你图、流量图、解锁徽章、提示条

import { useEffect, useRef, useSyncExternalStore } from 'react';
import { addCollection, Icon } from '@iconify/react/offline';
import { CheckCircle2, Globe2, Ban, Info, XCircle, ArrowRightLeft } from 'lucide-react';
import { cn, Tooltip } from './ui';
import { detectRegion, specialKind, stripFlag } from '../lib/region';
import { latencyLevel } from '../lib/format';
import { useApp } from '../store/app';
import type { ProbeResult } from '../lib/types';

// 国旗数据单独分包，不占首屏。用离线版 Icon：线上版遇到本地没有的图标会向公网图标接口发请求
let flagCodes: Set<string> | null = null;
const flagWaiters = new Set<() => void>();
void import('@iconify-json/circle-flags/icons.json').then(({ default: flags }) => {
  addCollection(flags as Parameters<typeof addCollection>[0]);
  flagCodes = new Set([...Object.keys(flags.icons), ...Object.keys(flags.aliases ?? {})]);
  flagWaiters.forEach((notify) => notify());
});
const subscribeFlags = (notify: () => void) => {
  flagWaiters.add(notify);
  return () => void flagWaiters.delete(notify);
};

/** 矢量圆形国旗（Windows 不支持 Emoji 国旗，统一用 SVG）。没有对应图标时显示地球 */
export function Flag({ code, className }: { code: string | null | undefined; className?: string }) {
  const known = useSyncExternalStore(subscribeFlags, () => flagCodes);
  const id = code?.toLowerCase();
  // 数据还没加载完：先占位，避免布局跳动
  if (id && !known) return <span className={cn('inline-block size-4 shrink-0 rounded-full bg-current opacity-10', className)} />;
  if (!id || !known?.has(id)) return <Globe2 className={cn('size-4 shrink-0 text-subtle', className)} />;
  return <Icon icon={`circle-flags:${id}`} className={cn('size-4 shrink-0', className)} />;
}

export function NodeIcon({ name, className }: { name: string; className?: string }) {
  const special = specialKind(name);
  if (special === 'direct') return <ArrowRightLeft className={cn('size-4 shrink-0 text-good', className)} />;
  if (special === 'reject') return <Ban className={cn('size-4 shrink-0 text-bad', className)} />;
  const code = detectRegion(name);
  // 策略组名常以 Emoji 开头（如 🚀 节点选择），此时不再额外画地球图标
  if (!code && /^\p{Extended_Pictographic}/u.test(name)) return null;
  return <Flag code={code} className={className} />;
}

/** 节点名：SVG 国旗 + 去掉 Emoji 的名称 */
export function NodeName({ name, className, iconClass }: { name: string; className?: string; iconClass?: string }) {
  return (
    <span className={cn('inline-flex min-w-0 items-center gap-1.5', className)}>
      <NodeIcon name={name} className={iconClass} />
      <span className="truncate">{stripFlag(name) || name}</span>
    </span>
  );
}

/** 延迟历史迷你折线图 */
export function Sparkline({ values, className }: { values: number[]; className?: string }) {
  const pts = values.slice(-12);
  if (pts.length < 2) return <svg className={className} viewBox="0 0 60 18" />;
  const valid = pts.filter((v) => v > 0);
  const max = Math.max(...valid, 1);
  const min = Math.min(...valid, max);
  const span = Math.max(max - min, max * 0.25, 10);
  const lv = latencyLevel(valid[valid.length - 1] ?? 0);
  const color = { good: 'var(--good)', ok: 'var(--warn)', bad: 'var(--bad)', none: 'var(--fg-subtle)' }[lv];
  const xy = pts.map((v, i) => {
    const x = (i / (pts.length - 1)) * 60;
    const y = v > 0 ? 15 - ((v - min) / span) * 12 : 17;
    return [x, y] as const;
  });
  const d = xy.map(([x, y], i) => `${i ? 'L' : 'M'}${x.toFixed(1)},${y.toFixed(1)}`).join(' ');
  return (
    <svg className={className} viewBox="0 0 60 18" preserveAspectRatio="none" aria-hidden>
      <path d={`${d} L60,18 L0,18 Z`} fill={color} opacity={0.12} />
      <path d={d} fill="none" stroke={color} strokeWidth={1.5} strokeLinejoin="round" strokeLinecap="round" vectorEffect="non-scaling-stroke" />
      {pts.map((v, i) => (v === 0 ? <circle key={i} cx={xy[i][0]} cy={16.5} r={1.2} fill="var(--bad)" /> : null))}
    </svg>
  );
}

/**
 * 实时流量面积图：数据每秒更新一次，用 requestAnimationFrame 做平滑横移插值。
 * 页面不可见时自动停止绘制以节省电量。
 */
export function TrafficChart({ down, up, className }: { down: number[]; up: number[]; className?: string }) {
  const ref = useRef<HTMLCanvasElement>(null);
  const data = useRef({ down, up, at: performance.now() });
  data.current = { down, up, at: data.current.down === down ? data.current.at : performance.now() };

  useEffect(() => {
    const canvas = ref.current;
    if (!canvas) return;
    const ctx = canvas.getContext('2d');
    if (!ctx) return;
    let raf = 0;
    let lastMax = 1;

    const draw = () => {
      raf = requestAnimationFrame(draw);
      if (document.hidden) return;
      const dpr = window.devicePixelRatio || 1;
      const w = canvas.clientWidth;
      const h = canvas.clientHeight;
      if (canvas.width !== Math.round(w * dpr) || canvas.height !== Math.round(h * dpr)) {
        canvas.width = Math.round(w * dpr);
        canvas.height = Math.round(h * dpr);
      }
      ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
      ctx.clearRect(0, 0, w, h);
      const { down, up, at } = data.current;
      const progress = Math.min(1, (performance.now() - at) / 1000);
      const ease = 1 - Math.pow(1 - progress, 3);
      const target = Math.max(...down, ...up, 64 * 1024);
      lastMax += (target * 1.15 - lastMax) * 0.08;
      const n = down.length;
      const step = w / (n - 2);
      const styles = getComputedStyle(canvas);
      const grid = styles.getPropertyValue('--border').trim();

      ctx.strokeStyle = grid;
      ctx.lineWidth = 1;
      for (let i = 1; i < 4; i++) {
        const y = Math.round((h / 4) * i) + 0.5;
        ctx.beginPath();
        ctx.moveTo(0, y);
        ctx.lineTo(w, y);
        ctx.stroke();
      }

      const series = (vals: number[], color: string, alpha: number) => {
        const pts = vals.map((v, i) => [(i - 1 - ease) * step, h - 2 - (v / lastMax) * (h - 8)] as const);
        ctx.beginPath();
        ctx.moveTo(pts[0][0], pts[0][1]);
        for (let i = 1; i < pts.length; i++) {
          const [x0, y0] = pts[i - 1];
          const [x1, y1] = pts[i];
          const cx = (x0 + x1) / 2;
          ctx.bezierCurveTo(cx, y0, cx, y1, x1, y1);
        }
        ctx.strokeStyle = color;
        ctx.lineWidth = 1.6;
        ctx.stroke();
        ctx.lineTo(pts[pts.length - 1][0], h);
        ctx.lineTo(pts[0][0], h);
        ctx.closePath();
        const g = ctx.createLinearGradient(0, 0, 0, h);
        g.addColorStop(0, color + Math.round(alpha * 255).toString(16).padStart(2, '0'));
        g.addColorStop(1, color + '00');
        ctx.fillStyle = g;
        ctx.fill();
      };
      const toHex = (v: string) => {
        const c = v.trim();
        if (c.startsWith('#') && c.length === 7) return c;
        return '#2dd4bf';
      };
      series(up, toHex(styles.getPropertyValue('--up')), 0.18);
      series(down, toHex(styles.getPropertyValue('--down')), 0.3);
    };
    raf = requestAnimationFrame(draw);
    return () => cancelAnimationFrame(raf);
  }, []);

  // 画布绝对定位，避免其固有尺寸反向撑大容器
  return (
    <div className={cn('relative h-full w-full', className)}>
      <canvas ref={ref} className="absolute inset-0 block h-full w-full" />
    </div>
  );
}

export const SERVICE_LABEL: Record<string, string> = {
  claude: 'Claude',
  openai: 'ChatGPT',
  gemini: 'Gemini',
  netflix: 'Netflix',
  youtube: 'YouTube',
  disney: 'Disney+',
  tiktok: 'TikTok',
};

const STATUS_TEXT = { ok: '可用', partial: '部分', blocked: '不可用', error: '检测失败' };

/** 解锁徽章：只展示可用/部分可用的服务，鼠标悬停看详情 */
export function UnlockBadges({ results, compact, max = 7 }: { results?: ProbeResult[]; compact?: boolean; max?: number }) {
  if (!results) return null;
  const shown = results.filter((r) => r.status === 'ok' || r.status === 'partial').slice(0, max);
  if (shown.length === 0) return <span className="text-[11px] text-subtle">无可用解锁</span>;
  return (
    <div className="flex flex-wrap items-center gap-1">
      {shown.map((r) => (
        <Tooltip key={r.service} content={`${SERVICE_LABEL[r.service] ?? r.service}：${STATUS_TEXT[r.status]}${r.region ? ` · ${r.region}` : ''}${r.detail ? ` · ${r.detail}` : ''}`}>
          <span
            className={cn(
              'inline-flex h-[18px] items-center rounded px-1.5 text-[10.5px] font-medium',
              r.status === 'ok' ? 'bg-good-soft text-good' : 'bg-warn-soft text-warn',
              compact && 'px-1',
            )}
          >
            {SERVICE_LABEL[r.service] ?? r.service}
          </span>
        </Tooltip>
      ))}
    </div>
  );
}

export function StatusIcon({ status, className }: { status: ProbeResult['status']; className?: string }) {
  const cls = cn('size-4 shrink-0', className);
  switch (status) {
    case 'ok':
      return <CheckCircle2 className={cn(cls, 'text-good')} />;
    case 'partial':
      return <Info className={cn(cls, 'text-warn')} />;
    case 'blocked':
      return <XCircle className={cn(cls, 'text-bad')} />;
    default:
      return <Ban className={cn(cls, 'text-subtle')} />;
  }
}

export function Toaster() {
  const toasts = useApp((s) => s.toasts);
  const dismiss = useApp((s) => s.dismiss);
  return (
    <div className="pointer-events-none fixed right-4 bottom-4 z-[60] flex flex-col items-end gap-2 max-md:right-3 max-md:bottom-24 max-md:left-3">
      {toasts.map((t) => (
        <button
          key={t.id}
          onClick={() => dismiss(t.id)}
          className="pointer-events-auto flex max-w-sm items-start gap-2 rounded-xl border border-line bg-elevated px-3.5 py-2.5 text-left text-[13px] shadow-pop"
        >
          {t.kind === 'success' ? <CheckCircle2 className="mt-px size-4 shrink-0 text-good" /> : t.kind === 'error' ? <XCircle className="mt-px size-4 shrink-0 text-bad" /> : <Info className="mt-px size-4 shrink-0 text-accent" />}
          <span className="break-words">{t.text}</span>
        </button>
      ))}
    </div>
  );
}

/** 链路展示：A → B → C */
export function ChainPath({ chain, className }: { chain: string[]; className?: string }) {
  return (
    <span className={cn('inline-flex min-w-0 flex-wrap items-center gap-1', className)}>
      {chain.map((c, i) => (
        <span key={i} className="inline-flex min-w-0 items-center gap-1">
          {i > 0 && <span className="text-subtle">→</span>}
          <NodeName name={c} iconClass="size-3.5" />
        </span>
      ))}
    </span>
  );
}
