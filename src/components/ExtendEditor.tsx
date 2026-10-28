// 扩展配置 / 扩展脚本编辑器（与 Clash Verge Rev 的 Merge / Script 语义一致）

import { lazy, Suspense, useEffect, useState } from 'react';
import { AlertTriangle, Info } from 'lucide-react';
import { useApp } from '../store/app';
import { Button, Dialog, Segmented } from './ui';
import type { Notice } from '../lib/types';

const CodeEditor = lazy(() => import('./YamlEditor'));

const ORDER = ['订阅配置', '全局扩展配置', '全局扩展脚本', '订阅扩展配置', '订阅扩展脚本', '应用设置写回', '覆写模块与我的规则'];

export function NoticeList({ notices }: { notices: Notice[] }) {
  if (notices.length === 0) return null;
  return (
    <div className="max-h-32 space-y-1 overflow-auto rounded-lg bg-surface-2 p-2.5 text-xs">
      {notices.map((n, i) => (
        <div key={i} className="flex items-start gap-1.5">
          {n.level === 'info' ? <Info className="mt-0.5 size-3 shrink-0 text-accent" /> : <AlertTriangle className="mt-0.5 size-3 shrink-0 text-warn" />}
          <span className="text-subtle">[{n.scope}]</span>
          <span className="selectable min-w-0 break-words">{n.message}</span>
        </div>
      ))}
    </div>
  );
}

export function ExtendEditor({ scope, title, open, onOpenChange }: { scope: string; title: string; open: boolean; onOpenChange: (v: boolean) => void }) {
  const backend = useApp((s) => s.backend);
  const toast = useApp((s) => s.toast);
  const [kind, setKind] = useState<'merge' | 'script'>('merge');
  const [text, setText] = useState('');
  const [saving, setSaving] = useState(false);
  const [notices, setNotices] = useState<Notice[]>([]);
  const [error, setError] = useState('');

  useEffect(() => {
    if (!open || !backend) return;
    setError('');
    setNotices([]);
    void backend.getExtend(scope, kind).then(setText, (e) => toast('error', String(e)));
  }, [open, scope, kind, backend, toast]);

  const save = async () => {
    if (!backend) return;
    setSaving(true);
    setError('');
    try {
      const n = await backend.saveExtend(scope, kind, text);
      setNotices(n);
      toast('success', '已保存并热重载');
      void useApp.getState().refreshProxies();
      void useApp.getState().refreshRules();
    } catch (e) {
      setError(String(e));
    } finally {
      setSaving(false);
    }
  };

  const step = scope === 'global' ? (kind === 'merge' ? 1 : 2) : kind === 'merge' ? 3 : 4;
  return (
    <Dialog
      open={open}
      onOpenChange={onOpenChange}
      wide
      title={title}
      desc={kind === 'merge' ? '列表与标量直接替换，嵌套对象逐键合并，dns / hosts 整体替换；prepend-/append- 前缀用于插入规则、节点与策略组' : '在沙箱中执行 main(config, profileName)，返回修改后的配置；不能访问网络与文件，单次执行限时 5 秒'}
      footer={
        <>
          <Button onClick={() => onOpenChange(false)}>关闭</Button>
          <Button variant="primary" loading={saving} onClick={() => void save()}>
            校验并保存
          </Button>
        </>
      }
    >
      <div className="space-y-3">
        <div className="flex flex-wrap items-center justify-between gap-2">
          <Segmented size="sm" value={kind} onChange={setKind} options={[{ value: 'merge', label: '扩展配置 YAML' }, { value: 'script', label: '扩展脚本 JS' }]} />
          <div className="flex flex-wrap items-center gap-1 text-[11px] text-subtle">
            {ORDER.map((o, i) => (
              <span key={o} className="flex items-center gap-1">
                {i > 0 && <span>→</span>}
                <span className={i === step ? 'rounded bg-accent-soft px-1 font-medium text-accent' : ''}>{o}</span>
              </span>
            ))}
          </div>
        </div>
        <div className="h-[48vh] overflow-hidden rounded-lg border border-line-strong">
          <Suspense fallback={<div className="p-4 text-xs text-muted">加载编辑器…</div>}>
            <CodeEditor value={text} onChange={setText} language={kind === 'script' ? 'javascript' : 'yaml'} />
          </Suspense>
        </div>
        {error && <div className="selectable rounded-lg bg-bad-soft p-2.5 font-mono text-xs break-words whitespace-pre-wrap text-bad">{error}</div>}
        <NoticeList notices={notices} />
      </div>
    </Dialog>
  );
}
