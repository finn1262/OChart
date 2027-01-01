import type {
  Bar, ChartLayout, ChartPaneState, IndicatorInputs, IndicatorPlugin, IndicatorResult,
  ScriptCompileError, ScriptLanguage, ScriptModule, SymbolInfo, Timeframe, Trade, WorkspaceDocument,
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
  readonly timeframe: Timeframe;
  readonly limit: number;
  readonly endTime?: number;
}

export interface DataAdapter {
  readonly id: string;
  readonly name: string;
  readonly capabilities: AdapterCapabilities;
  fetchHistory(request: HistoryRequest, signal?: AbortSignal): Promise<Bar[]>;
  fetchTrades(symbol: string, limit: number, signal?: AbortSignal): Promise<Trade[]>;
  subscribeTrades(symbol: string, onTrade: (trade: Trade) => void, onStatus: FeedStatusListener): Unsubscribe;
  subscribeBars(symbol: string, timeframe: Timeframe, onBar: (bar: Bar) => void, onStatus: FeedStatusListener): Unsubscribe;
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

/** Narrow contextBridge API available in the sandboxed renderer. No Node APIs. */
export interface OChartBridge {
  readonly platform: string;
  readonly version: string;
  fetchJson(url: string, initJson?: string): Promise<string>;
  openSocket(url: string, protocols?: readonly string[]): Promise<string>;
  sendSocket(socketId: string, payload: string): Promise<void>;
  closeSocket(socketId: string): Promise<void>;
  onSocketMessage(listener: (socketId: string, data: string) => void): Unsubscribe;
  onSocketStatus(listener: (socketId: string, status: string) => void): Unsubscribe;
  loadWorkspace(): Promise<WorkspaceDocument | null>;
  saveWorkspace(document: WorkspaceDocument): Promise<void>;
  appendJournal(entry: unknown): Promise<void>;
  readWorkspaceFile(relativePath: string): Promise<string>;
  writeWorkspaceFile(relativePath: string, content: string): Promise<void>;
  showOpenDialog(filters?: readonly { name: string; extensions: readonly string[] }[]): Promise<DialogResult>;
  showSaveDialog(defaultName?: string): Promise<DialogResult>;
}

declare global {
  interface Window {
    ochart: OChartBridge;
  }
}

export type PaneUpdate = (pane: ChartPaneState) => void;
export type LayoutUpdate = (layout: ChartLayout) => void;