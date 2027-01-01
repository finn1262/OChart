import type {
  Bar, ChartType, Drawing, FeedState, Plot, PriceScale, SymbolInfo, Timeframe,
} from './types.js';
import type { Unsubscribe } from './contracts.js';

/** Public API of a single chart pane controller, shared by chart engine and UI shell. */
export interface ChartController {
  attach(container: HTMLElement): void;
  setBars(bars: readonly Bar[]): void;
  /** Incrementally commits a forming-bar revision or single new tail bucket without copying full history. */
  updateFormingBar(bar: Bar): void;
  setChartType(type: ChartType): void;
  setVolume(enabled: boolean): void;
  setPriceScale(scale: PriceScale): void;
  setDrawings(drawings: readonly Drawing[]): void;
  setPlots(plots: readonly Plot[]): void;
  setActiveTool(tool: string | null): void;
  setCrosshairSync(listener: (time: number | null, price: number | null, sourceId: string) => void): void;
  syncCrosshair(time: number | null, price: number | null): void;
  onDrawingsChanged(listener: (drawings: readonly Drawing[]) => void): Unsubscribe;
  getDrawings(): readonly Drawing[];
  undo(): void;
  redo(): void;
  resize(width: number, height: number): void;
  destroy(): void;
}

/** Optional preloaded closed history passed to `startLive` to avoid a duplicate REST fetch. */
export interface StartLiveOptions {
  readonly history?: readonly Bar[];
}

/** Public API of the data engine used by the renderer shell. */
export interface DataEngine {
  loadHistory(symbol: SymbolInfo, timeframe: Timeframe, limit?: number): Promise<readonly Bar[]>;
  startLive(
    symbol: SymbolInfo,
    timeframe: Timeframe,
    onBar: (bar: Bar) => void,
    onState: (state: FeedState) => void,
    preload?: readonly Bar[] | StartLiveOptions,
  ): Unsubscribe;
  setVenue(venue: string): void;
  searchSymbols(query: string, limit?: number): Promise<readonly SymbolInfo[]>;
  refreshCatalog(): Promise<void>;
}

/** Public API of the indicator service used by the renderer shell. */
export interface IndicatorService {
  compute(pluginId: string, bars: readonly Bar[], inputs: Record<string, number | boolean | string>): Promise<readonly Plot[]>;
  registerScript(source: string, language: 'javascript' | 'typescript' | 'pine' | 'python', name?: string): Promise<{ id?: string; error?: string }>;
  listPlugins(): readonly { id: string; name: string; pane: 'overlay' | 'pane' }[];
}