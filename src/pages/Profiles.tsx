// 订阅：配置文件管理 + AuraSub 多订阅聚合与节点清洗工坊

import { lazy, Suspense, useEffect, useMemo, useState } from 'react';
import {
  ArrowRight,
  CheckCircle2,
  Copy,
  ExternalLink,
  FileCode2,
  FileUp,
  GripVertical,
  Puzzle,
  QrCode,
  ScrollText,
  Settings2,
  Filter,
  Home,
  Layers,
  Link2,
  Pencil,
  Plus,
  RefreshCw,
  Sparkles,
  Trash2,
  Wand2,
  XCircle,
} from 'lucide-react';
import { useApp } from '../store/app';
import { Badge, Button, Card, CardHeader, cn, Dialog, Empty, Field, IconButton, Input, PageHeader, Progress, Segmented, Select, Switch, Textarea, Tooltip } from '../components/ui';
import { Flag, NodeName } from '../components/common';
import { ExtendEditor, NoticeList } from '../components/ExtendEditor';
import type { Notice } from '../lib/types';
import { daysUntil, formatBytes, formatRelative } from '../lib/format';
import { ConsentDialog, PanelStatus } from '../components/panel';
import type { AuraSubConfig, PipelineReport, Profile, SubSource } from '../lib/types';
import { openExternal } from '../lib/external';

const YamlEditor = lazy(() => import('../components/YamlEditor'));


// ===================== 配置文件 =====================

function ImportBar() {
  const backend = useApp((s) => s.backend);
  const toast = useApp((s) => s.toast);
  const pending = useApp((s) => s.pendingImport);
  const [url, setUrl] = useState('');
  const [insecure, setInsecure] = useState(false);
  const [busy, setBusy] = useState(false);
  useEffect(() => {
    if (pending) setUrl(pending.url);
  }, [pending]);
  const submit = async () => {
    if (!backend || !url.trim()) return;
    setBusy(true);
    try {
      const p = await backend.importProfile(url.trim(), pending?.url === url.trim() ? pending?.name : undefined, insecure);
      useApp.getState().setPendingImport(null);
      toast('success', `已导入「${p.name}」，共 ${p.nodeCount} 个节点`);
      setUrl('');
      void useApp.getState().refreshProfiles();
      void useApp.getState().refreshProxies();
    } catch (e) {
      toast('error', `导入失败：${e}`);
    } finally {
      setBusy(false);
    }
  };
  return (
    <>
    {pending && (
      <div className="mb-3 flex items-center gap-2 rounded-lg bg-accent-soft px-3 py-2 text-xs text-accent">
        <ExternalLink className="size-3.5 shrink-0" />
        <span className="min-w-0 flex-1 truncate">来自 clash:// 链接{pending.name ? `「${pending.name}」` : ''}的订阅，确认无误后点击「导入订阅」</span>
        <button className="shrink-0 underline" onClick={() => { useApp.getState().setPendingImport(null); setUrl(''); }}>
          忽略
        </button>
      </div>
    )}
    <form
      onSubmit={(e) => {
        e.preventDefault();
        void submit();
      }}
      className="flex gap-2 max-sm:flex-col"
    >
      <Input value={url} onChange={(e) => setUrl(e.target.value)} placeholder="粘贴订阅链接（支持 Clash YAML、Base64、SIP008 与节点分享链接）" className="flex-1" />
      <Tooltip content="仅在订阅服务器证书无效且你信任该地址时开启">
        <label className="flex shrink-0 items-center gap-1.5 text-xs text-muted">
          <Switch checked={insecure} onChange={setInsecure} label="允许无效证书" />
          允许无效证书
        </label>
      </Tooltip>
      <Button type="submit" variant="primary" loading={busy} disabled={!url.trim()} icon={<Plus className="size-4" />}>
        导入订阅
      </Button>
    </form>
    </>
  );
}

function ProfileCard({ p, active, onEdit, onOptions, onExtend, onQr, dragProps }: { p: Profile; active: boolean; onEdit: () => void; onOptions: () => void; onExtend: () => void; onQr: () => void; dragProps: React.HTMLAttributes<HTMLDivElement> & { draggable: boolean } }) {
  const { backend, toast, patchSettings } = useApp.getState();
  const [busy, setBusy] = useState<'' | 'update' | 'delete' | 'use'>('');
  const [confirm, setConfirm] = useState(false);
  const [consent, setConsent] = useState(false);
  const ui = p.userinfo;
  const used = ui ? ui.upload + ui.download : 0;
  const ratio = ui?.total ? used / ui.total : 0;
  const days = ui ? daysUntil(ui.expire) : null;

  const act = async (kind: typeof busy, fn: () => Promise<unknown>, ok: string) => {
    setBusy(kind);
    try {
      await fn();
      toast('success', ok);
      void useApp.getState().refreshProfiles();
      void useApp.getState().refreshProxies();
    } catch (e) {
      toast('error', String(e));
    } finally {
      setBusy('');
    }
  };

  return (
    <Card data-testid="profile-card" className={cn('group/card flex min-w-0 flex-col p-4', active && 'border-accent ring-2 ring-accent/15')} {...dragProps}>
      <div data-testid="profile-card-header" className="flex min-w-0 items-start gap-2">
        <GripVertical className="mt-1 -ml-2 hidden size-4 shrink-0 cursor-grab text-subtle opacity-0 transition-opacity group-hover/card:opacity-100 sm:block" aria-label="拖动排序" />
        <div className="min-w-0 flex-1">
          <h3 className="line-clamp-2 min-h-10 break-all text-[14px] leading-5 font-semibold" title={p.name}>{p.name.trim() || (p.managed ? '我的订阅' : '未命名订阅')}</h3>
          <div className="mt-2 flex flex-wrap items-center gap-1.5">
            {active && <Badge tone="accent">使用中</Badge>}
            {p.managed && <Badge>账号订阅</Badge>}
            <Badge>{{ remote: '远程订阅', local: '本地', aura: 'AuraSub 聚合' }[p.kind]}</Badge>
          </div>
        </div>
      </div>
      <div className="mt-2 flex flex-wrap items-center gap-x-1.5 gap-y-1 text-[11px] text-subtle">
        <span>更新于 {formatRelative(p.updatedAt)}</span>
        {p.updateMinutes > 0 && <span>· 每 {p.updateMinutes >= 60 ? `${Math.round(p.updateMinutes / 60)} 小时` : `${p.updateMinutes} 分钟`}</span>}
      </div>
      <div role="group" aria-label="订阅操作" className="mt-3 flex min-h-8 flex-wrap items-center justify-end gap-1 border-t border-line pt-2">
          {p.kind !== 'local' && (
            <IconButton label="更新" disabled={busy !== ''} onClick={() => void act('update', () => backend!.updateProfile(p.id), `「${p.name}」已更新`)}>
              <RefreshCw className={cn('size-3.5', busy === 'update' && 'spin')} />
            </IconButton>
          )}
          <IconButton label="编辑配置文件" onClick={onEdit}>
            <Pencil className="size-3.5" />
          </IconButton>
          <IconButton label="扩展配置与脚本" onClick={onExtend}>
            <Puzzle className="size-3.5" />
          </IconButton>
          <IconButton label="订阅选项" onClick={onOptions}>
            <Settings2 className="size-3.5" />
          </IconButton>
          {p.homeUrl && (
            <IconButton label="打开机场首页" onClick={() => void openExternal(p.homeUrl)}>
              <ExternalLink className="size-3.5" />
            </IconButton>
          )}
          {p.url && (
            <IconButton label="二维码分享" onClick={onQr}>
              <QrCode className="size-3.5" />
            </IconButton>
          )}
          {p.url && (
            <IconButton
              label="复制订阅链接"
              onClick={() => {
                void navigator.clipboard.writeText(p.url);
                toast('info', '已复制订阅链接');
              }}
            >
              <Copy className="size-3.5" />
            </IconButton>
          )}
          {!p.managed && (
            <IconButton label="删除" onClick={() => setConfirm(true)} className="hover:text-bad">
              <Trash2 className="size-3.5" />
            </IconButton>
          )}
      </div>

      <div className="mt-4 grid grid-cols-3 gap-2 text-center">
        {[
          ['节点', p.nodeCount],
          ['策略组', p.groupCount],
          ['规则', p.ruleCount],
        ].map(([k, v]) => (
          <div key={k} className="rounded-lg bg-surface-2 py-2">
            <div className="num font-mono text-[15px] font-semibold">{v}</div>
            <div className="text-[11px] text-subtle">{k}</div>
          </div>
        ))}
      </div>

      <div className="mt-4 space-y-1.5">
        {ui && ui.total > 0 ? (
          <>
            <Progress value={ratio} tone={ratio > 0.9 ? 'bad' : ratio > 0.7 ? 'warn' : 'accent'} />
            <div className="flex justify-between text-[11px] text-subtle">
              <span>
                已用 {formatBytes(used)} / {formatBytes(ui.total)}
              </span>
              <span className={cn(days !== null && days < 7 && 'text-warn')}>{days === null ? '长期有效' : days >= 0 ? `${days} 天后到期` : '已到期'}</span>
            </div>
          </>
        ) : (
          <div className="text-[11px] text-subtle">{p.kind === 'local' ? '本地配置不会自动更新' : '订阅未提供流量信息'}</div>
        )}
        {p.lastError && (
          <div className="flex items-start gap-1 text-[11px] text-bad">
            <XCircle className="mt-px size-3 shrink-0" />
            上次更新失败：{p.lastError}
          </div>
        )}
        {p.panel && <PanelStatus profile={p} onManage={() => setConsent(true)} />}
      </div>
      <ConsentDialog profile={p} open={consent} onOpenChange={setConsent} />

      <div className="mt-4 flex gap-2 pt-1">
        {!active && (
          <Button size="sm" variant="soft" className="flex-1" loading={busy === 'use'} onClick={() => void act('use', () => patchSettings({ activeProfile: p.id }), `已切换到「${p.name}」`)}>
            使用此配置
          </Button>
        )}
      </div>

      <Dialog
        open={confirm}
        onOpenChange={setConfirm}
        title={`删除「${p.name}」？`}
        desc="配置文件将从磁盘删除，此操作无法撤销。"
        footer={
          <>
            <Button onClick={() => setConfirm(false)}>取消</Button>
            <Button
              variant="danger"
              loading={busy === 'delete'}
              onClick={() => {
                setConfirm(false);
                void act('delete', () => backend!.deleteProfile(p.id), '已删除');
              }}
            >
              删除
            </Button>
          </>
        }
      >
        <p className="text-[13px] text-muted">{active ? '这是正在使用的配置，删除后将自动切换到下一个配置。' : '删除后可以重新导入。'}</p>
      </Dialog>
    </Card>
  );
}

function EditorDialog({ profile, open, onOpenChange }: { profile: Profile | null; open: boolean; onOpenChange: (v: boolean) => void }) {
  const backend = useApp((s) => s.backend);
  const toast = useApp((s) => s.toast);
  const [text, setText] = useState('');
  const [name, setName] = useState('');
  const [saving, setSaving] = useState(false);
  const isNew = !profile;

  useEffect(() => {
    if (!open) return;
    setName(profile?.name ?? '');
    setText(isNew ? '# 粘贴完整的 Clash/mihomo 配置，或每行一个节点分享链接\n' : '');
    if (profile && backend) void backend.readProfile(profile.id).then(setText).catch((e) => toast('error', String(e)));
  }, [open, profile, backend, isNew, toast]);

  const save = async () => {
    if (!backend) return;
    setSaving(true);
    try {
      if (profile) await backend.saveProfile(profile.id, text, name);
      else await backend.createLocalProfile(name, text);
      toast('success', '配置已保存');
      onOpenChange(false);
      void useApp.getState().refreshProfiles();
      void useApp.getState().refreshProxies();
    } catch (e) {
      toast('error', String(e));
    } finally {
      setSaving(false);
    }
  };

  return (
    <Dialog
      open={open}
      onOpenChange={onOpenChange}
      wide
      title={isNew ? '新建本地配置' : `编辑「${profile?.name}」`}
      desc={profile?.kind === 'remote' ? '注意：远程订阅更新时会覆盖手动修改，持久的改动建议写在「规则与覆写」中' : undefined}
      footer={
        <>
          <Button onClick={() => onOpenChange(false)}>取消</Button>
          <Button variant="primary" loading={saving} onClick={() => void save()}>
            保存{profile ? '并重载' : ''}
          </Button>
        </>
      }
    >
      <div className="space-y-3">
        <Field label="名称">
          <Input value={name} onChange={(e) => setName(e.target.value)} placeholder="本地配置" />
        </Field>
        <div className="h-[52vh] overflow-hidden rounded-lg border border-line-strong">
          <Suspense fallback={<div className="p-4 text-xs text-muted">加载编辑器…</div>}>
            <YamlEditor value={text} onChange={setText} />
          </Suspense>
        </div>
      </div>
    </Dialog>
  );
}

function ProfileOptionsDialog({ profile, onOpenChange }: { profile: Profile | null; onOpenChange: (v: boolean) => void }) {
  const backend = useApp((s) => s.backend);
  const toast = useApp((s) => s.toast);
  const [draft, setDraft] = useState<Profile | null>(profile);
  useEffect(() => setDraft(profile), [profile]);
  if (!draft) return null;
  const set = <K extends keyof Profile>(k: K, v: Profile[K]) => setDraft({ ...draft, [k]: v });
  const save = async () => {
    try {
      await backend!.updateProfileOptions(draft.id, { name: draft.name, url: draft.url, updateMinutes: draft.updateMinutes, updateVia: draft.updateVia, allowInsecure: draft.allowInsecure, userAgent: draft.userAgent });
      toast('success', '订阅选项已保存');
      onOpenChange(false);
    } catch (e) {
      toast('error', String(e));
    }
  };
  const remote = draft.kind === 'remote';
  return (
    <Dialog open={!!profile} onOpenChange={onOpenChange} title="订阅选项" footer={<><Button onClick={() => onOpenChange(false)}>取消</Button><Button variant="primary" onClick={() => void save()}>保存</Button></>}>
      <div className="space-y-4">
        <Field label="名称">
          <Input value={draft.name} onChange={(e) => set('name', e.target.value)} />
        </Field>
        {remote && (
          <>
            <Field label="订阅链接">
              <Input value={draft.url} onChange={(e) => set('url', e.target.value)} className="font-mono text-xs" />
            </Field>
            <div className="grid grid-cols-2 gap-3">
              <Field label="自动更新间隔" hint="订阅响应头 profile-update-interval 会自动填入">
                <Select value={draft.updateMinutes} onChange={(e) => set('updateMinutes', +e.target.value)}>
                  {[[0, '跟随全局设置'], [60, '1 小时'], [180, '3 小时'], [360, '6 小时'], [720, '12 小时'], [1440, '24 小时'], [4320, '3 天']].map(([v, l]) => (
                    <option key={v} value={v}>{l}</option>
                  ))}
                  {![0, 60, 180, 360, 720, 1440, 4320].includes(draft.updateMinutes) && <option value={draft.updateMinutes}>{draft.updateMinutes} 分钟</option>}
                </Select>
              </Field>
              <Field label="更新方式">
                <Select value={draft.updateVia || 'auto'} onChange={(e) => set('updateVia', e.target.value as Profile['updateVia'])}>
                  <option value="auto">先直连，失败后经代理</option>
                  <option value="direct">仅直连</option>
                  <option value="proxy">仅经本地代理</option>
                </Select>
              </Field>
            </div>
            <Field label="User-Agent" hint="留空使用全局设置；部分机场依据 UA 返回不同格式">
              <Input value={draft.userAgent} onChange={(e) => set('userAgent', e.target.value)} placeholder="clash.meta" className="font-mono text-xs" />
            </Field>
            <label className="flex items-center justify-between rounded-xl border border-line p-3">
              <div>
                <div className="text-[13px]">允许无效证书（危险）</div>
                <div className="text-xs text-muted">仅在订阅服务器证书过期或自签且你信任该地址时开启</div>
              </div>
              <Switch checked={draft.allowInsecure} onChange={(v) => set('allowInsecure', v)} />
            </label>
          </>
        )}
      </div>
    </Dialog>
  );
}

function QrDialog({ profile, onOpenChange }: { profile: Profile | null; onOpenChange: (v: boolean) => void }) {
  const [src, setSrc] = useState('');
  useEffect(() => {
    if (!profile?.url) return;
    void import('qrcode').then((q) => q.toDataURL(profile.url, { width: 280, margin: 1 }).then(setSrc));
  }, [profile]);
  return (
    <Dialog open={!!profile} onOpenChange={onOpenChange} title={`分享「${profile?.name ?? ''}」`} desc="用手机客户端扫码导入。订阅链接等同于账号凭证，请勿分享给他人">
      <div className="flex flex-col items-center gap-3">
        {src && <img src={src} alt="订阅二维码" className="size-64 rounded-xl bg-white p-2" />}
        <div className="selectable max-w-full font-mono text-[11px] break-all text-subtle">{profile?.url}</div>
      </div>
    </Dialog>
  );
}

function TextViewer({ title, text, open, onOpenChange, desc }: { title: string; text: string; open: boolean; onOpenChange: (v: boolean) => void; desc?: string }) {
  return (
    <Dialog open={open} onOpenChange={onOpenChange} wide title={title} desc={desc}>
      <div className="h-[60vh] overflow-hidden rounded-lg border border-line-strong">
        <Suspense fallback={null}>
          <YamlEditor value={text} readOnly />
        </Suspense>
      </div>
    </Dialog>
  );
}

/** 拖入配置文件导入：Tauri 下使用原生拖放事件，浏览器下使用 HTML5 拖放 */
function useFileDrop(onFile: (name: string, text: string) => void) {
  const [over, setOver] = useState(false);
  const backend = useApp((s) => s.backend);
  useEffect(() => {
    if (backend?.kind === 'tauri') {
      let un: (() => void) | undefined;
      void import('@tauri-apps/api/webview').then(({ getCurrentWebview }) =>
        getCurrentWebview()
          .onDragDropEvent(async (e) => {
            if (e.payload.type === 'over' || e.payload.type === 'enter') setOver(true);
            else if (e.payload.type === 'leave') setOver(false);
            else if (e.payload.type === 'drop') {
              setOver(false);
              for (const path of e.payload.paths.filter((p) => /\.(ya?ml|txt|conf)$/i.test(p))) {
                onFile(path.split(/[\\/]/).pop() ?? path, await backend.readTextFile(path));
              }
            }
          })
          .then((f) => (un = f)),
      );
      return () => un?.();
    }
    const onOver = (e: DragEvent) => {
      e.preventDefault();
      setOver(true);
    };
    const onLeave = () => setOver(false);
    const onDrop = async (e: DragEvent) => {
      e.preventDefault();
      setOver(false);
      for (const f of Array.from(e.dataTransfer?.files ?? [])) onFile(f.name, await f.text());
    };
    window.addEventListener('dragover', onOver);
    window.addEventListener('dragleave', onLeave);
    window.addEventListener('drop', onDrop);
    return () => {
      window.removeEventListener('dragover', onOver);
      window.removeEventListener('dragleave', onLeave);
      window.removeEventListener('drop', onDrop);
    };
  }, [backend, onFile]);
  return over;
}

function ProfilesTab() {
  const profiles = useApp((s) => s.profiles);
  const active = useApp((s) => s.settings?.activeProfile);
  const backend = useApp((s) => s.backend);
  const toast = useApp((s) => s.toast);
  const [editing, setEditing] = useState<Profile | null>(null);
  const [editorOpen, setEditorOpen] = useState(false);
  const [updatingAll, setUpdatingAll] = useState(false);
  const [options, setOptions] = useState<Profile | null>(null);
  const [qr, setQr] = useState<Profile | null>(null);
  const [extend, setExtend] = useState<{ scope: string; title: string } | null>(null);
  const [viewer, setViewer] = useState<{ title: string; text: string; desc?: string } | null>(null);
  const [notices, setNotices] = useState<Notice[] | null>(null);
  const [dragId, setDragId] = useState<string | null>(null);

  const importText = async (name: string, text: string) => {
    try {
      const p = await backend!.createLocalProfile(name.replace(/\.(ya?ml|txt|conf)$/i, ''), text);
      toast('success', `已导入本地配置「${p.name}」`);
    } catch (e) {
      toast('error', `导入失败：${e}`);
    }
  };
  const dropping = useFileDrop((name, text) => void importText(name, text));

  const pickFile = async () => {
    if (backend?.kind !== 'tauri') return toast('info', '浏览器预览中请直接把文件拖进窗口');
    const { open } = await import('@tauri-apps/plugin-dialog');
    const path = await open({ multiple: false, filters: [{ name: '配置文件', extensions: ['yaml', 'yml', 'txt', 'conf'] }] });
    if (typeof path === 'string') await importText(path.split(/[\\/]/).pop() ?? '本地配置', await backend.readTextFile(path));
  };

  const dragProps = (id: string) => ({
    draggable: true,
    onDragStart: () => setDragId(id),
    onDragEnd: () => setDragId(null),
    onDragOver: (e: React.DragEvent) => e.preventDefault(),
    onDrop: (e: React.DragEvent) => {
      e.preventDefault();
      if (!dragId || dragId === id) return;
      const ids = profiles.map((p) => p.id).filter((x) => x !== dragId);
      ids.splice(ids.indexOf(id), 0, dragId);
      void backend?.reorderProfiles(ids);
      setDragId(null);
    },
  });

  const updateAll = async () => {
    if (!backend) return;
    setUpdatingAll(true);
    const remote = profiles.filter((p) => p.kind !== 'local');
    const results = await Promise.allSettled(remote.map((p) => backend.updateProfile(p.id)));
    const failed = results.filter((r) => r.status === 'rejected').length;
    toast(failed ? 'error' : 'success', failed ? `${remote.length - failed} 个成功，${failed} 个失败` : `已更新 ${remote.length} 个订阅`);
    setUpdatingAll(false);
    void useApp.getState().refreshProfiles();
  };

  return (
    <div className="relative space-y-4">
      {dropping && (
        <div className="pointer-events-none fixed inset-0 z-40 flex items-center justify-center bg-accent/10 backdrop-blur-[1px]">
          <div className="rounded-2xl border-2 border-dashed border-accent bg-elevated px-8 py-6 text-center shadow-pop">
            <FileUp className="mx-auto size-6 text-accent" />
            <div className="mt-2 text-[14px] font-medium">松开即可导入配置文件</div>
          </div>
        </div>
      )}
      <Card className="p-4">
        <ImportBar />
        <div className="mt-3 flex flex-wrap items-center gap-2 text-xs text-muted">
          <Button
            size="sm"
            variant="ghost"
            icon={<Plus className="size-3.5" />}
            onClick={() => {
              setEditing(null);
              setEditorOpen(true);
            }}
          >
            新建本地配置
          </Button>
          <Button size="sm" variant="ghost" icon={<RefreshCw className={cn('size-3.5', updatingAll && 'spin')} />} disabled={updatingAll} onClick={() => void updateAll()}>
            全部更新
          </Button>
          <Button size="sm" variant="ghost" icon={<FileUp className="size-3.5" />} onClick={() => void pickFile()}>
            从文件导入
          </Button>
          <span className="mx-1 h-4 w-px bg-line max-sm:hidden" />
          <Button size="sm" variant="ghost" icon={<Puzzle className="size-3.5" />} onClick={() => setExtend({ scope: 'global', title: '全局扩展（作用于所有订阅）' })}>
            全局扩展
          </Button>
          <Button
            size="sm"
            variant="ghost"
            icon={<FileCode2 className="size-3.5" />}
            onClick={async () => {
              try {
                setViewer({ title: '运行时配置', text: await backend!.runtimeConfig(), desc: '订阅经扩展、应用设置、覆写模块与我的规则处理后，内核实际使用的配置' });
              } catch (e) {
                toast('error', String(e));
              }
            }}
          >
            运行时配置
          </Button>
          <Button size="sm" variant="ghost" icon={<ScrollText className="size-3.5" />} onClick={async () => setNotices(await backend!.notices())}>
            扩展日志
          </Button>
          <span className="ml-auto text-subtle max-lg:hidden">支持拖入 YAML 文件；纯节点链接会自动生成分组与规则</span>
        </div>
      </Card>
      {profiles.length === 0 ? (
        <Card>
          <Empty icon={<Layers className="size-5" />} title="还没有配置" desc="导入机场订阅，或在「AuraSub 聚合工坊」中把多个订阅与自建节点合并成一份配置" />
        </Card>
      ) : (
        <div className="grid grid-cols-[repeat(auto-fill,minmax(min(100%,300px),1fr))] gap-4">
          {profiles.map((p) => (
            <ProfileCard
              key={p.id}
              p={p}
              active={p.id === active}
              onEdit={() => {
                setEditing(p);
                setEditorOpen(true);
              }}
              onOptions={() => setOptions(p)}
              onExtend={() => setExtend({ scope: p.id, title: `「${p.name}」的扩展` })}
              onQr={() => setQr(p)}
              dragProps={dragProps(p.id)}
            />
          ))}
        </div>
      )}
      <EditorDialog profile={editing} open={editorOpen} onOpenChange={setEditorOpen} />
      <ProfileOptionsDialog profile={options} onOpenChange={(v) => !v && setOptions(null)} />
      <QrDialog profile={qr} onOpenChange={(v) => !v && setQr(null)} />
      {extend && <ExtendEditor scope={extend.scope} title={extend.title} open onOpenChange={(v) => !v && setExtend(null)} />}
      {viewer && <TextViewer {...viewer} open onOpenChange={(v) => !v && setViewer(null)} />}
      <Dialog open={notices !== null} onOpenChange={(v) => !v && setNotices(null)} title="扩展日志" desc="最近一次生成运行配置时，扩展配置、扩展脚本与端口检查产生的提示">
        {notices && notices.length > 0 ? <NoticeList notices={notices} /> : <div className="py-6 text-center text-xs text-subtle">没有提示</div>}
      </Dialog>
    </div>
  );
}

// ===================== AuraSub 聚合工坊 =====================

const newId = () => Math.random().toString(36).slice(2, 10);

function SourceDialog({ source, open, onOpenChange, onSave }: { source: SubSource | null; open: boolean; onOpenChange: (v: boolean) => void; onSave: (s: SubSource) => void }) {
  const [draft, setDraft] = useState<SubSource | null>(source);
  useEffect(() => setDraft(source), [source, open]);
  if (!draft) return null;
  const set = <K extends keyof SubSource>(k: K, v: SubSource[K]) => setDraft({ ...draft, [k]: v });
  const valid = draft.name.trim() && (draft.kind === 'manual' ? draft.content.trim() : /^https?:\/\//.test(draft.url.trim()));
  return (
    <Dialog
      open={open}
      onOpenChange={onOpenChange}
      title={draft.kind === 'manual' ? '自建节点池' : '远程订阅来源'}
      footer={
        <>
          <Button onClick={() => onOpenChange(false)}>取消</Button>
          <Button variant="primary" disabled={!valid} onClick={() => onSave(draft)}>
            保存
          </Button>
        </>
      }
    >
      <div className="space-y-4">
        <Segmented
          value={draft.kind}
          onChange={(v) => set('kind', v)}
          options={[
            { value: 'remote', label: '远程订阅' },
            { value: 'manual', label: '手动节点' },
          ]}
        />
        <div className="grid grid-cols-2 gap-3">
          <Field label="名称" hint="会作为节点名中的来源标签">
            <Input value={draft.name} onChange={(e) => set('name', e.target.value)} placeholder="例如：主力" />
          </Field>
          <Field label="标签（可选）" hint="留空则使用名称">
            <Input value={draft.prefix} onChange={(e) => set('prefix', e.target.value)} placeholder="例如：A" />
          </Field>
        </div>
        {draft.kind === 'remote' ? (
          <Field label="订阅链接">
            <Input value={draft.url} onChange={(e) => set('url', e.target.value)} placeholder="https://" />
          </Field>
        ) : (
          <Field label="节点链接" hint="每行一个，支持 vless / vmess / trojan / ss / hy2 / tuic / socks5 / anytls">
            <Textarea value={draft.content} onChange={(e) => set('content', e.target.value)} rows={6} placeholder={'socks5://user:pass@203.0.113.10:1080#US 家宽\nhy2://password@example.com:443#HK'} />
          </Field>
        )}
        <label className="flex cursor-pointer items-start justify-between gap-4 rounded-xl border border-line bg-surface-2 p-3">
          <div>
            <div className="flex items-center gap-1.5 text-[13px] font-medium">
              <Home className="size-3.5 text-up" />
              设为落地池
            </div>
            <div className="mt-0.5 text-xs text-muted">这些节点会自动挂到「前置跳板」后面：本机 → 机场高速节点 → 落地节点 → 目标网站。适合静态住宅 IP 访问 AI 服务。</div>
          </div>
          <Switch checked={draft.landing} onChange={(v) => set('landing', v)} />
        </label>
      </div>
    </Dialog>
  );
}

const STEPS = [
  { icon: Filter, title: '过滤伪节点', desc: '剔除“剩余流量 / 到期 / 官网”等提示信息' },
  { icon: Copy, title: '相同连接去重', desc: '连接参数完全相同才合并，保留不同凭证、SNI 与传输方式' },
  { icon: Wand2, title: '标准化命名', desc: '识别地区、倍率、线路，统一为 HK-01 IEPL [来源·倍率]' },
  { icon: Link2, title: '链式挂载', desc: '落地池节点注入 dialer-proxy，自动生成地区组与分流规则' },
];

function Pipeline({ report }: { report: PipelineReport | null }) {
  const fetched = report?.sources.reduce((a, s) => a + s.fetched, 0) ?? null;
  const counts = report ? [`−${report.filtered}`, `−${report.duplicated}`, `${report.total} 个`, `${report.landing} 个落地`] : [];
  return (
    <div className="grid grid-cols-4 gap-2 max-md:grid-cols-2">
      {STEPS.map((s, i) => (
        <div key={s.title} className="relative rounded-xl border border-line bg-surface-2 p-3">
          <div className="flex items-center justify-between">
            <span className="flex size-6 items-center justify-center rounded-md bg-accent-soft text-accent">
              <s.icon className="size-3.5" />
            </span>
            {report && <span className="num font-mono text-xs font-semibold text-fg">{counts[i]}</span>}
          </div>
          <div className="mt-2 text-[13px] font-medium">
            {i + 1}. {s.title}
          </div>
          <div className="mt-0.5 text-[11px] leading-relaxed text-subtle">{s.desc}</div>
          {i < 3 && <ArrowRight className="absolute top-1/2 -right-2.5 z-10 size-3.5 -translate-y-1/2 text-subtle max-md:hidden" />}
        </div>
      ))}
      {fetched !== null && <div className="col-span-full text-[11px] text-subtle">本次共拉取 {fetched} 个原始节点</div>}
    </div>
  );
}

function AuraSubTab() {
  const backend = useApp((s) => s.backend);
  const toast = useApp((s) => s.toast);
  const [cfg, setCfg] = useState<AuraSubConfig | null>(null);
  const [report, setReport] = useState<PipelineReport | null>(null);
  const [busy, setBusy] = useState<'' | 'preview' | 'apply'>('');
  const [editing, setEditing] = useState<SubSource | null>(null);
  const [dialogOpen, setDialogOpen] = useState(false);
  const [filter, setFilter] = useState('');

  useEffect(() => {
    void backend?.aurasubGet().then(setCfg);
  }, [backend]);

  const save = (next: AuraSubConfig) => {
    setCfg(next);
    void backend?.aurasubSave(next);
  };

  const shownNodes = useMemo(() => {
    if (!report) return [];
    const k = filter.toLowerCase();
    return report.nodes.filter((n) => !k || n.name.toLowerCase().includes(k) || n.original.toLowerCase().includes(k));
  }, [report, filter]);

  if (!cfg) return null;
  const opts = cfg.options;
  const setOpt = <K extends keyof typeof opts>(k: K, v: (typeof opts)[K]) => save({ ...cfg, options: { ...opts, [k]: v } });

  const run = async (kind: 'preview' | 'apply') => {
    if (!backend) return;
    setBusy(kind);
    try {
      if (kind === 'preview') {
        setReport(await backend.aurasubPreview(cfg));
      } else {
        const [p, r] = await backend.aurasubApply(cfg);
        setReport(r);
        toast('success', `已生成「${p.name}」并启用：${r.total} 个节点`);
        void useApp.getState().refreshProfiles();
        void useApp.getState().refreshProxies();
      }
      setCfg(await backend.aurasubGet());
    } catch (e) {
      toast('error', String(e));
    } finally {
      setBusy('');
    }
  };

  const addSource = (kind: SubSource['kind']) => {
    setEditing({ id: newId(), name: '', kind, url: '', content: '', enabled: true, prefix: '', landing: kind === 'manual', userinfo: null, updatedAt: 0 });
    setDialogOpen(true);
  };

  return (
    <div className="grid grid-cols-12 gap-4">
      <Card className="col-span-12 xl:col-span-5">
        <CardHeader
          title="订阅来源"
          desc="多个机场订阅 + 自建节点，合并为一份配置"
          actions={
            <>
              <Button size="sm" variant="ghost" icon={<Plus className="size-3.5" />} onClick={() => addSource('remote')}>
                订阅
              </Button>
              <Button size="sm" variant="ghost" icon={<Home className="size-3.5" />} onClick={() => addSource('manual')}>
                节点池
              </Button>
            </>
          }
        />
        <div className="space-y-2 px-3 pb-3">
          {cfg.sources.length === 0 && <Empty title="还没有来源" desc="添加一个机场订阅，或粘贴自建节点链接作为落地池" />}
          {cfg.sources.map((s) => {
            const ui = s.userinfo;
            const rep = report?.sources.find((r) => r.id === s.id);
            return (
              <div key={s.id} className={cn('rounded-xl border border-line p-3 transition-opacity', !s.enabled && 'opacity-55')}>
                <div className="flex items-center gap-2">
                  <Switch
                    checked={s.enabled}
                    onChange={(v) => save({ ...cfg, sources: cfg.sources.map((x) => (x.id === s.id ? { ...x, enabled: v } : x)) })}
                    label="启用"
                  />
                  <span className="min-w-0 flex-1 truncate text-[13px] font-medium">{s.name}</span>
                  {s.landing && (
                    <Badge tone="up">
                      <Home className="size-3" />
                      落地池
                    </Badge>
                  )}
                  <Badge>{s.kind === 'manual' ? `${s.content.split('\n').filter((l) => l.includes('://')).length} 个节点` : '订阅'}</Badge>
                  <IconButton
                    label="编辑"
                    onClick={() => {
                      setEditing(s);
                      setDialogOpen(true);
                    }}
                  >
                    <Pencil className="size-3.5" />
                  </IconButton>
                  <IconButton label="移除" className="hover:text-bad" onClick={() => save({ ...cfg, sources: cfg.sources.filter((x) => x.id !== s.id) })}>
                    <Trash2 className="size-3.5" />
                  </IconButton>
                </div>
                <div className="mt-1.5 truncate pl-10 font-mono text-[11px] text-subtle">{s.kind === 'remote' ? s.url : s.content.split('\n')[0]}</div>
                {(ui?.total || rep) && (
                  <div className="mt-2 space-y-1 pl-10">
                    {ui && ui.total > 0 && <Progress value={(ui.upload + ui.download) / ui.total} className="h-1" />}
                    <div className="flex flex-wrap gap-x-3 text-[11px] text-subtle">
                      {ui && ui.total > 0 && (
                        <span>
                          {formatBytes(ui.upload + ui.download)} / {formatBytes(ui.total)}
                        </span>
                      )}
                      {ui && daysUntil(ui.expire) !== null && <span>{daysUntil(ui.expire)} 天后到期</span>}
                      {rep &&
                        (rep.error ? (
                          <span className="text-bad">失败：{rep.error}</span>
                        ) : (
                          <Tooltip content={rep.filteredNames.length ? `已过滤：${rep.filteredNames.join('、')}` : undefined}>
                            <span>
                              拉取 {rep.fetched} · 过滤 {rep.filtered} · 去重 {rep.duplicated} · 保留 <b className="text-fg">{rep.kept}</b>
                            </span>
                          </Tooltip>
                        ))}
                    </div>
                  </div>
                )}
              </div>
            );
          })}
        </div>
      </Card>

      <Card className="col-span-12 xl:col-span-7">
        <CardHeader title="清洗流水线" desc="全部在本地完成，无需部署 Sub-Store 服务" />
        <div className="space-y-4 px-4 pb-4">
          <Pipeline report={report} />
          <div className="grid grid-cols-2 gap-3 max-sm:grid-cols-1">
            <Field label="过滤规则（正则）" className="col-span-2 max-sm:col-span-1">
              <Input value={opts.exclude} onChange={(e) => setOpt('exclude', e.target.value)} className="font-mono text-xs" />
            </Field>
            <Field label="前置跳板组名称">
              <Input value={opts.relayGroup} onChange={(e) => setOpt('relayGroup', e.target.value)} />
            </Field>
            <div className="space-y-2 pt-5">
              {(
                [
                  ['rename', '标准化重命名'],
                  ['dedupe', '相同连接去重'],
                  ['regionGroups', '生成地区自动测速组'],
                ] as const
              ).map(([k, label]) => (
                <label key={k} className="flex cursor-pointer items-center justify-between text-[13px]">
                  {label}
                  <Switch checked={opts[k]} onChange={(v) => setOpt(k, v)} />
                </label>
              ))}
            </div>
          </div>
          <div className="flex justify-end gap-2 border-t border-line pt-3">
            <Button loading={busy === 'preview'} disabled={!!busy} icon={<Sparkles className="size-4" />} onClick={() => void run('preview')}>
              预览清洗结果
            </Button>
            <Button variant="primary" loading={busy === 'apply'} disabled={!!busy} icon={<CheckCircle2 className="size-4" />} onClick={() => void run('apply')}>
              生成配置并启用
            </Button>
          </div>
        </div>
      </Card>

      {report && (
        <Card className="col-span-12">
          <CardHeader
            title={`清洗结果 · ${report.total} 个节点`}
            desc={
              <span className="flex flex-wrap items-center gap-2">
                {Object.entries(report.regions).map(([r, n]) => (
                  <span key={r} className="flex items-center gap-1">
                    <Flag code={r} className="size-3.5" />
                    {n}
                  </span>
                ))}
              </span>
            }
            actions={<Input value={filter} onChange={(e) => setFilter(e.target.value)} placeholder="筛选" className="w-44" />}
          />
          <div className="max-h-[420px] overflow-auto px-2 pb-2">
            <table className="w-full text-left text-xs">
              <thead className="sticky top-0 bg-surface text-subtle">
                <tr>
                  <th className="px-2 py-2 font-medium">新名称</th>
                  <th className="px-2 py-2 font-medium max-md:hidden">原始名称</th>
                  <th className="px-2 py-2 font-medium">协议</th>
                  <th className="px-2 py-2 font-medium max-md:hidden">来源</th>
                </tr>
              </thead>
              <tbody>
                {shownNodes.map((n) => (
                  <tr key={n.name} className="border-t border-line">
                    <td className="px-2 py-1.5">
                      <span className="flex items-center gap-1.5">
                        <NodeName name={n.name} className="text-[12.5px]" />
                        {n.landing && <Badge tone="up">落地</Badge>}
                      </span>
                    </td>
                    <td className="max-w-[260px] truncate px-2 py-1.5 text-subtle max-md:hidden">{n.original}</td>
                    <td className="px-2 py-1.5 font-mono text-muted">{n.type}</td>
                    <td className="px-2 py-1.5 text-muted max-md:hidden">{n.source}</td>
                  </tr>
                ))}
              </tbody>
            </table>
          </div>
        </Card>
      )}

      <SourceDialog
        source={editing}
        open={dialogOpen}
        onOpenChange={setDialogOpen}
        onSave={(s) => {
          const exists = cfg.sources.some((x) => x.id === s.id);
          save({ ...cfg, sources: exists ? cfg.sources.map((x) => (x.id === s.id ? s : x)) : [...cfg.sources, s] });
          setDialogOpen(false);
        }}
      />
    </div>
  );
}

export function Profiles() {
  const [tab, setTab] = useState<'profiles' | 'aurasub'>('profiles');
  return (
    <>
      <PageHeader
        title="订阅"
        desc={tab === 'profiles' ? '管理配置文件；远程订阅按设置的间隔自动更新' : 'AuraSub：多机场订阅聚合、节点清洗与链式代理自动挂载'}
        actions={
          <Segmented
            value={tab}
            onChange={setTab}
            options={[
              { value: 'profiles', label: '配置文件' },
              { value: 'aurasub', label: <><Sparkles className="size-3.5" />AuraSub 聚合工坊</> },
            ]}
          />
        }
      />
      {tab === 'profiles' ? <ProfilesTab /> : <AuraSubTab />}
    </>
  );
}
