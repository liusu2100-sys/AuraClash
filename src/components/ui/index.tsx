// 基础 UI 组件

import { forwardRef, type ButtonHTMLAttributes, type InputHTMLAttributes, type ReactNode, type SelectHTMLAttributes, type TextareaHTMLAttributes } from 'react';
import * as SwitchPrimitive from '@radix-ui/react-switch';
import * as TooltipPrimitive from '@radix-ui/react-tooltip';
import * as DialogPrimitive from '@radix-ui/react-dialog';
import { clsx, type ClassValue } from 'clsx';
import { twMerge } from 'tailwind-merge';
import { Loader2, X } from 'lucide-react';
import { latencyLevel, type LatencyLevel } from '../../lib/format';

export const cn = (...v: ClassValue[]) => twMerge(clsx(v));

// ===== Button =====
type ButtonVariant = 'primary' | 'secondary' | 'ghost' | 'danger' | 'soft';
interface ButtonProps extends ButtonHTMLAttributes<HTMLButtonElement> {
  variant?: ButtonVariant;
  size?: 'xs' | 'sm' | 'md';
  loading?: boolean;
  icon?: ReactNode;
}

const variants: Record<ButtonVariant, string> = {
  primary: 'bg-accent text-accent-fg hover:bg-accent-hover shadow-sm',
  secondary: 'bg-surface border border-line-strong text-fg hover:bg-surface-2',
  soft: 'bg-accent-soft text-accent hover:brightness-110',
  ghost: 'text-muted hover:text-fg hover:bg-surface-2',
  danger: 'bg-bad-soft text-bad hover:brightness-110',
};
const sizes = { xs: 'h-6 px-2 text-xs gap-1 rounded-md', sm: 'h-7 px-2.5 text-xs gap-1.5 rounded-lg', md: 'h-8 px-3 text-[13px] gap-2 rounded-lg' };

export const Button = forwardRef<HTMLButtonElement, ButtonProps>(function Button(
  { variant = 'secondary', size = 'md', loading, icon, className, children, disabled, ...rest },
  ref,
) {
  return (
    <button
      ref={ref}
      disabled={disabled || loading}
      className={cn(
        'inline-flex shrink-0 items-center justify-center font-medium whitespace-nowrap transition-[background,color,filter,opacity] duration-150 disabled:pointer-events-none disabled:opacity-50',
        variants[variant],
        sizes[size],
        className,
      )}
      {...rest}
    >
      {loading ? <Loader2 className="size-3.5 spin" /> : icon}
      {children}
    </button>
  );
});

export function IconButton({ label, className, children, ...rest }: ButtonHTMLAttributes<HTMLButtonElement> & { label: string }) {
  return (
    <Tooltip content={label}>
      <button
        aria-label={label}
        className={cn('inline-flex size-7 shrink-0 items-center justify-center rounded-lg text-muted transition-colors hover:bg-surface-2 hover:text-fg disabled:opacity-40', className)}
        {...rest}
      >
        {children}
      </button>
    </Tooltip>
  );
}

// ===== Card =====
export function Card({ className, children, ...rest }: React.HTMLAttributes<HTMLDivElement>) {
  return (
    <div className={cn('rounded-[var(--radius-card)] border border-line bg-surface shadow-card', className)} {...rest}>
      {children}
    </div>
  );
}

export function CardHeader({ title, desc, actions, icon, className }: { title: ReactNode; desc?: ReactNode; actions?: ReactNode; icon?: ReactNode; className?: string }) {
  return (
    <div className={cn('flex flex-col gap-2 px-4 pt-3.5 pb-2 sm:flex-row sm:items-start sm:justify-between sm:gap-3', className)}>
      <div className="flex min-w-0 items-start gap-2.5">
        {icon && <div className="mt-0.5 text-muted">{icon}</div>}
        <div className="min-w-0">
          <div className="truncate text-[13px] font-semibold tracking-tight">{title}</div>
          {desc && <div className="mt-0.5 text-xs leading-5 text-muted">{desc}</div>}
        </div>
      </div>
      {actions && <div className="flex shrink-0 items-center gap-1">{actions}</div>}
    </div>
  );
}

// ===== Badge =====
type Tone = 'neutral' | 'accent' | 'good' | 'warn' | 'bad' | 'down' | 'up';
const tones: Record<Tone, string> = {
  neutral: 'bg-surface-2 text-muted border-line',
  accent: 'bg-accent-soft text-accent border-transparent',
  good: 'bg-good-soft text-good border-transparent',
  warn: 'bg-warn-soft text-warn border-transparent',
  bad: 'bg-bad-soft text-bad border-transparent',
  down: 'bg-[color-mix(in_srgb,var(--down)_12%,transparent)] text-down border-transparent',
  up: 'bg-[color-mix(in_srgb,var(--up)_14%,transparent)] text-up border-transparent',
};

export function Badge({ tone = 'neutral', className, children, mono }: { tone?: Tone; className?: string; children: ReactNode; mono?: boolean }) {
  return (
    <span className={cn('inline-flex h-5 shrink-0 items-center gap-1 rounded-md border px-1.5 text-[11px] leading-none font-medium whitespace-nowrap', tones[tone], mono && 'num font-mono', className)}>
      {children}
    </span>
  );
}

const levelTone: Record<LatencyLevel, Tone> = { good: 'good', ok: 'warn', bad: 'bad', none: 'neutral' };

export function LatencyPill({ ms, testing, className }: { ms: number | null | undefined; testing?: boolean; className?: string }) {
  if (testing)
    return (
      <Badge className={cn('w-14 justify-center', className)}>
        <Loader2 className="size-3 spin" />
      </Badge>
    );
  if (ms == null) {
    return (
      <Badge tone="neutral" mono className={cn('min-w-12 justify-center', className)}>
        未测
      </Badge>
    );
  }
  const lv = latencyLevel(ms);
  return (
    <Badge tone={levelTone[lv]} mono className={cn('min-w-12 justify-center', className)}>
      {lv === 'none' ? '超时' : `${ms} ms`}
    </Badge>
  );
}

// ===== Switch =====
export function Switch({ checked, onChange, disabled, label }: { checked: boolean; onChange: (v: boolean) => void; disabled?: boolean; label?: string }) {
  return (
    <SwitchPrimitive.Root
      checked={checked}
      onCheckedChange={onChange}
      disabled={disabled}
      aria-label={label}
      className="relative inline-flex h-[18px] w-8 shrink-0 cursor-pointer items-center rounded-full bg-surface-3 transition-colors duration-200 data-[state=checked]:bg-accent disabled:cursor-not-allowed disabled:opacity-50"
    >
      <SwitchPrimitive.Thumb className="block size-3.5 translate-x-0.5 rounded-full bg-white shadow-sm transition-transform duration-200 ease-[var(--ease-out-expo)] data-[state=checked]:translate-x-[16px]" />
    </SwitchPrimitive.Root>
  );
}

// ===== Segmented =====
export function Segmented<T extends string>({ value, onChange, options, size = 'md', className }: { value: T; onChange: (v: T) => void; options: { value: T; label: ReactNode }[]; size?: 'sm' | 'md'; className?: string }) {
  return (
    <div role="radiogroup" className={cn('inline-flex items-center rounded-lg border border-line bg-surface-2 p-0.5', className)}>
      {options.map((o) => (
        <button
          key={o.value}
          type="button"
          role="radio"
          aria-checked={value === o.value}
          onClick={() => onChange(o.value)}
          className={cn(
            'flex items-center gap-1.5 rounded-md font-medium whitespace-nowrap transition-all duration-150',
            size === 'sm' ? 'h-6 px-2 text-xs' : 'h-7 px-3 text-xs',
            value === o.value ? 'bg-surface text-fg shadow-sm dark:bg-surface-3' : 'text-muted hover:text-fg',
          )}
        >
          {o.label}
        </button>
      ))}
    </div>
  );
}

// ===== Inputs =====
const fieldCls = 'w-full rounded-lg border border-line-strong bg-surface px-2.5 text-[13px] text-fg placeholder:text-subtle transition-colors focus:border-accent focus:outline-none disabled:opacity-60 aria-invalid:border-bad';

export const Input = forwardRef<HTMLInputElement, InputHTMLAttributes<HTMLInputElement> & { icon?: ReactNode }>(function Input({ className, icon, ...rest }, ref) {
  if (!icon) return <input ref={ref} className={cn(fieldCls, 'h-8', className)} {...rest} />;
  return (
    <div className={cn('relative', className)}>
      <span className="pointer-events-none absolute top-1/2 left-2.5 -translate-y-1/2 text-subtle">{icon}</span>
      <input ref={ref} className={cn(fieldCls, 'h-8 pl-8')} {...rest} />
    </div>
  );
});

export function Textarea({ className, ...rest }: TextareaHTMLAttributes<HTMLTextAreaElement>) {
  return <textarea className={cn(fieldCls, 'min-h-20 py-2 font-mono text-xs leading-relaxed', className)} {...rest} />;
}

export function Select({ className, children, ...rest }: SelectHTMLAttributes<HTMLSelectElement>) {
  return (
    <select className={cn(fieldCls, 'h-8 cursor-pointer appearance-none bg-[length:12px] bg-[right_8px_center] bg-no-repeat pr-7', className)} style={{ backgroundImage: "url(\"data:image/svg+xml,%3Csvg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 24 24' fill='none' stroke='%23888' stroke-width='2.5'%3E%3Cpath d='m6 9 6 6 6-6'/%3E%3C/svg%3E\")" }} {...rest}>
      {children}
    </select>
  );
}

// ===== Tooltip =====
export function Tooltip({ content, children, side = 'top' }: { content: ReactNode; children: ReactNode; side?: 'top' | 'bottom' | 'left' | 'right' }) {
  if (!content) return <>{children}</>;
  return (
    <TooltipPrimitive.Root delayDuration={350}>
      <TooltipPrimitive.Trigger asChild>{children}</TooltipPrimitive.Trigger>
      <TooltipPrimitive.Portal>
        <TooltipPrimitive.Content side={side} sideOffset={6} className="z-50 max-w-72 rounded-md bg-fg px-2 py-1 text-xs text-bg shadow-pop">
          {content}
        </TooltipPrimitive.Content>
      </TooltipPrimitive.Portal>
    </TooltipPrimitive.Root>
  );
}

// ===== Dialog / Sheet =====
/** locked：不显示关闭按钮，按 Esc、点遮罩都关不掉（例如必须完成的更新） */
export function Dialog({ open, onOpenChange, title, desc, children, footer, wide, locked }: { open: boolean; onOpenChange: (v: boolean) => void; title: ReactNode; desc?: ReactNode; children: ReactNode; footer?: ReactNode; wide?: boolean; locked?: boolean }) {
  return (
    <DialogPrimitive.Root open={open} onOpenChange={onOpenChange}>
      <DialogPrimitive.Portal>
        <DialogPrimitive.Overlay className="fixed inset-0 z-40 bg-black/40 backdrop-blur-[2px] data-[state=open]:animate-in" />
        <DialogPrimitive.Content
          onEscapeKeyDown={locked ? (e) => e.preventDefault() : undefined}
          onPointerDownOutside={locked ? (e) => e.preventDefault() : undefined}
          onInteractOutside={locked ? (e) => e.preventDefault() : undefined}
          className={cn(
            'fixed top-1/2 left-1/2 z-50 flex max-h-[86vh] w-[calc(100vw-32px)] -translate-x-1/2 -translate-y-1/2 flex-col rounded-2xl border border-line bg-elevated shadow-pop focus:outline-none',
            wide ? 'max-w-4xl' : 'max-w-lg',
          )}
        >
          <div className="flex items-start justify-between gap-4 border-b border-line px-5 py-4">
            <div>
              <DialogPrimitive.Title className="text-[15px] font-semibold">{title}</DialogPrimitive.Title>
              {desc ? <DialogPrimitive.Description className="mt-0.5 text-xs text-muted">{desc}</DialogPrimitive.Description> : <DialogPrimitive.Description className="sr-only">{String(title)}</DialogPrimitive.Description>}
            </div>
            {!locked && (
              <DialogPrimitive.Close className="rounded-md p-1 text-muted hover:bg-surface-2 hover:text-fg" aria-label="关闭">
                <X className="size-4" />
              </DialogPrimitive.Close>
            )}
          </div>
          <div className="min-h-0 flex-1 overflow-auto px-5 py-4">{children}</div>
          {footer && <div className="flex justify-end gap-2 border-t border-line px-5 py-3">{footer}</div>}
        </DialogPrimitive.Content>
      </DialogPrimitive.Portal>
    </DialogPrimitive.Root>
  );
}

export function Sheet({ open, onOpenChange, title, desc, children, footer }: { open: boolean; onOpenChange: (v: boolean) => void; title: ReactNode; desc?: ReactNode; children: ReactNode; footer?: ReactNode }) {
  return (
    <DialogPrimitive.Root open={open} onOpenChange={onOpenChange}>
      <DialogPrimitive.Portal>
        <DialogPrimitive.Overlay className="fixed inset-0 z-40 bg-black/30" />
        <DialogPrimitive.Content className="fixed inset-y-0 right-0 z-50 flex w-full max-w-[460px] flex-col border-l border-line bg-elevated shadow-pop focus:outline-none max-md:inset-x-0 max-md:top-auto max-md:max-h-[88vh] max-md:max-w-none max-md:rounded-t-2xl max-md:border-t max-md:border-l-0">
          <div className="flex items-start justify-between gap-4 border-b border-line px-5 py-4">
            <div className="min-w-0">
              <DialogPrimitive.Title className="truncate text-[15px] font-semibold">{title}</DialogPrimitive.Title>
              {desc ? <DialogPrimitive.Description className="mt-0.5 truncate text-xs text-muted">{desc}</DialogPrimitive.Description> : <DialogPrimitive.Description className="sr-only">{String(title)}</DialogPrimitive.Description>}
            </div>
            <DialogPrimitive.Close className="rounded-md p-1 text-muted hover:bg-surface-2 hover:text-fg" aria-label="关闭">
              <X className="size-4" />
            </DialogPrimitive.Close>
          </div>
          <div className="min-h-0 flex-1 overflow-auto px-5 py-4">{children}</div>
          {footer && <div className="flex justify-end gap-2 border-t border-line px-5 py-3">{footer}</div>}
        </DialogPrimitive.Content>
      </DialogPrimitive.Portal>
    </DialogPrimitive.Root>
  );
}

// ===== 其他 =====
export function Empty({ icon, title, desc, action }: { icon?: ReactNode; title: string; desc?: string; action?: ReactNode }) {
  return (
    <div className="flex flex-col items-center justify-center gap-2 px-6 py-12 text-center">
      {icon && <div className="mb-1 rounded-xl bg-surface-2 p-3 text-subtle">{icon}</div>}
      <div className="text-[13px] font-medium">{title}</div>
      {desc && <div className="max-w-sm text-xs text-muted">{desc}</div>}
      {action && <div className="mt-2">{action}</div>}
    </div>
  );
}

export function Progress({ value, tone = 'accent', className }: { value: number; tone?: 'accent' | 'good' | 'warn' | 'bad'; className?: string }) {
  const color = { accent: 'bg-accent', good: 'bg-good', warn: 'bg-warn', bad: 'bg-bad' }[tone];
  return (
    <div className={cn('h-1.5 w-full overflow-hidden rounded-full bg-surface-3', className)}>
      <div className={cn('h-full rounded-full transition-[width] duration-500', color)} style={{ width: `${Math.min(100, Math.max(0, value * 100))}%` }} />
    </div>
  );
}

export function Field({ label, hint, children, className }: { label: ReactNode; hint?: ReactNode; children: ReactNode; className?: string }) {
  return (
    <label className={cn('block space-y-1.5', className)}>
      <div className="text-xs font-medium text-muted">{label}</div>
      {children}
      {hint && <div className="text-[11px] text-subtle">{hint}</div>}
    </label>
  );
}

export function Kbd({ children }: { children: ReactNode }) {
  return <kbd className="inline-flex h-5 min-w-5 items-center justify-center rounded border border-line-strong bg-surface-2 px-1 font-mono text-[10px] text-muted">{children}</kbd>;
}

export function PageHeader({ title, desc, actions }: { title: ReactNode; desc?: ReactNode; actions?: ReactNode }) {
  return (
    <div className="flex flex-wrap items-end justify-between gap-3 pb-4">
      <div className="min-w-0">
        <h1 className="text-lg font-semibold tracking-tight">{title}</h1>
        {desc && <p className="mt-0.5 text-xs text-muted">{desc}</p>}
      </div>
      {actions && <div className="flex flex-wrap items-center gap-2">{actions}</div>}
    </div>
  );
}
