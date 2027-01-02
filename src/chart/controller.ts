import type { Bar, Drawing, DrawingAnchor, Plot, PriceScale } from '../shared/types.js';
import type { ChartController } from '../shared/controller.js';
import type { Unsubscribe } from '../shared/contracts.js';
import { DomRenderSurface } from './canvas.js';
import { EnvelopeCache } from './envelope.js';
import {
  applyShiftConstraint, constrainAnchor, createDrawing, defaultStyleFor, DrawingStore, DRAWING_TOOLS,
  hitTestDrawing, requiredAnchors, snapAnchor, snapAnchorToBarOhlc,
  type DrawingPatch, type DrawingView, type MagnetMode, type ZOrderDirection,
} from './drawings.js';
import { ChartRenderer, priceAreaWithStudyPanes, type CrosshairState, type RenderState } from './renderer.js';
import { studyPaneRects, type StudyPaneLayout } from '../indicators/panes.js';
import { DEFAULT_APPEARANCE_VARS, readAppearanceVars, type ChartAppearance, type ChartAppearanceVars } from '../ui/settings.js';
import { PriceMapper } from './scales.js';
import {
  applyFormingBarToViewport, DEFAULT_BAR_SPACING, formingTailDirtyX, isValidDisplayTimezone,
  nearestBarIndex, panHorizontal, panPrice, priceRect, refitPrice, resetPriceScale,
  resetTimeScale, scalePrice, setAutoPriceScale, setBarSpacing, TimeMapper, timeRect,
  zoomHorizontal, type ExtendedChartType, type ViewportState,
} from './viewport.js';
import type { ChartTheme } from './theme.js';

/** Canvas-local hit result for target-specific chart context menus. */
export interface CanvasHitTest {
  readonly kind: 'drawing' | 'study';
  readonly id: string;
  /** Locked drawings stay selectable but cannot be moved, edited or deleted. */
  readonly locked?: boolean;
}

type DragMode =
  | { readonly kind: 'none' }
  | { readonly kind: 'pan'; readonly startX: number }
  | { readonly kind: 'price-scale'; readonly startY: number }
  | { readonly kind: 'time-scale'; readonly startX: number }
  | { readonly kind: 'draw' }
  | { readonly kind: 'brush' }
  | { readonly kind: 'move-handle'; readonly drawingId: string; readonly handleIndex: number; readonly startAnchors: readonly DrawingAnchor[] }
  | { readonly kind: 'move-drawing'; readonly drawingId: string; readonly startX: number; readonly startY: number; readonly startAnchors: readonly DrawingAnchor[] };

interface DragPreview {
  readonly id: string;
  readonly anchors: readonly DrawingAnchor[];
}

let nextControllerId = 1;

/** Nominal bar interval used only to keep pre-history drag geometry finite. */
const NOMINAL_FALLBACK_BAR_MS = 60_000;

function clamp(value: number, low: number, high: number): number {
  return Math.max(low, Math.min(high, value));
}

function sameAnchors(a: readonly DrawingAnchor[], b: readonly DrawingAnchor[]): boolean {
  return a.length === b.length
    && a.every((anchor, index) => anchor.time === b[index]?.time && anchor.price === b[index]?.price);
}

/** Canvas2D implementation of the shared {@link ChartController} contract. */
export class ChartControllerImpl implements ChartController {
  readonly id = `chart-${nextControllerId++}`;

  /** Current effective price scale (including manual-zoom auto flag). */
  get priceScale(): PriceScale {
    return { ...this.viewport.priceScale };
  }
  private readonly viewport: ViewportState;
  private readonly drawingListeners = new Set<(drawings: readonly Drawing[]) => void>();
  private readonly selectionListeners = new Set<(id: string | null) => void>();
  private readonly toolCompleteListeners = new Set<() => void>();
  private readonly activeToolListeners = new Set<(tool: string | null) => void>();
  private readonly store: DrawingStore;
  private stayInDrawingMode = false;
  private plots: readonly Plot[] = [];
  private studyPanes: StudyPaneLayout | null = null;
  private activeTool: string | null = null;
  private magnet: MagnetMode = 'weak';
  private showGrid = DEFAULT_APPEARANCE_VARS.showGrid;
  private crosshairMode: 'normal' | 'magnet' = DEFAULT_APPEARANCE_VARS.crosshairMode;
  private displayTimezone = DEFAULT_APPEARANCE_VARS.displayTimezone;
  private syncCrosshairEnabled = DEFAULT_APPEARANCE_VARS.syncCrosshair;
  private magnetStrength: 'weak' | 'strong' = DEFAULT_APPEARANCE_VARS.magnetStrength;
  private appearanceOverrides: { -readonly [K in keyof ChartAppearanceVars]?: ChartAppearanceVars[K] } = {};
  private lastCssBarSpacing = DEFAULT_BAR_SPACING;
  private syncListener: ((time: number | null, price: number | null, sourceId: string) => void) | null = null;
  private localHoverListener: ((time: number | null, price: number | null, sourceId: string) => void) | null = null;
  private crosshair: CrosshairState | null = null;
  private syncedCrosshair: CrosshairState | null = null;
  private selectedDrawingId: string | null = null;
  private draftAnchors: DrawingAnchor[] = [];
  private draftTool: string | null = null;
  private drag: DragMode = { kind: 'none' };
  private dragPreview: DragPreview | null = null;
  private container: HTMLElement | null = null;
  private historyCanvas: HTMLCanvasElement | null = null;
  private overlayCanvas: HTMLCanvasElement | null = null;
  private renderer: ChartRenderer | null = null;
  private unsubscribeStore: Unsubscribe | null = null;

  constructor() {
    this.store = new DrawingStore();
    this.unsubscribeStore = this.store.onChange((drawings) => {
      for (const listener of this.drawingListeners) listener(drawings);
      if (this.selectedDrawingId !== null && !drawings.some((item) => item.id === this.selectedDrawingId)) {
        this.setSelectionInternal(null);
      }
      this.renderOverlay();
    });
    this.viewport = {
      bars: [],
      chartType: 'candles',
      volume: false,
      priceScale: { mode: 'regular', auto: true, invert: false },
      firstVisibleIndex: 0,
      barSpacing: 8,
      priceRange: { low: 0, high: 100, reference: 100 },
      autoPrice: true,
      barsVersion: 0,
      envelopeCache: new EnvelopeCache(),
      haBars: null,
      haBarsVersion: -1,
      width: 800,
      height: 600,
    };
  }

  attach(container: HTMLElement): void {
    if (this.container === container) return;
    this.detachDom();
    this.container = container;
    if (getComputedStyleSafe(container).position === 'static') container.style.position = 'relative';
    if (container.tabIndex < 0) container.tabIndex = 0;

    const history = document.createElement('canvas');
    const overlay = document.createElement('canvas');
    for (const [canvas, pointerEvents] of [[history, 'none'], [overlay, 'auto']] as const) {
      canvas.style.position = 'absolute';
      canvas.style.left = '0';
      canvas.style.top = '0';
      canvas.style.pointerEvents = pointerEvents;
      container.appendChild(canvas);
    }
    this.historyCanvas = history;
    this.overlayCanvas = overlay;
    this.renderer = new ChartRenderer(new DomRenderSurface(history), new DomRenderSurface(overlay));
    overlay.addEventListener('pointerdown', this.onPointerDown);
    overlay.addEventListener('pointermove', this.onPointerMove);
    overlay.addEventListener('pointerup', this.onPointerUp);
    overlay.addEventListener('pointercancel', this.onPointerCancel);
    overlay.addEventListener('pointerleave', this.onPointerLeave);
    overlay.addEventListener('dblclick', this.onDoubleClick);
    overlay.addEventListener('wheel', this.onWheel);
    container.addEventListener('keydown', this.onKeyDown);
    this.syncAppearance();
    this.resize(container.clientWidth || this.viewport.width, container.clientHeight || this.viewport.height);
  }

  setBars(bars: readonly Bar[]): void {
    const previousCount = this.viewport.bars.length;
    this.viewport.bars = [...bars];
    this.viewport.barsVersion++;
    this.viewport.envelopeCache?.clear();
    if (previousCount === 0 && bars.length > 0) {
      const plot = this.plotRect();
      this.viewport.firstVisibleIndex = Math.max(0, bars.length - Math.max(20, Math.floor(plot.width / this.viewport.barSpacing)));
    } else if (previousCount > 0) {
      this.viewport.firstVisibleIndex = Math.max(-20, this.viewport.firstVisibleIndex + (bars.length - previousCount));
    }
    this.renderer?.invalidateCache();
    refitPrice(this.viewport, this.plots);
    this.render();
  }

  /**
   * Incremental forming-bar commit. Mutates only the tail bar slot, refreshes affected
   * envelope/pyramid/Heikin Ashi cache entries and repaints only the dirty tail column
   * unless autoscale changed the price range (in which case a full repaint is required).
   * Full history loads still go through setBars.
   */
  updateFormingBar(bar: Bar): void {
    if (!isFiniteBar(bar)) return;
    if (this.viewport.bars.length === 0) {
      this.setBars([bar]);
      return;
    }
    const change = applyFormingBarToViewport(this.viewport, bar);
    if (change === 'ignored') return;
    const previous = this.viewport.priceRange;
    refitPrice(this.viewport, this.plots);
    if (previous.low !== this.viewport.priceRange.low ||
        previous.high !== this.viewport.priceRange.high ||
        previous.reference !== this.viewport.priceRange.reference) {
      this.render();
      return;
    }
    this.renderer?.renderFormingTail(this.renderState(), formingTailDirtyX(this.viewport));
  }

  setChartType(type: ExtendedChartType): void {
    this.viewport.chartType = type;
    this.renderer?.invalidateCache();
    refitPrice(this.viewport, this.plots);
    this.render();
  }

  setVolume(enabled: boolean): void {
    this.viewport.volume = enabled;
    refitPrice(this.viewport, this.plots);
    this.render();
  }

  setPriceScale(scale: PriceScale): void {
    this.syncAppearance();
    this.viewport.priceScale = { ...scale };
    this.viewport.autoPrice = scale.auto;
    refitPrice(this.viewport, this.plots);
    this.render();
  }

  /** Applies appearance properties directly (used when the shell does not set CSS vars). */
  setTheme(theme: ChartTheme): void {
    this.renderer?.setTheme(theme);
    this.render();
  }

  setAppearance(next: Partial<ChartAppearance>): void {
    if (next.showGrid !== undefined) this.appearanceOverrides.showGrid = next.showGrid;
    if (next.crosshairMode !== undefined) this.appearanceOverrides.crosshairMode = next.crosshairMode;
    if (next.syncCrosshair !== undefined) this.appearanceOverrides.syncCrosshair = next.syncCrosshair;
    if (next.displayTimezone !== undefined) this.appearanceOverrides.displayTimezone = isValidDisplayTimezone(next.displayTimezone) ? next.displayTimezone : 'UTC';
    if (next.barSpacing !== undefined && Number.isFinite(next.barSpacing) && next.barSpacing > 0) {
      this.appearanceOverrides.barSpacing = Math.max(0.002, Math.min(40, next.barSpacing));
      this.lastCssBarSpacing = readAppearanceVars(this.container).barSpacing;
    }
    if (next.magnetStrength !== undefined) this.appearanceOverrides.magnetStrength = next.magnetStrength;
    this.refreshAppearance();
  }

  setShowGrid(enabled: boolean): void {
    this.appearanceOverrides.showGrid = enabled;
    this.refreshAppearance();
  }

  setCrosshairMode(mode: 'normal' | 'magnet'): void {
    this.appearanceOverrides.crosshairMode = mode;
    this.refreshAppearance();
  }

  setSyncCrosshair(enabled: boolean): void {
    this.appearanceOverrides.syncCrosshair = enabled;
    this.refreshAppearance();
  }

  /** View-only display time zone; UTC bar timestamps are never modified. */
  setDisplayTimezone(zone: string): void {
    this.appearanceOverrides.displayTimezone = isValidDisplayTimezone(zone) ? zone : 'UTC';
    this.refreshAppearance();
  }

  setBarSpacing(spacing: number): void {
    if (!Number.isFinite(spacing) || spacing <= 0) return;
    const next = Math.max(0.002, Math.min(40, spacing));
    this.appearanceOverrides.barSpacing = next;
    this.lastCssBarSpacing = readAppearanceVars(this.container).barSpacing;
    setBarSpacing(this.viewport, next, undefined, this.plots);
    this.render();
  }

  getBarSpacing(): number {
    return this.viewport.barSpacing;
  }

  resetPriceScale(): void {
    this.clearCrosshair();
    resetPriceScale(this.viewport, this.plots);
    this.render();
  }

  resetTimeScale(): void {
    this.clearCrosshair();
    this.markManualBarSpacing();
    resetTimeScale(this.viewport, this.plots);
    this.render();
  }

  /** Drops the appearance bar-spacing override after a user-driven axis/wheel change. */
  private markManualBarSpacing(): void {
    delete this.appearanceOverrides.barSpacing;
    this.lastCssBarSpacing = readAppearanceVars(this.container).barSpacing;
  }

  private clearCrosshair(): void {
    this.crosshair = null;
    this.syncedCrosshair = null;
    this.localHoverListener?.(null, null, this.id);
    if (this.syncCrosshairEnabled) this.syncListener?.(null, null, this.id);
  }

  /** Reads appearance CSS vars from the container and syncs chart interaction state. */
  syncAppearance(): void {
    const vars: ChartAppearanceVars = { ...readAppearanceVars(this.container), ...this.appearanceOverrides };
    const previousSync = this.syncCrosshairEnabled;
    this.showGrid = vars.showGrid;
    this.crosshairMode = vars.crosshairMode;
    this.syncCrosshairEnabled = vars.syncCrosshair;
    if (previousSync && !this.syncCrosshairEnabled) this.syncListener?.(null, null, this.id);
    this.displayTimezone = vars.displayTimezone;
    this.magnetStrength = vars.magnetStrength;
    if (this.magnet !== 'off') this.magnet = vars.magnetStrength;
    if (vars.barSpacing !== this.lastCssBarSpacing || this.appearanceOverrides.barSpacing !== undefined) {
      this.lastCssBarSpacing = vars.barSpacing;
      setBarSpacing(this.viewport, vars.barSpacing, undefined, this.plots);
    }
  }

  refreshAppearance(): void {
    this.syncAppearance();
    this.render();
  }

  setDrawings(drawings: readonly Drawing[]): void {
    this.dragPreview = null;
    this.draftAnchors = [];
    this.draftTool = null;
    this.store.setAll(drawings);
    this.setSelectionInternal(null);
    this.render();
  }

  setPlots(plots: readonly Plot[]): void {
    this.plots = [...plots];
    refitPrice(this.viewport, this.plots);
    this.render();
  }

  /** Reserves scaled oscillator lanes beneath the price plot for `pane` studies. */
  setStudyPanes(layout: StudyPaneLayout | null): void {
    this.studyPanes = layout !== null && layout.panes.length > 0 ? layout : null;
    this.render();
  }

  /** Resets both price auto-scale and bar spacing to fit the loaded history. */
  resetScales(): void {
    this.resetPriceScale();
    this.resetTimeScale();
  }

  /** Effective price rect after subtracting stacked oscillator lanes. */
  private plotRect() {
    return priceAreaWithStudyPanes(this.viewport, this.studyPanes);
  }

  setActiveTool(tool: string | null): void {
    this.activeTool = tool && (DRAWING_TOOLS as readonly string[]).includes(tool) ? tool : null;
    this.draftAnchors = [];
    this.draftTool = null;
    this.drag = { kind: 'none' };
    this.dragPreview = null;
    this.render();
  }

  /** Enables stay-in-drawing mode; otherwise a drawing tool clears after one completed drawing. */
  setStayInDrawingMode(enabled: boolean): void {
    this.stayInDrawingMode = enabled;
  }

  /** Registers a listener invoked after a drawing gesture completes. */
  onToolComplete(listener: () => void): Unsubscribe {
    this.toolCompleteListeners.add(listener);
    return () => { this.toolCompleteListeners.delete(listener); };
  }

  /** Registers a listener invoked when the controller itself clears or changes the active tool. */
  onActiveToolChange(listener: (tool: string | null) => void): Unsubscribe {
    this.activeToolListeners.add(listener);
    return () => { this.activeToolListeners.delete(listener); };
  }

  /** Registers a listener invoked whenever the selected drawing id changes. */
  onSelectionChange(listener: (id: string | null) => void): Unsubscribe {
    this.selectionListeners.add(listener);
    return () => { this.selectionListeners.delete(listener); };
  }

  /** External selection sync from the shell/Object tree; shows handles without re-emitting loops. */
  setSelectedDrawing(id: string | null): void {
    this.setSelectionInternal(id);
    this.renderOverlay();
  }

  private setSelectionInternal(id: string | null): void {
    const next = id !== null && this.store.all.some((item) => item.id === id) ? id : null;
    if (next === this.selectedDrawingId) return;
    this.selectedDrawingId = next;
    for (const listener of this.selectionListeners) listener(next);
  }

  /**
   * Cancels an in-progress draft, drag preview or pan/axis drag. Returns true when something
   * was cancelled while keeping the active tool (so Esc cancels draft first, then exits tool).
   */
  cancelDraft(): boolean {
    if (this.draftTool !== null || this.draftAnchors.length > 0 || this.drag.kind === 'draw' || this.drag.kind === 'brush') {
      this.draftAnchors = [];
      this.draftTool = null;
      this.drag = { kind: 'none' };
      this.renderOverlay();
      return true;
    }
    if (this.dragPreview !== null || this.drag.kind === 'move-handle' || this.drag.kind === 'move-drawing') {
      this.dragPreview = null;
      this.drag = { kind: 'none' };
      this.renderOverlay();
      return true;
    }
    if (this.drag.kind === 'pan' || this.drag.kind === 'price-scale' || this.drag.kind === 'time-scale') {
      this.drag = { kind: 'none' };
      return true;
    }
    return false;
  }

  /** Sets magnet snapping strength for new drawing anchors (engine-local default: weak). */
  setMagnet(mode: MagnetMode): void {
    this.magnet = mode;
    if (mode !== 'off') this.appearanceOverrides.magnetStrength = mode;
  }

  setCrosshairSync(listener: (time: number | null, price: number | null, sourceId: string) => void): void {
    this.syncListener = listener;
  }

  /**
   * Local hover listener independent of cross-pane sync; drives status-bar OHLC readout
   * even when syncCrosshair is disabled.
   */
  setLocalHoverListener(listener: (time: number | null, price: number | null, sourceId: string) => void): void {
    this.localHoverListener = listener;
  }

  syncCrosshair(time: number | null, price: number | null): void {
    if (time === null || price === null) {
      this.syncedCrosshair = null;
    } else {
      const view = this.view();
      const barIndex = nearestBarIndex(this.viewport.bars, time);
      const x = barIndex >= 0 ? view.timeMapper.xOfIndex(barIndex) : view.timeMapper.xOfTime(time);
      this.syncedCrosshair = { x, y: view.priceMapper.map(price), barIndex, time, price };
    }
    this.renderOverlay();
  }

  onDrawingsChanged(listener: (drawings: readonly Drawing[]) => void): Unsubscribe {
    this.drawingListeners.add(listener);
    return () => { this.drawingListeners.delete(listener); };
  }

  getDrawings(): readonly Drawing[] {
    return this.store.all;
  }

  mutateDrawing(id: string, patch: DrawingPatch): boolean {
    return this.store.mutateDrawing(id, patch);
  }

  removeDrawing(id: string): boolean {
    return this.store.removeDrawing(id);
  }

  toggleDrawingLock(id: string): boolean {
    return this.store.toggleLock(id);
  }

  toggleDrawingHidden(id: string): boolean {
    return this.store.toggleHidden(id);
  }

  reorderDrawing(id: string, direction: ZOrderDirection): boolean {
    return this.store.reorder(id, direction);
  }

  cloneDrawing(id: string): Drawing | null {
    return this.store.cloneDrawing(id);
  }

  undo(): void {
    this.store.undo();
  }

  redo(): void {
    this.store.redo();
  }

  resize(width: number, height: number): void {
    this.viewport.width = Math.max(1, Math.floor(width));
    this.viewport.height = Math.max(1, Math.floor(height));
    const dpr = typeof window !== 'undefined' && Number.isFinite(window.devicePixelRatio) && window.devicePixelRatio > 0
      ? window.devicePixelRatio
      : 1;
    this.renderer?.invalidateCache();
    if (this.container && this.historyCanvas && this.overlayCanvas) {
      getSurface(this.historyCanvas).resize(this.viewport.width, this.viewport.height, dpr);
      getSurface(this.overlayCanvas).resize(this.viewport.width, this.viewport.height, dpr);
    }
    refitPrice(this.viewport, this.plots);
    this.render();
  }

  destroy(): void {
    this.detachDom();
    this.drawingListeners.clear();
    this.selectionListeners.clear();
    this.toolCompleteListeners.clear();
    this.activeToolListeners.clear();
    this.dragPreview = null;
    this.syncListener = null;
    this.localHoverListener = null;
    this.unsubscribeStore?.();
    this.unsubscribeStore = null;
  }

  private detachDom(): void {
    if (this.overlayCanvas) {
      this.overlayCanvas.removeEventListener('pointerdown', this.onPointerDown);
      this.overlayCanvas.removeEventListener('pointermove', this.onPointerMove);
      this.overlayCanvas.removeEventListener('pointerup', this.onPointerUp);
      this.overlayCanvas.removeEventListener('pointercancel', this.onPointerCancel);
      this.overlayCanvas.removeEventListener('pointerleave', this.onPointerLeave);
      this.overlayCanvas.removeEventListener('dblclick', this.onDoubleClick);
      this.overlayCanvas.removeEventListener('wheel', this.onWheel);
      this.overlayCanvas.remove();
    }
    this.historyCanvas?.remove();
    if (this.container) this.container.removeEventListener('keydown', this.onKeyDown);
    this.container = null;
    this.historyCanvas = null;
    this.overlayCanvas = null;
    this.renderer = null;
  }

  private view(): { readonly priceMapper: PriceMapper; readonly timeMapper: TimeMapper; readonly drawingView: DrawingView } {
    const rect = this.plotRect();
    const priceMapper = new PriceMapper(rect, this.viewport.priceRange, this.viewport.priceScale);
    const timeMapper = new TimeMapper(this.viewport.firstVisibleIndex, this.viewport.barSpacing, rect.left, this.viewport.bars);
    return {
      priceMapper,
      timeMapper,
      drawingView: { timeMapper, priceMapper, bounds: rect, bars: this.viewport.bars },
    };
  }

  private renderState(): RenderState {
    const preview = this.dragPreview;
    const drawings = preview === null
      ? this.store.all
      : this.store.all.map((drawing) => (drawing.id === preview.id ? { ...drawing, anchors: preview.anchors } : drawing));
    return {
      viewport: this.viewport,
      plots: this.plots,
      drawings,
      crosshair: this.crosshair,
      syncedCrosshair: this.syncedCrosshair,
      selectedDrawingId: this.selectedDrawingId,
      previewDrawing: this.draftTool !== null && this.draftAnchors.length > 0
        ? createDrawing(this.draftTool, this.draftAnchors)
        : null,
      showGrid: this.showGrid,
      displayTimezone: this.displayTimezone,
      studyPanes: this.studyPanes,
    };
  }

  private render(): void {
    this.renderer?.render(this.renderState());
  }

  private renderOverlay(): void {
    this.renderer?.renderOverlay(this.renderState());
  }

  private localPoint(event: PointerEvent | WheelEvent): { readonly x: number; readonly y: number } {
    const box = this.overlayCanvas?.getBoundingClientRect();
    return {
      x: event.clientX - (box?.left ?? 0),
      y: event.clientY - (box?.top ?? 0),
    };
  }

  /** Continuous UTC ms time at a pixel X (interpolated between bar open times). */
  private timeAtX(x: number, timeMapper: TimeMapper): number {
    const bars = this.viewport.bars;
    // Before history arrives, anchor against wall-clock time so drawings never get zero/
    // NaN anchors (they land near live bars once history loads). Horizontal position adds
    // a nominal 1-minute bar offset so a drag drawn before data loads keeps its shape.
    if (bars.length === 0) {
      const spacing = Math.max(0.002, this.viewport.barSpacing);
      return Date.now() + ((x - this.plotRect().left) / spacing) * NOMINAL_FALLBACK_BAR_MS;
    }
    const fractional = timeMapper.indexAtX(x);
    const i0 = clamp(Math.floor(fractional), 0, bars.length - 1);
    const i1 = clamp(i0 + 1, 0, bars.length - 1);
    const b0 = bars[i0];
    const b1 = bars[i1];
    if (!b0) return Date.now();
    if (!b1 || i0 === i1) return b0.time;
    const t = clamp(fractional - i0, 0, 1);
    return b0.time + (b1.time - b0.time) * t;
  }

  private anchorAt(
    x: number,
    y: number,
    shift = false,
    origin: DrawingAnchor | null = null,
    tool = this.draftTool ?? '',
    ctrlSnap = false,
  ): DrawingAnchor {
    const view = this.view();
    const anchor = constrainAnchor(
      { time: this.timeAtX(x, view.timeMapper), price: view.priceMapper.unmap(y) },
      origin,
      tool,
      shift,
      this.magnet,
      view.drawingView,
    );
    return ctrlSnap ? snapAnchorToBarOhlc(anchor, view.drawingView, x) : anchor;
  }

  private updateCrosshair(x: number, y: number, ctrlKey: boolean): void {
    const view = this.view();
    const rect = this.plotRect();
    const bar = view.timeMapper.barAtX(x);
    let price = view.priceMapper.unmap(y);
    if ((ctrlKey || this.crosshairMode === 'magnet') && bar.index >= 0) {
      const source = this.viewport.bars[bar.index];
      if (source) {
        const candidates = [source.open, source.high, source.low, source.close];
        let best = price;
        let bestDist = Infinity;
        for (const candidate of candidates) {
          const dist = Math.abs(view.priceMapper.map(candidate) - y);
          if (dist < bestDist) { bestDist = dist; best = candidate; }
        }
        price = best;
      }
    }
    const within = x >= rect.left && x <= rect.left + rect.width && y >= rect.top && y <= rect.bottom;
    this.crosshair = within
      ? { x: bar.x, y: view.priceMapper.map(price), barIndex: bar.index, time: bar.time, price }
      : null;
    this.localHoverListener?.(bar.time, within ? price : null, this.id);
    if (this.syncCrosshairEnabled) this.syncListener?.(bar.time, within ? price : null, this.id);
  }

  private hitDrawing(x: number, y: number): { readonly id: string; readonly handleIndex?: number } | null {
    const view = this.view().drawingView;
    const ordered = [...this.store.all].sort((a, b) => (b.zIndex ?? 0) - (a.zIndex ?? 0));
    for (const drawing of ordered) {
      const hit = hitTestDrawing(drawing, x, y, view);
      if (hit.hit) {
        return hit.handleIndex !== undefined
          ? { id: drawing.id, handleIndex: hit.handleIndex }
          : { id: drawing.id };
      }
    }
    return null;
  }

  /**
   * Hit-tests canvas-local coordinates for a right-click context menu.
   * Visible drawings take precedence in z-order (hidden are skipped, locked stay
   * selectable), then oscillator study panes by their rendered rect. Returns null
   * over axes, the volume lane and empty chart areas.
   */
  hitTestAt(x: number, y: number): CanvasHitTest | null {
    if (!Number.isFinite(x) || !Number.isFinite(y)) return null;
    const area = priceRect(this.viewport);
    if (x < area.left || x > area.right || y < area.top || y > area.bottom) return null;
    const hit = this.hitDrawing(x, y);
    if (hit) {
      const drawing = this.store.all.find((item) => item.id === hit.id);
      return {
        kind: 'drawing',
        id: hit.id,
        ...(drawing?.locked === true ? { locked: true } : {}),
      };
    }
    if (this.studyPanes !== null && this.studyPanes.panes.length > 0) {
      const { panes } = studyPaneRects(area, this.studyPanes);
      for (const { pane, rect } of panes) {
        if (x >= rect.left && x <= rect.left + rect.width && y >= rect.top && y <= rect.top + rect.height) {
          return { kind: 'study', id: pane.studyId };
        }
      }
    }
    return null;
  }

  private readonly onPointerDown = (event: PointerEvent): void => {
    if (event.button !== 0) return;
    const { x, y } = this.localPoint(event);
    this.overlayCanvas?.setPointerCapture?.(event.pointerId);
    const plot = this.plotRect();
    const axis = timeRect(this.viewport);
    // Axis drags take precedence over drawing tools so they never create a drawing.
    if (x >= plot.left + plot.width && y < axis.top) {
      this.clearCrosshair();
      this.drag = { kind: 'price-scale', startY: y };
      this.renderOverlay();
      return;
    }
    if (y >= axis.top) {
      this.clearCrosshair();
      this.drag = { kind: 'time-scale', startX: x };
      this.renderOverlay();
      return;
    }
    this.updateCrosshair(x, y, event.ctrlKey || event.metaKey);
    this.drag = { kind: 'none' };
    this.dragPreview = null;

    if (this.activeTool && (DRAWING_TOOLS as readonly string[]).includes(this.activeTool)) {
      const tool = this.activeTool;
      this.draftTool = tool;
      this.draftAnchors = [this.anchorAt(
        x, y, event.shiftKey, null, tool, event.ctrlKey || event.metaKey,
      )];
      this.drag = { kind: tool === 'brush' ? 'brush' : 'draw' };
      this.renderOverlay();
      return;
    }

    const hit = this.hitDrawing(x, y);
    if (hit) {
      this.setSelectionInternal(hit.id);
      const drawing = this.store.all.find((d) => d.id === hit.id);
      if (drawing && drawing.locked !== true) {
        const startAnchors = drawing.anchors.map((a) => ({ time: a.time, price: a.price }));
        if (hit.handleIndex !== undefined) {
          this.drag = { kind: 'move-handle', drawingId: hit.id, handleIndex: hit.handleIndex, startAnchors };
        } else {
          this.drag = { kind: 'move-drawing', drawingId: hit.id, startX: x, startY: y, startAnchors };
        }
      }
    } else {
      this.setSelectionInternal(null);
      this.drag = { kind: 'pan', startX: x };
    }
    this.renderOverlay();
  };

  private readonly onPointerMove = (event: PointerEvent): void => {
    const { x, y } = this.localPoint(event);
    const axisDrag = this.drag.kind === 'price-scale' || this.drag.kind === 'time-scale';
    if (!axisDrag) this.updateCrosshair(x, y, event.ctrlKey || event.metaKey);
    const view = this.view();
    if (this.drag.kind === 'price-scale') {
      const plot = this.plotRect();
      const delta = y - this.drag.startY;
      if (event.shiftKey) panPrice(this.viewport, delta, this.plots);
      else scalePrice(this.viewport, Math.exp(delta / 150), plot.top + plot.height / 2);
      this.drag = { kind: 'price-scale', startY: y };
      this.refreshCrosshairInPlot(x, y, event);
      this.render();
      return;
    }
    if (this.drag.kind === 'time-scale') {
      const plot = this.plotRect();
      const delta = x - this.drag.startX;
      this.markManualBarSpacing();
      if (event.shiftKey) {
        panHorizontal(this.viewport, delta);
        refitPrice(this.viewport, this.plots);
      } else {
        setBarSpacing(this.viewport, this.viewport.barSpacing * Math.exp(delta / 150), plot.left + plot.width, this.plots);
      }
      this.drag = { kind: 'time-scale', startX: x };
      this.refreshCrosshairInPlot(x, y, event);
      this.render();
      return;
    }
    if (this.drag.kind === 'pan') {
      panHorizontal(this.viewport, x - this.drag.startX);
      this.drag = { kind: 'pan', startX: x };
      refitPrice(this.viewport, this.plots);
      this.render();
      return;
    }
    const ctrlSnap = event.ctrlKey || event.metaKey;
    if (this.drag.kind === 'draw') {
      const origin = this.draftAnchors[0] ?? null;
      const tool = this.draftTool ?? '';
      const constrained = this.anchorAt(x, y, event.shiftKey, origin, tool, ctrlSnap);
      this.draftAnchors = requiredAnchors(tool) === 1 || origin === null
        ? [constrained]
        : [origin, constrained];
      this.renderOverlay();
      return;
    }
    if (this.drag.kind === 'brush') {
      const last = this.draftAnchors[this.draftAnchors.length - 1];
      const px = last ? view.timeMapper.xOfTime(last.time) : -Infinity;
      const py = last ? view.priceMapper.map(last.price) : -Infinity;
      if (Math.hypot(x - px, y - py) >= 3) {
        this.draftAnchors.push(this.anchorAt(x, y, event.shiftKey, null, 'brush', ctrlSnap));
      }
      this.renderOverlay();
      return;
    }
    if (this.drag.kind === 'move-handle') {
      const drag = this.drag;
      const drawing = this.store.all.find((d) => d.id === drag.drawingId);
      if (!drawing) return;
      const base = drag.startAnchors;
      const anchor = this.anchorAt(
        x, y, event.shiftKey, drag.startAnchors[0] ?? null, drawing.tool, ctrlSnap,
      );
      const anchors = base.map((a, i) => (i === drag.handleIndex ? anchor : { time: a.time, price: a.price }));
      this.dragPreview = { id: drag.drawingId, anchors };
      this.renderOverlay();
      return;
    }
    if (this.drag.kind === 'move-drawing') {
      const { startAnchors, startX, startY, drawingId } = this.drag;
      const drawing = this.store.all.find((d) => d.id === drawingId);
      // Convert pixel delta through TimeMapper bar-time interpolation instead of a global average step.
      const dt = this.timeAtX(x, view.timeMapper) - this.timeAtX(startX, view.timeMapper);
      const dyPrice = view.priceMapper.unmap(y) - view.priceMapper.unmap(startY);
      const shifted = startAnchors.map((a) => ({ time: a.time + dt, price: a.price + dyPrice }));
      let anchors: readonly DrawingAnchor[] = shifted;
      if (ctrlSnap) {
        anchors = shifted.map((a) => snapAnchorToBarOhlc(a, view.drawingView));
      } else if (this.magnet !== 'off' || event.shiftKey) {
        const first = shifted[0];
        if (first) {
          const origin = startAnchors[0] ?? null;
          const magnetized = this.magnet === 'off' ? first : snapAnchor(first, view.drawingView, this.magnet);
          const constrainedFirst = event.shiftKey && origin !== null
            ? applyShiftConstraint(magnetized, origin, drawing?.tool ?? '', view.drawingView)
            : magnetized;
          const deltaTime = constrainedFirst.time - first.time;
          const deltaPrice = constrainedFirst.price - first.price;
          anchors = shifted.map((a) => ({ time: a.time + deltaTime, price: a.price + deltaPrice }));
        }
      }
      if (!anchors.every((a) => Number.isFinite(a.time) && Number.isFinite(a.price))) return;
      this.dragPreview = { id: drawingId, anchors };
      this.renderOverlay();
      return;
    }
    this.renderOverlay();
  };

  private readonly onPointerUp = (event: PointerEvent): void => {
    if (this.overlayCanvas?.hasPointerCapture?.(event.pointerId)) {
      this.overlayCanvas.releasePointerCapture?.(event.pointerId);
    }
    const ctrlSnap = event.ctrlKey || event.metaKey;
    if ((this.drag.kind === 'draw' || this.drag.kind === 'brush') && this.draftTool) {
      const { x, y } = this.localPoint(event);
      const tool = this.draftTool;
      const required = requiredAnchors(tool);
      if (this.drag.kind === 'draw') {
        if (required === 1) {
          if (this.draftAnchors.length === 0) {
            this.draftAnchors = [this.anchorAt(x, y, event.shiftKey, null, tool, ctrlSnap)];
          }
          this.draftAnchors = this.draftAnchors.slice(0, 1);
        } else if (this.draftAnchors.length < 2) {
          this.draftAnchors.push(this.anchorAt(
            x, y, event.shiftKey, this.draftAnchors[0] ?? null, tool, ctrlSnap,
          ));
        }
      }
      const needed = this.drag.kind === 'brush' ? 2 : required;
      const anchors = this.drag.kind === 'brush' ? this.draftAnchors : this.draftAnchors.slice(0, needed);
      if (anchors.length >= needed && anchors.every((a) => Number.isFinite(a.time) && Number.isFinite(a.price))) {
        const drawing = createDrawing(tool, anchors, { style: defaultStyleFor(tool) });
        this.store.add(drawing);
        this.setSelectionInternal(drawing.id);
        this.dragPreview = null;
        this.draftAnchors = [];
        this.draftTool = null;
        if (!this.stayInDrawingMode) {
          this.activeTool = null;
          for (const listener of this.activeToolListeners) listener(null);
        }
        for (const listener of this.toolCompleteListeners) listener();
      } else {
        this.draftAnchors = [];
        this.draftTool = null;
      }
    } else if ((this.drag.kind === 'move-handle' || this.drag.kind === 'move-drawing') && this.dragPreview !== null) {
      const preview = this.dragPreview;
      const drag = this.drag;
      this.dragPreview = null;
      const drawing = this.store.all.find((d) => d.id === drag.drawingId);
      if (drawing && !sameAnchors(drawing.anchors, preview.anchors)) {
        this.store.update(drag.drawingId, { anchors: preview.anchors });
      }
    } else {
      this.dragPreview = null;
    }
    this.drag = { kind: 'none' };
    this.render();
  };

  /** A cancelled pointer (touch/pen/OS interrupt) aborts the draft/preview instead of committing it. */
  private readonly onPointerCancel = (event: PointerEvent): void => {
    if (this.overlayCanvas?.hasPointerCapture?.(event.pointerId)) {
      this.overlayCanvas.releasePointerCapture?.(event.pointerId);
    }
    this.cancelDraft();
    this.draftAnchors = [];
    this.draftTool = null;
    this.dragPreview = null;
    this.drag = { kind: 'none' };
    this.render();
  };

  private readonly onPointerLeave = (): void => {
    this.clearCrosshair();
    this.renderOverlay();
  };

  /** Re-evaluates the crosshair only while the pointer is over the price plot. */
  private refreshCrosshairInPlot(x: number, y: number, event: PointerEvent): void {
    const plot = this.plotRect();
    if (x >= plot.left && x <= plot.left + plot.width && y >= plot.top && y <= plot.bottom) {
      this.updateCrosshair(x, y, event.ctrlKey || event.metaKey);
    } else {
      this.crosshair = null;
    }
  }

  /** Double-click a price axis to restore auto-scale, or a time axis to reset bar spacing. */
  private readonly onDoubleClick = (event: MouseEvent): void => {
    event.preventDefault?.();
    const box = this.overlayCanvas?.getBoundingClientRect();
    const x = event.clientX - (box?.left ?? 0);
    const y = event.clientY - (box?.top ?? 0);
    const plot = this.plotRect();
    const axis = timeRect(this.viewport);
    if (y >= axis.top && x <= plot.left + plot.width) this.resetTimeScale();
    else this.resetPriceScale();
  };

  private setAutoPrice(enabled: boolean): void {
    setAutoPriceScale(this.viewport, enabled);
  }

  private readonly onWheel = (event: WheelEvent): void => {
    event.preventDefault?.();
    const { x, y } = this.localPoint(event);
    const view = this.view();
    const plot = this.plotRect();
    const axis = timeRect(this.viewport);
    const factor = event.deltaY < 0 ? 1.15 : 1 / 1.15;
    if (x >= plot.left + plot.width && y < axis.top) {
      this.clearCrosshair();
      this.setAutoPrice(false);
      this.viewport.priceRange = view.priceMapper.zoom(event.deltaY < 0 ? 0.9 : 1.1, y);
      this.render();
      return;
    }
    if (y >= axis.top) {
      this.clearCrosshair();
      this.markManualBarSpacing();
      zoomHorizontal(this.viewport, factor, x);
      refitPrice(this.viewport, this.plots);
      this.render();
      return;
    }
    if (event.ctrlKey || event.metaKey) {
      this.setAutoPrice(false);
      this.viewport.priceRange = view.priceMapper.zoom(event.deltaY < 0 ? 0.9 : 1.1, y);
    } else if (event.shiftKey) {
      panHorizontal(this.viewport, event.deltaY);
      refitPrice(this.viewport, this.plots);
    } else {
      this.markManualBarSpacing();
      zoomHorizontal(this.viewport, factor, x);
      refitPrice(this.viewport, this.plots);
    }
    this.render();
  };

  private readonly onKeyDown = (event: KeyboardEvent): void => {
    const view = this.view();
    const rect = this.plotRect();
    const ctrl = event.ctrlKey || event.metaKey;
    // Undo/redo is owned by the shell's document listener; handling it here too double-fires.
    if (event.key === 'Escape') {
      // Esc cancels an in-progress draft/preview first without losing the active tool.
      if (this.cancelDraft()) {
        event.preventDefault?.();
        event.stopPropagation?.();
        return;
      }
      const hadTool = this.activeTool !== null;
      const hadSelection = this.selectedDrawingId !== null;
      if (hadTool || hadSelection) {
        this.activeTool = null;
        this.draftAnchors = [];
        this.draftTool = null;
        this.dragPreview = null;
        this.drag = { kind: 'none' };
        this.setSelectionInternal(null);
        this.render();
        if (hadTool) for (const listener of this.activeToolListeners) listener(null);
        event.preventDefault?.();
        event.stopPropagation?.();
      }
      return;
    }
    if (event.key === 'ArrowLeft') {
      if (ctrl) {
        this.markManualBarSpacing();
        zoomHorizontal(this.viewport, 1 / 1.15, rect.left + rect.width / 2);
      }
      else panHorizontal(this.viewport, event.shiftKey ? 10 : 40);
      refitPrice(this.viewport, this.plots);
      this.render();
      event.preventDefault?.();
    } else if (event.key === 'ArrowRight') {
      if (ctrl) {
        this.markManualBarSpacing();
        zoomHorizontal(this.viewport, 1.15, rect.left + rect.width / 2);
      }
      else panHorizontal(this.viewport, event.shiftKey ? -10 : -40);
      refitPrice(this.viewport, this.plots);
      this.render();
      event.preventDefault?.();
    } else if (event.key === 'ArrowUp') {
      this.setAutoPrice(false);
      this.viewport.priceRange = ctrl
        ? view.priceMapper.zoom(0.85, rect.top + rect.height / 2)
        : view.priceMapper.pan(30);
      this.render();
      event.preventDefault?.();
    } else if (event.key === 'ArrowDown') {
      this.setAutoPrice(false);
      this.viewport.priceRange = ctrl
        ? view.priceMapper.zoom(1.18, rect.top + rect.height / 2)
        : view.priceMapper.pan(-30);
      this.render();
      event.preventDefault?.();
    }
  };

}

function isFiniteBar(bar: Bar): boolean {
  return Number.isFinite(bar.time) && Number.isFinite(bar.open) &&
    Number.isFinite(bar.high) && Number.isFinite(bar.low) &&
    Number.isFinite(bar.close) && Number.isFinite(bar.volume);
}

function getComputedStyleSafe(element: HTMLElement): { readonly position: string } {
  return typeof getComputedStyle === 'function' ? getComputedStyle(element) : { position: 'static' };
}

function getSurface(canvas: HTMLCanvasElement): { resize(width: number, height: number, dpr: number): void } {
  if (!cachedSurfaces.has(canvas)) cachedSurfaces.set(canvas, new DomRenderSurface(canvas));
  return cachedSurfaces.get(canvas)!;
}

const cachedSurfaces = new WeakMap<HTMLCanvasElement, DomRenderSurface>();