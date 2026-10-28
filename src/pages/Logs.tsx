// 日志：实时内核日志，按级别过滤、搜索、暂停

import { useEffect, useMemo, useRef, useState } from 'react';
import { useVirtualizer } from '@tanstack/react-virtual';
import { Download, Pause, Play, Search, Trash2 } from 'lucide-react';
import { useApp } from '../store/app';
import { Button, Card, cn, Empty, Input, PageHeader, Segmented } from '../components/ui';

const LEVEL_CLS: Record<string, string> = {
  debug: 'text-subtle',
  info: 'text-accent',
  warning: 'text-warn',
  error: 'text-bad',
};

/** 为 mihomo 连接日志着色：网络类型、目标、命中规则、出口、错误 */
function Highlight({ text }: { text: string }) {
  const m = text.match(/^(\[(?:TCP|UDP)\])\s+(.*?)\s+-->\s+(\S+)(.*)$/);
  if (!m) {
    const err = text.indexOf('error:');
    if (err < 0) return <>{text}</>;
    return (
      <>
        {text.slice(0, err)}
        <span className="text-bad">{text.slice(err)}</span>
      </>
    );
  }
  const [, net, src, dst, rest] = m;
  const rule = rest.match(/match (\S+?\(.*?\)|\S+)/);
  const using = rest.match(/using (.*)$/);
  const err = rest.match(/error: (.*)$/);
  return (
    <>
      <span className="text-subtle">{net}</span> <span className="text-subtle">{src}</span> <span className="text-subtle">→</span> <span className="font-medium text-fg">{dst}</span>
      {rule && (
        <>
          {' '}
          <span className="rounded bg-accent-soft px-1 text-accent">{rule[1]}</span>
        </>
      )}
      {using && (
        <>
          {' '}
          <span className="text-down">{using[1]}</span>
        </>
      )}
      {err && (
        <>
          {' '}
          <span className="text-bad">{err[1]}</span>
        </>
      )}
    </>
  );
}

/** 导出日志：桌面端弹出保存对话框，浏览器中直接下载 */
async function exportLogs(list: { time: number; type: string; payload: string }[]) {
  const { backend, toast } = useApp.getState();
  const text = list.map((l) => `${new Date(l.time).toISOString()} [${l.type.toUpperCase()}] ${l.payload}`).join('\n');
  const name = `auraclash-${new Date().toISOString().slice(0, 19).replace(/[:T]/g, '-')}.log`;
  try {
    if (backend?.kind === 'tauri') {
      const { save } = await import('@tauri-apps/plugin-dialog');
      const path = await save({ defaultPath: name, filters: [{ name: '日志', extensions: ['log', 'txt'] }] });
      if (!path) return;
      await backend.writeTextFile(path, text);
    } else {
      const a = document.createElement('a');
      a.href = URL.createObjectURL(new Blob([text], { type: 'text/plain' }));
      a.download = name;
      a.click();
      URL.revokeObjectURL(a.href);
    }
    toast('success', `已导出 ${list.length} 条日志`);
  } catch (e) {
    toast('error', String(e));
  }
}

export function Logs() {
  const logs = useApp((s) => s.logs);
  const level = useApp((s) => s.logLevel);
  const paused = useApp((s) => s.logsPaused);
  const { setLogLevel, setLogsPaused, clearLogs } = useApp.getState();
  const [q, setQ] = useState('');
  const [follow, setFollow] = useState(true);
  const ref = useRef<HTMLDivElement>(null);
  const shown = useMemo(() => {
    const k = q.toLowerCase();
    return k ? logs.filter((l) => l.payload.toLowerCase().includes(k)) : logs;
  }, [logs, q]);
  const virt = useVirtualizer({ count: shown.length, getScrollElement: () => ref.current, estimateSize: () => 26, overscan: 20 });

  useEffect(() => {
    if (follow && shown.length) virt.scrollToIndex(shown.length - 1, { align: 'end' });
  }, [shown.length, follow, virt]);

  return (
    <>
      <PageHeader
        title="日志"
        actions={
          <>
            <Segmented size="sm" value={level} onChange={setLogLevel} options={['debug', 'info', 'warning', 'error'].map((v) => ({ value: v, label: { debug: '调试', info: '信息', warning: '警告', error: '错误' }[v] }))} />
            <Button size="sm" variant="ghost" icon={paused ? <Play className="size-3.5" /> : <Pause className="size-3.5" />} onClick={() => setLogsPaused(!paused)}>
              {paused ? '继续' : '暂停'}
            </Button>
            <Button size="sm" variant="ghost" icon={<Download className="size-3.5" />} onClick={() => void exportLogs(shown)}>
              导出
            </Button>
            <Button size="sm" variant="ghost" icon={<Trash2 className="size-3.5" />} onClick={clearLogs}>
              清空
            </Button>
          </>
        }
      />
      <Card className="overflow-hidden">
        <div className="flex items-center gap-2 border-b border-line p-3">
          <Input icon={<Search className="size-3.5" />} value={q} onChange={(e) => setQ(e.target.value)} placeholder="搜索日志" className="w-72 max-sm:flex-1" />
          <span className="ml-auto text-xs text-subtle">{shown.length} 条</span>
        </div>
        <div
          ref={ref}
          onScroll={(e) => {
            const el = e.currentTarget;
            setFollow(el.scrollHeight - el.scrollTop - el.clientHeight < 40);
          }}
          className="h-[calc(100vh-230px)] min-h-[300px] overflow-auto font-mono text-[11.5px]"
        >
          {shown.length === 0 ? (
            <Empty title="等待日志…" desc="内核产生的日志会实时显示在这里" />
          ) : (
            <div style={{ height: virt.getTotalSize(), position: 'relative' }}>
              {virt.getVirtualItems().map((vi) => {
                const l = shown[vi.index];
                return (
                  <div key={vi.key} data-index={vi.index} ref={virt.measureElement} className="selectable absolute inset-x-0 flex gap-3 px-4 py-1 hover:bg-surface-2" style={{ top: vi.start }}>
                    <span className="num shrink-0 text-subtle">{new Date(l.time).toLocaleTimeString('zh-CN', { hour12: false })}</span>
                    <span className={cn('w-12 shrink-0 uppercase', LEVEL_CLS[l.type])}>{l.type === 'warning' ? 'warn' : l.type}</span>
                    <span className="min-w-0 break-words text-muted">
                      <Highlight text={l.payload} />
                    </span>
                  </div>
                );
              })}
            </div>
          )}
        </div>
      </Card>
    </>
  );
}
