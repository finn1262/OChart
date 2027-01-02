import { ChartControllerImpl } from './controller.js';
import type { Bar } from '../shared/types.js';
import type { ChartController } from '../shared/controller.js';

/** Chart controller with the incremental forming-bar commit entry point. */
export type IncrementalChartController = ChartController & {
  updateFormingBar(bar: Bar): void;
};

/** Creates a Canvas2D chart pane controller matching the shared contract. */
export function createChartController(): IncrementalChartController {
  return new ChartControllerImpl();
}

export { ChartControllerImpl } from './controller.js';
export { ChartRenderer, type CrosshairState, type RenderState } from './renderer.js';
export { PriceMapper, fitPriceRange, fromScale, makeRect, toScale, type PriceRange, type Rect } from './scales.js';
export { toHeikinAshi, toHeikinAshiBar, updateHeikinAshiTail } from './heikin-ashi.js';
export { buildPixelEnvelope, EnvelopeCache, type EnvelopeParams, type PixelEnvelope } from './envelope.js';
export {
  createDrawing, defaultStyleFor, distanceToSegment, drawingHandles, drawingPoints,
  hitTestDrawing, parseDrawings, renderDrawing, renderDrawings, requiredAnchors,
  serializeDrawings, snapAnchor, snapAnchorToBarOhlc, DrawingStore, DRAWING_TOOLS, FIB_LEVELS,
  type DrawingHit, type DrawingTool, type DrawingView, type MagnetMode,
} from './drawings.js';
export { DomRenderSurface, type DrawContext, type RenderSurface } from './canvas.js';
export { THEME, DEFAULT_CHART_THEME, chartThemeFromColors, type ChartColors, type ChartTheme } from './theme.js';
export {
  TimeMapper, applyFormingBarToViewport, displayBars, formingTailDirtyX, nearestBarIndex,
  panHorizontal, priceRect, refitPrice, timeRect, visibleBarRange, volumeRect, zoomHorizontal,
  type FormingBarChange, type ViewportState,
} from './viewport.js';
