import type {
  AnyTimeframe, Bar, ChartType, Drawing, FeedState, Plot, PriceScale, SymbolInfo,
} from './types.js';
import type { Unsubscribe } from './contracts.js';
import type { DrawingPatch, MagnetMode, ZOrderDirection } from '../chart/drawings.js';
import type { ChartAppearance } from '../ui/settings.js';
import type { ChartTheme } from '../chart/theme.js';
import type { StudyPaneLayout } from '../indicators/panes.js';

/** Result of a canvas-space hit test for drawing and study context menus. */
export interface CanvasHitTest {
  readonly kind: 'drawing' | 'study';
  readonly id: string;
  /** Locked drawings stay selectable but cannot be moved, edited or deleted. */
  readonly locked?: boolean;
}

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
  /** Enables or disables stay-in-drawing mode; one-shot tools clear after each drawing when false. */
  setStayInDrawingMode?(enabled: boolean): void;
  /** Notifies after a drawing gesture completes and creates a drawing. */
  onToolComplete?(listener: () => void): Unsubscribe;
  /** Notifies when the controller itself changes the active tool (one-shot completion or Esc). */
  onActiveToolChange?(listener: (tool: string | null) => void): Unsubscribe;
  /** Cancels an in-progress draft or drag; returns true when something was cancelled. */
  cancelDraft?(): boolean;
  /** Notifies when the selected drawing changes (canvas click, create, delete or external sync). */
  onSelectionChange?(listener: (id: string | null) => void): Unsubscribe;
  /** Selects a drawing by id so its handles show, or clears selection with null. */
  setSelectedDrawing?(id: string | null): void;
  /** Sets drawing-anchor magnet strength (off / weak / strong). */
  setMagnet(mode: MagnetMode): void;
  /** Applies chart appearance behaviour properties across panes. */
  setAppearance(next: Partial<ChartAppearance>): void;
  /** Applies the shared Canvas2D colour theme derived from appearance. */
  setTheme(theme: ChartTheme): void;
  /** Supplies separate scaled oscillator lanes for `pane` studies. */
  setStudyPanes(layout: StudyPaneLayout | null): void;
  /** Local hover listener independent of cross-pane crosshair sync. */
  setLocalHoverListener(listener: (time: number | null, price: number | null, sourceId: string) => void): void;
  /** Resets both price and time scales to auto-fit. */
  resetScales(): void;
  resetPriceScale(): void;
  resetTimeScale(): void;
  setSyncCrosshair(enabled: boolean): void;
  setBarSpacing(spacing: number): void;
  getBarSpacing(): number;
  setCrosshairSync(listener: (time: number | null, price: number | null, sourceId: string) => void): void;
  syncCrosshair(time: number | null, price: number | null): void;
  onDrawingsChanged(listener: (drawings: readonly Drawing[]) => void): Unsubscribe;
  getDrawings(): readonly Drawing[];
  /** Store-aware mutations that preserve the pane's undo history. */
  mutateDrawing(id: string, patch: DrawingPatch): boolean;
  removeDrawing(id: string): boolean;
  toggleDrawingLock(id: string): boolean;
  toggleDrawingHidden(id: string): boolean;
  reorderDrawing(id: string, direction: ZOrderDirection): boolean;
  cloneDrawing(id: string): Drawing | null;
  undo(): void;
  redo(): void;
  /** Hit-tests canvas-local coordinates for drawings and oscillator study panes. */
  hitTestAt(x: number, y: number): CanvasHitTest | null;
  resize(width: number, height: number): void;
  destroy(): void;
}

/** Optional preloaded closed history passed to `startLive` to avoid a duplicate REST fetch. */
export interface StartLiveOptions {
  readonly history?: readonly Bar[];
}

/** Public API of the data engine used by the renderer shell. */
export interface DataEngine {
  loadHistory(symbol: SymbolInfo, timeframe: AnyTimeframe, limit?: number): Promise<readonly Bar[]>;
  startLive(
    symbol: SymbolInfo,
    timeframe: AnyTimeframe,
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