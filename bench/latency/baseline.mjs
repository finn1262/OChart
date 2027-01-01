/**
 * Reproducible in-process latency baseline for OChart's Electron + TypeScript data path.
 *
 * Measures: fixture WebSocket message handed to the renderer
 *   -> BridgeVenueAdapter parse (+ LiveBarAggregator when native != target)
 *   -> LiveFeed queueBar / coalesce / SeriesStore forming-bar commit
 *   -> shell applyLiveBar
 *   -> controller-equivalent viewport refresh (envelope invalidation + refitPrice)
 *   -> ChartRenderer.render (static history + overlay) on the test MockDrawContext.
 *
 * Excludes: Electron main-process WebSocket receive, main<->renderer IPC,
 * requestAnimationFrame scheduling, real Canvas2D rasterization and compositor.
 * No production code is modified; compiled dist/ modules and the bundled
 * tests/chart/mock-canvas.ts test double are imported as-is.
 */
import { performance } from 'node:perf_hooks';
import os from 'node:os';
import fs from 'node:fs/promises';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

import { VENUE_SPECS, createAdapter } from '../../dist/data/adapters/index.js';
import { parseTimeframe, timeframeMs, DAY_MS } from '../../dist/data/timeframes.js';
import { LiveFeed } from '../../dist/data/LiveFeed.js';
import { ChartRenderer } from '../../dist/chart/renderer.js';
import { EnvelopeCache } from '../../dist/chart/envelope.js';
import { refitPrice } from '../../dist/chart/viewport.js';
import { applyLiveBar, MAX_BARS } from '../../dist/ui/live-bars.js';
import { MockRenderSurface } from './mock-canvas.mjs';

const APP = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '../..');
const FIXTURES = path.join(APP, 'fixtures', 'providers');
const OUT_DIR = path.dirname(fileURLToPath(import.meta.url));
const VENUES = ['binance', 'bybit', 'okx', 'coinbase', 'kraken', 'hyperliquid', 'deribit'];
const TIMEFRAMES = ['1s', '1m', '5m', '1h', '1D', '1W', '1M', '1T'];
const ITERATIONS = 1000;
const WARMUP = 25;
const HISTORY_COUNT = 500;
const EVENT_TRADE_TIME = 1699999201000; // from fixtures/providers/*/ws-trade.json
const MONTH_EVENT = Date.UTC(2023, 10, 1);
const COALESCE_DEFAULT = 16;            // LiveFeed default coalesceMs

const fixtures = new Map();
for (const venue of VENUES) {
  const dir = path.join(FIXTURES, venue);
  fixtures.set(venue, {
    history: JSON.parse(await fs.readFile(path.join(dir, 'history.json'), 'utf8')),
    candle: JSON.parse(await fs.readFile(path.join(dir, 'ws-candle.json'), 'utf8')),
    trade: JSON.parse(await fs.readFile(path.join(dir, 'ws-trade.json'), 'utf8')),
  });
}

function floorDiv(a, b) { return Math.floor(a / b); }
function pct(sorted, p) {
  if (sorted.length === 0) return 0;
  const idx = (sorted.length - 1) * p;
  const lo = Math.floor(idx), hi = Math.ceil(idx);
  return sorted[lo] + (sorted[hi] - sorted[lo]) * (idx - lo);
}
function stats(samples) {
  const s = [...samples].sort((a, b) => a - b);
  const sum = s.reduce((a, b) => a + b, 0);
  const round = (v) => Math.round(v * 10000) / 10000;
  return {
    n: s.length,
    mean: round(sum / s.length),
    p50: round(pct(s, 0.50)),
    p95: round(pct(s, 0.95)),
    p99: round(pct(s, 0.99)),
    max: round(s[s.length - 1]),
  };
}

/** Extracts five deterministic OHLCV tuples from the venue fixture history. */
function fixtureTuples(venue) {
  const h = fixtures.get(venue).history;
  const raw = Array.isArray(h) ? h
    : h.candles ? h.candles
    : h.result?.list ? h.result.list
    : h.data ? h.data
    : h.result?.ticks ? h.result.ticks.map((t, i) => [t, h.result.open[i], h.result.high[i], h.result.low[i], h.result.close[i], h.result.volume[i]])
    : Object.values(h.result ?? {}).find(Array.isArray) ?? [];
  return raw.slice(0, 5).map((row) => {
    if (Array.isArray(row)) return [Number(row[1]), Number(row[2]), Number(row[3]), Number(row[4]), Number(row[5])];
    return [Number(row.open), Number(row.high), Number(row.low), Number(row.close), Number(row.volume)];
  });
}

/** Builds a fixture-shaped REST history JSON with 500 strictly ascending closed bars before eventBucket. */
function buildHistoryJson(venue, timeframe, native, eventBucket) {
  const tuples = fixtureTuples(venue);
  const step = timeframe.unit === 'months' ? DAY_MS : (timeframeMs(timeframe) ?? DAY_MS);
  const last = timeframe.unit === 'months' ? eventBucket - 31 * DAY_MS : eventBucket - step;
  const start = last - (HISTORY_COUNT - 1) * step;
  const rows = [];
  for (let i = 0; i < HISTORY_COUNT; i++) {
    const t = start + i * step;
    const [o, h, l, c, v] = tuples[i % tuples.length];
    rows.push({ time: t, o, h, l, c, v });
  }
  const ordered = (venue === 'bybit' || venue === 'okx') ? [...rows].reverse() : rows;
  const fmt = (x) => String(x);
  switch (venue) {
    case 'binance':
      return JSON.stringify(ordered.map((r) => [r.time, r.o, r.h, r.l, r.c, r.v, r.time + step - 1, (r.v * r.c).toFixed(1), 40, '6.0', '0', false, '0', '0', '0', '0']));
    case 'bybit':
      return JSON.stringify({ retCode: 0, retMsg: 'OK', result: { category: 'spot', symbol: 'SIMBTCUSDT', list: ordered.map((r) => [fmt(r.time), r.o, r.h, r.l, r.c, r.v, (r.v * r.c).toFixed(1)]) }, retExtInfo: {}, time: EVENT_TRADE_TIME });
    case 'okx':
      return JSON.stringify({ code: '0', msg: '', data: ordered.map((r) => [fmt(r.time), r.o, r.h, r.l, r.c, r.v, r.v, (r.v * r.c).toFixed(1), '1']) });
    case 'coinbase':
      return JSON.stringify({ candles: ordered.map((r) => ({ start: new Date(r.time).toISOString(), low: r.l, high: r.h, open: r.o, close: r.c, volume: r.v })) });
    case 'kraken':
      return JSON.stringify({ error: [], result: { SIMBTCUSD: ordered.map((r) => [Math.floor(r.time / 1000), r.o, r.h, r.l, r.c, r.c, r.v, 40]), last: fmt(Math.floor(ordered[ordered.length - 1].time / 1000)) } });
    case 'hyperliquid':
      return JSON.stringify(ordered.map((r) => ({ t: r.time, T: r.time + step - 1, s: 'SIMBTC', i: native.code, o: r.o, h: r.h, l: r.l, c: r.c, v: r.v, n: 40 })));
    case 'deribit':
      return JSON.stringify({ result: {
        ticks: ordered.map((r) => r.time), open: ordered.map((r) => r.o), high: ordered.map((r) => r.h),
        low: ordered.map((r) => r.l), close: ordered.map((r) => r.c), volume: ordered.map((r) => r.v),
      } });
    default: throw new Error('Unknown venue ' + venue);
  }
}

/** Deterministically mutates one fixture WS message so the forming bar changes on every iteration. */
function buildMessage(venue, mode, eventBucket, native, i) {
  const close = 100.5 + (i % 1000) * 0.01;
  const high = Math.max(101, close + 0.5);
  const volume = 12.5 + (i % 1000) * 0.1;
  const price = 100.5 + (i % 1000) * 0.01;
  const c = structuredClone(fixtures.get(venue)[mode === 'bars' ? 'candle' : 'trade']);
  const iso = new Date(eventBucket).toISOString();
  const tradeTime = EVENT_TRADE_TIME + i;
  const isoTrade = new Date(tradeTime).toISOString();
  switch (venue) {
    case 'binance':
      if (mode === 'bars') { c.k.t = eventBucket; c.k.T = eventBucket + (timeframeMs(native.timeframe) ?? 1000) - 1; c.k.c = close.toFixed(2); c.k.h = high.toFixed(2); c.k.v = volume.toFixed(2); }
      else { c.T = tradeTime; c.p = price.toFixed(2); }
      break;
    case 'bybit':
      if (mode === 'bars') { c.data[0][0] = String(eventBucket); c.data[0][2] = high.toFixed(2); c.data[0][4] = close.toFixed(2); c.data[0][5] = volume.toFixed(2); }
      else { c.data[0].T = String(tradeTime); c.data[0].p = price.toFixed(2); }
      break;
    case 'okx':
      if (mode === 'bars') { c.data[0][0] = String(eventBucket); c.data[0][2] = high.toFixed(2); c.data[0][4] = close.toFixed(2); c.data[0][5] = volume.toFixed(2); }
      else { c.data[0].ts = String(tradeTime); c.data[0].px = price.toFixed(2); }
      break;
    case 'coinbase':
      if (mode === 'bars') { c.events[0].candles[0].start = iso; c.events[0].candles[0].high = high.toFixed(2); c.events[0].candles[0].close = close.toFixed(2); c.events[0].candles[0].volume = volume.toFixed(2); }
      else { c.events[0].trades[0].time = isoTrade; c.events[0].trades[0].price = price.toFixed(2); }
      break;
    case 'kraken':
      if (mode === 'bars') { c.data[0].open_ts = iso; c.data[0].high = high.toFixed(2); c.data[0].close = close.toFixed(2); c.data[0].volume = volume.toFixed(2); }
      else { c.data[0].timestamp = isoTrade; c.data[0].price = price.toFixed(2); }
      break;
    case 'hyperliquid':
      if (mode === 'bars') { c.data.t = eventBucket; c.data.T = eventBucket + (timeframeMs(native.timeframe) ?? 60000) - 1; c.data.h = high; c.data.c = close; c.data.v = volume; }
      else { c.data[0].time = tradeTime; c.data[0].px = price; }
      break;
    case 'deribit':
      if (mode === 'bars') { c.params.data[0].t = eventBucket; c.params.data[0].h = high; c.params.data[0].c = close; c.params.data[0].v = volume; }
      else { c.params.data[0].timestamp = tradeTime; c.params.data[0].price = price; }
      break;
  }
  return JSON.stringify(c);
}

/** In-memory OChartBridge replacement; delivery timestamp is t0 ("message received"). */
class FixtureBridge {
  constructor(historyJson) {
    this.historyJson = historyJson;
    this.socketId = 'sock-bench';
    this.sent = [];
    this.msgListeners = new Set();
    this.statusListeners = new Set();
  }
  get platform() { return 'linux'; }
  get version() { return 'bench'; }
  async fetchJson() { return this.historyJson; }
  async openSocket() { return this.socketId; }
  async sendSocket(_id, payload) { this.sent.push(payload); }
  async closeSocket() {}
  onSocketMessage(fn) { this.msgListeners.add(fn); return () => this.msgListeners.delete(fn); }
  onSocketStatus(fn) { this.statusListeners.add(fn); return () => this.statusListeners.delete(fn); }
  emitStatus(status) { for (const fn of this.statusListeners) fn(this.socketId, status); }
  deliver(data) {
    const t0 = performance.now();
    for (const fn of this.msgListeners) fn(this.socketId, data);
    return t0;
  }
}

/** LiveFeed.start requires REST history; for timeframes with no venue-native history (1s on 5 venues, 1T on all), delegate history to 1m while streaming the real trade-aggregation path. */
class HistoryFallbackShim {
  constructor(base, fallback) { this.base = base; this.fallback = fallback; }
  get id() { return this.base.id; }
  get name() { return this.base.name; }
  get capabilities() { return this.base.capabilities; }
  fetchHistory(req, signal) { return this.base.fetchHistory({ ...req, timeframe: this.fallback }, signal); }
  fetchTrades(s, l, signal) { return this.base.fetchTrades(s, l, signal); }
  subscribeTrades(...args) { return this.base.subscribeTrades(...args); }
  subscribeBars(...args) { return this.base.subscribeBars(...args); }
  discoverSymbols(signal) { return this.base.discoverSymbols(signal); }
}

async function waitFor(predicate, timeoutMs = 2000) {
  const deadline = performance.now() + timeoutMs;
  while (!predicate()) {
    if (performance.now() > deadline) throw new Error('Timed out waiting for adapter subscription');
    await new Promise((r) => setTimeout(r, 1));
  }
}

function eventBucketFor(timeframe) {
  if (timeframe.unit === 'months') return MONTH_EVENT;
  if (timeframe.unit === 'ticks') return EVENT_TRADE_TIME;
  return floorDiv(EVENT_TRADE_TIME, timeframeMs(timeframe)) * timeframeMs(timeframe);
}

/** Runs one (venue, timeframe, coalesceMs) benchmark configuration. */
async function runCase(venue, tfId, coalesceMs, iterations = ITERATIONS) {
  const spec = VENUE_SPECS[venue];
  const symbol = spec.defaultSymbols[0];
  const timeframe = parseTimeframe(tfId);
  const native = spec.nativeInterval(timeframe);
  const mode = (spec.capabilities.bars && native !== null) ? 'bars' : 'trades';
  const eventBucket = eventBucketFor(timeframe);
  const historyJson = buildHistoryJson(venue, timeframe, native ?? parseTimeframe('1m'), eventBucket);
  const bridge = new FixtureBridge(historyJson);
  const baseAdapter = createAdapter(venue, bridge);
  const adapter = native === null ? new HistoryFallbackShim(baseAdapter, parseTimeframe('1m')) : baseAdapter;

  const historySurface = new MockRenderSurface(800, 600);
  const mainSurface = new MockRenderSurface(800, 600);
  const renderer = new ChartRenderer(historySurface, mainSurface);
  const viewport = {
    bars: [], chartType: 'candles', volume: false,
    priceScale: { mode: 'regular', auto: true, invert: false },
    firstVisibleIndex: 0, barSpacing: 8,
    priceRange: { low: 0, high: 100, reference: 100 },
    autoPrice: true, barsVersion: 0,
    envelopeCache: new EnvelopeCache(), haBars: null, haBarsVersion: -1,
    width: 800, height: 600,
  };
  const renderState = () => ({
    viewport, plots: [], drawings: [], crosshair: null, syncedCrosshair: null,
    selectedDrawingId: null, previewDrawing: null,
  });
  const shellBars = [];
  const samples = [];
  let iteration = null;
  let tAdapterEmit = 0;
  let drawOpsPerFrame = 0;

  // Harness-side observation of the exact adapter onBar emission (no production edits).
  const rawSubscribeBars = adapter.subscribeBars.bind(adapter);
  adapter.subscribeBars = (sym, tf, onBar, onStatus) => {
    return rawSubscribeBars(sym, tf, (bar) => { tAdapterEmit = performance.now(); onBar(bar); }, onStatus);
  };

  const feed = new LiveFeed(adapter, {
    now: () => eventBucket + 1000,
    coalesceMs,
    staleMs: 3_600_000,
    delayedMs: 3_600_000,
  });
  const stop = feed.start(symbol, timeframe, (bar) => {
    const applyResult = applyLiveBar(shellBars, bar, MAX_BARS);
    if (!applyResult.changed) {
      if (iteration !== null) {
        const r = iteration;
        iteration = null;
        r.reject(new Error('applyLiveBar reported unchanged bar; fixture did not advance forming bar'));
      }
      return;
    }
    // Mirrors ChartControllerImpl.setBars + shell.commitLive.
    viewport.bars = [...shellBars];
    viewport.barsVersion++;
    viewport.envelopeCache?.clear();
    renderer.invalidateCache();
    refitPrice(viewport, []);
    const tController = performance.now();
    renderer.render(renderState());
    const tRendered = performance.now();
    if (drawOpsPerFrame === 0) drawOpsPerFrame = historySurface.context.ops + mainSurface.context.ops;
    if (iteration !== null) {
      const r = iteration;
      iteration = null;
      r.resolve({
        parse: tAdapterEmit - r.t0,
        coalesce: tController - tAdapterEmit,
        renderFrame: tRendered - tController,
        total: tRendered - r.t0,
      });
    }
  }, () => {});

  // Windows timer granularity is ~15.6-16ms for setTimeout(...,0); for the pure-work
  // matrix (coalesceMs=0) replace only the 0ms coalesce timer with setImmediate so the
  // CPU data path is measured without OS tick padding. Real coalesceMs=16 uses native timers.
  const realSetTimeout = globalThis.setTimeout;
  const realClearTimeout = globalThis.clearTimeout;
  const immediates = new Set();
  if (coalesceMs === 0) {
    globalThis.setTimeout = (fn, delay, ...rest) => {
      if (delay === 0) {
        const h = setImmediate(() => { immediates.delete(h); fn(...rest); });
        immediates.add(h);
        return h;
      }
      return realSetTimeout(fn, delay, ...rest);
    };
    globalThis.clearTimeout = (h) => {
      if (immediates.has(h)) { immediates.delete(h); clearImmediate(h); }
      else realClearTimeout(h);
    };
  }
  try {
    await waitFor(() => bridge.msgListeners.size > 0);
    await new Promise((r) => setTimeout(r, 5));
    bridge.emitStatus('OPEN');
    await new Promise((r) => setTimeout(r, 1));
    for (let i = 0; i < WARMUP + iterations; i++) {
      const message = buildMessage(venue, mode, eventBucket, native ?? parseTimeframe('1m'), i);
      const promise = new Promise((resolve, reject) => {
        iteration = { t0: 0, resolve, reject };
      });
      const t0 = bridge.deliver(message);
      iteration.t0 = t0;
      const sample = await (args.has('--debug') ? Promise.race([promise, new Promise((_, rej) => setTimeout(() => rej(new Error('iteration ' + i + ' timed out; state=' + feed.currentState + ' bars=' + feed.bars.length + ' shellBars=' + shellBars.length + ' listeners=' + bridge.msgListeners.size + ' sent=' + JSON.stringify(bridge.sent))), 500))]) : promise);
      if (i >= WARMUP) samples.push(sample);
    }
  } finally {
    stop();
    globalThis.setTimeout = realSetTimeout;
    globalThis.clearTimeout = realClearTimeout;
  }

  return {
    venue,
    timeframe: tfId,
    mode,
    nativeInterval: native?.code ?? null,
    coalesceMs,
    iterations,
    historyBars: feed.bars.length,
    drawOpsPerFrame,
    parseMs: stats(samples.map((s) => s.parse)),
    coalesceAndCommitMs: stats(samples.map((s) => s.coalesce)),
    renderFrameMs: stats(samples.map((s) => s.renderFrame)),
    totalMs: stats(samples.map((s) => s.total)),
  };
}

function round4(v) { return Math.round(v * 10000) / 10000; }

/** Read-only public keyless REST + WS probe, <= 4.5s each, using only adapter-defined URLs. */
async function probeVenueLive(venue) {
  const spec = VENUE_SPECS[venue];
  const symbol = spec.defaultSymbols[0].symbol;
  const tf = parseTimeframe('1m');
  const native = spec.nativeInterval(tf);
  const TIMEOUT = 4500;
  const restReq = spec.historyRequest(symbol, native, { symbol, timeframe: tf, limit: 10 });
  const restStart = performance.now();
  let rest;
  try {
    const init = restReq.initJson ? JSON.parse(restReq.initJson) : undefined;
    const res = await fetch(restReq.url, { ...init, signal: AbortSignal.timeout(TIMEOUT) });
    const buf = await res.arrayBuffer();
    const text = new TextDecoder().decode(buf);
    if (!res.ok) throw new Error('HTTP ' + res.status + ': ' + text.slice(0, 160));
    let json;
    try { json = JSON.parse(text); } catch (cause) { throw new Error('Non-JSON REST body (' + res.status + '): ' + text.slice(0, 160), { cause }); }
    const bars = spec.parsers.history(json, tf, native);
    rest = { ok: res.ok, status: res.status, ms: round4(performance.now() - restStart), bytes: buf.byteLength, parsedBars: bars.length };
  } catch (e) {
    rest = { ok: false, ms: round4(performance.now() - restStart), error: String(e?.cause?.message || e?.message || e?.name || e) };
  }

  const wsUrl = spec.socketUrl(symbol, 'bars', native);
  const sub = spec.subscription(symbol, 'bars', native);
  const wsStart = performance.now();
  let ws;
  try {
    const sock = new WebSocket(wsUrl);
    ws = await new Promise((resolve, reject) => {
      let done = false;
      let openMs = 0;
      const finish = (fn, val) => { if (done) return; done = true; clearTimeout(timer); fn(val); };
      const timer = setTimeout(() => {
        if (!done) { done = true; try { sock.close(); } catch { /* ignore close error */ } reject(new Error('timeout 4500ms waiting for first candle message')); }
      }, TIMEOUT);
      sock.addEventListener('error', (ev) => finish(reject, new Error(String(ev?.message ?? 'WebSocket error'))));
      sock.addEventListener('close', (ev) => finish(reject, new Error('WebSocket closed before first candle (code ' + String(ev?.code ?? 'n/a') + ')')));
      sock.addEventListener('open', () => {
        openMs = round4(performance.now() - wsStart);
        for (const m of sub.messages) sock.send(m);
      });
      sock.addEventListener('message', (ev) => {
        const data = String(ev.data);
        let bars = [];
        try { bars = spec.parsers.candleMessage(JSON.parse(data)); } catch { /* ignore non-candle frames */ }
        if (bars.length > 0) {
          const firstDataMs = round4(performance.now() - wsStart);
          finish(resolve, { ok: true, openMs, firstDataMs, postOpenMs: round4(firstDataMs - openMs) });
          try { sock.close(); } catch { /* ignore close error */ }
        }
      });
    });
  } catch (e) {
    ws = { ok: false, ms: round4(performance.now() - wsStart), error: String(e?.message ?? e) };
  }
  return { venue, symbol, restUrl: restReq.url, wsUrl, rest, ws };
}

async function windowsCaption() {
  try {
    const { execFileSync } = await import('node:child_process');
    return execFileSync('powershell', ['-NoProfile', '-Command', '(Get-CimInstance Win32_OperatingSystem).Caption'], { encoding: 'utf8', timeout: 5000 }).trim();
  } catch { return os.type() + ' ' + os.release(); }
}

function mdTable(headers, rows) {
  const esc = (v) => String(v).replace(/\|/g, '\\|');
  return ['| ' + headers.join(' | ') + ' |', '| ' + headers.map(() => '---').join(' | ') + ' |',
    ...rows.map((r) => '| ' + r.map(esc).join(' | ') + ' |')].join('\n');
}
function fmtStat(s) {
  return s.p50.toFixed(3) + ' / ' + s.p95.toFixed(3) + ' / ' + s.p99.toFixed(3) + ' / ' + s.max.toFixed(3);
}

const args = new Set(process.argv.slice(2));
const singleArg = [...args].find((a) => a.startsWith('--single='));
const startedAt = new Date();
const hardware = {
  cpu: (os.cpus()[0]?.model ?? 'unknown').trim(),
  logicalCores: os.cpus().length,
  ramGiB: Math.round((os.totalmem() / 1024 ** 3) * 100) / 100,
  os: await windowsCaption(),
  osRelease: os.release(),
  arch: os.arch(),
  node: process.version,
};

let cases = [];
let defaultCoalesceCases = [];
let liveProbes = [];

const matrixOnly = args.has('--matrix-only') || args.has('--probes-only');
const priorReport = (matrixOnly || args.has('--probes-only')) ? JSON.parse(await fs.readFile(path.join(OUT_DIR, 'report.json'), 'utf8')) : null;

if (singleArg) {
  const [venue, tfId] = singleArg.slice('--single='.length).split(':');
  const coalesceMs = Number([...args].find((a) => a.startsWith('--coalesce='))?.split('=')[1] ?? '0');
  const iterations = Number([...args].find((a) => a.startsWith('--iters='))?.split('=')[1] ?? ITERATIONS);
  const c = await runCase(venue, tfId, coalesceMs, iterations);
  cases.push(c);
  console.log('SINGLE', JSON.stringify(c));
} else {
  if (!args.has('--probes-only')) {
  console.log('Matrix: coalesceMs=0, 25 warmup + 1000 measured iterations per (venue, timeframe)...');
  for (const venue of VENUES) {
    for (const tf of TIMEFRAMES) {
      const c = await runCase(venue, tf, 0, ITERATIONS);
      cases.push(c);
      console.log('  ' + venue.padEnd(11) + ' ' + tf.padEnd(3) + ' mode=' + c.mode.padEnd(6) +
        ' p50=' + c.totalMs.p50.toFixed(3) + 'ms p95=' + c.totalMs.p95.toFixed(3) +
        'ms render=' + c.renderFrameMs.p50.toFixed(3) + 'ms');
    }
  }
  } else { cases = priorReport.cases; }
  if (!matrixOnly) {
  console.log('App-default coalesceMs=16: 25 warmup + 1000 measured iterations for 1m across 7 venues...');
  for (const venue of VENUES) {
    const c = await runCase(venue, '1m', COALESCE_DEFAULT, ITERATIONS);
    defaultCoalesceCases.push(c);
    console.log('  ' + venue.padEnd(11) + ' 1m  coalesce=16 p50=' + c.totalMs.p50.toFixed(3) + 'ms p95=' + c.totalMs.p95.toFixed(3) + 'ms');
  }
  } else { defaultCoalesceCases = priorReport.defaultCoalesceCases; }
  console.log('Live probes (<= 4.5s each, all 7 venues in parallel)...');
  if (!matrixOnly || args.has('--refresh-probes') || args.has('--probes-only')) liveProbes = await Promise.all(VENUES.map(probeVenueLive));
  else liveProbes = priorReport.liveProbes;
  for (const p of liveProbes) console.log('  ' + p.venue.padEnd(11) + ' rest=' + (p.rest.ok ? p.rest.ms + 'ms' : 'ERR ' + p.rest.error) + ' ws=' + (p.ws.ok ? p.ws.firstDataMs + 'ms' : 'ERR ' + p.ws.error));
}

const report = {
  generatedUtc: startedAt.toISOString(),
  finishedUtc: new Date().toISOString(),
  hardware,
  commands: [
    'npx esbuild tests/chart/mock-canvas.ts --bundle --format=esm --platform=neutral --outfile=bench/latency/mock-canvas.mjs',
    'node bench/latency/baseline.mjs',
  ],
  sourceModules: [
    'dist/data/adapters/index.js', 'dist/data/adapters/support.js', 'dist/data/LiveFeed.js',
    'dist/data/series.js', 'dist/ui/live-bars.js', 'dist/chart/renderer.js', 'dist/chart/viewport.js',
    'bench/latency/mock-canvas.mjs (bundle of tests/chart/mock-canvas.ts)',
  ],
  measuredPath: 'WebSocket message delivered to renderer onSocketMessage -> BridgeVenueAdapter parsers (+ LiveBarAggregator) -> LiveFeed queueBar/coalesce/SeriesStore forming commit -> applyLiveBar -> controller viewport refresh (envelope clear + refitPrice) -> ChartRenderer.render (static + overlay) on MockDrawContext',
  excludedFromInProcess: [
    'Electron main-process WebSocket receive and net:socket:message IPC',
    'requestAnimationFrame scheduling and DOM/Canvas2D pixel rasterization/compositor',
    'UI shell status bar / watchlist / right panel DOM updates',
    'Indicator computation (no studies configured in baseline)',
  ],
  timeframes: TIMEFRAMES,
  unsupportedTimeframesNote: '1R is not a valid OChart timeframe id (src/data/timeframes.ts accepts T,s,m,h,D,W,M). 1W and 1M are included as range-like higher timeframes.',
  harnessNotes: [
    'For coalesceMs=0 (pure-work matrix), only setTimeout(fn,0) is substituted with setImmediate inside runCase to avoid Windows ~15.98ms timer-tick padding; real coalesceMs=16 uses native setTimeout.',
    'For timeframes with no venue-native REST history (1T on all 7 venues; 1s on bybit, coinbase, kraken, hyperliquid, deribit), a harness-side shim delegates LiveFeed.loadHistory to 1m REST history while streaming the real adapter trade-aggregation path.',
    'renderFrameMs measures ChartRenderer.render draw-call submission to MockDrawContext (58 ops/frame typical), not DOM Canvas2D rasterization or GPU/compositor presentation.',
  ],
  iterationsPerCase: ITERATIONS,
  warmupIterations: WARMUP,
  historyBars: HISTORY_COUNT,
  cases,
  defaultCoalesceCases,
  liveProbes,
};

await fs.writeFile(path.join(OUT_DIR, 'report.json'), JSON.stringify(report, null, 2) + '\n', 'utf8');
if (!singleArg) {
  const lines = [];
  lines.push('# OChart Electron + TS in-process latency baseline');
  lines.push('');
  lines.push('- Generated (UTC): ' + report.generatedUtc + ' (finished ' + report.finishedUtc + ')');
  lines.push('- Hardware: ' + hardware.cpu + ', ' + hardware.logicalCores + ' logical cores, ' + hardware.ramGiB + ' GiB RAM');
  lines.push('- OS: ' + hardware.os + ' (' + hardware.osRelease + ', ' + hardware.arch + '); Node ' + hardware.node);
  lines.push('- Commands (from `E:\\AI Vault\\OChart\\app`):');
  for (const cmd of report.commands) lines.push('  - `' + cmd + '`');
  lines.push('');
  lines.push('## What is measured');
  lines.push('');
  lines.push('t0 = the instant the raw fixture WebSocket JSON string is delivered to the renderer `onSocketMessage` listener (i.e. after main-process WebSocket receive and IPC). End = completion of `ChartRenderer.render` (static history layer + overlay) on the exact `MockDrawContext` from `tests/chart/mock-canvas.ts`.');
  lines.push('');
  lines.push('Path: `BridgeVenueAdapter` (JSON.parse + `spec.parsers.candleMessage`/`tradeMessage` + `LiveBarAggregator` where native interval != target) -> `LiveFeed.queueBar` / coalesce timer / `SeriesStore.upsertForming` -> `applyLiveBar` -> controller-equivalent `setBars` (`viewport.bars` copy, `EnvelopeCache.clear`, `refitPrice`) -> `ChartRenderer.render`.');
  lines.push('');
  lines.push('Excluded: Electron main-process WebSocket receive, `net:socket:message` IPC, `requestAnimationFrame` scheduling, real DOM Canvas2D rasterization/compositor, status-bar/watchlist DOM updates, indicator computation. Fixtures are the synthetic `fixtures/providers/<venue>/*` payloads (SIMBTC), with 500 fixture-derived history bars and close/volume/price varied per iteration so the forming bar always changes.');
  lines.push('');
  lines.push('All tables show **p50 / p95 / p99 / max in ms** over 25 warmup + 1000 measured iterations per cell.');
  lines.push('');
  lines.push('Windows timer granularity on this host: `setTimeout(fn, 0..8)` takes ~15.98 ms and `setTimeout(fn, 16)` ~30.8 ms. The pure-work matrix substitutes only 0 ms coalesce timers with `setImmediate` inside the harness to expose the CPU data path; the app-default `coalesceMs=16` table uses real native timers. `renderFrameMs` is draw-call submission to `MockDrawContext` (~58 ops/frame), not real Canvas2D rasterization or compositor presentation.');
  lines.push('');
  lines.push('## Matrix: pure in-process pipeline, coalesceMs=0 (app simulation without coalescing wait)');
  lines.push('');
  lines.push(mdTable(['Venue', 'TF', 'Path', 'Native', 'Total p50/p95/p99/max', 'Parse p50/p95/p99/max', 'Coalesce+commit p50/p95/p99/max', 'Render frame p50/p95/p99/max'],
    cases.map((c) => [c.venue, c.timeframe, c.mode, c.nativeInterval ?? '-', fmtStat(c.totalMs), fmtStat(c.parseMs), fmtStat(c.coalesceAndCommitMs), fmtStat(c.renderFrameMs)])));
  lines.push('');
  lines.push('## App default coalescing (`coalesceMs=16`), 1m, 1000 iterations per venue');
  lines.push('');
  lines.push(mdTable(['Venue', 'Total p50/p95/p99/max', 'Coalesce+commit p50/p95/p99/max', 'Render frame p50/p95/p99/max'],
    defaultCoalesceCases.map((c) => [c.venue, fmtStat(c.totalMs), fmtStat(c.coalesceAndCommitMs), fmtStat(c.renderFrameMs)])));
  lines.push('');
  lines.push('Each message is delivered alone and awaited, so the 16 ms coalescing timer is fully paid per message; under continuous live traffic the app batches multiple updates into one `flushPending` commit and defers the render to `requestAnimationFrame` (up to ~16.7 ms extra).');
  lines.push('');
  lines.push('## Live public keyless probes (read-only, <= 4.5s each)');
  lines.push('');
  lines.push('URLs come exclusively from `VENUE_SPECS` in `src/data/adapters/*.ts` with the default 1m symbol; no API keys. REST measures request start -> full response body; WS measures `new WebSocket()` -> first message whose `candleMessage` parser returns >= 1 bar.');
  lines.push('');
  lines.push(mdTable(['Venue', 'REST url', 'REST ms / bars', 'WS url', 'WS open ms', 'WS first candle ms', 'Error'],
    liveProbes.map((p) => [p.venue, p.restUrl, p.rest.ok ? p.rest.ms + ' (' + p.rest.parsedBars + ' bars, HTTP ' + p.rest.status + ')' : 'ERR ' + p.rest.error, p.wsUrl,
      p.ws.ok ? String(p.ws.openMs) : '-', p.ws.ok ? String(p.ws.firstDataMs) : '-', p.ws.ok ? '-' : ((!p.rest.ok ? 'REST: ' + p.rest.error + '; ' : '') + 'WS: ' + p.ws.error)])));
  lines.push('');
  lines.push('## Exchange -> screen estimate (NOT a full app measurement)');
  lines.push('');
  lines.push('Estimate = live WS first-candle latency + in-process pipeline p50 (coalesceMs=0) or p50 (coalesceMs=16), for 1m on each venue where the live probe succeeded. It excludes main-process IPC, rAF and compositor time, and assumes one candle message arrives at a time.');
  lines.push('');
  const c0 = Object.fromEntries(cases.filter((c) => c.timeframe === '1m').map((c) => [c.venue, c]));
  const c16 = Object.fromEntries(defaultCoalesceCases.map((c) => [c.venue, c]));
  lines.push(mdTable(['Venue', 'WS first candle ms', '+ pipeline p50 (coalesce=0)', 'Estimate ms', '+ pipeline p50 (coalesce=16)', 'Estimate ms'],
    liveProbes.map((p) => {
      if (!p.ws.ok) return [p.venue, 'n/a', '-', 'n/a', '-', 'n/a'];
      const a = c0[p.venue].totalMs.p50, b = c16[p.venue].totalMs.p50;
      return [p.venue, String(p.ws.firstDataMs), a.toFixed(3), (p.ws.firstDataMs + a).toFixed(3), b.toFixed(3), (p.ws.firstDataMs + b).toFixed(3)];
    })));
  lines.push('');
  lines.push('## What a true end-to-end app measurement requires');
  lines.push('');
  lines.push('1. Launch the packaged Electron app (`npm run package:win` / `release\\win-unpacked\\O-Chart.exe`) with a Playwright hook (`playwright.config.ts` + `@playwright/test` are already installed), configure each venue + 1m symbol in the UI, and instrument timestamps at: main-process `WebSocket` `message` event (`src/main/ipc.ts`), `net:socket:message` arrival in the preload/renderer, `LiveFeed` `onBar`, `commitLive`/`ChartControllerImpl.setBars`, and `requestAnimationFrame` completion / compositor frame presentation (e.g. Chromium tracing `devtools.timeline` `DrawFrame`/`PresentFrame`).');
  lines.push('2. Capture each venue over >= 1000 real messages and report both "message received -> screen" and "exchange -> screen", where the latter needs a monotonic clock shared between main and renderer (or `performance.timeOrigin`-aligned timestamps) and includes exchange-to-main network time.');
  lines.push('3. Add an opt-in debug-only timestamp hook (behind a build/env flag) or use Chromium DevTools Protocol tracing without modifying production behavior; baseline here deliberately avoids production instrumentation.');
  lines.push('');
  lines.push('Note: `1R` is not a timeframe accepted by `src/data/timeframes.ts` (`T`, `s`, `m`, `h`, `D`, `W`, `M`); `1W`/`1M` cover the range-like higher timeframes. Because `LiveFeed.start` requires REST history, for `1T` (all venues) and `1s` (bybit, coinbase, kraken, hyperliquid, deribit) the harness wraps the adapter with a 1m REST history shim while streaming the real venue trade-aggregation path.');
  lines.push('');
  await fs.writeFile(path.join(OUT_DIR, 'report.md'), lines.join('\n'), 'utf8');
}
console.log('DONE', singleArg ? 'single' : 'full');