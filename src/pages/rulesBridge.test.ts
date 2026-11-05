import { expect, it } from 'vitest';
import { setSimulateTarget, useSimulateTarget } from './rulesBridge';

it('每次设置目标都更新序号，相同目标也能再次触发模拟', () => {
  const before = useSimulateTarget.getState().nonce;
  setSimulateTarget('a.com', 'curl');
  expect(useSimulateTarget.getState()).toMatchObject({ target: 'a.com', process: 'curl', nonce: before + 1 });
  setSimulateTarget('a.com');
  expect(useSimulateTarget.getState()).toMatchObject({ target: 'a.com', process: '', nonce: before + 2 });
});
