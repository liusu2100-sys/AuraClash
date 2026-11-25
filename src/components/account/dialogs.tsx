// 账号操作对话框：改密码、绑定邮箱、兑换卡密。密码只放在对话框自己的状态里，关掉就清空

import { useEffect, useId, useState, type FormEvent, type ReactNode } from 'react';
import { Gift, Mail } from 'lucide-react';
import { useApp } from '../../store/app';
import { Button, Dialog, Input } from '../ui';
import { FieldNote, FormMessage, PasswordInput, useCountdown } from './fields';
import { commandError, emailProblem, formatRemaining, passwordProblem } from '../../lib/account';

interface Props {
  open: boolean;
  onClose: () => void;
}

/** 表单对话框的公共部分：提交中、错误、限流倒计时 */
function useForm(open: boolean, reset: () => void) {
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState('');
  const [left, startCountdown] = useCountdown();
  useEffect(() => {
    if (open) return;
    reset();
    setError('');
  }, [open]); // eslint-disable-line react-hooks/exhaustive-deps
  const run = async (action: () => Promise<void>) => {
    setBusy(true);
    setError('');
    try {
      await action();
    } catch (e) {
      const problem = commandError(e);
      setError(problem.message);
      if (problem.retryAfter) startCountdown(problem.retryAfter);
    } finally {
      setBusy(false);
    }
  };
  return { busy, error, setError, left, run };
}

function FormDialog({ open, onClose, title, desc, submitLabel, icon, form, disabled, onSubmit, children }: Props & { title: string; desc: string; submitLabel: string; icon?: ReactNode; form: ReturnType<typeof useForm>; disabled?: boolean; onSubmit: () => void; children: ReactNode }) {
  const id = useId();
  const submit = (e: FormEvent) => {
    e.preventDefault();
    if (!form.busy && !form.left && !disabled) onSubmit();
  };
  return (
    <Dialog
      open={open}
      onOpenChange={(v) => !v && onClose()}
      title={title}
      desc={desc}
      footer={
        <>
          <Button variant="ghost" onClick={onClose}>取消</Button>
          <Button type="submit" form={id} variant="primary" icon={icon} loading={form.busy} disabled={disabled || form.left > 0}>{form.left > 0 ? `请 ${formatRemaining(form.left)}后再试` : submitLabel}</Button>
        </>
      }
    >
      <form id={id} onSubmit={submit} noValidate className="space-y-3.5">
        {children}
        {form.error && <FormMessage tone="error">{form.error}</FormMessage>}
      </form>
    </Dialog>
  );
}

function Labeled({ label, id, children }: { label: string; id: string; children: ReactNode }) {
  return (
    <div>
      <label htmlFor={id} className="mb-1.5 block text-xs font-medium text-muted">{label}</label>
      {children}
    </div>
  );
}

export function PasswordDialog({ open, onClose }: Props) {
  const backend = useApp((s) => s.backend);
  const setAccount = useApp((s) => s.setAccount);
  const toast = useApp((s) => s.toast);
  const [current, setCurrent] = useState('');
  const [next, setNext] = useState('');
  const [again, setAgain] = useState('');
  const [tried, setTried] = useState(false);
  const form = useForm(open, () => {
    setCurrent('');
    setNext('');
    setAgain('');
    setTried(false);
  });
  const id = useId();
  const problems = {
    current: current ? null : '请填写当前密码',
    next: passwordProblem(next) ?? (next === current ? '新密码不能和当前密码相同' : null),
    again: again === next ? null : '两次输入的密码不一致',
  };
  const submit = () => {
    setTried(true);
    if (problems.current || problems.next || problems.again || !backend) return;
    void form.run(async () => {
      setAccount(await backend.accountChangePassword(current, next));
      toast('success', '密码已修改，其他设备和网页的登录已退出');
      onClose();
    });
  };
  return (
    <FormDialog open={open} onClose={onClose} title="修改密码" desc="修改后，其他设备和网页上的登录会全部退出；本设备保持登录，代理不断开" submitLabel="修改密码" form={form} onSubmit={submit}>
      <Labeled label="当前密码" id={`${id}-c`}>
        <PasswordInput id={`${id}-c`} value={current} onChange={setCurrent} autoComplete="current-password" autoFocus invalid={tried && !!problems.current} describedBy={`${id}-cn`} />
        <FieldNote id={`${id}-cn`} problem={tried ? problems.current : null} />
      </Labeled>
      <Labeled label="新密码" id={`${id}-n`}>
        <PasswordInput id={`${id}-n`} value={next} onChange={setNext} autoComplete="new-password" meter invalid={tried && !!problems.next} describedBy={`${id}-nn`} />
        <FieldNote id={`${id}-nn`} problem={tried ? problems.next : null} hint={next ? undefined : '至少 8 位，建议字母和数字混用'} />
      </Labeled>
      <Labeled label="确认新密码" id={`${id}-a`}>
        <PasswordInput id={`${id}-a`} value={again} onChange={setAgain} autoComplete="new-password" invalid={tried && !!problems.again} describedBy={`${id}-an`} />
        <FieldNote id={`${id}-an`} problem={tried ? problems.again : null} />
      </Labeled>
    </FormDialog>
  );
}

export function EmailDialog({ open, onClose }: Props) {
  const backend = useApp((s) => s.backend);
  const setAccount = useApp((s) => s.setAccount);
  const toast = useApp((s) => s.toast);
  const bound = useApp((s) => s.account?.me?.member.email ?? '');
  const [email, setEmail] = useState('');
  const [password, setPassword] = useState('');
  const [tried, setTried] = useState(false);
  const form = useForm(open, () => {
    setEmail('');
    setPassword('');
    setTried(false);
  });
  const id = useId();
  const problems = { email: emailProblem(email, true) ?? (email.trim().toLowerCase() === bound.toLowerCase() ? '和现在的邮箱一样' : null), password: password ? null : '请填写当前密码' };
  const submit = () => {
    setTried(true);
    if (problems.email || problems.password || !backend) return;
    void form.run(async () => {
      const result = await backend.accountChangeEmail(email.trim(), password);
      setAccount(result.status);
      toast('success', result.message);
      onClose();
    });
  };
  return (
    <FormDialog open={open} onClose={onClose} title={bound ? '更换邮箱' : '绑定邮箱'} desc={bound ? `现在绑定的是 ${bound}` : '用来找回密码和接收到期提醒，也可以用邮箱登录'} submitLabel="保存" icon={<Mail className="size-3.5" />} form={form} onSubmit={submit}>
      <Labeled label="新邮箱" id={`${id}-e`}>
        <Input id={`${id}-e`} type="email" icon={<Mail className="size-3.5" />} value={email} onChange={(e) => setEmail(e.target.value)} autoComplete="email" autoCapitalize="none" spellCheck={false} autoFocus aria-invalid={(tried && !!problems.email) || undefined} aria-describedby={`${id}-en`} />
        <FieldNote id={`${id}-en`} problem={tried ? problems.email : null} />
      </Labeled>
      <Labeled label="当前密码" id={`${id}-p`}>
        <PasswordInput id={`${id}-p`} value={password} onChange={setPassword} autoComplete="current-password" invalid={tried && !!problems.password} describedBy={`${id}-pn`} />
        <FieldNote id={`${id}-pn`} problem={tried ? problems.password : null} hint="邮箱能用来找回密码，所以要核对一次" />
      </Labeled>
    </FormDialog>
  );
}

/** 卡密输入框：对话框和没有套餐时的引导卡片共用 */
export function useRedeem(onDone?: () => void) {
  const backend = useApp((s) => s.backend);
  const setAccount = useApp((s) => s.setAccount);
  const toast = useApp((s) => s.toast);
  const [code, setCode] = useState('');
  const form = useForm(true, () => {});
  const submit = () => {
    if (!backend) return;
    if (!code.trim()) {
      form.setError('请填写卡密');
      return;
    }
    void form.run(async () => {
      const result = await backend.accountRedeem(code.trim());
      setAccount(result.status);
      setCode('');
      const problem = result.status.syncError;
      toast(problem ? 'error' : 'success', problem ? `${result.message}但订阅还没导入：${problem}` : result.message);
      onDone?.();
    });
  };
  return { code, setCode, submit, form };
}

export function RedeemDialog({ open, onClose }: Props) {
  const redeem = useRedeem(onClose);
  const id = useId();
  useEffect(() => {
    if (open) redeem.form.setError('');
  }, [open]); // eslint-disable-line react-hooks/exhaustive-deps
  return (
    <FormDialog open={open} onClose={onClose} title="兑换卡密" desc="开通、续期或更换套餐，已有订阅的链接不变" submitLabel="兑换" icon={<Gift className="size-3.5" />} form={redeem.form} onSubmit={redeem.submit}>
      <Labeled label="卡密" id={id}>
        <Input id={id} value={redeem.code} onChange={(e) => redeem.setCode(e.target.value)} autoCapitalize="characters" autoCorrect="off" autoComplete="off" spellCheck={false} autoFocus className="font-mono" placeholder="NB-XXXX-XXXX-XXXX-XXXX" />
      </Labeled>
    </FormDialog>
  );
}
