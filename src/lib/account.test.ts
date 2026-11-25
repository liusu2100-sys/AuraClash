import { describe, expect, it } from 'vitest';
import { commandError, emailProblem, formatRemaining, passwordProblem, passwordStrength, usernameProblem } from './account';

describe('账号表单校验', () => {
  it('用户名规则和后台一致', () => {
    expect(usernameProblem('alice_01')).toBeNull();
    expect(usernameProblem(' Alice ')).toBeNull();
    for (const bad of ['', 'ab', 'a'.repeat(33), '有中文', 'a-b-c', 'a b c']) expect(usernameProblem(bad)).not.toBeNull();
  });
  it('邮箱选填，填了要合法', () => {
    expect(emailProblem('')).toBeNull();
    expect(emailProblem('', true)).not.toBeNull();
    expect(emailProblem('a@b.co')).toBeNull();
    for (const bad of ['a', 'a@b', '@b.co', 'a b@c.de']) expect(emailProblem(bad)).not.toBeNull();
  });
  it('密码按字节算 8-128', () => {
    expect(passwordProblem('1234567')).not.toBeNull();
    expect(passwordProblem('12345678')).toBeNull();
    expect(passwordProblem('a'.repeat(128))).toBeNull();
    expect(passwordProblem('密'.repeat(43))).not.toBeNull();
  });
  it('强度：常见弱密码不算强', () => {
    expect(passwordStrength('short')).toBe(0);
    expect(passwordStrength('password1')).toBe(1);
    expect(passwordStrength('aaaaaaaaaaaaaa')).toBe(1);
    expect(passwordStrength('blue7tree')).toBe(2);
    expect(passwordStrength('blue7tree-river')).toBe(3);
  });
});

describe('命令错误', () => {
  it('结构化错误和字符串错误都能读', () => {
    expect(commandError({ code: 'rate_limited', message: '太频繁', retryAfter: 600 })).toEqual({ code: 'rate_limited', message: '太频繁', retryAfter: 600 });
    expect(commandError('连接失败')).toEqual({ code: '', message: '连接失败', retryAfter: null });
    expect(commandError(new Error('x')).message).toBe('x');
    expect(commandError({ code: 1, message: 'm', retryAfter: 'soon' })).toEqual({ code: '', message: 'm', retryAfter: null });
  });
  it('剩余时间', () => {
    expect(formatRemaining(30)).toBe('30 秒');
    expect(formatRemaining(600)).toBe('10 分钟');
    expect(formatRemaining(3600 * 5 + 10)).toBe('5 小时');
    expect(formatRemaining(86400 * 2 + 10)).toBe('2 天');
    expect(formatRemaining(-5)).toBe('0 秒');
  });
});
