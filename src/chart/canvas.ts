/** Minimal Canvas2D subset used by the chart renderer; implemented by DOM and test canvases. */
export interface DrawContext {
  fillStyle: string;
  strokeStyle: string;
  lineWidth: number;
  font: string;
  textAlign: CanvasTextAlign;
  textBaseline: CanvasTextBaseline;
  globalAlpha: number;
  clearRect(x: number, y: number, width: number, height: number): void;
  fillRect(x: number, y: number, width: number, height: number): void;
  strokeRect(x: number, y: number, width: number, height: number): void;
  beginPath(): void;
  closePath(): void;
  moveTo(x: number, y: number): void;
  lineTo(x: number, y: number): void;
  arc(x: number, y: number, radius: number, startAngle: number, endAngle: number): void;
  rect(x: number, y: number, width: number, height: number): void;
  clip(): void;
  stroke(): void;
  fill(): void;
  save(): void;
  restore(): void;
  setLineDash(segments: readonly number[]): void;
  fillText(text: string, x: number, y: number): void;
  measureText(text: string): { readonly width: number };
  setTransform(a: number, b: number, c: number, d: number, e: number, f: number): void;
}

/** HiDPI-aware drawing surface backed by a canvas element or a test double. */
export interface RenderSurface {
  readonly context: DrawContext;
  readonly cssWidth: number;
  readonly cssHeight: number;
  resize(width: number, height: number, dpr: number): void;
}

/** Wraps a DOM canvas and keeps its backing store aligned with devicePixelRatio. */
export class DomRenderSurface implements RenderSurface {
  private readonly canvas: HTMLCanvasElement;
  private readonly ctx: DrawContext;
  private w = 0;
  private h = 0;

  constructor(canvas: HTMLCanvasElement) {
    this.canvas = canvas;
    const ctx = canvas.getContext('2d');
    if (!ctx) throw new Error('Canvas2D context unavailable');
    this.ctx = ctx as DrawContext;
  }

  get context(): DrawContext {
    return this.ctx;
  }

  get cssWidth(): number {
    return this.w;
  }

  get cssHeight(): number {
    return this.h;
  }

  resize(width: number, height: number, dpr: number): void {
    const safeDpr = Number.isFinite(dpr) && dpr > 0 ? dpr : 1;
    this.w = Math.max(1, Math.floor(width));
    this.h = Math.max(1, Math.floor(height));
    this.canvas.width = Math.max(1, Math.round(this.w * safeDpr));
    this.canvas.height = Math.max(1, Math.round(this.h * safeDpr));
    this.canvas.style.width = `${this.w}px`;
    this.canvas.style.height = `${this.h}px`;
    this.ctx.setTransform(safeDpr, 0, 0, safeDpr, 0, 0);
  }
}