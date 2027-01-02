import type {
  Bar, ChartLayout, ChartPaneState, IndicatorInputs, IndicatorPlugin, IndicatorResult,
  AnyTimeframe, ScriptCompileError, ScriptLanguage, ScriptModule, SymbolInfo, Trade, WorkspaceDocument,
} from './types.js';

export type Unsubscribe = () => void;
export type FeedStatusListener = (state: 'LIVE' | 'RECONNECTING' | 'STALE' | 'ERROR', detail?: string) => void;

export interface AdapterCapabilities {
  readonly history: boolean;
  readonly trades: boolean;
  readonly bars: boolean;
  readonly symbolDiscovery: boolean;
  readonly maxHistoryBars: number;
}

export interface HistoryRequest {
  readonly symbol: string;
  readonly timeframe: AnyTimeframe;
  readonly limit: number;
  /** Minimum price tick for trade-derived range bars; supplied by the caller. */
  readonly minTick?: number;
  readonly endTime?: number;
}

export interface DataAdapter {
  readonly id: string;
  readonly name: string;
  readonly capabilities: AdapterCapabilities;
  fetchHistory(request: HistoryRequest, signal?: AbortSignal): Promise<Bar[]>;
  fetchTrades(symbol: string, limit: number, signal?: AbortSignal): Promise<Trade[]>;
  subscribeTrades(symbol: string, onTrade: (trade: Trade) => void, onStatus: FeedStatusListener): Unsubscribe;
  subscribeBars(symbol: string, timeframe: AnyTimeframe, onBar: (bar: Bar) => void, onStatus: FeedStatusListener): Unsubscribe;
  discoverSymbols(signal?: AbortSignal): Promise<SymbolInfo[]>;
}

/** Single contract implemented by built-in studies and every user script runtime. */
export interface IndicatorExecutor {
  readonly plugin: IndicatorPlugin;
  compute(bars: readonly Bar[], inputs: IndicatorInputs): IndicatorResult;
}

export interface ScriptRuntime {
  readonly language: ScriptLanguage;
  compile(source: string, name?: string): Promise<{ module?: ScriptModule; error?: ScriptCompileError }>;
  execute(module: ScriptModule, bars: readonly Bar[], inputs: IndicatorInputs): Promise<IndicatorResult>;
  dispose(): void;
}

export interface WorkspaceStore {
  load(): Promise<WorkspaceDocument | null>;
  save(document: WorkspaceDocument): Promise<void>;
  appendJournal(entry: unknown): Promise<void>;
}

export interface DialogResult {
  readonly canceled: boolean;
  readonly filePath?: string;
  readonly filePaths?: readonly string[];
}

/** Bounded rolling latency percentiles in milliseconds (nearest-rank). */
export interface LatencyPercentiles {
  readonly count: number;
  readonly p50: number | null;
  readonly p95: number | null;
  readonly p99: number | null;
  readonly max: number | null;
}

/**
 * Read-only latency snapshot. `messageToScreen` measures main-process WebSocket
 * message receipt to the completed live frame commit in the renderer.
 * `exchangeToScreen` is only available when a real venue event timestamp is parsed;
 * `Bar.time` is bucket-open time and is never treated as an exchange event timestamp.
 */
export interface LatencyStats {
  readonly messageToScreen: LatencyPercentiles;
  readonly exchangeToScreen: LatencyPercentiles & {
    readonly available: boolean;
    readonly reason?: string;
  };
  readonly lastBarCount: number | null;
  readonly droppedSamples: number;
  readonly windowSize: number;
  readonly clock: string;
}

/** Write-only recorder used by the renderer shell; bounds and validation live in preload. */
export interface LatencyRecorder {
  recordMessageToScreen(latencyMs: number, barCount: number): void;
  reset(): void;
}

/** Exactly the alert IPC channels registered by `bindAlertIpc` in `src/alerts/ipc.ts`. */
export const ALERT_IPC_CHANNELS = Object.freeze([
  'alerts:state',
  'alerts:log',
  'alerts:add-rule',
  'alerts:remove-rule',
  'alerts:set-enabled',
  'alerts:rearm',
  'alerts:set-secret',
  'alerts:evaluate',
] as const);

export type AlertIpcChannel = (typeof ALERT_IPC_CHANNELS)[number];

/** Narrow contextBridge API available in the sandboxed renderer. No Node APIs. */
export interface OChartBridge {
  readonly platform: string;
  readonly version: string;
  fetchJson(url: string, initJson?: string): Promise<string>;
  openSocket(url: string, protocols?: readonly string[]): Promise<string>;
  sendSocket(socketId: string, payload: string): Promise<void>;
  closeSocket(socketId: string): Promise<void>;
  /** `receivedAt` is a main-process epoch-aligned monotonic timestamp (ms), when present. */
  onSocketMessage(listener: (socketId: string, data: string, receivedAt?: number) => void): Unsubscribe;
  onSocketStatus(listener: (socketId: string, status: string) => void): Unsubscribe;
  loadWorkspace(): Promise<WorkspaceDocument | null>;
  saveWorkspace(document: WorkspaceDocument): Promise<void>;
  appendJournal(entry: unknown): Promise<void>;
  readWorkspaceFile(relativePath: string): Promise<string>;
  writeWorkspaceFile(relativePath: string, content: string): Promise<void>;
  showOpenDialog(filters?: readonly { name: string; extensions: readonly string[] }[]): Promise<DialogResult>;
  showSaveDialog(defaultName?: string): Promise<DialogResult>;
  latencyStats(): LatencyStats;
  /** Additive Phase 2D bridge: reads an OS-selected CSV/JSON/TXT file chosen via showOpenDialog. */
  readImportFile(filePath: string): Promise<string>;
  /** Additive Phase 2D bridge: atomically writes an OS-selected CSV/JSON export. */
  writeExportFile(filePath: string, content: string): Promise<void>;
  /** Additive Phase 2D bridge: quarantine warnings recorded by main. */
  workspaceStatus(): Promise<{ readonly warnings: readonly string[] }>;
  /** Additive Phase 2D bridge: strict `alerts:*`-only allowlist matching `src/alerts/ipc.ts`. */
  alertInvoke(channel: AlertIpcChannel, ...args: unknown[]): Promise<unknown>;
}

/** Env-var gated (`OCHART_LATENCY_TEST=1`) deterministic mock socket bridge for E2E tests. */
export interface LatencyTestBridge {
  readonly mockSocketId: string;
  emitMockMessage(text: string): Promise<number>;
}

declare global {
  interface Window {
    ochart: OChartBridge;
    ochartLatency: LatencyRecorder;
    ochartLatencyTest?: LatencyTestBridge;
  }
}

export type PaneUpdate = (pane: ChartPaneState) => void;
export type LayoutUpdate = (layout: ChartLayout) => void;