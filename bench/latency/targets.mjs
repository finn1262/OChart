/** Quantitative targets harness: 10k bars + 5 indicators + 50 drawings pan/zoom CPU frame time.
 * Run from app/: npm run build && node bench/latency/targets.mjs
 * Measures draw-call submission to MockDrawContext, NOT GPU rasterisation or compositor presentation.
 */
import { performance } from 'node:perf_hooks';
import { ChartRenderer } from '../../dist/chart/renderer.js';
import { EnvelopeCache } from '../../dist/chart/envelope.js';
import { refitPrice, panHorizontal, zoomHorizontal } from '../../dist/chart/viewport.js';
import { createDrawing } from '../../dist/chart/drawings.js';
import { BUILTIN_EXECUTORS } from '../../dist/indicators/builtins.js';
import { MockRenderSurface } from './mock-canvas.mjs';

const BAR_COUNT = 10_000;
const WIDTH = 1440;
const HEIGHT = 900;
const START = Date.UTC(2026, 0, 1);
const STEP = 60_000;

function pct(sorted, p) {
  if (sorted.length === 0) return 0;
  const idx = (sorted.length - 1) * p;
  const lo = Math.floor(idx), hi = Math.ceil(idx);
  return sorted[lo] + (sorted[hi] - sorted[lo]) * (idx - lo);
}
function stats(samples) {
  const s = [...samples].sort((a, b) => a - b);
  const r = (v) => Math.round(v * 100) / 100;
  return { n: s.length, p50: r(pct(s, .5)), p95: r(pct(s, .95)), p99: r(pct(s, .99)), max: r(s[s.length - 1]) };
}

const bars = Array.from({ length: BAR_COUNT }, (_, i) => {
  const base = 100 + Math.sin(i / 120) * 12 + i * 0.002;
  const open = base;
  const close = base + Math.cos(i / 37) * 0.8;
  const high = Math.max(open, close) + Math.abs(Math.sin(i / 19)) * 1.2;
  const low = Math.min(open, close) - Math.abs(Math.cos(i / 23)) * 1.2;
  return Object.freeze({ time: START + i * STEP, open, high, low, close, volume: 100 + (i % 50) });
});

const plotIds = ['sma', 'ema', 'bollinger', 'rsi', 'atr'];
const plots = plotIds.flatMap((id) => {
  const executor = BUILTIN_EXECUTORS.find((e) => e.plugin.id === id);
  if (!executor) throw new Error('Missing built-in ' + id);
  const defaults = Object.fromEntries(executor.plugin.inputs.map((i) => [i.key, i.default]));
  return executor.compute(bars, defaults).plots;
});

const drawings = Array.from({ length: 50 }, (_, i) => {
  const a = { time: bars[BAR_COUNT - 260 + (i % 40)].time, price: 100 + (i % 17) * 0.6 };
  const b = { time: bars[BAR_COUNT - 240 + (i % 40)].time, price: 101 + (i % 19) * 0.6 };
  return createDrawing(i % 3 === 0 ? 'horizontal-line' : 'trendline', i % 3 === 0 ? [a] : [a, b], 'bench-draw-' + i);
});

const viewport = {
  bars, chartType: 'candles', volume: true,
  priceScale: { mode: 'regular', auto: true, invert: false },
  firstVisibleIndex: BAR_COUNT - 180, barSpacing: 8,
  priceRange: { min: 80, max: 130 }, autoPrice: true,
  barsVersion: 1, envelopeCache: new EnvelopeCache(),
  haBars: null, haBarsVersion: -1, width: WIDTH, height: HEIGHT,
};
refitPrice(viewport, plots);
const renderer = new ChartRenderer(new MockRenderSurface(), new MockRenderSurface());
const state = () => ({
  viewport, plots, drawings, crosshair: null, syncedCrosshair: null,
  selectedDrawingId: null, previewDrawing: null, showGrid: true, displayTimezone: 'UTC',
});
renderer.render(state());

const samples = [];
for (let i = 0; i < 40; i++) { panHorizontal(viewport, -6); renderer.render(state()); }
for (let i = 0; i < 400; i++) {
  if (i % 5 === 0) zoomHorizontal(viewport, i % 10 === 0 ? 1.08 : 0.93, WIDTH / 2);
  else panHorizontal(viewport, i % 2 === 0 ? -7 : 7);
  const t0 = performance.now();
  renderer.render(state());
  samples.push(performance.now() - t0);
}
const frame = stats(samples);
console.log(JSON.stringify({
  scenario: '10000 bars, 5 built-in indicator plot sets, 50 drawings, pan+zoom',
  frames: frame.n,
  opsPerFrame: renderer.history.context.ops + renderer.overlay.context.ops,
  frameCpuMs: frame,
  budgetMs: 16.7,
  meets60FpsCpu: frame.p95 <= 16.7,
  note: 'CPU draw-call submission only; excludes real Canvas2D rasterisation and compositor presentation.',
}, null, 2));

// Symbol switch timing via DataEngine + BarCache (in-process, excludes IPC/network).
const { createDataEngine } = await import('../../dist/data/index.js');
const { parseTimeframe } = await import('../../dist/data/timeframes.js');
const cacheFiles = new Map();
const klines = bars.slice(-1000).map((b) => [b.time, String(b.open), String(b.high), String(b.low), String(b.close), String(b.volume), b.time + STEP - 1, '100', 1, '5', '0', '0']);
const bridge = {
  platform: 'win32', version: 'bench',
  fetchJson: async () => JSON.stringify(klines),
  readWorkspaceFile: async (p) => { if (!cacheFiles.has(p)) throw new Error('ENOENT'); return cacheFiles.get(p); },
  writeWorkspaceFile: async (p, c) => { cacheFiles.set(p, c); },
  loadWorkspace: async () => null, saveWorkspace: async () => undefined, appendJournal: async () => undefined,
  openSocket: async () => 'sock-0', sendSocket: async () => undefined, closeSocket: async () => undefined,
  onSocketMessage: () => () => undefined, onSocketStatus: () => () => undefined,
  readImportFile: async () => '', writeExportFile: async () => undefined, workspaceStatus: async () => ({ warnings: [] }),
};
const engine = createDataEngine(bridge);
const sym = { symbol: 'BTCUSDT', description: 'Bitcoin / Tether', venue: 'BINANCE', market: 'spot', tickSize: 0.01 };
const tf = parseTimeframe('1m');
const tUncached = performance.now();
const first = await engine.loadHistory(sym, tf, 1000);
const uncachedMs = Math.round((performance.now() - tUncached) * 100) / 100;
await new Promise((r) => setTimeout(r, 0));
const tCached = performance.now();
const second = await engine.loadHistory(sym, tf, 1000);
const cachedMs = Math.round((performance.now() - tCached) * 100) / 100;
console.log(JSON.stringify({
  scenario: 'symbol switch history load (1000 bars)',
  uncachedMs, cachedMs, bars: first.length, cachedEqual: second.length === first.length,
  targets: { cachedMs: 500, uncachedMs: 2000 },
  note: 'In-process DataEngine/BarCache timing; excludes main-process IPC and WebSocket startup.',
}, null, 2));
