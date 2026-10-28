# 02 — UI 设计系统、依赖配置与核心 React 组件代码规范

## 一、 前端依赖清单 (`package.json` 规范)

```json
{
  "name": "aura-clash",
  "private": true,
  "version": "1.0.0",
  "type": "module",
  "scripts": {
    "dev": "vite",
    "build": "tsc && vite build",
    "preview": "vite preview",
    "tauri": "tauri"
  },
  "dependencies": {
    "@iconify/react": "^5.2.0",
    "@monaco-editor/react": "^4.7.0",
    "@radix-ui/react-dialog": "^1.1.6",
    "@radix-ui/react-dropdown-menu": "^2.1.6",
    "@radix-ui/react-popover": "^1.1.6",
    "@radix-ui/react-scroll-area": "^1.2.3",
    "@radix-ui/react-select": "^2.1.6",
    "@radix-ui/react-switch": "^1.1.3",
    "@radix-ui/react-tabs": "^1.1.3",
    "@radix-ui/react-tooltip": "^1.1.8",
    "@tanstack/react-table": "^8.21.2",
    "@tanstack/react-virtual": "^3.13.0",
    "@tauri-apps/api": "^2.3.0",
    "@tauri-apps/plugin-shell": "^2.2.0",
    "@xyflow/react": "^12.4.4",
    "class-variance-authority": "^0.7.1",
    "clsx": "^2.1.1",
    "cmdk": "^1.0.4",
    "immer": "^10.1.1",
    "lucide-react": "^0.475.0",
    "motion": "^12.4.2",
    "react": "^19.0.0",
    "react-dom": "^19.0.0",
    "tailwind-merge": "^3.0.1",
    "tinykeys": "^3.0.0",
    "zustand": "^5.0.3"
  },
  "devDependencies": {
    "@tailwindcss/vite": "^4.0.6",
    "@tauri-apps/cli": "^2.3.0",
    "@types/react": "^19.0.8",
    "@types/react-dom": "^19.0.3",
    "tailwindcss": "^4.0.6",
    "typescript": "^5.7.3",
    "vite": "^6.1.0"
  }
}
```

---

## 二、 极光毛玻璃设计令牌与全局样式 (`src/styles/theme.css`)

```css
@import "tailwindcss";

:root {
  --background: #0b0e14;
  --sidebar: rgba(15, 19, 28, 0.78);
  --card: rgba(22, 27, 40, 0.72);
  --border: rgba(255, 255, 255, 0.08);
  --foreground: #f1f5f9;
  --muted-foreground: #94a3b8;
  --primary: #6366f1;
  --primary-foreground: #ffffff;
}

.light {
  --background: #f8fafc;
  --sidebar: rgba(241, 245, 249, 0.85);
  --card: rgba(255, 255, 255, 0.88);
  --border: rgba(15, 23, 42, 0.09);
  --foreground: #0f172a;
  --muted-foreground: #64748b;
  --primary: #4f46e5;
  --primary-foreground: #ffffff;
}

/* 原生感毛玻璃卡片通用类 */
.aura-glass {
  background: var(--card);
  backdrop-filter: blur(20px) saturate(180%);
  -webkit-backdrop-filter: blur(20px) saturate(180%);
  border: 1px solid var(--border);
  box-shadow: 0 8px 30px -6px rgba(0, 0, 0, 0.22), inset 0 1px 0 0 rgba(255, 255, 255, 0.06);
}
```

---

## 三、 核心 TypeScript 数据模型 (`src/types/mihomo.ts`)

```typescript
// 代理运行模式
export type ProxyMode = 'rule' | 'global' | 'direct';

// 平台设备形态（支持桌面端与 Android 端自适应预览）
export type DeviceFormFactor = 'desktop' | 'android';

// 单个代理节点完整元数据
export interface ProxyNode {
  id: string;
  name: string;
  countryCode: string; // ISO 2字母国旗码，如 'hk', 'us', 'jp', 'sg'，传给 circle-flags:*
  protocol: 'Hysteria2' | 'VLESS-Reality' | 'TUIC-v5' | 'Trojan' | 'Shadowsocks' | 'Socks5-TLS' | 'WireGuard';
  providerName: string; // 所属机场或节点池名称，如 "主力机场A" | "自建静态家宽"
  multiplier: string; // 倍率，如 "1.0x", "1.5x", "0.2x"
  latency: number | null; // 当前延迟 ms，null 表示超时
  latencyHistory: number[]; // 近 10 次历史延迟数组，用于绘制 Sparkline
  packetLoss: number; // 丢包率百分比 0.0 ~ 100.0
  dialerProxy?: string; // 若为链式代理落地节点，指向前置跳板策略组或节点名
  isResidentialIsp?: boolean; // 是否为原生 ISP 住宅属性
  unlocks: Array<'Claude' | 'OpenAI' | 'Gemini' | 'Netflix 4K' | 'Disney+' | 'YouTube' | 'TikTok'>;
}

// 策略组定义
export interface ProxyGroup {
  name: string;
  type: 'select' | 'url-test' | 'fallback' | 'load-balance' | 'smart';
  icon: string;
  now: string; // 当前选中节点名称
  nodes: ProxyNode[];
}

// 进程/应用级实时流量统计项
export interface AppTrafficItem {
  id: string;
  processName: string; // 如 "claude.exe" 或 Android 包名 "com.anthropic.claude"
  displayName: string; // 如 "Claude Code CLI"
  iconText: string;
  boundGroup: string; // 当前绑定的策略组或出口
  activeHost: string; // 当前代表性连接目标主机
  downloadSpeed: number; // Bytes/s
  uploadSpeed: number; // Bytes/s
  totalDownload: number; // 累计 Bytes
  activeConnections: number;
}

// 实时活动连接与规则回溯项
export interface ActiveConnection {
  id: string;
  host: string;
  destinationIP: string;
  destinationPort: number;
  network: 'TCP' | 'UDP (QUIC)';
  processName: string;
  ruleType: string; // 如 "RULE-SET" | "GEOSITE" | "PROCESS-NAME"
  rulePayload: string; // 如 "ai-anthropic"
  ruleLineNumber: number; // 命中的规则行号，用于回溯调试
  chains: string[]; // 如 ["🤖 AIGC 链式家宽组", "🇭🇰 HKG-IEPL-01", "🇺🇸 US-AT&T-静态家宽"]
  downloadSpeed: number;
  uploadSpeed: number;
  startTime: number;
}

// AuraSub 订阅源定义
export interface SubscriptionSource {
  id: string;
  name: string;
  type: 'remote_sub' | 'landing_pool';
  url?: string;
  enabled: boolean;
  tagPrefix: string;
  isLandingPool: boolean; // 若为 true，自动挂载前置跳板组成链式代理
  usedQuotaGB: number;
  totalQuotaGB: number;
  expireDaysLeft: number;
  nodeCount: number;
  filteredTrashCount: number;
}
```

---

## 四、 核心高复用 React 组件模板

### 1. 矢量国旗组件 (`src/components/common/CountryFlag.tsx`)
> 解决 Windows 系统不支持 Emoji 国旗渲染的顽疾。
```tsx
import React from 'react';
import { Icon } from '@iconify/react';

export const CountryFlag: React.FC<{ code: string; className?: string }> = ({
  code,
  className = 'w-4 h-4',
}) => {
  const normalized = (code || 'xx').toLowerCase();
  return <Icon icon={`circle-flags:${normalized}`} className={`shrink-0 rounded-full ${className}`} />;
};
```

### 2. 60fps 双缓冲实时频谱流量画布 (`src/components/dashboard/TrafficCanvas.tsx`)
```tsx
import React, { useEffect, useRef } from 'react';

interface TrafficCanvasProps {
  downloadSeries: number[]; // 长度 60 的历史速率数组 (MB/s)
  uploadSeries: number[];
}

export const TrafficCanvas: React.FC<TrafficCanvasProps> = ({ downloadSeries, uploadSeries }) => {
  const canvasRef = useRef<HTMLCanvasElement | null>(null);

  useEffect(() => {
    const canvas = canvasRef.current;
    if (!canvas) return;
    const ctx = canvas.getContext('2d');
    if (!ctx) return;

    const dpr = window.devicePixelRatio || 1;
    const width = canvas.clientWidth;
    const height = canvas.clientHeight;
    canvas.width = width * dpr;
    canvas.height = height * dpr;
    ctx.scale(dpr, dpr);

    ctx.clearRect(0, 0, width, height);
    const maxVal = Math.max(...downloadSeries, ...uploadSeries, 5);

    const drawCurve = (data: number[], strokeColor: string, fillStart: string) => {
      if (data.length < 2) return;
      ctx.beginPath();
      data.forEach((v, i) => {
        const x = (i / (data.length - 1)) * width;
        const y = height - (v / maxVal) * (height - 8) - 2;
        if (i === 0) ctx.moveTo(x, y);
        else ctx.lineTo(x, y);
      });
      ctx.strokeStyle = strokeColor;
      ctx.lineWidth = 2;
      ctx.stroke();

      ctx.lineTo(width, height);
      ctx.lineTo(0, height);
      ctx.closePath();
      const grad = ctx.createLinearGradient(0, 0, 0, height);
      grad.addColorStop(0, fillStart);
      grad.addColorStop(1, 'rgba(6, 182, 212, 0.0)');
      ctx.fillStyle = grad;
      ctx.fill();
    };

    drawCurve(downloadSeries, '#06b6d4', 'rgba(6, 182, 212, 0.42)');
    drawCurve(uploadSeries, '#a855f7', 'rgba(168, 85, 247, 0.25)');
  }, [downloadSeries, uploadSeries]);

  return <canvas ref={canvasRef} className="w-full h-14 block" />;
};
```
