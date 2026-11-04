// 账号登录页：启用账号的版本在进入主界面前显示。Mac、Windows、安卓共用这一套界面。
// 密码只放在这个组件的状态里，交给 Rust 后不进全局状态，也不写本地存储。

import { useEffect, useState, type FocusEvent, type FormEvent } from 'react';
import { CircleAlert, CircleCheck, KeyRound, LogIn, Mail, Ticket, User, UserPlus } from 'lucide-react';
import { useApp } from '../store/app';
import { useTheme } from '../components/layout/Shell';
import { Button, Field, Input, Segmented } from '../components/ui';
import type { AccountConfig } from '../lib/types';

type Mode = 'login' | 'register' | 'forgot';

/** 手机键盘弹出后，把正在输入的框滚到可见位置 */
const revealOnFocus = (e: FocusEvent<HTMLInputElement>) => {
  const el = e.currentTarget;
  setTimeout(() => el.scrollIntoView({ block: 'center', behavior: 'smooth' }), 250);
};

export function Login() {
  useTheme();
  const backend = useApp((s) => s.backend);
  const applyAccount = useApp((s) => s.setAccount);
  const staleReason = useApp((s) => s.account?.lastError);
  const [config, setConfig] = useState<AccountConfig | null>(null);
  const [configError, setConfigError] = useState<string | null>(null);
  const [mode, setMode] = useState<Mode>('login');
  const [account, setAccount] = useState('');
  const [password, setPassword] = useState('');
  const [email, setEmail] = useState('');
  const [invite, setInvite] = useState('');
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [info, setInfo] = useState<string | null>(null);

  const loadConfig = () => {
    setConfigError(null);
    backend?.accountConfig().then(setConfig, (e) => setConfigError(String(e)));
  };
  useEffect(loadConfig, [backend]); // eslint-disable-line react-hooks/exhaustive-deps

  const switchMode = (m: Mode) => {
    setMode(m);
    setError(null);
    setInfo(null);
  };

  const submit = async (e: FormEvent) => {
    e.preventDefault();
    if (!backend || busy) return;
    setBusy(true);
    setError(null);
    setInfo(null);
    try {
      if (mode === 'forgot') {
        setInfo(await backend.accountForgot(account));
      } else if (mode === 'login') {
        const status = await backend.accountLogin(account, password);
        setPassword('');
        applyAccount(status);
      } else {
        const status = await backend.accountRegister(account, password, email, invite);
        setPassword('');
        applyAccount(status);
      }
    } catch (err) {
      setError(String(err));
    } finally {
      setBusy(false);
    }
  };

  const canRegister = config?.registrationEnabled !== false;
  const submitLabel = mode === 'login' ? '登录' : mode === 'register' ? '注册并登录' : '发送重置邮件';
  return (
    <div className="relative h-full overflow-y-auto">
      <div className="aurora" />
      {/* 没有主界面的顶栏时，靠这一条拖动窗口 */}
      <div data-tauri-drag-region className="absolute inset-x-0 top-0 h-[52px]" />
      <div className="relative flex min-h-full flex-col items-center justify-center px-4 py-14 max-md:justify-start max-md:pt-16 max-md:pb-[45vh]" style={{ paddingTop: 'max(env(safe-area-inset-top), 56px)' }}>
        <div className="mb-5 flex flex-col items-center gap-2">
          <img src="/logo.svg" alt="" className="size-12" />
          <h1 className="text-[18px] font-semibold tracking-tight">{config?.brand || 'AuraClash'}</h1>
        </div>
        <form onSubmit={submit} className="w-full max-w-[360px] space-y-3.5 rounded-[var(--radius-card)] border border-line bg-surface p-5 shadow-pop" data-testid="login-form">
          {mode === 'forgot' ? (
            <div className="text-[14px] font-semibold">找回密码</div>
          ) : canRegister ? (
            <Segmented
              value={mode}
              onChange={switchMode}
              className="flex w-full [&>button]:flex-1 [&>button]:justify-center"
              options={[
                { value: 'login', label: '登录' },
                { value: 'register', label: '注册' },
              ]}
            />
          ) : (
            <div className="text-[14px] font-semibold">登录</div>
          )}

          {mode !== 'login' && mode !== 'forgot' ? null : (
            <Field label="用户名或邮箱">
              <Input icon={<User className="size-3.5" />} value={account} onChange={(e) => setAccount(e.target.value)} onFocus={revealOnFocus} autoComplete="username" autoCapitalize="none" autoCorrect="off" spellCheck={false} required autoFocus />
            </Field>
          )}
          {mode === 'register' && (
            <>
              <Field label="用户名" hint="3-32 位字母、数字或下划线">
                <Input icon={<User className="size-3.5" />} value={account} onChange={(e) => setAccount(e.target.value)} onFocus={revealOnFocus} autoComplete="username" autoCapitalize="none" autoCorrect="off" spellCheck={false} required autoFocus />
              </Field>
              <Field label="邮箱（选填）" hint="用于找回密码，不填就无法自助找回">
                <Input icon={<Mail className="size-3.5" />} type="email" value={email} onChange={(e) => setEmail(e.target.value)} onFocus={revealOnFocus} autoComplete="email" autoCapitalize="none" spellCheck={false} />
              </Field>
              {(config?.inviteRequired || invite) && (
                <Field label="邀请码">
                  <Input icon={<Ticket className="size-3.5" />} value={invite} onChange={(e) => setInvite(e.target.value)} onFocus={revealOnFocus} autoCapitalize="none" spellCheck={false} required={config?.inviteRequired} />
                </Field>
              )}
            </>
          )}
          {mode !== 'forgot' && (
            <Field label="密码" hint={mode === 'register' ? '至少 8 位' : undefined}>
              <Input icon={<KeyRound className="size-3.5" />} type="password" value={password} onChange={(e) => setPassword(e.target.value)} onFocus={revealOnFocus} autoComplete={mode === 'register' ? 'new-password' : 'current-password'} minLength={mode === 'register' ? 8 : undefined} required />
            </Field>
          )}

          {(error || (mode === 'login' && staleReason)) && (
            <div role="alert" className="flex items-start gap-1.5 text-xs text-bad">
              <CircleAlert className="mt-px size-3.5 shrink-0" />
              <span>{error || staleReason}</span>
            </div>
          )}
          {info && (
            <div role="status" className="flex items-start gap-1.5 text-xs text-good">
              <CircleCheck className="mt-px size-3.5 shrink-0" />
              <span>{info}</span>
            </div>
          )}
          {configError && !config && (
            <div className="flex items-center justify-between gap-2 text-xs text-warn">
              <span className="min-w-0">{configError}</span>
              <Button type="button" size="xs" variant="ghost" onClick={loadConfig}>重试</Button>
            </div>
          )}

          <Button type="submit" variant="primary" className="w-full" loading={busy} icon={mode === 'register' ? <UserPlus className="size-3.5" /> : mode === 'login' ? <LogIn className="size-3.5" /> : <Mail className="size-3.5" />}>
            {busy && mode !== 'forgot' ? '正在验证…' : submitLabel}
          </Button>

          <div className="text-center text-xs">
            {mode === 'forgot' ? (
              <button type="button" className="text-accent hover:underline" onClick={() => switchMode('login')}>返回登录</button>
            ) : mode === 'login' ? (
              <button type="button" className="text-muted hover:text-fg" onClick={() => switchMode('forgot')}>忘记密码？</button>
            ) : null}
          </div>
        </form>
      </div>
    </div>
  );
}
