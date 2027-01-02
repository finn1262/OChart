import { contextBridge, ipcRenderer } from 'electron';
import type {
  LatencyPercentiles, LatencyRecorder, LatencyStats, OChartBridge,
} from '../shared/contracts.js';

// Sandboxed preloads cannot require sibling CJS files; keep this literal identical to
// ALERT_IPC_CHANNELS in src/shared/contracts.ts and bindAlertIpc in src/alerts/ipc.ts.
const ALERT_CHANNEL_SET: ReadonlySet<string> = new Set([
  'alerts:state',
  'alerts:log',
  'alerts:add-rule',
  'alerts:remove-rule',
  'alerts:set-enabled',
  'alerts:rearm',
  'alerts:set-secret',
  'alerts:evaluate',
]);

const MAX_LATENCY_SAMPLES = 2000;
const LATENCY_CLOCK = 'performance.timeOrigin + performance.now() (epoch-aligned main + renderer monotonic clocks)';
const EXCHANGE_UNAVAILABLE = 'Venue event timestamps are not exposed to the renderer; Bar.time is bucket-open time, not exchange event time.';

// Bounded rolling sample store lives in preload; the renderer shell computes each
// receipt-to-commit delta and pushes it via the read/write recorder below.
const samples: number[] = [];
let droppedSamples = 0;
let lastBarCount: number | null = null;

function summarize(values: readonly number[]): LatencyPercentiles {
  if (values.length === 0) return { count: 0, p50: null, p95: null, p99: null, max: null };
  const sorted = [...values].sort((a, b) => a - b);
  const rank = (quantile: number): number =>
    sorted[Math.min(sorted.length - 1, Math.ceil(quantile * sorted.length) - 1)] as number;
  return {
    count: sorted.length,
    p50: rank(0.5),
    p95: rank(0.95),
    p99: rank(0.99),
    max: sorted[sorted.length - 1] as number,
  };
}

function latencyStats(): LatencyStats {
  return Object.freeze({
    messageToScreen: Object.freeze(summarize(samples)),
    exchangeToScreen: Object.freeze({ ...summarize([]), available: false, reason: EXCHANGE_UNAVAILABLE }),
    lastBarCount,
    droppedSamples,
    windowSize: MAX_LATENCY_SAMPLES,
    clock: LATENCY_CLOCK,
  });
}

const recorder: LatencyRecorder = {
  recordMessageToScreen(latencyMs: number, barCount: number): void {
    if (!Number.isFinite(latencyMs) || latencyMs < 0 || latencyMs > 60_000) return;
    if (samples.length >= MAX_LATENCY_SAMPLES) {
      samples.shift();
      droppedSamples++;
    }
    samples.push(latencyMs);
    if (Number.isFinite(barCount) && barCount >= 0) lastBarCount = Math.trunc(barCount);
  },
  reset(): void {
    samples.length = 0;
    droppedSamples = 0;
    lastBarCount = null;
  },
};

// Env-var gated deterministic mock bridge for latency E2E tests only.
const testMode = process.env.OCHART_LATENCY_TEST === '1';
const mockHistory = (url: string): Promise<string> =>
  url.includes('/api/v3/klines')
    ? ipcRenderer.invoke('latency:mock:history', url)
    : Promise.resolve('{"symbols":[]}');

const bridge: OChartBridge = {
  platform: process.platform,
  version: process.env.npm_package_version ?? '0.3.0',
  fetchJson: testMode
    ? (url) => mockHistory(url)
    : (url, initJson) => ipcRenderer.invoke('net:fetch', url, initJson),
  openSocket: testMode
    ? (url) => ipcRenderer.invoke('latency:mock:open', url)
    : (url, protocols) => ipcRenderer.invoke('net:socket:open', url, protocols),
  sendSocket: testMode
    ? () => Promise.resolve()
    : (id, payload) => ipcRenderer.invoke('net:socket:send', id, payload),
  closeSocket: testMode
    ? () => Promise.resolve()
    : (id) => ipcRenderer.invoke('net:socket:close', id),
  onSocketMessage: (listener) => {
    const handler = (_event: unknown, socketId: string, data: string, receivedAt?: number): void =>
      listener(socketId, data, receivedAt);
    ipcRenderer.on('net:socket:message', handler);
    return () => ipcRenderer.removeListener('net:socket:message', handler);
  },
  onSocketStatus: (listener) => {
    const handler = (_event: unknown, socketId: string, status: string): void => listener(socketId, status);
    ipcRenderer.on('net:socket:status', handler);
    return () => ipcRenderer.removeListener('net:socket:status', handler);
  },
  loadWorkspace: () => ipcRenderer.invoke('workspace:load'),
  saveWorkspace: (document) => ipcRenderer.invoke('workspace:save', document),
  appendJournal: (entry) => ipcRenderer.invoke('workspace:journal', entry),
  readWorkspaceFile: (relativePath) => ipcRenderer.invoke('workspace:read', relativePath),
  writeWorkspaceFile: (relativePath, content) => ipcRenderer.invoke('workspace:write', relativePath, content),
  showOpenDialog: (filters) => ipcRenderer.invoke('dialog:open', filters),
  showSaveDialog: (defaultName) => ipcRenderer.invoke('dialog:save', defaultName),
  latencyStats,
  readImportFile: (filePath) => ipcRenderer.invoke('import:read', filePath),
  writeExportFile: (filePath, content) => ipcRenderer.invoke('export:write', filePath, content),
  workspaceStatus: () => ipcRenderer.invoke('workspace:status'),
  alertInvoke: (channel, ...args) => {
    if (!ALERT_CHANNEL_SET.has(channel)) return Promise.reject(new Error('Unsupported alert IPC channel'));
    return ipcRenderer.invoke(channel, ...args);
  },
};

contextBridge.exposeInMainWorld('ochart', Object.freeze(bridge));
contextBridge.exposeInMainWorld('ochartLatency', Object.freeze(recorder));
if (testMode) {
  contextBridge.exposeInMainWorld('ochartLatencyTest', Object.freeze({
    mockSocketId: 'mock-latency',
    emitMockMessage: (text: string): Promise<number> => ipcRenderer.invoke('latency:mock:emit', text),
  }));
}
