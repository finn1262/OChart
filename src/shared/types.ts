/** Core domain types shared by main, renderer, data, chart and indicator modules. */

export type TimeframeUnit = 'ticks' | 'seconds' | 'minutes' | 'hours' | 'days' | 'weeks' | 'months';

export interface Timeframe {
  readonly id: string;
  readonly value: number;
  readonly unit: TimeframeUnit;
}

/** Separate count-based range-bar identity (1R..1000R): no UTC bucket, trade-derived only. */
export interface RangeTimeframe {
  readonly id: string;
  readonly value: number;
  readonly unit: 'ranges';
}

/** Union of UTC/count-based `Timeframe` and trade-derived `RangeTimeframe`. */
export type AnyTimeframe = Timeframe | RangeTimeframe;

export interface Trade {
  readonly time: number;
  readonly price: number;
  readonly size: number;
}

export interface Bar {
  /** UTC epoch milliseconds representing the bar open time. */
  readonly time: number;
  readonly open: number;
  readonly high: number;
  readonly low: number;
  readonly close: number;
  readonly volume: number;
  /** True only for the provisional current bucket; never stored in closed history. */
  readonly forming?: boolean;
}

export interface SymbolInfo {
  readonly symbol: string;
  readonly description: string;
  readonly venue: string;
  readonly market: 'spot' | 'perp' | 'future';
  readonly tickSize?: number;
}

export type FeedState = 'DEMO' | 'CONNECTING' | 'LIVE' | 'RECONNECTING' | 'STALE' | 'DELAYED' | 'OFFLINE' | 'ERROR';
export type ChartType = 'candles' | 'hollow-candles' | 'bars' | 'line' | 'area' | 'heikin-ashi';
export type PriceScaleMode = 'regular' | 'log' | 'percent' | 'indexed';

export interface PriceScale {
  readonly mode: PriceScaleMode;
  readonly auto: boolean;
  readonly invert: boolean;
  readonly lockedBarSpacing?: number;
}

export interface DrawingAnchor {
  readonly time: number;
  readonly price: number;
}

export interface DrawingStyle {
  readonly color: string;
  readonly lineWidth: number;
  readonly lineStyle: 'solid' | 'dashed' | 'dotted';
  readonly opacity: number;
  readonly fontSize?: number;
  readonly text?: string;
}

export interface Drawing {
  readonly id: string;
  readonly tool: string;
  readonly anchors: readonly DrawingAnchor[];
  readonly style: DrawingStyle;
  readonly symbol?: string;
  readonly locked?: boolean;
  readonly hidden?: boolean;
  readonly zIndex?: number;
}

export type IndicatorInputType = 'number' | 'integer' | 'boolean' | 'string' | 'color';

export interface IndicatorInputDef {
  readonly key: string;
  readonly label: string;
  readonly type: IndicatorInputType;
  readonly default: number | boolean | string;
  readonly min?: number;
  readonly max?: number;
}

export interface IndicatorStyleDef {
  readonly key: string;
  readonly label: string;
  readonly default: string;
  /** Value presentation: colour (default) or whole-number line width 1..6. */
  readonly kind?: 'color' | 'width';
}

export type IndicatorInputs = Record<string, number | boolean | string>;
export type IndicatorStyles = Record<string, string>;
export type PlotKind = 'line' | 'histogram' | 'dots' | 'band';

export interface Plot {
  readonly id: string;
  readonly name: string;
  readonly kind: PlotKind;
  readonly color: string;
  readonly lineWidth?: number;
  /** Aligned with the input bar array by index; null means no value. */
  readonly values: readonly (number | null)[];
  readonly values2?: readonly (number | null)[];
}

export interface IndicatorPlugin {
  readonly id: string;
  readonly name: string;
  readonly inputs: readonly IndicatorInputDef[];
  readonly styles: readonly IndicatorStyleDef[];
  readonly pane: 'overlay' | 'pane';
  readonly description?: string;
  /** Picker category; scripts use the derived Custom / Scripts category. */
  readonly category?: string;
}

export interface IndicatorResult {
  readonly plots: readonly Plot[];
  readonly error?: { readonly message: string; readonly line?: number };
}

export interface StudyInstance {
  readonly id: string;
  readonly pluginId: string;
  readonly pane: 'overlay' | number;
  readonly inputs: IndicatorInputs;
  readonly styles: IndicatorStyles;
  readonly visible: boolean;
}

export interface WatchlistEntry {
  readonly symbol: SymbolInfo;
  readonly lastPrice?: number;
  readonly changePercent?: number;
}

export interface Watchlist {
  readonly id: string;
  readonly name: string;
  readonly entries: readonly WatchlistEntry[];
}

export interface ChartPaneState {
  readonly id: string;
  readonly symbol: SymbolInfo;
  readonly timeframe: AnyTimeframe;
  readonly chartType: ChartType;
  readonly volume: boolean;
  readonly priceScale: PriceScale;
  readonly studies: readonly StudyInstance[];
  readonly drawings: readonly Drawing[];
}

export type LayoutKind = '1' | '2-v' | '2-h' | '2x2';

export interface ChartLayout {
  readonly id: string;
  readonly name: string;
  readonly kind: LayoutKind;
  readonly panes: readonly ChartPaneState[];
  readonly syncCrosshair: boolean;
}

export interface WorkspacePreferences {
  readonly theme: 'dark';
  readonly feedStateVisible: boolean;
  readonly showWatchlist: boolean;
  readonly showDrawingToolbar: boolean;
  /** Collapsible workstation panels; default to right open, bottom closed. */
  readonly showRightPanel?: boolean;
  readonly showBottomPanel?: boolean;
  readonly bottomPanelHeight?: number;
  /** View-only IANA time zone for axis labels; never mutates stored UTC bar times. */
  readonly displayTimezone?: string;
  /** Visible bar width in pixels, shared across panes. */
  readonly barSpacing?: number;
}

export interface WorkspaceDocument {
  readonly version: number;
  readonly activeLayoutId: string;
  readonly layouts: readonly ChartLayout[];
  readonly watchlists: readonly Watchlist[];
  readonly preferences: WorkspacePreferences;
}

export type ScriptLanguage = 'javascript' | 'typescript' | 'pine' | 'python';

export interface ScriptModule {
  readonly id: string;
  readonly language: ScriptLanguage;
  readonly name: string;
  readonly inputs: readonly IndicatorInputDef[];
  readonly styles: readonly IndicatorStyleDef[];
  readonly pane: 'overlay' | 'pane';
}

export interface ScriptCompileError {
  readonly message: string;
  readonly line?: number;
  readonly unsupported?: string;
}