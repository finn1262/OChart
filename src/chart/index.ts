import { ChartControllerImpl } from './controller.js';
import type { ChartController } from '../shared/controller.js';

/** Creates a Canvas2D chart pane controller matching the shared contract. */
export function createChartController(): ChartController {
  return new ChartControllerImpl();
}

export { ChartControllerImpl } from './controller.js';
export { ChartRenderer, type CrosshairState, type RenderState } from './renderer.js';
export { PriceMapper, fitPriceRange, fromScale, makeRect, toScale, type PriceRange, type Rect } from './scales.js';
export { toHeikinAshi } from './heikin-ashi.js';
export { buildPixelEnvelope, EnvelopeCache, type EnvelopeParams, type PixelEnvelope } from './envelope.js';
export {
  createDrawing, defaultStyleFor, distanceToSegment, drawingHandles, drawingPoints,
  hitTestDrawing, parseDrawings, renderDrawing, renderDrawings, requiredAnchors,
  serializeDrawings, snapAnchor, DrawingStore, DRAWING_TOOLS, FIB_LEVELS,
  type DrawingHit, type DrawingTool, type DrawingView, type MagnetMode,
} from './drawings.js';
export { DomRenderSurface, type DrawContext, type RenderSurface } from './canvas.js';
export { THEME } from './theme.js';
export {
  TimeMapper, displayBars, nearestBarIndex, panHorizontal, priceRect, refitPrice, timeRect,
  visibleBarRange, volumeRect, zoomHorizontal, type ViewportState,
} from './viewport.js';
