import type { DrawContext, RenderSurface } from '../../src/chart/canvas.js';

function assertFinite(a: number, b = 0, c = 0, d = 0, e = 0, f = 0): void {
  if (!Number.isFinite(a) || !Number.isFinite(b) || !Number.isFinite(c)
    || !Number.isFinite(d) || !Number.isFinite(e) || !Number.isFinite(f)) {
    throw new Error('Non-finite canvas coordinate');
  }
}

/** In-memory Canvas2D double that counts emitted draw calls and validates coordinates. */
export class MockDrawContext implements DrawContext {
  fillStyle = '#000';
  strokeStyle = '#000';
  lineWidth = 1;
  font = '11px monospace';
  textAlign: CanvasTextAlign = 'left';
  textBaseline: CanvasTextBaseline = 'alphabetic';
  globalAlpha = 1;
  ops = 0;
  readonly texts: string[] = [];

  clearRect(x: number, y: number, w: number, h: number): void { assertFinite(x, y, w, h); this.ops++; }
  fillRect(x: number, y: number, w: number, h: number): void { assertFinite(x, y, w, h); this.ops++; }
  strokeRect(x: number, y: number, w: number, h: number): void { assertFinite(x, y, w, h); this.ops++; }
  beginPath(): void { this.ops++; }
  closePath(): void { this.ops++; }
  moveTo(x: number, y: number): void { assertFinite(x, y); this.ops++; }
  lineTo(x: number, y: number): void { assertFinite(x, y); this.ops++; }
  arc(x: number, y: number, r: number, a0: number, a1: number): void { assertFinite(x, y, r, a0, a1); this.ops++; }
  rect(x: number, y: number, w: number, h: number): void { assertFinite(x, y, w, h); this.ops++; }
  clip(): void { this.ops++; }
  stroke(): void { this.ops++; }
  fill(): void { this.ops++; }
  save(): void { this.ops++; }
  restore(): void { this.ops++; }
  setLineDash(_segments: readonly number[]): void { this.ops++; }
  fillText(text: string, x: number, y: number): void { assertFinite(x, y); this.texts.push(text); this.ops++; }
  measureText(text: string): { readonly width: number } { return { width: text.length * 6 }; }
  setTransform(a: number, b: number, c: number, d: number, e: number, f: number): void { assertFinite(a, b, c, d, e, f); }
}

export class MockRenderSurface implements RenderSurface {
  readonly context = new MockDrawContext();
  cssWidth: number;
  cssHeight: number;

  constructor(width: number, height: number) {
    this.cssWidth = width;
    this.cssHeight = height;
  }

  resize(width: number, height: number, _dpr: number): void {
    this.cssWidth = width;
    this.cssHeight = height;
  }
}