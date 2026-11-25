// 账号表单的校验和错误处理。规则和后台一致，先在本机提示，少跑一趟网络。

export interface CommandError {
  code: string;
  message: string;
  /** 限流时要等的秒数 */
  retryAfter: number | null;
}

/** Rust 命令的错误可能是字符串，也可能是 { code, message, retryAfter } */
export function commandError(e: unknown): CommandError {
  if (e && typeof e === 'object' && 'message' in e) {
    const o = e as { code?: unknown; message: unknown; retryAfter?: unknown };
    return { code: typeof o.code === 'string' ? o.code : '', message: String(o.message), retryAfter: typeof o.retryAfter === 'number' ? o.retryAfter : null };
  }
  return { code: '', message: String(e), retryAfter: null };
}

/** 用户名：3-32 位字母、数字或下划线。返回问题说明，没问题返回 null */
export function usernameProblem(value: string): string | null {
  const v = value.trim();
  if (!v) return '请填写用户名';
  if (v.length < 3 || v.length > 32) return '用户名要 3-32 位';
  return /^[a-z0-9_]+$/i.test(v) ? null : '用户名只能用字母、数字和下划线';
}

export function emailProblem(value: string, required = false): string | null {
  const v = value.trim();
  if (!v) return required ? '请填写邮箱' : null;
  return /^[^\s@]+@[^\s@]+\.[^\s@]+$/.test(v) ? null : '邮箱格式不正确';
}

/** 后台按字节算长度，8-128 */
export function passwordProblem(value: string): string | null {
  const bytes = new TextEncoder().encode(value).length;
  if (bytes < 8) return '密码至少 8 位';
  return bytes > 128 ? '密码太长，最多 128 位' : null;
}

export type Strength = 0 | 1 | 2 | 3;

/** 密码强度：0 不够长，1 弱，2 中，3 强 */
export function passwordStrength(value: string): Strength {
  if (passwordProblem(value)) return 0;
  const kinds = [/[a-z]/, /[A-Z]/, /\d/, /[^a-zA-Z\d]/].filter((r) => r.test(value)).length;
  const weak = /^(.)\1+$/.test(value) || /^(?:password|12345678|qwertyui|abcdefgh|11111111|iloveyou)/i.test(value);
  if (weak) return 1;
  if (value.length >= 12 && kinds >= 2) return 3;
  return kinds >= 2 ? 2 : 1;
}

export const STRENGTH_LABEL: Record<Strength, string> = { 0: '', 1: '弱', 2: '中', 3: '强' };

const OS_LABEL: Record<string, string> = { macos: 'Mac', windows: 'Windows', linux: 'Linux', android: '安卓', ios: 'iPhone' };
export const osLabel = (os?: string) => (os ? (OS_LABEL[os] ?? os) : '');

/** “还有多久”：用于流量重置、限流倒计时 */
export function formatRemaining(seconds: number): string {
  const s = Math.max(0, Math.ceil(seconds));
  if (s < 60) return `${s} 秒`;
  if (s < 3600) return `${Math.ceil(s / 60)} 分钟`;
  if (s < 86400) return `${Math.floor(s / 3600)} 小时`;
  return `${Math.floor(s / 86400)} 天`;
}
