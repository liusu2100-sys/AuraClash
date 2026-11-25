// 账号表单共用的输入框：密码（可显示、大写提示、强度）、提示行、倒计时

import { useEffect, useState, type FocusEvent, type KeyboardEvent, type ReactNode } from 'react';
import { CircleAlert, CircleCheck, Eye, EyeOff, KeyRound } from 'lucide-react';
import { cn, Input } from '../ui';
import { passwordStrength, STRENGTH_LABEL } from '../../lib/account';

/** 手机键盘弹出后，把正在输入的框滚到可见位置 */
export const revealOnFocus = (e: FocusEvent<HTMLInputElement>) => {
  const el = e.currentTarget;
  setTimeout(() => {
    // 这段时间里对话框可能已经关了
    if (el.isConnected) el.scrollIntoView?.({ block: 'center', behavior: 'smooth' });
  }, 250);
};

interface PasswordProps {
  id?: string;
  value: string;
  onChange: (v: string) => void;
  autoComplete: 'current-password' | 'new-password';
  invalid?: boolean;
  describedBy?: string;
  autoFocus?: boolean;
  onBlur?: () => void;
  /** 显示强度条（设置新密码时） */
  meter?: boolean;
}

export function PasswordInput({ id, value, onChange, autoComplete, invalid, describedBy, autoFocus, onBlur, meter }: PasswordProps) {
  const [visible, setVisible] = useState(false);
  const [caps, setCaps] = useState(false);
  const watchCaps = (e: KeyboardEvent<HTMLInputElement>) => setCaps(e.getModifierState('CapsLock'));
  const strength = meter ? passwordStrength(value) : 0;
  return (
    <div>
      <div className="relative">
        <Input
          id={id}
          icon={<KeyRound className="size-3.5" />}
          type={visible ? 'text' : 'password'}
          value={value}
          onChange={(e) => onChange(e.target.value)}
          onFocus={revealOnFocus}
          onBlur={() => {
            setCaps(false);
            onBlur?.();
          }}
          onKeyDown={watchCaps}
          onKeyUp={watchCaps}
          autoComplete={autoComplete}
          autoCapitalize="none"
          autoCorrect="off"
          spellCheck={false}
          autoFocus={autoFocus}
          aria-invalid={invalid || undefined}
          aria-describedby={describedBy}
          className="[&>input]:pr-9"
        />
        <button
          type="button"
          className="absolute top-1/2 right-1 grid size-6 -translate-y-1/2 place-items-center rounded-md text-subtle hover:text-fg"
          aria-label={visible ? '隐藏密码' : '显示密码'}
          aria-pressed={visible}
          onClick={() => setVisible(!visible)}
        >
          {visible ? <EyeOff className="size-3.5" /> : <Eye className="size-3.5" />}
        </button>
      </div>
      {caps && <div className="mt-1 text-[11px] text-warn">大写锁定已打开</div>}
      {meter && value && (
        <div className="mt-1.5 flex items-center gap-2" aria-live="polite">
          <div className="flex flex-1 gap-1" aria-hidden="true">
            {[1, 2, 3].map((n) => (
              <span key={n} className={cn('h-1 flex-1 rounded-full bg-surface-3 transition-colors', strength >= n && (strength === 1 ? 'bg-bad' : strength === 2 ? 'bg-warn' : 'bg-good'))} />
            ))}
          </div>
          <span className="w-14 text-right text-[11px] text-subtle">{strength ? `强度${STRENGTH_LABEL[strength]}` : '太短'}</span>
        </div>
      )}
    </div>
  );
}

export function FormMessage({ tone, children, id }: { tone: 'error' | 'ok' | 'warn'; children: ReactNode; id?: string }) {
  const Icon = tone === 'ok' ? CircleCheck : CircleAlert;
  return (
    <div id={id} role={tone === 'error' ? 'alert' : 'status'} className={cn('flex items-start gap-1.5 text-xs', tone === 'error' ? 'text-bad' : tone === 'ok' ? 'text-good' : 'text-warn')}>
      <Icon className="mt-px size-3.5 shrink-0" />
      <span className="min-w-0 break-words">{children}</span>
    </div>
  );
}

/** 输入框下面的说明：有问题时变成红色的问题 */
export function FieldNote({ id, problem, hint }: { id: string; problem?: string | null; hint?: ReactNode }) {
  if (!problem && !hint) return null;
  return (
    <div id={id} className={cn('mt-1 text-[11px]', problem ? 'text-bad' : 'text-subtle')}>
      {problem || hint}
    </div>
  );
}

/** 倒计时：start(秒) 开始，返回剩余秒数 */
export function useCountdown(): [number, (seconds: number) => void] {
  const [until, setUntil] = useState(0);
  const [left, setLeft] = useState(0);
  useEffect(() => {
    if (!until) return;
    const tick = () => {
      const rest = Math.max(0, Math.ceil((until - Date.now()) / 1000));
      setLeft(rest);
      if (!rest) setUntil(0);
    };
    tick();
    const timer = setInterval(tick, 500);
    return () => clearInterval(timer);
  }, [until]);
  return [left, (seconds) => setUntil(Date.now() + seconds * 1000)];
}
