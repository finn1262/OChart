/**
 * Independent reference implementations for indicator verification tests.
 * Written directly from the mathematical definitions (naive full recomputation, no
 * incremental state, no imports from src/indicators) so they cross-check production code.
 */

export type RefSeries = readonly (number | null)[];

export interface RefBar {
  readonly time: number;
  readonly open: number;
  readonly high: number;
  readonly low: number;
  readonly close: number;
  readonly volume: number;
}

const finite = (v: number | null | undefined): v is number => typeof v === 'number' && Number.isFinite(v);

export function refSMA(values: RefSeries, period: number): (number | null)[] {
  const out: (number | null)[] = [];
  for (let i = 0; i < values.length; i++) {
    if (i < period - 1) { out.push(null); continue; }
    let sum = 0;
    let ok = true;
    for (let j = i - period + 1; j <= i; j++) {
      const v = values[j];
      if (!finite(v)) { ok = false; break; }
      sum += v;
    }
    out.push(ok ? sum / period : null);
  }
  return out;
}

export function refEMA(values: RefSeries, period: number): (number | null)[] {
  const out: (number | null)[] = new Array(values.length).fill(null);
  const alpha = 2 / (period + 1);
  const seen: number[] = [];
  let prev: number | null = null;
  for (let i = 0; i < values.length; i++) {
    const v = values[i];
    if (!finite(v)) continue;
    if (prev === null) {
      seen.push(v);
      if (seen.length === period) {
        prev = seen.reduce((a, b) => a + b, 0) / period;
        out[i] = prev;
      }
    } else {
      prev = alpha * v + (1 - alpha) * prev;
      out[i] = prev;
    }
  }
  return out;
}

export function refRMA(values: RefSeries, period: number): (number | null)[] {
  const out: (number | null)[] = new Array(values.length).fill(null);
  const seen: number[] = [];
  let prev: number | null = null;
  for (let i = 0; i < values.length; i++) {
    const v = values[i];
    if (!finite(v)) continue;
    if (prev === null) {
      seen.push(v);
      if (seen.length === period) {
        prev = seen.reduce((a, b) => a + b, 0) / period;
        out[i] = prev;
      }
    } else {
      prev = ((period - 1) * prev + v) / period;
      out[i] = prev;
    }
  }
  return out;
}

export function refWMA(values: RefSeries, period: number): (number | null)[] {
  const out: (number | null)[] = [];
  const denom = (period * (period + 1)) / 2;
  for (let i = 0; i < values.length; i++) {
    if (i < period - 1) { out.push(null); continue; }
    let sum = 0;
    let ok = true;
    for (let k = 0; k < period; k++) {
      const v = values[i - period + 1 + k];
      if (!finite(v)) { ok = false; break; }
      sum += v * (k + 1);
    }
    out.push(ok ? sum / denom : null);
  }
  return out;
}

export function refHMA(values: RefSeries, period: number): (number | null)[] {
  const half = Math.max(1, Math.floor(period / 2));
  const root = Math.max(1, Math.round(Math.sqrt(period)));
  const w1 = refWMA(values, half);
  const w2 = refWMA(values, period);
  const diff = values.map((_, i) => (finite(w1[i]) && finite(w2[i]) ? 2 * (w1[i] as number) - (w2[i] as number) : null));
  return refWMA(diff, root);
}

export function refPopStdDev(values: RefSeries, period: number): (number | null)[] {
  const mean = refSMA(values, period);
  return values.map((_, i) => {
    const m = mean[i];
    if (!finite(m)) return null;
    let acc = 0;
    for (let j = i - period + 1; j <= i; j++) {
      const v = values[j];
      if (!finite(v)) return null;
      acc += (v - m) * (v - m);
    }
    return Math.sqrt(acc / period);
  });
}

export function refTrueRange(bars: readonly RefBar[]): (number | null)[] {
  return bars.map((bar, i) => {
    const prevClose = i > 0 ? bars[i - 1]?.close : bar.close;
    if (!finite(prevClose)) return null;
    return Math.max(bar.high - bar.low, Math.abs(bar.high - prevClose), Math.abs(bar.low - prevClose));
  });
}

export function refATR(bars: readonly RefBar[], period: number): (number | null)[] {
  return refRMA(refTrueRange(bars), period);
}

export function refRSI(closes: RefSeries, period: number): (number | null)[] {
  const gains: (number | null)[] = [null];
  const losses: (number | null)[] = [null];
  for (let i = 1; i < closes.length; i++) {
    const a = closes[i - 1];
    const b = closes[i];
    if (!finite(a) || !finite(b)) { gains.push(null); losses.push(null); continue; }
    gains.push(Math.max(b - a, 0));
    losses.push(Math.max(a - b, 0));
  }
  const avgGain = refRMA(gains, period);
  const avgLoss = refRMA(losses, period);
  return closes.map((_, i) => {
    const g = avgGain[i];
    const l = avgLoss[i];
    if (!finite(g) || !finite(l)) return null;
    if (l === 0) return g === 0 ? 50 : 100;
    return 100 - 100 / (1 + g / l);
  });
}

export function refMACD(closes: RefSeries, fast: number, slow: number, signal: number) {
  const f = refEMA(closes, fast);
  const s = refEMA(closes, slow);
  const macd = closes.map((_, i) => (finite(f[i]) && finite(s[i]) ? (f[i] as number) - (s[i] as number) : null));
  const sig = refEMA(macd, signal);
  const hist = macd.map((m, i) => (finite(m) && finite(sig[i]) ? m - (sig[i] as number) : null));
  return { macd, signal: sig, hist };
}

export function refRollingMax(values: RefSeries, period: number): (number | null)[] {
  return values.map((_, i) => {
    if (i < period - 1) return null;
    let best = -Infinity;
    for (let j = i - period + 1; j <= i; j++) {
      const v = values[j];
      if (!finite(v)) return null;
      best = Math.max(best, v);
    }
    return best;
  });
}

export function refRollingMin(values: RefSeries, period: number): (number | null)[] {
  return values.map((_, i) => {
    if (i < period - 1) return null;
    let best = Infinity;
    for (let j = i - period + 1; j <= i; j++) {
      const v = values[j];
      if (!finite(v)) return null;
      best = Math.min(best, v);
    }
    return best;
  });
}

export function refVWAP(bars: readonly RefBar[]): (number | null)[] {
  let pv = 0;
  let vol = 0;
  return bars.map((bar) => {
    const tp = (bar.high + bar.low + bar.close) / 3;
    pv += tp * bar.volume;
    vol += bar.volume;
    return vol > 0 ? pv / vol : null;
  });
}

export function refSessionVWAP(bars: readonly RefBar[]): (number | null)[] {
  const out: (number | null)[] = [];
  let day = '';
  let pv = 0;
  let vol = 0;
  for (const bar of bars) {
    const key = new Date(bar.time).toISOString().slice(0, 10);
    if (key !== day) { day = key; pv = 0; vol = 0; }
    pv += ((bar.high + bar.low + bar.close) / 3) * bar.volume;
    vol += bar.volume;
    out.push(vol > 0 ? pv / vol : null);
  }
  return out;
}

export function refVWMA(bars: readonly RefBar[], period: number): (number | null)[] {
  return bars.map((_, i) => {
    if (i < period - 1) return null;
    let pv = 0;
    let vol = 0;
    for (let j = i - period + 1; j <= i; j++) {
      const bar = bars[j] as RefBar;
      pv += bar.close * bar.volume;
      vol += bar.volume;
    }
    return vol > 0 ? pv / vol : null;
  });
}

export function refBollinger(closes: RefSeries, period: number, mult: number) {
  const basis = refSMA(closes, period);
  const sd = refPopStdDev(closes, period);
  const upper = basis.map((b, i) => (finite(b) && finite(sd[i]) ? b + mult * (sd[i] as number) : null));
  const lower = basis.map((b, i) => (finite(b) && finite(sd[i]) ? b - mult * (sd[i] as number) : null));
  return { basis, upper, lower };
}

export function refKeltner(bars: readonly RefBar[], period: number, mult: number, atrPeriod: number) {
  const basis = refEMA(bars.map((b) => b.close), period);
  const atr = refATR(bars, atrPeriod);
  const upper = basis.map((b, i) => (finite(b) && finite(atr[i]) ? b + mult * (atr[i] as number) : null));
  const lower = basis.map((b, i) => (finite(b) && finite(atr[i]) ? b - mult * (atr[i] as number) : null));
  return { basis, upper, lower };
}

export function refDonchian(bars: readonly RefBar[], period: number) {
  const upper = refRollingMax(bars.map((b) => b.high), period);
  const lower = refRollingMin(bars.map((b) => b.low), period);
  const middle = upper.map((u, i) => (finite(u) && finite(lower[i]) ? (u + (lower[i] as number)) / 2 : null));
  return { upper, lower, middle };
}

export function refSuperTrend(bars: readonly RefBar[], atrPeriod: number, mult: number) {
  const atr = refATR(bars, atrPeriod);
  const up: (number | null)[] = bars.map(() => null);
  const down: (number | null)[] = bars.map(() => null);
  let upper: number | null = null;
  let lower: number | null = null;
  let dir: 'up' | 'down' = 'up';
  for (let i = 0; i < bars.length; i++) {
    const a = atr[i];
    if (!finite(a)) continue;
    const bar = bars[i] as RefBar;
    const mid = (bar.high + bar.low) / 2;
    const bu = mid + mult * a;
    const bl = mid - mult * a;
    if (upper === null || lower === null) {
      upper = bu; lower = bl; dir = bar.close >= mid ? 'up' : 'down';
    } else {
      const prevClose = (bars[i - 1] as RefBar).close;
      if (bu < upper || prevClose > upper) upper = bu;
      if (bl > lower || prevClose < lower) lower = bl;
      if (dir === 'up' && bar.close < lower) dir = 'down';
      else if (dir === 'down' && bar.close > upper) dir = 'up';
    }
    if (dir === 'up') up[i] = lower;
    else down[i] = upper;
  }
  return { up, down };
}

export function refIchimoku(
  bars: readonly RefBar[],
  conversionPeriod: number,
  basePeriod: number,
  spanBPeriod: number,
  displacement: number,
) {
  const highs = bars.map((b) => b.high);
  const lows = bars.map((b) => b.low);
  const mid = (period: number) => {
    const hh = refRollingMax(highs, period);
    const ll = refRollingMin(lows, period);
    return hh.map((h, i) => (finite(h) && finite(ll[i]) ? (h + (ll[i] as number)) / 2 : null));
  };
  const conversion = mid(conversionPeriod);
  const base = mid(basePeriod);
  const spanAraw = conversion.map((c, i) => (finite(c) && finite(base[i]) ? (c + (base[i] as number)) / 2 : null));
  const spanBraw = mid(spanBPeriod);
  const spanA = spanAraw.map((_, i) => (i - displacement >= 0 ? spanAraw[i - displacement] ?? null : null));
  const spanB = spanBraw.map((_, i) => (i - displacement >= 0 ? spanBraw[i - displacement] ?? null : null));
  return { conversion, base, spanA, spanB };
}

export function refStochastic(bars: readonly RefBar[], kPeriod: number, dPeriod: number) {
  const hh = refRollingMax(bars.map((b) => b.high), kPeriod);
  const ll = refRollingMin(bars.map((b) => b.low), kPeriod);
  const rawK = bars.map((bar, i) => {
    const h = hh[i];
    const l = ll[i];
    if (!finite(h) || !finite(l)) return null;
    const range = h - l;
    return range === 0 ? 50 : ((bar.close - l) / range) * 100;
  });
  return { k: rawK, d: refSMA(rawK, dPeriod) };
}

export function refStochRsi(closes: RefSeries, rsiPeriod: number, stochPeriod: number, kSmooth: number, dSmooth: number) {
  const rsi = refRSI(closes, rsiPeriod);
  const hh = refRollingMax(rsi, stochPeriod);
  const ll = refRollingMin(rsi, stochPeriod);
  const raw = rsi.map((v, i) => {
    const h = hh[i];
    const l = ll[i];
    if (!finite(v) || !finite(h) || !finite(l)) return null;
    const range = h - l;
    return range === 0 ? 50 : ((v - l) / range) * 100;
  });
  const k = refSMA(raw, kSmooth);
  return { k, d: refSMA(k, dSmooth) };
}

export function refADX(bars: readonly RefBar[], diLength: number, adxSmoothing: number) {
  const n = bars.length;
  const tr: (number | null)[] = new Array(n).fill(null);
  const plusDm: (number | null)[] = new Array(n).fill(null);
  const minusDm: (number | null)[] = new Array(n).fill(null);
  for (let i = 1; i < n; i++) {
    const cur = bars[i] as RefBar;
    const prev = bars[i - 1] as RefBar;
    tr[i] = Math.max(cur.high - cur.low, Math.abs(cur.high - prev.close), Math.abs(cur.low - prev.close));
    const up = cur.high - prev.high;
    const down = prev.low - cur.low;
    plusDm[i] = up > down && up > 0 ? up : 0;
    minusDm[i] = down > up && down > 0 ? down : 0;
  }
  const str = refRMA(tr, diLength);
  const sp = refRMA(plusDm, diLength);
  const sm = refRMA(minusDm, diLength);
  const plusDi: (number | null)[] = new Array(n).fill(null);
  const minusDi: (number | null)[] = new Array(n).fill(null);
  const dx: (number | null)[] = new Array(n).fill(null);
  for (let i = 0; i < n; i++) {
    const t = str[i];
    const p = sp[i];
    const m = sm[i];
    if (!finite(t) || !finite(p) || !finite(m)) continue;
    const pdi = t > 0 ? (100 * p) / t : 0;
    const mdi = t > 0 ? (100 * m) / t : 0;
    plusDi[i] = pdi;
    minusDi[i] = mdi;
    dx[i] = pdi + mdi === 0 ? 0 : (100 * Math.abs(pdi - mdi)) / (pdi + mdi);
  }
  return { adx: refRMA(dx, adxSmoothing), plusDi, minusDi };
}

export function refOBV(bars: readonly RefBar[]): (number | null)[] {
  const out: (number | null)[] = [];
  let total = 0;
  for (let i = 0; i < bars.length; i++) {
    if (i === 0) { out.push(0); continue; }
    const prev = (bars[i - 1] as RefBar).close;
    const cur = bars[i] as RefBar;
    if (cur.close > prev) total += cur.volume;
    else if (cur.close < prev) total -= cur.volume;
    out.push(total);
  }
  return out;
}

export function refCCI(bars: readonly RefBar[], period: number): (number | null)[] {
  const tp = bars.map((b) => (b.high + b.low + b.close) / 3);
  const mean = refSMA(tp, period);
  return bars.map((_, i) => {
    const m = mean[i];
    if (!finite(m)) return null;
    let dev = 0;
    for (let j = i - period + 1; j <= i; j++) dev += Math.abs((tp[j] as number) - m);
    const md = dev / period;
    return md === 0 ? 0 : ((tp[i] as number) - m) / (0.015 * md);
  });
}

export function refWilliamsR(bars: readonly RefBar[], period: number): (number | null)[] {
  const hh = refRollingMax(bars.map((b) => b.high), period);
  const ll = refRollingMin(bars.map((b) => b.low), period);
  return bars.map((bar, i) => {
    const h = hh[i];
    const l = ll[i];
    if (!finite(h) || !finite(l)) return null;
    const range = h - l;
    return range === 0 ? -50 : ((h - bar.close) / range) * -100;
  });
}

export function refROC(closes: RefSeries, period: number): (number | null)[] {
  return closes.map((_, i) => {
    if (i < period) return null;
    const prev = closes[i - period];
    const cur = closes[i];
    if (!finite(prev) || !finite(cur) || prev === 0) return null;
    return ((cur - prev) / prev) * 100;
  });
}

export function refMFI(bars: readonly RefBar[], period: number): (number | null)[] {
  const tp = bars.map((b) => (b.high + b.low + b.close) / 3);
  const pos: number[] = [0];
  const neg: number[] = [0];
  for (let i = 1; i < bars.length; i++) {
    const flow = (tp[i] as number) * (bars[i] as RefBar).volume;
    const cur = tp[i] as number;
    const prev = tp[i - 1] as number;
    if (cur > prev) { pos.push(flow); neg.push(0); }
    else if (cur < prev) { pos.push(0); neg.push(flow); }
    else { pos.push(0); neg.push(0); }
  }
  return bars.map((_, i) => {
    if (i < period) return null;
    let p = 0;
    let n = 0;
    for (let j = i - period + 1; j <= i; j++) { p += pos[j] as number; n += neg[j] as number; }
    return p + n === 0 ? 50 : (100 * p) / (p + n);
  });
}

export function refVolume(bars: readonly RefBar[]) {
  const up = bars.map((b) => (b.close >= b.open ? b.volume : null));
  const down = bars.map((b) => (b.close < b.open ? b.volume : null));
  return { up, down };
}
