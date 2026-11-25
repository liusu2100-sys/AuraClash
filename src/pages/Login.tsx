// 账号登录页：启用账号的版本在进入主界面前显示。Mac、Windows、安卓共用这一套界面。
// 密码只放在这个组件的状态里，交给 Rust 后不进全局状态，也不写本地存储。

import { useEffect, useId, useRef, useState, type FormEvent } from 'react';
import { ArrowLeft, LogIn, Mail, RefreshCw, Ticket, User, UserPlus, WifiOff } from 'lucide-react';
import { useApp } from '../store/app';
import { useTheme } from '../components/layout/Shell';
import { Button, Input, Segmented } from '../components/ui';
import { FieldNote, FormMessage, PasswordInput, revealOnFocus, useCountdown } from '../components/account/fields';
import { commandError, emailProblem, formatRemaining, passwordProblem, usernameProblem } from '../lib/account';
import type { AccountConfig } from '../lib/types';

type Mode = 'login' | 'register' | 'forgot';
type FieldName = 'account' | 'email' | 'invite' | 'password' | 'confirm';

/** 重置邮件、限流以外的错误不用倒计时；发过一次重置邮件后隔一会儿才能再发 */
const FORGOT_COOLDOWN = 60;

export function Login() {
  useTheme();
  const backend = useApp((s) => s.backend);
  const applyAccount = useApp((s) => s.setAccount);
  const toast = useApp((s) => s.toast);
  const staleReason = useApp((s) => s.account?.lastError);
  const lastAccount = useApp((s) => s.account?.lastAccount);
  const [config, setConfig] = useState<AccountConfig | null>(null);
  const [configError, setConfigError] = useState<string | null>(null);
  const [configBusy, setConfigBusy] = useState(false);
  const [mode, setMode] = useState<Mode>('login');
  const [account, setAccount] = useState(lastAccount ?? '');
  const [password, setPassword] = useState('');
  const [confirm, setConfirm] = useState('');
  const [email, setEmail] = useState('');
  const [invite, setInvite] = useState('');
  const [showInvite, setShowInvite] = useState(false);
  const [touched, setTouched] = useState<Partial<Record<FieldName, boolean>>>({});
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [info, setInfo] = useState<string | null>(null);
  const [left, startCountdown] = useCountdown();
  const [forgotLeft, startForgotCountdown] = useCountdown();
  const formRef = useRef<HTMLFormElement>(null);
  const ids = useId();
  const fid = (name: FieldName) => `${ids}-${name}`;
  const nid = (name: FieldName) => `${ids}-${name}-note`;

  const loadConfig = async () => {
    if (!backend) return;
    setConfigBusy(true);
    try {
      setConfig(await backend.accountConfig());
      setConfigError(null);
    } catch (e) {
      setConfigError(commandError(e).message);
    } finally {
      setConfigBusy(false);
    }
  };
  useEffect(() => {
    void loadConfig();
  }, [backend]); // eslint-disable-line react-hooks/exhaustive-deps

  const switchMode = (m: Mode) => {
    setMode(m);
    setError(null);
    setInfo(null);
    setTouched({});
    setPassword('');
    setConfirm('');
  };

  const problems: Partial<Record<FieldName, string | null>> =
    mode === 'register'
      ? {
          account: usernameProblem(account),
          email: emailProblem(email),
          invite: config?.inviteRequired && !invite.trim() ? '请填写邀请码' : null,
          password: passwordProblem(password),
          confirm: !confirm ? '请再输入一次密码' : confirm !== password ? '两次输入的密码不一致' : null,
        }
      : mode === 'login'
        ? { account: account.trim() ? null : '请填写用户名或邮箱', password: password ? null : '请填写密码' }
        : { account: account.trim() ? null : '请填写用户名或邮箱' };
  const shown = (name: FieldName) => (touched[name] ? problems[name] : null);
  const touch = (name: FieldName) => setTouched((t) => ({ ...t, [name]: true }));

  const submit = async (e: FormEvent) => {
    e.preventDefault();
    if (!backend || busy || left || (mode === 'forgot' && forgotLeft)) return;
    const names = Object.keys(problems) as FieldName[];
    const first = names.find((n) => problems[n]);
    if (first) {
      setTouched(Object.fromEntries(names.map((n) => [n, true])));
      formRef.current?.querySelector<HTMLInputElement>(`#${CSS.escape(fid(first))}`)?.focus();
      return;
    }
    setBusy(true);
    setError(null);
    setInfo(null);
    try {
      if (mode === 'forgot') {
        setInfo(await backend.accountForgot(account));
        startForgotCountdown(FORGOT_COOLDOWN);
      } else if (mode === 'login') {
        const status = await backend.accountLogin(account, password);
        setPassword('');
        applyAccount(status);
      } else {
        const status = await backend.accountRegister(account, password, email, invite);
        setPassword('');
        setConfirm('');
        applyAccount(status);
        toast('success', email.trim() && config?.mailEnabled !== false ? `注册成功，验证邮件已发到 ${email.trim()}` : '注册成功');
      }
    } catch (err) {
      const problem = commandError(err);
      setError(problem.message);
      if (problem.retryAfter) startCountdown(problem.retryAfter);
      if (problem.code === 'invalid_credentials') setPassword('');
      // 连不上服务时，注册开关这些也可能没读到
      if (problem.code === 'network' && !config) void loadConfig();
    } finally {
      setBusy(false);
    }
  };

  const canRegister = config?.registrationEnabled !== false;
  const mailOff = config?.mailEnabled === false;
  const submitLabel = mode === 'login' ? '登录' : mode === 'register' ? '注册并登录' : '发送重置邮件';
  const waiting = left > 0 ? `请 ${formatRemaining(left)}后再试` : mode === 'forgot' && forgotLeft > 0 ? `${forgotLeft} 秒后可以重新发送` : null;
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
        <form ref={formRef} onSubmit={submit} noValidate className="w-full max-w-[360px] space-y-3.5 rounded-[var(--radius-card)] border border-line bg-surface p-5 shadow-pop" data-testid="login-form">
          {mode === 'forgot' ? (
            <div>
              <div className="text-[14px] font-semibold">找回密码</div>
              <p className="mt-1 text-xs text-muted">我们会给账号绑定的邮箱发一封重置邮件，链接 1 小时内有效。</p>
            </div>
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
            <div>
              <div className="text-[14px] font-semibold">登录</div>
              <p className="mt-1 text-xs text-muted">现在没有开放注册，账号请联系客服开通。</p>
            </div>
          )}

          <div>
            <label htmlFor={fid('account')} className="mb-1.5 block text-xs font-medium text-muted">{mode === 'register' ? '用户名' : '用户名或邮箱'}</label>
            <Input
              id={fid('account')}
              icon={<User className="size-3.5" />}
              value={account}
              onChange={(e) => setAccount(e.target.value)}
              onFocus={revealOnFocus}
              onBlur={() => account && touch('account')}
              autoComplete="username"
              autoCapitalize="none"
              autoCorrect="off"
              spellCheck={false}
              aria-invalid={!!shown('account') || undefined}
              aria-describedby={nid('account')}
              autoFocus={!(mode === 'login' && lastAccount)}
              key={mode}
            />
            <FieldNote id={nid('account')} problem={shown('account')} hint={mode === 'register' ? '3-32 位字母、数字或下划线' : undefined} />
          </div>

          {mode === 'register' && (
            <div>
              <label htmlFor={fid('email')} className="mb-1.5 block text-xs font-medium text-muted">邮箱（选填）</label>
              <Input
                id={fid('email')}
                icon={<Mail className="size-3.5" />}
                type="email"
                value={email}
                onChange={(e) => setEmail(e.target.value)}
                onFocus={revealOnFocus}
                onBlur={() => email && touch('email')}
                autoComplete="email"
                autoCapitalize="none"
                spellCheck={false}
                aria-invalid={!!shown('email') || undefined}
                aria-describedby={nid('email')}
              />
              <FieldNote id={nid('email')} problem={shown('email')} hint={mailOff ? '网站暂时不发邮件，填了以后可以用邮箱登录' : '用来找回密码，建议填写'} />
            </div>
          )}

          {mode !== 'forgot' && (
            <div>
              <label htmlFor={fid('password')} className="mb-1.5 block text-xs font-medium text-muted">密码</label>
              <PasswordInput
                key={mode}
                id={fid('password')}
                value={password}
                onChange={setPassword}
                onBlur={() => mode === 'register' && password && touch('password')}
                autoComplete={mode === 'register' ? 'new-password' : 'current-password'}
                invalid={!!shown('password')}
                describedBy={nid('password')}
                autoFocus={mode === 'login' && !!lastAccount}
                meter={mode === 'register'}
              />
              <FieldNote id={nid('password')} problem={shown('password')} hint={mode === 'register' && !password ? '至少 8 位，建议字母和数字混用' : undefined} />
            </div>
          )}

          {mode === 'register' && (
            <div>
              <label htmlFor={fid('confirm')} className="mb-1.5 block text-xs font-medium text-muted">确认密码</label>
              <PasswordInput id={fid('confirm')} value={confirm} onChange={setConfirm} onBlur={() => confirm && touch('confirm')} autoComplete="new-password" invalid={!!shown('confirm')} describedBy={nid('confirm')} />
              <FieldNote id={nid('confirm')} problem={shown('confirm')} />
            </div>
          )}

          {mode === 'register' &&
            (config?.inviteRequired || showInvite || invite ? (
              <div>
                <label htmlFor={fid('invite')} className="mb-1.5 block text-xs font-medium text-muted">邀请码{config?.inviteRequired ? '' : '（选填）'}</label>
                <Input
                  id={fid('invite')}
                  icon={<Ticket className="size-3.5" />}
                  value={invite}
                  onChange={(e) => setInvite(e.target.value)}
                  onFocus={revealOnFocus}
                  onBlur={() => touch('invite')}
                  autoCapitalize="none"
                  autoComplete="off"
                  spellCheck={false}
                  aria-invalid={!!shown('invite') || undefined}
                  aria-describedby={nid('invite')}
                />
                <FieldNote id={nid('invite')} problem={shown('invite')} />
              </div>
            ) : (
              <button type="button" className="text-xs text-accent hover:underline" onClick={() => setShowInvite(true)}>有邀请码？</button>
            ))}

          {(error || (mode === 'login' && staleReason)) && <FormMessage tone="error">{error || staleReason}</FormMessage>}
          {info && <FormMessage tone="ok">{info}</FormMessage>}
          {mode === 'forgot' && mailOff && <FormMessage tone="warn">网站暂时不能发邮件，请联系客服重置密码。</FormMessage>}
          {configError && !config && (
            <div className="flex items-center gap-2 rounded-lg bg-warn-soft px-2.5 py-2 text-xs text-warn" role="status">
              <WifiOff className="size-3.5 shrink-0" />
              <span className="min-w-0 flex-1 break-words">{configError}</span>
              <Button type="button" size="xs" variant="ghost" loading={configBusy} icon={<RefreshCw className="size-3" />} onClick={() => void loadConfig()}>重试</Button>
            </div>
          )}

          <Button type="submit" variant="primary" className="w-full" loading={busy} disabled={!!waiting || (mode === 'forgot' && mailOff)} icon={mode === 'register' ? <UserPlus className="size-3.5" /> : mode === 'login' ? <LogIn className="size-3.5" /> : <Mail className="size-3.5" />}>
            {busy ? (mode === 'forgot' ? '正在发送…' : '正在验证…') : (waiting ?? submitLabel)}
          </Button>

          {mode === 'register' && config?.trafficGuard && (
            <p className="text-[11px] leading-relaxed text-subtle" data-testid="traffic-notice">
              注册即表示同意：账号订阅会统计上传、下载流量合计，用来防止大量下载和上传。不记录网址和访问内容；节点、应用等明细可以在“流量统计”里关闭。
            </p>
          )}

          <div className="text-center text-xs">
            {mode === 'forgot' ? (
              <button type="button" className="inline-flex items-center gap-1 text-accent hover:underline" onClick={() => switchMode('login')}><ArrowLeft className="size-3" />返回登录</button>
            ) : mode === 'login' ? (
              <button type="button" className="text-muted hover:text-fg" onClick={() => switchMode('forgot')}>忘记密码？</button>
            ) : null}
          </div>
        </form>
        {mode === 'login' && config?.trafficGuard && <p className="mt-3 max-w-[360px] text-center text-[11px] text-subtle">账号订阅会统计流量合计，用来防止大量下载和上传</p>}
      </div>
    </div>
  );
}
