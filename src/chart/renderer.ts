import type { Bar, Drawing, Plot } from '../shared/types.js';
import type { DrawContext, RenderSurface } from './canvas.js';
import { EnvelopeCache, virtualColumnAt, type VirtualEnvelope } from './envelope.js';
import { makeRect, PriceMapper, type Rect } from './scales.js';
import { DEFAULT_CHART_THEME, type ChartTheme } from './theme.js';
import {
  displayBars, priceRect, timeRect, TimeMapper, visibleBarRange, volumeRect, VOLUME_LANE_RATIO,
  type ViewportState,
} from './viewport.js';
import { renderDrawings, type DrawingView } from './drawings.js';
import { studyPaneRects, type StudyPaneLayout } from '../indicators/panes.js';

export interface CrosshairState {
  readonly x: number | null;
  readonly y: number | null;
  readonly barIndex: number | null;
  readonly time: number | null;
  readonly price: number | null;
}

export interface RenderState {
  readonly viewport: ViewportState;
  readonly plots: readonly Plot[];
  readonly drawings: readonly Drawing[];
  readonly crosshair: CrosshairState | null;
  readonly syncedCrosshair: CrosshairState | null;
  readonly selectedDrawingId: string | null;
  readonly previewDrawing: Drawing | null;
  /** False hides horizontal and vertical grid lines (from --grid-visible). */
  readonly showGrid?: boolean;
  /** View-only IANA zone used for time axis and crosshair labels. */
  readonly displayTimezone?: string;
  /** Optional separate scaled oscillator lanes for `pane` indicator studies. */
  readonly studyPanes?: StudyPaneLayout | null;
}

function formatPaneValue(value: number): string {
  return Math.abs(value) >= 100 ? value.toFixed(1) : Math.abs(value) >= 1 ? value.toFixed(2) : value.toFixed(4);
}

/** Price plot rect after reserving stacked oscillator lanes (matches ChartControllerImpl.plotRect). */
export function priceAreaWithStudyPanes(viewport: ViewportState, layout?: StudyPaneLayout | null): Rect {
  const full = priceRect(viewport);
  if (!layout || layout.panes.length === 0) return full;
  const reserved = Math.min(0.8, layout.reservedFraction) * full.height;
  return { ...full, height: Math.max(1, full.height - reserved) };
}

/** Own Canvas2D renderer: static history layer + interactive overlay layer. */
export class ChartRenderer {
  private readonly history: RenderSurface;
  private readonly overlay: RenderSurface;
  private readonly localEnvelopes = new EnvelopeCache();
  private theme: ChartTheme = DEFAULT_CHART_THEME;

  constructor(history: RenderSurface, overlay: RenderSurface) {
    this.history = history;
    this.overlay = overlay;
  }

  invalidateCache(): void {
    this.localEnvelopes.clear();
  }

  /** Applies the shared appearance palette to all Canvas2D drawing and invalidates cached layers. */
  setTheme(theme: ChartTheme): void {
    this.theme = theme;
    this.invalidateCache();
  }

  render(state: RenderState): void {
    this.renderStatic(state);
    this.renderOverlay(state);
  }

  /** Repaints only the dirty tail band on the static canvas, then refreshes the overlay. */
  renderFormingTail(state: RenderState, dirtyFromX: number): void {
    const { viewport } = state;
    const left = Math.max(0, Math.min(viewport.width, Math.floor(dirtyFromX)));
    const ctx = this.history.context;
    ctx.save();
    ctx.beginPath();
    ctx.rect(left, 0, viewport.width - left, viewport.height);
    ctx.clip();
    this.renderStatic(state, left);
    ctx.restore();
    this.renderOverlay(state);
  }

  /** Draws background, axes, grid, price series, volume lane and indicator plots. */
  renderStatic(state: RenderState, clipLeft = 0): void {
    const ctx = this.history.context;
    const { viewport } = state;
    const hasStudyPanes = state.studyPanes !== undefined && state.studyPanes !== null && state.studyPanes.panes.length > 0;
    const areas = hasStudyPanes && state.studyPanes
      ? studyPaneRects(priceRect(viewport), state.studyPanes)
      : null;
    const full = priceRect(viewport);
    const rect = areas ? makeRect(areas.price.left, areas.price.top, areas.price.width, areas.price.height) : full;
    const volumeHeight = viewport.volume ? Math.max(36, Math.floor(rect.height * VOLUME_LANE_RATIO)) : 0;
    const vol = hasStudyPanes
      ? makeRect(rect.left, rect.bottom - volumeHeight, rect.width, volumeHeight)
      : volumeRect(viewport);
    const time = timeRect(viewport);
    const mapper = new PriceMapper(rect, viewport.priceRange, viewport.priceScale);
    const bars = displayBars(viewport);
    const timeMapper = new TimeMapper(viewport.firstVisibleIndex, viewport.barSpacing, rect.left, bars);
    const range = visibleBarRange(viewport);
    const aggregated = viewport.barSpacing < 1 && bars.length > 0;

    ctx.save();
    ctx.globalAlpha = 1;
    ctx.fillStyle = this.theme.background;
    ctx.fillRect(0, 0, viewport.width, viewport.height);
    ctx.fillStyle = this.theme.panel;
    ctx.fillRect(rect.left + rect.width, 0, viewport.width - rect.left - rect.width, viewport.height - time.height);
    ctx.fillRect(0, time.top, viewport.width, time.height);
    if (viewport.volume) {
      ctx.fillStyle = this.theme.grid;
      ctx.fillRect(vol.left, vol.top, vol.width, 1);
    }

    if (state.showGrid !== false) this.drawGrid(ctx, rect, mapper, time, timeMapper, bars, viewport, clipLeft);

    ctx.beginPath();
    ctx.rect(rect.left, rect.top, rect.width, rect.height);
    ctx.clip();
    if (aggregated) {
      this.drawAggregatedSeries(ctx, rect, mapper, viewport, clipLeft);
    } else {
      this.drawSeries(ctx, rect, mapper, bars, viewport, timeMapper, range, clipLeft);
    }
    this.drawPlots(ctx, rect, mapper, timeMapper, state.plots, range, viewport.barSpacing, clipLeft);
    ctx.restore();

    if (viewport.volume) {
      ctx.save();
      ctx.beginPath();
      ctx.rect(vol.left, vol.top, vol.width, vol.height);
      ctx.clip();
      if (aggregated) this.drawAggregatedVolume(ctx, vol, viewport, clipLeft);
      else this.drawVolume(ctx, vol, bars, viewport, timeMapper, range, clipLeft);
      ctx.restore();
    }

    this.drawAxes(ctx, rect, time, mapper, timeMapper, bars, viewport, clipLeft, state.displayTimezone);
    if (areas) {
      this.drawStudyPanes(
        ctx,
        areas.panes.map((entry) => ({
          pane: entry.pane,
          rect: makeRect(entry.rect.left, entry.rect.top, entry.rect.width, entry.rect.height),
        })),
        viewport, timeMapper, range, clipLeft, state.showGrid !== false,
      );
    }
  }

  /** Draws stacked oscillator lanes with independent normalized scaling and labels. */
  private drawStudyPanes(
    ctx: DrawContext,
    panes: readonly { readonly pane: StudyPaneLayout['panes'][number]; readonly rect: Rect }[],
    viewport: ViewportState,
    timeMapper: TimeMapper,
    range: { readonly start: number; readonly end: number },
    clipLeft: number,
    showGrid: boolean,
  ): void {
    const first = panes[0];
    const axisLeft = first ? first.rect.left + first.rect.width : 0;
    const axisWidth = Math.max(0, viewport.width - axisLeft);
    for (const { pane, rect } of panes) {
      ctx.save();
      ctx.globalAlpha = 1;
      ctx.strokeStyle = this.theme.border;
      ctx.lineWidth = 1;
      ctx.setLineDash([]);
      ctx.beginPath();
      ctx.moveTo(Math.max(rect.left, clipLeft), Math.round(rect.top) + 0.5);
      ctx.lineTo(rect.left + rect.width, Math.round(rect.top) + 0.5);
      ctx.stroke();
      if (showGrid) {
        ctx.strokeStyle = this.theme.grid;
        const mid = Math.round(rect.top + rect.height / 2) + 0.5;
        ctx.beginPath();
        ctx.moveTo(Math.max(rect.left, clipLeft), mid);
        ctx.lineTo(rect.left + rect.width, mid);
        ctx.stroke();
      }
      const mapper = new PriceMapper(
        rect, { low: 0, high: 1, reference: 0 }, { mode: 'regular', auto: false, invert: false },
      );
      ctx.beginPath();
      ctx.rect(rect.left, rect.top, rect.width, rect.height);
      ctx.clip();
      const plots: Plot[] = pane.plots.map((item) => ({
        id: item.plot.id,
        name: item.plot.name,
        kind: item.plot.kind,
        color: item.plot.color,
        ...(item.plot.lineWidth === undefined ? {} : { lineWidth: item.plot.lineWidth }),
        values: item.normalizedValues,
        ...(item.normalizedValues2 === undefined ? {} : { values2: item.normalizedValues2 }),
      }));
      this.drawPlots(ctx, rect, mapper, timeMapper, plots, range, viewport.barSpacing, clipLeft);
      ctx.restore();
      if (axisWidth > 0) {
        ctx.save();
        ctx.globalAlpha = 1;
        ctx.fillStyle = this.theme.muted;
        ctx.font = this.theme.font;
        ctx.textAlign = 'left';
        ctx.textBaseline = 'top';
        ctx.fillText(pane.name.slice(0, 16), axisLeft + 4, rect.top + 3);
        ctx.textBaseline = 'bottom';
        ctx.fillText(formatPaneValue(pane.high), axisLeft + 4, rect.top + rect.height - 2);
        ctx.textBaseline = 'top';
        ctx.fillText(formatPaneValue(pane.low), axisLeft + 4, rect.top + 14);
        ctx.restore();
      }
    }
  }

  /** Draws crosshairs, synced crosshair and all drawing objects. */
  renderOverlay(state: RenderState): void {
    const ctx = this.overlay.context;
    const { viewport } = state;
    const rect = priceRect(viewport);
    const time = timeRect(viewport);
    const mapper = new PriceMapper(rect, viewport.priceRange, viewport.priceScale);
    const bars = displayBars(viewport);
    const timeMapper = new TimeMapper(viewport.firstVisibleIndex, viewport.barSpacing, rect.left, bars);

    ctx.clearRect(0, 0, viewport.width, viewport.height);
    if (state.syncedCrosshair) {
      this.drawCrosshair(ctx, state.syncedCrosshair, rect, time, mapper, this.theme.crosshairSync, true, state.displayTimezone);
    }
    if (state.crosshair) {
      this.drawCrosshair(ctx, state.crosshair, rect, time, mapper, this.theme.crosshair, false, state.displayTimezone);
    }
    const view: DrawingView = { timeMapper, priceMapper: mapper, bounds: rect, bars };
    renderDrawings(ctx, state.drawings, view, {
      selectedId: state.selectedDrawingId,
      preview: state.previewDrawing,
    });
  }

  private drawGrid(
    ctx: DrawContext,
    rect: Rect,
    mapper: PriceMapper,
    time: Rect,
    timeMapper: TimeMapper,
    bars: readonly Bar[],
    viewport: ViewportState,
    clipLeft: number,
  ): void {
    ctx.strokeStyle = this.theme.grid;
    ctx.lineWidth = 1;
    ctx.setLineDash([]);
    ctx.globalAlpha = 1;
    const ticks = 5;
    const lineLeft = Math.max(rect.left, clipLeft);
    for (let i = 0; i <= ticks; i++) {
      const y = Math.round(rect.top + (i / ticks) * rect.height) + 0.5;
      ctx.beginPath();
      ctx.moveTo(lineLeft, y);
      ctx.lineTo(rect.left + rect.width, y);
      ctx.stroke();
    }
    const step = Math.max(1, timeMapper.labelStep());
    const first = Math.max(0, Math.floor(viewport.firstVisibleIndex / step) * step);
    for (let i = first; i < bars.length && timeMapper.xOfIndex(i) < rect.left + rect.width; i += step) {
      const x = Math.round(timeMapper.xOfIndex(i)) + 0.5;
      if (x < lineLeft) continue;
      ctx.beginPath();
      ctx.moveTo(x, rect.top);
      ctx.lineTo(x, time.top);
      ctx.stroke();
    }
    void mapper;
  }

  private drawAxes(
    ctx: DrawContext,
    rect: Rect,
    time: Rect,
    mapper: PriceMapper,
    timeMapper: TimeMapper,
    bars: readonly Bar[],
    viewport: ViewportState,
    clipLeft: number,
    displayTimezone?: string,
  ): void {
    ctx.globalAlpha = 1;
    ctx.fillStyle = this.theme.muted;
    ctx.strokeStyle = this.theme.border;
    ctx.setLineDash([]);
    ctx.lineWidth = 1;
    ctx.font = this.theme.font;
    ctx.textAlign = 'left';
    ctx.textBaseline = 'middle';
    ctx.beginPath();
    ctx.moveTo(rect.left + rect.width + 0.5, 0);
    ctx.lineTo(rect.left + rect.width + 0.5, time.top);
    ctx.moveTo(0, time.top + 0.5);
    ctx.lineTo(viewport.width, time.top + 0.5);
    ctx.stroke();

    for (let i = 0; i <= 5; i++) {
      const value = mapper.high - (i / 5) * (mapper.high - mapper.low);
      const x = rect.left + rect.width + 6;
      if (i === 0) {
        // Anchor the top/bottom labels inside the plot so the glyphs are never half-clipped.
        ctx.textBaseline = 'top';
        ctx.fillText(mapper.formatTick(value), x, rect.top + 2);
      } else if (i === 5) {
        ctx.textBaseline = 'bottom';
        ctx.fillText(mapper.formatTick(value), x, rect.bottom - 2);
      } else {
        ctx.textBaseline = 'middle';
        ctx.fillText(mapper.formatTick(value), x, Math.round(rect.top + (i / 5) * rect.height));
      }
    }
    const step = Math.max(1, timeMapper.labelStep());
    const first = Math.max(0, Math.floor(viewport.firstVisibleIndex / step) * step);
    const showDate = viewport.barSpacing >= 4 || step > 1;
    ctx.textAlign = 'center';
    ctx.textBaseline = 'middle';
    for (let i = first; i < bars.length && timeMapper.xOfIndex(i) < rect.left + rect.width; i += step) {
      const x = timeMapper.xOfIndex(i);
      if (x < Math.max(rect.left + 28, clipLeft - 28) || x > rect.left + rect.width - 28) continue;
      const bar = bars[i];
      if (bar) ctx.fillText(TimeMapper.formatInZone(bar.time, showDate, displayTimezone), x, time.top + time.height / 2);
    }
  }

  private drawSeries(
    ctx: DrawContext,
    rect: Rect,
    mapper: PriceMapper,
    bars: readonly Bar[],
    viewport: ViewportState,
    timeMapper: TimeMapper,
    range: { readonly start: number; readonly end: number },
    clipLeft: number,
  ): void {
    const bodyWidth = Math.max(1, Math.min(20, viewport.barSpacing * 0.7));
    const type = viewport.chartType;
    const start = clippedBarStart(range, viewport.firstVisibleIndex, viewport.barSpacing, rect.left, clipLeft);
    if (type === 'line' || type === 'area') {
      if (type === 'area') {
        ctx.beginPath();
        let started = false;
        for (let i = start; i <= range.end; i++) {
          const bar = bars[i];
          if (!bar) continue;
          const x = timeMapper.xOfIndex(i);
          const y = mapper.map(bar.close);
          if (!started) { ctx.moveTo(x, rect.bottom); ctx.lineTo(x, y); started = true; }
          else ctx.lineTo(x, y);
        }
        if (started) {
          ctx.lineTo(timeMapper.xOfIndex(range.end), rect.bottom);
          ctx.lineTo(timeMapper.xOfIndex(start), rect.bottom);
          ctx.closePath();
          ctx.fillStyle = 'rgba(41, 98, 255, 0.18)';
          ctx.globalAlpha = 1;
          ctx.fill();
        }
      }
      ctx.beginPath();
      let started = false;
      ctx.strokeStyle = this.theme.up;
      ctx.lineWidth = Math.max(1, Math.min(2, viewport.barSpacing * 0.4));
      ctx.setLineDash([]);
      ctx.globalAlpha = 1;
      for (let i = start; i <= range.end; i++) {
        const bar = bars[i];
        if (!bar) continue;
        const x = timeMapper.xOfIndex(i);
        const y = mapper.map(bar.close);
        if (!started) { ctx.moveTo(x, y); started = true; }
        else ctx.lineTo(x, y);
      }
      ctx.stroke();
      return;
    }

    ctx.setLineDash([]);
    ctx.globalAlpha = 1;
    ctx.lineWidth = 1;
    for (let i = start; i <= range.end; i++) {
      const bar = bars[i];
      if (!bar) continue;
      const x = Math.round(timeMapper.xOfIndex(i)) + 0.5;
      const up = bar.close >= bar.open;
      const color = up ? this.theme.up : this.theme.down;
      const yHigh = mapper.map(bar.high);
      const yLow = mapper.map(bar.low);
      const yOpen = mapper.map(bar.open);
      const yClose = mapper.map(bar.close);
      ctx.strokeStyle = color;
      ctx.fillStyle = color;
      if (type === 'bars') {
        ctx.beginPath();
        ctx.moveTo(x, yHigh);
        ctx.lineTo(x, yLow);
        ctx.moveTo(x - bodyWidth / 2, yOpen);
        ctx.lineTo(x, yOpen);
        ctx.moveTo(x, yClose);
        ctx.lineTo(x + bodyWidth / 2, yClose);
        ctx.stroke();
      } else {
        ctx.beginPath();
        ctx.moveTo(x, yHigh);
        ctx.lineTo(x, yLow);
        ctx.stroke();
        const top = Math.min(yOpen, yClose);
        const height = Math.max(1, Math.abs(yClose - yOpen));
        if (type === 'hollow-candles' && up) {
          ctx.strokeRect(x - bodyWidth / 2, top, bodyWidth, height);
        } else {
          ctx.fillRect(x - bodyWidth / 2, top, bodyWidth, height);
        }
      }
    }
  }

  /** Envelope-based drawing when there is more than one bar per screen pixel. */
  private drawAggregatedSeries(
    ctx: DrawContext,
    rect: Rect,
    mapper: PriceMapper,
    viewport: ViewportState,
    clipLeft: number,
  ): void {
    const env = this.virtualEnvelope(viewport);
    const colStart = clippedColumnStart(rect.left, clipLeft);
    ctx.setLineDash([]);
    ctx.globalAlpha = 1;
    ctx.lineWidth = 1;
    const isLineOrArea = viewport.chartType === 'line' || viewport.chartType === 'area';
    if (isLineOrArea) {
      ctx.fillStyle = 'rgba(41, 98, 255, 0.18)';
      ctx.strokeStyle = this.theme.up;
      ctx.lineWidth = 1;
      ctx.beginPath();
      let started = false;
      for (let col = colStart; col < rect.width; col++) {
        const v = virtualColumnAt(env, col, viewport.firstVisibleIndex);
        if (v < 0) continue;
        const x = rect.left + col + 0.5;
        const y = mapper.map(env.high[v] ?? 0);
        if (!started) { ctx.moveTo(x, y); started = true; }
        else ctx.lineTo(x, y);
      }
      if (started) {
        for (let col = rect.width - 1; col >= colStart; col--) {
          const v = virtualColumnAt(env, col, viewport.firstVisibleIndex);
          if (v < 0) continue;
          ctx.lineTo(rect.left + col + 0.5, mapper.map(env.low[v] ?? 0));
        }
        ctx.closePath();
        ctx.fill();
      }
      ctx.beginPath();
      started = false;
      for (let col = colStart; col < rect.width; col++) {
        const v = virtualColumnAt(env, col, viewport.firstVisibleIndex);
        if (v < 0) continue;
        const x = rect.left + col + 0.5;
        const y = mapper.map(env.close[v] ?? 0);
        if (!started) { ctx.moveTo(x, y); started = true; }
        else ctx.lineTo(x, y);
      }
      ctx.stroke();
      return;
    }
    for (let col = colStart; col < rect.width; col++) {
      const v = virtualColumnAt(env, col, viewport.firstVisibleIndex);
      if (v < 0) continue;
      const x = rect.left + col + 0.5;
      const up = (env.close[v] ?? 0) >= (env.open[v] ?? 0);
      ctx.strokeStyle = up ? this.theme.up : this.theme.down;
      ctx.fillStyle = up ? this.theme.up : this.theme.down;
      ctx.beginPath();
      ctx.moveTo(x, mapper.map(env.high[v] ?? 0));
      ctx.lineTo(x, mapper.map(env.low[v] ?? 0));
      ctx.stroke();
      const y1 = mapper.map(env.open[v] ?? 0);
      const y2 = mapper.map(env.close[v] ?? 0);
      const top = Math.min(y1, y2);
      const height = Math.max(1, Math.abs(y2 - y1));
      if (viewport.chartType === 'hollow-candles' && up) ctx.strokeRect(x - 0.5, top, 1, height);
      else ctx.fillRect(x - 0.5, top, 1, height);
    }
  }

  private virtualEnvelope(viewport: ViewportState): VirtualEnvelope {
    const cache = viewport.envelopeCache ?? this.localEnvelopes;
    return cache.getVirtual(displayBars(viewport), viewport.barSpacing, viewport.barsVersion, viewport.chartType);
  }

  private volumeMax(
    bars: readonly Bar[],
    viewport: ViewportState,
    range: { readonly start: number; readonly end: number },
  ): number {
    const step = viewport.barSpacing < 1 ? Math.max(1, Math.ceil(1 / viewport.barSpacing)) : 1;
    let max = 0;
    for (let i = range.start; i <= range.end; i += step) {
      const v = bars[i]?.volume ?? 0;
      if (v > max) max = v;
    }
    return max > 0 ? max * 1.1 : 1;
  }

  private drawVolume(
    ctx: DrawContext,
    vol: Rect,
    bars: readonly Bar[],
    viewport: ViewportState,
    timeMapper: TimeMapper,
    range: { readonly start: number; readonly end: number },
    clipLeft: number,
  ): void {
    const max = this.volumeMax(bars, viewport, range);
    const width = Math.max(1, Math.min(20, viewport.barSpacing * 0.7));
    ctx.setLineDash([]);
    ctx.globalAlpha = 1;
    for (let i = clippedBarStart(range, viewport.firstVisibleIndex, viewport.barSpacing, vol.left, clipLeft); i <= range.end; i++) {
      const bar = bars[i];
      if (!bar || bar.volume <= 0) continue;
      const h = Math.max(1, (bar.volume / max) * vol.height);
      ctx.fillStyle = bar.close >= bar.open ? this.theme.volumeUp : this.theme.volumeDown;
      ctx.fillRect(Math.round(timeMapper.xOfIndex(i) - width / 2), vol.bottom - h, width, h);
    }
  }

  private drawAggregatedVolume(ctx: DrawContext, vol: Rect, viewport: ViewportState, clipLeft: number): void {
    const env = this.virtualEnvelope(viewport);
    let max = 0;
    for (let col = 0; col < vol.width; col++) {
      const v = virtualColumnAt(env, col, viewport.firstVisibleIndex);
      if (v < 0) continue;
      const value = env.volume[v] ?? 0;
      if (value > max) max = value;
    }
    const scale = max > 0 ? vol.height / (max * 1.1) : 0;
    ctx.setLineDash([]);
    ctx.globalAlpha = 1;
    for (let col = clippedColumnStart(vol.left, clipLeft); col < vol.width; col++) {
      const v = virtualColumnAt(env, col, viewport.firstVisibleIndex);
      if (v < 0) continue;
      const h = Math.max(1, (env.volume[v] ?? 0) * scale);
      const up = (env.close[v] ?? 0) >= (env.open[v] ?? 0);
      ctx.fillStyle = up ? this.theme.volumeUp : this.theme.volumeDown;
      ctx.fillRect(vol.left + col, vol.bottom - h, 1, h);
    }
  }

  private drawPlots(
    ctx: DrawContext,
    rect: Rect,
    mapper: PriceMapper,
    timeMapper: TimeMapper,
    plots: readonly Plot[],
    range: { readonly start: number; readonly end: number },
    barSpacing: number,
    clipLeft: number,
  ): void {
    const step = barSpacing < 1 ? Math.max(1, Math.ceil(1 / barSpacing)) : 1;
    const firstPlot = clippedBarStart(range, timeMapper.firstVisibleIndex, barSpacing, timeMapper.plotLeft, clipLeft);
    // Full renders sample range.start + k*step; keep that phase so dirty repaints never
    // seam or drop the tail forming value, and include one earlier sample for line joins.
    const start = Math.max(
      range.start,
      range.start + (Math.floor((firstPlot - range.start) / step) - 1) * step,
    );
    ctx.setLineDash([]);
    for (const plot of plots) {
      ctx.strokeStyle = plot.color;
      ctx.fillStyle = plot.color;
      ctx.lineWidth = plot.lineWidth ?? 1.5;
      ctx.globalAlpha = 1;
      if (plot.kind === 'band' && plot.values2) {
        for (let i = start; i <= Math.min(range.end, plot.values.length - 1, plot.values2.length - 1); i += step) {
          const a = plot.values[i];
          const b = plot.values2[i];
          if (a === null || b === null || a === undefined || b === undefined) continue;
          const x = timeMapper.xOfIndex(i);
          const y1 = mapper.map(a);
          const y2 = mapper.map(b);
          ctx.globalAlpha = 0.2;
          ctx.fillRect(x, Math.min(y1, y2), Math.max(1, step * barSpacing), Math.abs(y2 - y1));
        }
        ctx.globalAlpha = 1;
      }
      if (plot.kind === 'histogram') {
        for (let i = start; i <= Math.min(range.end, plot.values.length - 1); i += step) {
          const v = plot.values[i];
          if (v === null || v === undefined || !Number.isFinite(v)) continue;
          const y = mapper.map(v);
          const base = Math.max(rect.top, Math.min(rect.bottom, mapper.map(0)));
          ctx.fillRect(timeMapper.xOfIndex(i), Math.min(y, base), Math.max(1, step * barSpacing), Math.max(1, Math.abs(y - base)));
        }
        continue;
      }
      if (plot.kind === 'dots') {
        for (let i = start; i <= Math.min(range.end, plot.values.length - 1); i += step) {
          const v = plot.values[i];
          if (v === null || v === undefined || !Number.isFinite(v)) continue;
          ctx.beginPath();
          ctx.arc(timeMapper.xOfIndex(i), mapper.map(v), 2, 0, Math.PI * 2);
          ctx.fill();
        }
        continue;
      }
      ctx.beginPath();
      let started = false;
      for (let i = start; i <= Math.min(range.end, plot.values.length - 1); i += step) {
        const v = plot.values[i];
        if (v === null || v === undefined || !Number.isFinite(v)) { started = false; continue; }
        const x = timeMapper.xOfIndex(i);
        const y = mapper.map(v);
        if (!started) { ctx.moveTo(x, y); started = true; }
        else ctx.lineTo(x, y);
      }
      ctx.stroke();
    }
  }

  private drawCrosshair(
    ctx: DrawContext,
    crosshair: CrosshairState,
    rect: Rect,
    time: Rect,
    mapper: PriceMapper,
    color: string,
    dashed: boolean,
    displayTimezone?: string,
  ): void {
    ctx.save();
    ctx.globalAlpha = 1;
    ctx.strokeStyle = color;
    ctx.fillStyle = this.theme.crosshairLabelBg;
    ctx.lineWidth = 1;
    ctx.font = this.theme.font;
    ctx.setLineDash(dashed ? [4, 4] : [4, 3]);
    if (crosshair.x !== null && crosshair.x >= rect.left && crosshair.x <= rect.left + rect.width) {
      const x = Math.round(crosshair.x) + 0.5;
      ctx.beginPath();
      ctx.moveTo(x, rect.top);
      ctx.lineTo(x, time.top);
      ctx.stroke();
      if (crosshair.time !== null && !dashed) {
        const label = TimeMapper.formatInZone(crosshair.time, true, displayTimezone);
        const w = Math.max(56, label.length * 7 + 12);
        const labelX = time.width >= w ? Math.max(w / 2, Math.min(time.width - w / 2, x)) : x;
        ctx.setLineDash([]);
        ctx.fillRect(labelX - w / 2, time.top + 2, w, time.height - 4);
        ctx.fillStyle = this.theme.text;
        ctx.textAlign = 'center';
        ctx.textBaseline = 'middle';
        ctx.fillText(label, labelX, time.top + time.height / 2);
        ctx.fillStyle = this.theme.crosshairLabelBg;
      }
    }
    if (crosshair.y !== null && crosshair.y >= rect.top && crosshair.y <= rect.bottom) {
      const y = Math.round(crosshair.y) + 0.5;
      ctx.beginPath();
      ctx.moveTo(rect.left, y);
      ctx.lineTo(rect.left + rect.width, y);
      ctx.stroke();
      if (crosshair.price !== null && !dashed) {
        const label = mapper.formatTick(mapper.toScale(crosshair.price));
        ctx.setLineDash([]);
        const x0 = rect.left + rect.width + 2;
        // Keep the 20px-high price label fully inside the vertical canvas bounds.
        const labelY = rect.height >= 20
          ? Math.max(rect.top + 10, Math.min(rect.bottom - 10, y))
          : (rect.top + rect.bottom) / 2;
        ctx.fillRect(x0, labelY - 10, rect.width > 0 ? 64 : 0, 20);
        ctx.fillStyle = this.theme.text;
        ctx.textAlign = 'left';
        ctx.textBaseline = 'middle';
        ctx.fillText(label, x0 + 5, labelY);
      }
    }
    ctx.restore();
  }
}

/** Skips bars entirely to the left of a dirty-region clip without changing visible geometry. */
function clippedBarStart(
  range: { readonly start: number; readonly end: number },
  firstVisibleIndex: number,
  barSpacing: number,
  plotLeft: number,
  clipLeft: number,
): number {
  if (clipLeft <= plotLeft || barSpacing <= 0) return range.start;
  const index = Math.floor(firstVisibleIndex + (clipLeft - plotLeft) / barSpacing) - 1;
  return Math.max(range.start, Math.min(range.end, index));
}

/** Skips aggregated pixel columns entirely to the left of a dirty-region clip. */
function clippedColumnStart(plotLeft: number, clipLeft: number): number {
  return Math.max(0, Math.floor(clipLeft - plotLeft) - 1);
}