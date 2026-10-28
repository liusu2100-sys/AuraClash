// 跨页面传递“待模拟的目标”，供命令面板与连接详情跳转到规则页时使用

import { create } from 'zustand';

interface SimState {
  target: string;
  process: string;
  nonce: number;
}

export const useSimulateTarget = create<SimState>(() => ({ target: '', process: '', nonce: 0 }));

export function setSimulateTarget(target: string, process = '') {
  useSimulateTarget.setState((s) => ({ target, process, nonce: s.nonce + 1 }));
}
