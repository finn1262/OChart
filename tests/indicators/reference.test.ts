import { describe, expect, it } from 'vitest';
import type { Bar, Plot } from '../../src/shared/types.js';
import { BUILTIN_EXECUTORS, builtinPlugins } from '../../src/indicators/builtins.js';
import * as ref from './reference-impl.js';

function compute(id: string, bars: readonly Bar[], inputs: Record<string, number | boolean | string> = {}): readonly Plot[] {
  const executor = BUILTIN_EXECUTORS.find((candidate) => candidate.plugin.id === id);
  if (!executor) throw new Error(`Missing built-in ${id}`);
  return executor.compute(bars, inputs).plots;
}

function plot(id: string, bars: readonly Bar[], plotId: string, inputs: Record<string, number | boolean | string> = {}): Plot {
  const plots = compute(id, bars, inputs);
  const found = plots.find((candidate) => candidate.id === plotId);
  if (!found) throw new Error(`Missing plot ${id}.${plotId}; have ${plots.map((p) => p.id).join(',')}`);
  return found;
}

/** Strict comparison: nulls must align; finite numbers within 1e-8 relative (1e-10 absolute floor). */
function expectSeries(actual: readonly (number | null)[] | undefined, expected: readonly (number | null)[], label: string, rel = 1e-8): void {
  expect(actual, `${label}: missing series`).toBeDefined();
  const values = actual as readonly (number | null)[];
  expect(values.length, `${label}: length`).toBe(expected.length);
  for (let i = 0; i < expected.length; i++) {
    const a = values[i];
    const e = expected[i];
    const aFinite = typeof a === 'number' && Number.isFinite(a);
    if (e === null || e === undefined) {
      expect(aFinite, `${label}[${i}] expected null, got ${String(a)}`).toBe(false);
      continue;
    }
    expect(aFinite, `${label}[${i}] expected ${e}, got ${String(a)}`).toBe(true);
    const av = a as number;
    const tolerance = Math.max(1e-10, rel * Math.max(Math.abs(av), Math.abs(e)));
    expect(Math.abs(av - e), `${label}[${i}]: ${av} vs ${e}`).toBeLessThanOrEqual(tolerance);
  }
}

/** Deterministic pseudo-random OHLCV series (no real venue data). */
function seededBars(count: number, seed = 20270102, stepMs = 3_600_000): Bar[] {
  let state = seed >>> 0;
  const next = (): number => {
    state = (Math.imul(state, 1664525) + 1013904223) >>> 0;
    return state / 0x1_0000_0000;
  };
  const bars: Bar[] = [];
  let close = 100;
  for (let i = 0; i < count; i++) {
    const prevClose = close;
    const drift = (next() - 0.47) * 2.4 + Math.sin(i / 11) * 0.6;
    close = Math.max(5, Number((prevClose + drift).toFixed(4)));
    const open = Number((prevClose + (next() - 0.5) * 0.4).toFixed(4));
    const high = Number((Math.max(open, close) + next() * 1.3).toFixed(4));
    const low = Number((Math.min(open, close) - next() * 1.3).toFixed(4));
    const volume = i % 17 === 0 ? 0 : Math.round(100 + next() * 900);
    bars.push({ time: 1_800_000_000_000 + i * stepMs, open, high, low, close, volume });
  }
  return bars;
}

const bars160 = seededBars(160);
const closeSeries = bars160.map((b) => b.close);

describe('independent reference verification (default inputs, 160 synthetic bars)', () => {
  it('sma, ema, wma, hma match direct formulas', () => {
    expectSeries(plot('sma', bars160, 'sma').values, ref.refSMA(closeSeries, 20), 'sma');
    expectSeries(plot('ema', bars160, 'ema').values, ref.refEMA(closeSeries, 20), 'ema');
    expectSeries(plot('wma', bars160, 'wma').values, ref.refWMA(closeSeries, 20), 'wma');
    expectSeries(plot('hma', bars160, 'hma').values, ref.refHMA(closeSeries, 20), 'hma');
  });

  it('vwap, session-vwap and vwma match direct formulas', () => {
    expectSeries(plot('vwap', bars160, 'vwap').values, ref.refVWAP(bars160), 'vwap');
    expectSeries(plot('session-vwap', bars160, 'session-vwap').values, ref.refSessionVWAP(bars160), 'session-vwap');
    expectSeries(plot('vwma', bars160, 'vwma').values, ref.refVWMA(bars160, 20), 'vwma');
  });

  it('bollinger, keltner and donchian match direct formulas', () => {
    const bb = ref.refBollinger(closeSeries, 20, 2);
    expectSeries(plot('bollinger', bars160, 'bollinger-basis').values, bb.basis, 'bollinger-basis');
    const bollBand = plot('bollinger', bars160, 'bollinger-band');
    expectSeries(bollBand.values, bb.upper, 'bollinger-upper');
    expectSeries(bollBand.values2, bb.lower, 'bollinger-lower');
    expect(bollBand.kind).toBe('band');

    const kc = ref.refKeltner(bars160, 20, 2, 10);
    expectSeries(plot('keltner', bars160, 'keltner-basis').values, kc.basis, 'keltner-basis');
    const kBands = plot('keltner', bars160, 'keltner-band');
    expect(kBands.kind).toBe('band');
    expectSeries(kBands.values, kc.upper, 'keltner-upper');
    expectSeries(kBands.values2, kc.lower, 'keltner-lower');

    const dc = ref.refDonchian(bars160, 20);
    const dBand = plot('donchian', bars160, 'donchian-band');
    expect(dBand.kind).toBe('band');
    expectSeries(dBand.values, dc.upper, 'donchian-upper');
    expectSeries(dBand.values2, dc.lower, 'donchian-lower');
    expectSeries(plot('donchian', bars160, 'donchian-middle').values, dc.middle, 'donchian-middle');
  });

  it('supertrend matches the reference state machine and never shows both directions on one bar', () => {
    const st = ref.refSuperTrend(bars160, 10, 3);
    const upPlot = plot('supertrend', bars160, 'supertrend-up');
    const downPlot = plot('supertrend', bars160, 'supertrend-down');
    expectSeries(upPlot.values, st.up, 'supertrend-up');
    expectSeries(downPlot.values, st.down, 'supertrend-down');
    for (let i = 0; i < bars160.length; i++) {
      expect(upPlot.values[i] !== null && downPlot.values[i] !== null).toBe(false);
    }
    expect(upPlot.values.some((v) => v !== null)).toBe(true);
    expect(downPlot.values.some((v) => v !== null)).toBe(true);
  });

  it('ichimoku matches reference conversion/base/Senkou spans with forward displacement', () => {
    const ich = ref.refIchimoku(bars160, 9, 26, 52, 26);
    expectSeries(plot('ichimoku', bars160, 'ichimoku-conversion').values, ich.conversion, 'ichimoku-conversion');
    expectSeries(plot('ichimoku', bars160, 'ichimoku-base').values, ich.base, 'ichimoku-base');
    const cloud = plot('ichimoku', bars160, 'ichimoku-cloud');
    expect(cloud.kind).toBe('band');
    expectSeries(cloud.values, ich.spanA, 'ichimoku-spanA');
    expectSeries(cloud.values2, ich.spanB, 'ichimoku-spanB');
    // Displacement: cloud at index i only depends on bars up to i - displacement.
    expect(cloud.values[25]).toBeNull();
    expect(cloud.values[26 + 51]).not.toBeNull();
  });

  it('rsi, macd and stochastic match reference implementations', () => {
    expectSeries(plot('rsi', bars160, 'rsi').values, ref.refRSI(closeSeries, 14), 'rsi');
    const macd = ref.refMACD(closeSeries, 12, 26, 9);
    expectSeries(plot('macd', bars160, 'macd').values, macd.macd, 'macd');
    expectSeries(plot('macd', bars160, 'macd-signal').values, macd.signal, 'macd-signal');
    expectSeries(plot('macd', bars160, 'macd-histogram').values, macd.hist, 'macd-histogram');
    const stoch = ref.refStochastic(bars160, 14, 3);
    expectSeries(plot('stochastic', bars160, 'stochastic-k').values, stoch.k, 'stochastic-k');
    expectSeries(plot('stochastic', bars160, 'stochastic-d').values, stoch.d, 'stochastic-d');
  });

  it('stoch-rsi, cci, williams-r and roc match reference implementations', () => {
    const sr = ref.refStochRsi(closeSeries, 14, 14, 3, 3);
    expectSeries(plot('stoch-rsi', bars160, 'stoch-rsi-k').values, sr.k, 'stoch-rsi-k');
    expectSeries(plot('stoch-rsi', bars160, 'stoch-rsi-d').values, sr.d, 'stoch-rsi-d');
    expectSeries(plot('cci', bars160, 'cci').values, ref.refCCI(bars160, 20), 'cci');
    expectSeries(plot('williams-r', bars160, 'williams-r').values, ref.refWilliamsR(bars160, 14), 'williams-r');
    expectSeries(plot('roc', bars160, 'roc').values, ref.refROC(closeSeries, 9), 'roc');
  });

  it('adx/dmi, atr, obv, mfi and volume match reference implementations', () => {
    const adx = ref.refADX(bars160, 14, 14);
    expectSeries(plot('adx', bars160, 'adx').values, adx.adx, 'adx');
    expectSeries(plot('adx', bars160, 'adx-plus-di').values, adx.plusDi, 'adx-plus-di');
    expectSeries(plot('adx', bars160, 'adx-minus-di').values, adx.minusDi, 'adx-minus-di');
    expectSeries(plot('atr', bars160, 'atr').values, ref.refATR(bars160, 14), 'atr');
    expectSeries(plot('obv', bars160, 'obv').values, ref.refOBV(bars160), 'obv');
    expectSeries(plot('mfi', bars160, 'mfi').values, ref.refMFI(bars160, 14), 'mfi');
    const vol = ref.refVolume(bars160);
    expectSeries(plot('volume', bars160, 'volume-up').values, vol.up, 'volume-up');
    expectSeries(plot('volume', bars160, 'volume-down').values, vol.down, 'volume-down');
  });

  it('non-default inputs still match reference implementations', () => {
    const inputs = { period: 7, kPeriod: 5, dPeriod: 4, fast: 5, slow: 13, signal: 4 };
    expectSeries(plot('sma', bars160, 'sma', inputs).values, ref.refSMA(closeSeries, 7), 'sma7');
    expectSeries(plot('ema', bars160, 'ema', inputs).values, ref.refEMA(closeSeries, 7), 'ema7');
    expectSeries(plot('wma', bars160, 'wma', inputs).values, ref.refWMA(closeSeries, 7), 'wma7');
    expectSeries(plot('hma', bars160, 'hma', inputs).values, ref.refHMA(closeSeries, 7), 'hma7');
    expectSeries(plot('vwma', bars160, 'vwma', inputs).values, ref.refVWMA(bars160, 7), 'vwma7');
    const bb = ref.refBollinger(closeSeries, 7, 2.5);
    const boll = compute('bollinger', bars160, { period: 7, stdDev: 2.5 });
    expectSeries(boll.find((p) => p.id === 'bollinger-basis')?.values, bb.basis, 'bb7-basis');
    expectSeries(boll.find((p) => p.id === 'bollinger-band')?.values, bb.upper, 'bb7-upper');
    expectSeries(boll.find((p) => p.id === 'bollinger-band')?.values2, bb.lower, 'bb7-lower');
    const kc = ref.refKeltner(bars160, 7, 1.5, 5);
    const kelt = compute('keltner', bars160, { period: 7, multiplier: 1.5, atrPeriod: 5 });
    expectSeries(kelt.find((p) => p.id === 'keltner-band')?.values, kc.upper, 'kc7-upper');
    expectSeries(kelt.find((p) => p.id === 'keltner-band')?.values2, kc.lower, 'kc7-lower');
    const dc = ref.refDonchian(bars160, 7);
    const don = compute('donchian', bars160, { period: 7 });
    expectSeries(don.find((p) => p.id === 'donchian-band')?.values, dc.upper, 'dc7-upper');
    expectSeries(don.find((p) => p.id === 'donchian-band')?.values2, dc.lower, 'dc7-lower');
    const st = ref.refSuperTrend(bars160, 4, 1.8);
    const sup = compute('supertrend', bars160, { atrPeriod: 4, multiplier: 1.8 });
    expectSeries(sup.find((p) => p.id === 'supertrend-up')?.values, st.up, 'st4-up');
    expectSeries(sup.find((p) => p.id === 'supertrend-down')?.values, st.down, 'st4-down');
    const ich = ref.refIchimoku(bars160, 5, 11, 21, 8);
    const ichPlots = compute('ichimoku', bars160, { conversionPeriod: 5, basePeriod: 11, spanBPeriod: 21, displacement: 8 });
    expectSeries(ichPlots.find((p) => p.id === 'ichimoku-conversion')?.values, ich.conversion, 'ich5-conv');
    expectSeries(ichPlots.find((p) => p.id === 'ichimoku-cloud')?.values, ich.spanA, 'ich5-spanA');
    expectSeries(ichPlots.find((p) => p.id === 'ichimoku-cloud')?.values2, ich.spanB, 'ich5-spanB');
    expectSeries(plot('rsi', bars160, 'rsi', inputs).values, ref.refRSI(closeSeries, 7), 'rsi7');
    const macd = ref.refMACD(closeSeries, 5, 13, 4);
    expectSeries(plot('macd', bars160, 'macd', inputs).values, macd.macd, 'macd5');
    expectSeries(plot('macd', bars160, 'macd-signal', inputs).values, macd.signal, 'macd5-signal');
    expectSeries(plot('macd', bars160, 'macd-histogram', inputs).values, macd.hist, 'macd5-hist');
    const stoch = ref.refStochastic(bars160, 5, 4);
    expectSeries(plot('stochastic', bars160, 'stochastic-k', inputs).values, stoch.k, 'stoch5-k');
    expectSeries(plot('stochastic', bars160, 'stochastic-d', inputs).values, stoch.d, 'stoch5-d');
    const sr = ref.refStochRsi(closeSeries, 7, 9, 2, 4);
    const srInputs = { rsiPeriod: 7, stochPeriod: 9, kSmooth: 2, dSmooth: 4 };
    expectSeries(plot('stoch-rsi', bars160, 'stoch-rsi-k', srInputs).values, sr.k, 'stochrsi-k');
    expectSeries(plot('stoch-rsi', bars160, 'stoch-rsi-d', srInputs).values, sr.d, 'stochrsi-d');
    expectSeries(plot('cci', bars160, 'cci', inputs).values, ref.refCCI(bars160, 7), 'cci7');
    expectSeries(plot('williams-r', bars160, 'williams-r', inputs).values, ref.refWilliamsR(bars160, 7), 'willr7');
    expectSeries(plot('roc', bars160, 'roc', inputs).values, ref.refROC(closeSeries, 7), 'roc7');
    const adx = ref.refADX(bars160, 7, 5);
    const adxInputs = { diLength: 7, adxSmoothing: 5 };
    expectSeries(plot('adx', bars160, 'adx', adxInputs).values, adx.adx, 'adx7');
    expectSeries(plot('adx', bars160, 'adx-plus-di', adxInputs).values, adx.plusDi, 'adx7-plus');
    expectSeries(plot('adx', bars160, 'adx-minus-di', adxInputs).values, adx.minusDi, 'adx7-minus');
    expectSeries(plot('atr', bars160, 'atr', inputs).values, ref.refATR(bars160, 7), 'atr7');
    expectSeries(plot('mfi', bars160, 'mfi', inputs).values, ref.refMFI(bars160, 7), 'mfi7');
  });
});

describe('known vectors and analytic examples', () => {
  const bar = (i: number, close: number, volume = 10, high = close + 1, low = close - 1, open = close): Bar => ({
    time: 1_700_000_000_000 + i * 60_000, open, high, low, close, volume,
  });

  it('WMA(3) weights 1,2,3 over closes 1..6', () => {
    const bars = [1, 2, 3, 4, 5, 6].map((c, i) => bar(i, c));
    // i=2: (1*1+2*2+3*3)/6 = 14/6; i=3: (1*2+2*3+3*4)/6 = 20/6
    expectSeries(compute('wma', bars, { period: 3 })[0]?.values, [null, null, 14 / 6, 20 / 6, 26 / 6, 32 / 6], 'wma3');
  });

  it('HMA(4) on linear closes agrees with the two-stage WMA formula', () => {
    const closes = [1, 2, 3, 4, 5, 6, 7, 8, 9, 10];
    const bars = closes.map((c, i) => bar(i, c));
    expectSeries(compute('hma', bars, { period: 4 })[0]?.values, ref.refHMA(closes, 4), 'hma4');
    // WMA(2) at i=4 (closes 3,4) = (3+8)/3 = 11/3; WMA(4) = (1+4+9+16)/10 = 3;
    // diff = 22/3 - 3 = 13/3. diff at i=5: 2*(4+10)/3 - (2+6+12+20)/10 = 28/3 - 4 = 16/3.
    // HMA(4) at i=5 = WMA(diff,2) = (13/3 + 2*16/3)/3 = 45/9 = 5.
    // For a linear series WMA(n) at i equals i+1 - (n-1)/2: WMA(2) = i + 1/3, WMA(4) = i.
    // diff[i] = 2*(i + 1/3) - i = i + 2/3; HMA(4) = WMA(diff, 2) at i = i + 1 = close[i]
    // (zero lag on linear data): HMA[4] = 5, HMA[5] = 6, HMA[6] = 7.
    const hma = compute('hma', bars, { period: 4 })[0]?.values ?? [];
    expect(hma[1]).toBeNull();
    expect(hma[3]).toBeNull();
    expect(hma[4] as number).toBeCloseTo(5, 12);
    expect(hma[5] as number).toBeCloseTo(6, 12);
    expect(hma[6] as number).toBeCloseTo(7, 12);
  });

  it('Bollinger Bands over [2,4,4,4,5,5,7,9] give basis 5 and population std dev 2', () => {
    const closes = [2, 4, 4, 4, 5, 5, 7, 9];
    const bars = closes.map((c, i) => bar(i, c));
    const plots = compute('bollinger', bars, { period: 8, stdDev: 1 });
    const band = plots.find((p) => p.id === 'bollinger-band');
    expect(plots.find((p) => p.id === 'bollinger-basis')?.values[7]).toBeCloseTo(5, 12);
    expect(band?.values[7]).toBeCloseTo(7, 12);
    expect(band?.values2?.[7]).toBeCloseTo(3, 12);
  });

  it('Wilder RSI(14) on the StockCharts example closes yields 70.464135 at bar 14', () => {
    const closes = [
      44.34, 44.09, 44.15, 43.61, 44.33, 44.83, 45.10, 45.42, 45.84, 46.08, 45.89, 46.03, 45.61, 46.28,
      46.28, 46.00, 46.03, 46.41, 46.22, 45.64, 46.21, 46.25, 45.71, 46.45, 45.78, 45.35, 44.03, 44.18,
      44.22, 44.57, 43.42, 42.66, 43.13,
    ];
    const bars = closes.map((c, i) => bar(i, c));
    const rsi = compute('rsi', bars, { period: 14 })[0]?.values ?? [];
    // Exact value from the first 14 average gain 3.34/14 and average loss 1.40/14:
    // RS = 3.34/1.40 = 2.385714..., RSI = 100 - 100 / (1 + RS) = 70.464135...
    expect(rsi[13]).toBeNull();
    expect(rsi[14] as number).toBeCloseTo(100 - 100 / (1 + 3.34 / 1.40), 9);
    expect(rsi[14] as number).toBeCloseTo(70.46413502109705, 9);
    expectSeries(rsi, ref.refRSI(closes, 14), 'rsi-stockcharts');
  });

  it('CCI on typical prices 1,2,3 gives 100', () => {
    const bars = [1, 2, 3].map((v, i) => ({ time: 1_700_000_000_000 + i * 60_000, open: v, high: v, low: v, close: v, volume: 10 }));
    expect(compute('cci', bars, { period: 3 })[0]?.values[2] as number).toBeCloseTo(100, 9);
  });

  it('Williams %R on highs 10,11,12 / lows 8,9,10 with close 11 gives -25', () => {
    const bars = [
      bar(0, 9, 10, 10, 8), bar(1, 10, 10, 11, 9), bar(2, 11, 10, 12, 10),
    ];
    expect(compute('williams-r', bars, { period: 3 })[0]?.values[2] as number).toBeCloseTo(-25, 12);
  });

  it('ROC(2) on closes 10,12,15,9 gives 50% and -25%', () => {
    const bars = [10, 12, 15, 9].map((c, i) => bar(i, c));
    // i=2: (15-10)/10 = 50%; i=3: (9-12)/12 = -25%.
    expectSeries(compute('roc', bars, { period: 2 })[0]?.values, [null, null, 50, -25], 'roc2');
  });

  it('OBV adds volume on up closes, subtracts on down closes and ignores unchanged closes', () => {
    const closes = [10, 10, 11, 9, 9];
    const volumes = [100, 200, 300, 400, 500];
    const bars = closes.map((c, i) => bar(i, c, volumes[i] as number));
    expectSeries(compute('obv', bars)[0]?.values, [0, 0, 300, -100, -100], 'obv');
  });

  it('MFI(2) on typical prices 10,11,10,12 with volumes 100,200,300,400', () => {
    const tp = [10, 11, 10, 12];
    const volumes = [100, 200, 300, 400];
    const bars = tp.map((v, i) => ({ time: 1_700_000_000_000 + i * 60_000, open: v, high: v, low: v, close: v, volume: volumes[i] as number }));
    const mfi = compute('mfi', bars, { period: 2 })[0]?.values ?? [];
    expect(mfi[1]).toBeNull();
    // flows: +2200, -3000, +4800
    expect(mfi[2] as number).toBeCloseTo((100 * 2200) / (2200 + 3000), 9);
    expect(mfi[3] as number).toBeCloseTo((100 * 4800) / (4800 + 3000), 9);
  });

  it('Donchian(3) uses highest high / lowest low including the current bar', () => {
    const highs = [10, 12, 11, 15];
    const lows = [8, 9, 7, 10];
    const bars = highs.map((h, i) => ({ time: 1_700_000_000_000 + i * 60_000, open: 9, high: h, low: lows[i] as number, close: 10, volume: 10 }));
    const plots = compute('donchian', bars, { period: 3 });
    const band = plots.find((p) => p.id === 'donchian-band');
    expectSeries(band?.values, [null, null, 12, 15], 'dc-upper');
    expectSeries(band?.values2, [null, null, 7, 7], 'dc-lower');
    expectSeries(plots.find((p) => p.id === 'donchian-middle')?.values, [null, null, 9.5, 11], 'dc-mid');
  });

  it('Session VWAP resets at each UTC day boundary', () => {
    const day = 86_400_000;
    const start = Date.UTC(2027, 0, 1, 23, 30, 0);
    const bars: Bar[] = [
      { time: start, open: 10, high: 11, low: 9, close: 10, volume: 2 },          // tp 10
      { time: start + 10 * 60_000, open: 20, high: 21, low: 19, close: 20, volume: 2 }, // tp 20 * 2
      { time: start + 20 * 60_000, open: 30, high: 31, low: 29, close: 30, volume: 6 }, // tp 30 * 6
      { time: start + 20 * 60_000 + day, open: 50, high: 51, low: 49, close: 50, volume: 1 }, // new day, tp 50
    ];
    const session = compute('session-vwap', bars)[0]?.values ?? [];
    const cumulative = compute('vwap', bars)[0]?.values ?? [];
    // Session: day1 weighted mean = (20 + 40 + 180) / 10 = 24; day2 restarts at 50.
    expect(session[0] as number).toBeCloseTo(10, 12);
    expect(session[1] as number).toBeCloseTo(15, 12);
    expect(session[2] as number).toBeCloseTo(24, 12);
    expect(session[3] as number).toBeCloseTo(50, 12);
    // Cumulative VWAP keeps day 1 history: (240 + 50) / 11 = 26.3636...
    expect(cumulative[3] as number).toBeCloseTo(290 / 11, 12);
  });

  it('SuperTrend flips to the down line on a crash and back up on a recovery', () => {
    const bars: Bar[] = [];
    let price = 100;
    for (let i = 0; i < 30; i++) {
      const up = i < 20;
      price += up ? 0.8 : (i < 25 ? -6 : 4);
      bars.push({ time: 1_700_000_000_000 + i * 60_000, open: price - 0.5, high: price + 1, low: price - 1, close: price, volume: 10 });
    }
    const plots = compute('supertrend', bars, { atrPeriod: 5, multiplier: 2 });
    const upValues = plots.find((p) => p.id === 'supertrend-up')?.values ?? [];
    const downValues = plots.find((p) => p.id === 'supertrend-down')?.values ?? [];
    expect(upValues.slice(5, 20).every((v) => v !== null)).toBe(true);
    expect(downValues.slice(21, 25).some((v) => v !== null)).toBe(true);
    expect(upValues.slice(27).some((v) => v !== null)).toBe(true);
    // Down-line values sit above price while falling; up-line values sit below price while rising.
    for (let i = 21; i < 25; i++) {
      if (downValues[i] !== null) expect(downValues[i] as number).toBeGreaterThan(bars[i]?.close as number);
    }
  });

  it('ADX/DMI returns zeros for flat bars and separates DI lines for steady trends', () => {
    const flat: Bar[] = Array.from({ length: 60 }, (_, i) => ({
      time: 1_700_000_000_000 + i * 60_000, open: 100, high: 100, low: 100, close: 100, volume: 10,
    }));
    const flatAdx = compute('adx', flat, { diLength: 14, adxSmoothing: 14 });
    expect(flatAdx.find((p) => p.id === 'adx')?.values[40]).toBe(0);
    expect(flatAdx.find((p) => p.id === 'adx-plus-di')?.values[40]).toBe(0);
    expect(flatAdx.find((p) => p.id === 'adx-minus-di')?.values[40]).toBe(0);

    const upBars: Bar[] = Array.from({ length: 80 }, (_, i) => {
      const c = 100 + i * 1.5;
      return { time: 1_700_000_000_000 + i * 60_000, open: c - 1, high: c + 1.2, low: c - 1.6, close: c, volume: 10 };
    });
    const upPlots = compute('adx', upBars, { diLength: 14, adxSmoothing: 14 });
    const plus = upPlots.find((p) => p.id === 'adx-plus-di')?.values[60] as number;
    const minus = upPlots.find((p) => p.id === 'adx-minus-di')?.values[60] as number;
    const adx = upPlots.find((p) => p.id === 'adx')?.values[60] as number;
    expect(plus).toBeGreaterThan(minus);
    expect(adx).toBeGreaterThan(25);

    const downBars: Bar[] = Array.from({ length: 80 }, (_, i) => {
      const c = 300 - i * 1.5;
      return { time: 1_700_000_000_000 + i * 60_000, open: c + 1, high: c + 1.6, low: c - 1.2, close: c, volume: 10 };
    });
    const downPlots = compute('adx', downBars, { diLength: 14, adxSmoothing: 14 });
    expect(downPlots.find((p) => p.id === 'adx-minus-di')?.values[60] as number)
      .toBeGreaterThan(downPlots.find((p) => p.id === 'adx-plus-di')?.values[60] as number);
    // No lookahead: ADX only becomes defined after diLength + adxSmoothing - 1 bars.
    expect(upPlots.find((p) => p.id === 'adx')?.values[26]).toBeNull();
    expect(upPlots.find((p) => p.id === 'adx')?.values[27]).not.toBeNull();
  });

  it('Keltner with multiplier 0 collapses bands onto the EMA basis', () => {
    const plots = compute('keltner', bars160, { period: 20, multiplier: 0.000001, atrPeriod: 10 });
    const basis = plots.find((p) => p.id === 'keltner-basis')?.values ?? [];
    const band = plots.find((p) => p.id === 'keltner-band');
    for (let i = 0; i < bars160.length; i++) {
      if (basis[i] === null) expect(band?.values[i]).toBeNull();
      else expect(Math.abs((band?.values[i] as number) - (basis[i] as number))).toBeLessThan(1e-3);
    }
  });

  it('MACD collapses to zero on a constant close series', () => {
    const flat = Array.from({ length: 80 }, (_, i) => bar(i, 50));
    const macd = compute('macd', flat);
    for (const p of macd) {
      for (const v of p.values) {
        if (v !== null) expect(Math.abs(v)).toBeLessThan(1e-9);
      }
    }
  });
});

describe('warmup first-defined indexes match docs/INDICATORS.md', () => {
  const firstDefined = (values: readonly (number | null)[]): number => values.findIndex((v) => v !== null);
  const first = (id: string, plotId: string, key: 'values' | 'values2' = 'values'): number => {
    const p = plot(id, bars160, plotId);
    return firstDefined((key === 'values2' ? p.values2 : p.values) ?? []);
  };
  it('matches the documented warmup column for every default-input study', () => {
    expect(first('sma', 'sma')).toBe(19);
    expect(first('ema', 'ema')).toBe(19);
    expect(first('wma', 'wma')).toBe(19);
    expect(first('hma', 'hma')).toBe(22);
    expect(first('vwma', 'vwma')).toBe(19);
    // Fixture bar 0 has zero volume, so cumulative VWAP is null there and starts at bar 1;
    // with a traded first bar both VWAPs are defined immediately.
    expect(first('vwap', 'vwap')).toBe(1);
    expect(first('session-vwap', 'session-vwap')).toBe(1);
    const tradedFirst = bars160.map((b, i) => (i === 0 ? { ...b, volume: 10 } : b));
    expect(firstDefined(plot('vwap', tradedFirst, 'vwap').values)).toBe(0);
    expect(firstDefined(plot('session-vwap', tradedFirst, 'session-vwap').values)).toBe(0);
    expect(first('bollinger', 'bollinger-basis')).toBe(19);
    expect(first('bollinger', 'bollinger-band')).toBe(19);
    expect(first('keltner', 'keltner-basis')).toBe(19);
    expect(first('keltner', 'keltner-band')).toBe(19);
    expect(first('donchian', 'donchian-band')).toBe(19);
    expect(first('donchian', 'donchian-middle')).toBe(19);
    expect(first('supertrend', 'supertrend-up')).toBe(9);
    expect(first('ichimoku', 'ichimoku-conversion')).toBe(8);
    expect(first('ichimoku', 'ichimoku-base')).toBe(25);
    expect(first('ichimoku', 'ichimoku-cloud')).toBe(51);
    expect(first('ichimoku', 'ichimoku-cloud', 'values2')).toBe(77);
    expect(first('rsi', 'rsi')).toBe(14);
    expect(first('macd', 'macd')).toBe(25);
    expect(first('macd', 'macd-signal')).toBe(33);
    expect(first('macd', 'macd-histogram')).toBe(33);
    expect(first('stochastic', 'stochastic-k')).toBe(13);
    expect(first('stochastic', 'stochastic-d')).toBe(15);
    expect(first('stoch-rsi', 'stoch-rsi-k')).toBe(29);
    expect(first('stoch-rsi', 'stoch-rsi-d')).toBe(31);
    expect(first('cci', 'cci')).toBe(19);
    expect(first('williams-r', 'williams-r')).toBe(13);
    expect(first('roc', 'roc')).toBe(9);
    expect(first('adx', 'adx-plus-di')).toBe(14);
    expect(first('adx', 'adx-minus-di')).toBe(14);
    expect(first('adx', 'adx')).toBe(27);
    expect(first('atr', 'atr')).toBe(13);
    expect(first('obv', 'obv')).toBe(0);
    expect(first('mfi', 'mfi')).toBe(14);
    const volumePlots = compute('volume', bars160);
    expect(Math.min(...volumePlots.map((p) => firstDefined(p.values)))).toBe(0);
  });
});

describe('edge cases: warmup, flat windows, zero volume, zero division, invalid bars', () => {
  it('empty and single-bar inputs never throw and stay index aligned', () => {
    for (const plugin of builtinPlugins()) {
      for (const bars of [[] as Bar[], [seededBars(1)[0] as Bar]]) {
        const plots = compute(plugin.id, bars);
        expect(plots.length, plugin.id).toBeGreaterThan(0);
        for (const p of plots) {
          expect(p.values.length, `${plugin.id}.${p.id}`).toBe(bars.length);
          if (p.values2) expect(p.values2.length, `${plugin.id}.${p.id}.values2`).toBe(bars.length);
          expect(new Set(plots.map((candidate) => candidate.id)).size).toBe(plots.length);
        }
      }
    }
  });

  it('flat constant bars give finite neutral values and never NaN/Infinity', () => {
    const flat: Bar[] = Array.from({ length: 80 }, (_, i) => ({
      time: 1_700_000_000_000 + i * 60_000, open: 100, high: 100, low: 100, close: 100, volume: 10,
    }));
    for (const plugin of builtinPlugins()) {
      const plots = compute(plugin.id, flat);
      for (const p of plots) {
        for (const series of [p.values, p.values2 ?? []]) {
          for (const v of series) {
            if (v !== null) expect(Number.isFinite(v), `${plugin.id}.${p.id} finite`).toBe(true);
          }
        }
      }
    }
    const at = (id: string, plotId: string, index: number): number | null =>
      (plot(id, flat, plotId).values[index] ?? null);
    expect(at('stochastic', 'stochastic-k', 40)).toBe(50);
    expect(at('stoch-rsi', 'stoch-rsi-k', 60)).toBe(50);
    expect(at('williams-r', 'williams-r', 40)).toBe(-50);
    expect(at('cci', 'cci', 40)).toBe(0);
    expect(at('mfi', 'mfi', 40)).toBe(50);
    expect(at('rsi', 'rsi', 40)).toBe(50);
    expect(at('roc', 'roc', 40)).toBe(0);
    expect(at('obv', 'obv', 40)).toBe(0);
    expect(at('atr', 'atr', 40)).toBe(0);
    expect(at('adx', 'adx', 60)).toBe(0);
    expect(at('bollinger', 'bollinger-band', 40)).toBe(100);
    expect(plot('bollinger', flat, 'bollinger-band').values2?.[40]).toBe(100);
    expect(at('keltner', 'keltner-band', 40)).toBe(100);
    expect(at('donchian', 'donchian-band', 40)).toBe(100);
    expect(plot('donchian', flat, 'donchian-band').values2?.[40]).toBe(100);
    expect(at('ichimoku', 'ichimoku-conversion', 40)).toBe(100);
    expect(at('vwap', 'vwap', 40)).toBe(100);
    expect(at('session-vwap', 'session-vwap', 40)).toBe(100);
    expect(at('vwma', 'vwma', 40)).toBe(100);
    expect(at('supertrend', 'supertrend-up', 40)).toBe(100);
  });

  it('zero volume yields null for volume-weighted means and neutral MFI', () => {
    const bars: Bar[] = Array.from({ length: 60 }, (_, i) => ({
      time: 1_700_000_000_000 + i * 60_000, open: 10 + i, high: 11 + i, low: 9 + i, close: 10.5 + i, volume: 0,
    }));
    expect(plot('vwap', bars, 'vwap').values.every((v) => v === null)).toBe(true);
    expect(plot('session-vwap', bars, 'session-vwap').values.every((v) => v === null)).toBe(true);
    expect(plot('vwma', bars, 'vwma').values.every((v) => v === null)).toBe(true);
    expect(plot('mfi', bars, 'mfi').values.slice(14).every((v) => v === 50)).toBe(true);
    expect(plot('obv', bars, 'obv').values.slice(0, 10).every((v) => v === 0)).toBe(true);
  });

  it('insufficient bars stay null during warmup for every study', () => {
    const short = seededBars(3);
    expect(plot('sma', short, 'sma').values.every((v) => v === null)).toBe(true);
    expect(plot('rsi', short, 'rsi').values.every((v) => v === null)).toBe(true);
    expect(plot('adx', short, 'adx').values.every((v) => v === null)).toBe(true);
    expect(plot('ichimoku', short, 'ichimoku-cloud').values.every((v) => v === null)).toBe(true);
    expect(plot('supertrend', seededBars(5), 'supertrend-up').values.every((v) => v === null)).toBe(true);
    expect(plot('mfi', short, 'mfi').values.every((v) => v === null)).toBe(true);
  });

  it('zero previous close yields null Rate of Change instead of Infinity', () => {
    const bars = [0, 10, 20, 0, 5].map((c, i) => ({
      time: 1_700_000_000_000 + i * 60_000, open: c, high: c + 1, low: Math.max(0, c - 1), close: c, volume: 10,
    }));
    const roc = compute('roc', bars, { period: 1 })[0]?.values ?? [];
    expect(roc[0]).toBeNull();
    expect(roc[1]).toBeNull(); // previous close was 0
    expect(roc[2] as number).toBeCloseTo(100, 12);
    expect(roc[3] as number).toBeCloseTo(-100, 12);
    expect(roc[4]).toBeNull();
  });

  it('handles negative or non-finite volume defensively without producing non-finite outputs', () => {
    const bars: Bar[] = Array.from({ length: 40 }, (_, i) => ({
      time: 1_700_000_000_000 + i * 60_000,
      open: 10 + i * 0.2, high: 11 + i * 0.2, low: 9 + i * 0.2, close: 10 + i * 0.3,
      volume: i % 7 === 0 ? -5 : i % 11 === 0 ? Number.NaN : 100,
    }));
    for (const id of ['vwap', 'session-vwap', 'vwma', 'obv', 'mfi', 'volume']) {
      const plots = compute(id, bars);
      for (const p of plots) {
        expect(p.values.length).toBe(bars.length);
        for (const v of p.values) {
          if (v !== null) expect(Number.isFinite(v)).toBe(true);
        }
      }
    }
  });

  it('every plot carries a lineWidth within 1..6', () => {
    for (const plugin of builtinPlugins()) {
      for (const p of compute(plugin.id, seededBars(20))) {
        expect(p.lineWidth, `${plugin.id}.${p.id}`).toBeGreaterThanOrEqual(1);
        expect(p.lineWidth, `${plugin.id}.${p.id}`).toBeLessThanOrEqual(6);
      }
    }
  });
});

describe('no lookahead and incremental equals batch', () => {
  function expectPrefixMatches(id: string, full: readonly Plot[], prefix: readonly Plot[], length: number, label: string): void {
    expect(prefix.length).toBe(full.length);
    for (let p = 0; p < full.length; p++) {
      const f = full[p] as Plot;
      const q = prefix[p] as Plot;
      expect(q.id).toBe(f.id);
      for (const key of ['values', 'values2'] as const) {
        const fs = f[key];
        const qs = q[key];
        if (fs === undefined) { expect(qs).toBeUndefined(); continue; }
        expect(qs?.length ?? 0).toBeGreaterThanOrEqual(length);
        for (let i = 0; i < length; i++) {
          const a = qs?.[i] ?? null;
          const b = fs[i] ?? null;
          if (a === null || b === null) {
            expect(a, `${label} ${id}.${f.id}.${key}[${i}]`).toBe(b);
          } else {
            const diff = Math.abs(a - b);
            expect(diff, `${label} ${id}.${f.id}.${key}[${i}] ${a} vs ${b}`).toBeLessThanOrEqual(1e-9 * Math.max(1, Math.abs(b)));
          }
        }
      }
    }
  }

  for (const plugin of builtinPlugins()) {
    it(`${plugin.id}: values at bar t depend only on bars <= t and incremental == batch within 1e-9`, () => {
      const inputs = Object.fromEntries(plugin.inputs.map((input) => [input.key, input.default]));
      const full = compute(plugin.id, bars160, inputs);
      for (const length of [1, 5, 20, 60, 110]) {
        const prefix = compute(plugin.id, bars160.slice(0, length), inputs);
        expectPrefixMatches(plugin.id, full, prefix, length, `prefix${length}`);
      }
      // Mutating future bars must not change any earlier bar's values.
      const mutated = bars160.map((b, i) => (i >= 100
        ? { ...b, open: b.open * 1.4, high: b.high * 1.7 + 3, low: b.low * 0.6, close: b.close * 1.5 + 5, volume: b.volume * 3 + 11 }
        : b));
      const mutatedPlots = compute(plugin.id, mutated, inputs);
      expectPrefixMatches(plugin.id, full, mutatedPlots, 100, 'mutatedFuture');
    });
  }
});
