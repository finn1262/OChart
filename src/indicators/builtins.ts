import type {
  Bar,
  IndicatorInputDef,
  IndicatorInputs,
  IndicatorPlugin,
  IndicatorStyleDef,
  Plot,
  PlotKind,
} from '../shared/types.js';
import type { IndicatorExecutor } from '../shared/contracts.js';
import { resolveIndicatorConfiguration, STYLE_INPUT_PREFIX } from './settings.js';

export { STYLE_INPUT_PREFIX };

type Series = readonly (number | null)[];

function positiveInt(inputs: IndicatorInputs, key: string, fallback: number, max = 10_000): number {
  const raw = inputs[key];
  const value = typeof raw === 'number' && Number.isFinite(raw) ? Math.floor(raw) : fallback;
  return Math.min(max, Math.max(1, value));
}

function positiveNumber(inputs: IndicatorInputs, key: string, fallback: number, max = 10_000): number {
  const raw = inputs[key];
  const value = typeof raw === 'number' && Number.isFinite(raw) ? raw : fallback;
  return Math.min(max, Math.max(0.000001, value));
}

function styleValue(plugin: IndicatorPlugin, inputs: IndicatorInputs, key: string): string {
  const override = inputs[STYLE_INPUT_PREFIX + key];
  if (typeof override === 'string' && override.length > 0 && override.length <= 64) {
    return override;
  }
  return plugin.styles.find((style) => style.key === key)?.default ?? '#d1d4dc';
}

function makePlot(
  id: string,
  name: string,
  kind: PlotKind,
  color: string,
  values: Series,
  lineWidth = 2,
  values2?: Series,
): Plot {
  if (values2 === undefined) {
    return { id, name, kind, color, lineWidth, values };
  }
  return { id, name, kind, color, lineWidth, values, values2 };
}

function finite(value: number): number | null {
  return Number.isFinite(value) ? value : null;
}

function sma(values: Series, period: number): Series {
  const out: (number | null)[] = new Array<number | null>(values.length).fill(null);
  let sum = 0;
  let count = 0;
  for (let i = 0; i < values.length; i++) {
    const v = values[i] ?? null;
    if (v !== null) {
      sum += v;
      count++;
    }
    if (i >= period) {
      const old = values[i - period] ?? null;
      if (old !== null) {
        sum -= old;
        count--;
      }
    }
    if (count === period) {
      out[i] = finite(sum / period);
    }
  }
  return out;
}

/** Standard EMA seeded with the SMA of the first `period` finite values. */
function ema(values: Series, period: number): Series {
  const out: (number | null)[] = new Array<number | null>(values.length).fill(null);
  const alpha = 2 / (period + 1);
  let seedSum = 0;
  let seedCount = 0;
  let previous: number | null = null;
  for (let i = 0; i < values.length; i++) {
    const v = values[i] ?? null;
    if (v === null) continue;
    if (previous === null) {
      seedSum += v;
      seedCount++;
      if (seedCount === period) {
        previous = seedSum / period;
        out[i] = finite(previous);
      }
    } else {
      previous = alpha * v + (1 - alpha) * previous;
      out[i] = finite(previous);
    }
  }
  return out;
}

function closes(bars: readonly Bar[]): Series {
  return bars.map((bar) => finite(bar.close));
}

function trueRanges(bars: readonly Bar[]): Series {
  return bars.map((bar, index) => {
    if (![bar.high, bar.low, bar.close].every(Number.isFinite)) return null;
    const prevClose = index > 0 && Number.isFinite(bars[index - 1]?.close ?? NaN)
      ? (bars[index - 1]?.close as number)
      : bar.close;
    return finite(Math.max(bar.high - bar.low, Math.abs(bar.high - prevClose), Math.abs(bar.low - prevClose)));
  });
}

/** Wilder's smoothing (RMA): seed with SMA of first `period` finite values. */
function wilder(values: Series, period: number): Series {
  const out: (number | null)[] = new Array<number | null>(values.length).fill(null);
  let seedSum = 0;
  let seedCount = 0;
  let previous: number | null = null;
  for (let i = 0; i < values.length; i++) {
    const v = values[i] ?? null;
    if (v === null) continue;
    if (previous === null) {
      seedSum += v;
      seedCount++;
      if (seedCount === period) {
        previous = seedSum / period;
        out[i] = finite(previous);
      }
    } else {
      previous = (previous * (period - 1) + v) / period;
      out[i] = finite(previous);
    }
  }
  return out;
}

function rollingExtrema(values: Series, period: number, mode: 'max' | 'min'): Series {
  const out: (number | null)[] = new Array<number | null>(values.length).fill(null);
  for (let i = period - 1; i < values.length; i++) {
    let extreme: number | null = null;
    let valid = true;
    for (let j = i - period + 1; j <= i; j++) {
      const v = values[j] ?? null;
      if (v === null) {
        valid = false;
        break;
      }
      extreme = extreme === null
        ? v
        : mode === 'max'
          ? Math.max(extreme, v)
          : Math.min(extreme, v);
    }
    out[i] = valid ? finite(extreme as number) : null;
  }
  return out;
}

function populationStdDev(values: Series, period: number): Series {
  const mean = sma(values, period);
  const out: (number | null)[] = new Array<number | null>(values.length).fill(null);
  for (let i = period - 1; i < values.length; i++) {
    const m = mean[i];
    if (m === null || m === undefined) continue;
    let sumSq = 0;
    let valid = true;
    for (let j = i - period + 1; j <= i; j++) {
      const v = values[j] ?? null;
      if (v === null) {
        valid = false;
        break;
      }
      sumSq += (v - m) ** 2;
    }
    if (valid) out[i] = finite(Math.sqrt(sumSq / period));
  }
  return out;
}

class BuiltinExecutor implements IndicatorExecutor {
  readonly plugin: IndicatorPlugin;
  private readonly run: (bars: readonly Bar[], inputs: IndicatorInputs, plugin: IndicatorPlugin) => Plot[];

  constructor(
    plugin: IndicatorPlugin,
    run: (bars: readonly Bar[], inputs: IndicatorInputs, plugin: IndicatorPlugin) => Plot[],
  ) {
    this.plugin = plugin;
    this.run = run;
  }

  compute(bars: readonly Bar[], inputs: IndicatorInputs): IndicatorResultPlots {
    const resolved = resolveIndicatorConfiguration(this.plugin, inputs);
    return { plots: this.run(bars, resolved.computeInputs, this.plugin) };
  }
}

type IndicatorResultPlots = { readonly plots: readonly Plot[] };

const inputDef = (
  key: string,
  label: string,
  defaultValue: number,
  min?: number,
  max?: number,
): IndicatorInputDef => ({
  key, label, type: 'number', default: defaultValue,
  ...(min === undefined ? {} : { min }),
  ...(max === undefined ? {} : { max }),
});

const styleDef = (key: string, label: string, defaultValue: string): IndicatorStyleDef => ({ key, label, default: defaultValue });

const smaPlugin: IndicatorPlugin = {
  id: 'sma',
  name: 'Simple Moving Average',
  pane: 'overlay',
  description: 'Arithmetic mean of the last N closes.',
  inputs: [inputDef('period', 'Length', 20, 1, 10_000)],
  styles: [styleDef('line', 'Line color', '#f0b90b')],
};

const emaPlugin: IndicatorPlugin = {
  id: 'ema',
  name: 'Exponential Moving Average',
  pane: 'overlay',
  description: 'EMA seeded with the SMA of the first N closes.',
  inputs: [inputDef('period', 'Length', 20, 1, 10_000)],
  styles: [styleDef('line', 'Line color', '#26a69a')],
};

const vwapPlugin: IndicatorPlugin = {
  id: 'vwap',
  name: 'Volume Weighted Average Price',
  pane: 'overlay',
  description: 'Cumulative typical price weighted by volume.',
  inputs: [],
  styles: [styleDef('line', 'Line color', '#9b6dff')],
};

const bollingerPlugin: IndicatorPlugin = {
  id: 'bollinger',
  name: 'Bollinger Bands',
  pane: 'overlay',
  description: 'SMA basis with population standard deviation bands.',
  inputs: [inputDef('period', 'Length', 20, 1, 10_000), inputDef('stdDev', 'Std Dev', 2, 0.000001, 100)],
  styles: [styleDef('basis', 'Basis color', '#f0b90b'), styleDef('band', 'Band color', '#4f9cff')],
};

const rsiPlugin: IndicatorPlugin = {
  id: 'rsi',
  name: 'Relative Strength Index',
  pane: 'pane',
  description: "Wilder's RSI on closes.",
  inputs: [inputDef('period', 'Length', 14, 1, 10_000)],
  styles: [styleDef('line', 'Line color', '#b47cff')],
};

const macdPlugin: IndicatorPlugin = {
  id: 'macd',
  name: 'MACD',
  pane: 'pane',
  description: 'Fast EMA minus slow EMA, signal EMA and histogram.',
  inputs: [
    inputDef('fast', 'Fast length', 12, 1, 10_000),
    inputDef('slow', 'Slow length', 26, 1, 10_000),
    inputDef('signal', 'Signal length', 9, 1, 10_000),
  ],
  styles: [
    styleDef('macd', 'MACD color', '#4f9cff'),
    styleDef('signal', 'Signal color', '#ff9f43'),
    styleDef('histogram', 'Histogram color', '#26a69a'),
  ],
};

const atrPlugin: IndicatorPlugin = {
  id: 'atr',
  name: 'Average True Range',
  pane: 'pane',
  description: "Wilder's average of true range.",
  inputs: [inputDef('period', 'Length', 14, 1, 10_000)],
  styles: [styleDef('line', 'Line color', '#ff9f43')],
};

const stochasticPlugin: IndicatorPlugin = {
  id: 'stochastic',
  name: 'Stochastic Oscillator',
  pane: 'pane',
  description: '%K and %D over the highest high / lowest low window.',
  inputs: [
    inputDef('kPeriod', '%K length', 14, 1, 10_000),
    inputDef('dPeriod', '%D length', 3, 1, 10_000),
  ],
  styles: [styleDef('k', '%K color', '#4f9cff'), styleDef('d', '%D color', '#f0b90b')],
};

const volumePlugin: IndicatorPlugin = {
  id: 'volume',
  name: 'Volume',
  pane: 'pane',
  description: 'Up/down coloured volume histogram.',
  inputs: [],
  styles: [styleDef('upColor', 'Up color', '#26a69a'), styleDef('downColor', 'Down color', '#ef5350')],
};

export const BUILTIN_EXECUTORS: readonly IndicatorExecutor[] = [
  new BuiltinExecutor(smaPlugin, (bars, inputs, plugin) => {
    const period = positiveInt(inputs, 'period', 20);
    return [makePlot('sma', `SMA ${period}`, 'line', styleValue(plugin, inputs, 'line'), sma(closes(bars), period))];
  }),

  new BuiltinExecutor(emaPlugin, (bars, inputs, plugin) => {
    const period = positiveInt(inputs, 'period', 20);
    return [makePlot('ema', `EMA ${period}`, 'line', styleValue(plugin, inputs, 'line'), ema(closes(bars), period))];
  }),

  new BuiltinExecutor(vwapPlugin, (bars, inputs, plugin) => {
    const out: (number | null)[] = [];
    let pv = 0;
    let vol = 0;
    for (const bar of bars) {
      if (![bar.high, bar.low, bar.close, bar.volume].every(Number.isFinite) || bar.volume < 0) {
        out.push(null);
        continue;
      }
      pv += ((bar.high + bar.low + bar.close) / 3) * bar.volume;
      vol += bar.volume;
      out.push(vol > 0 ? finite(pv / vol) : null);
    }
    return [makePlot('vwap', 'VWAP', 'line', styleValue(plugin, inputs, 'line'), out)];
  }),

  new BuiltinExecutor(bollingerPlugin, (bars, inputs, plugin) => {
    const period = positiveInt(inputs, 'period', 20);
    const mult = positiveNumber(inputs, 'stdDev', 2, 100);
    const src = closes(bars);
    const basis = sma(src, period);
    const sd = populationStdDev(src, period);
    const upper: (number | null)[] = [];
    const lower: (number | null)[] = [];
    for (let i = 0; i < src.length; i++) {
      const b = basis[i] ?? null;
      const s = sd[i] ?? null;
      upper.push(b !== null && s !== null ? finite(b + mult * s) : null);
      lower.push(b !== null && s !== null ? finite(b - mult * s) : null);
    }
    return [
      makePlot('bollinger-basis', 'Basis', 'line', styleValue(plugin, inputs, 'basis'), basis),
      makePlot('bollinger-band', `Bollinger ${period} (${mult})`, 'band', styleValue(plugin, inputs, 'band'), upper, 2, lower),
    ];
  }),

  new BuiltinExecutor(rsiPlugin, (bars, inputs, plugin) => {
    const period = positiveInt(inputs, 'period', 14);
    const src = closes(bars);
    const gains: (number | null)[] = [null];
    const losses: (number | null)[] = [null];
    for (let i = 1; i < src.length; i++) {
      const a = src[i - 1] ?? null;
      const b = src[i] ?? null;
      if (a === null || b === null) {
        gains.push(null);
        losses.push(null);
      } else {
        const delta = b - a;
        gains.push(finite(Math.max(delta, 0)));
        losses.push(finite(Math.max(-delta, 0)));
      }
    }
    const avgGain = wilder(gains, period);
    const avgLoss = wilder(losses, period);
    const out: (number | null)[] = [];
    for (let i = 0; i < src.length; i++) {
      const g = avgGain[i] ?? null;
      const l = avgLoss[i] ?? null;
      if (g === null || l === null) {
        out.push(null);
      } else if (l === 0) {
        out.push(g === 0 ? 50 : 100);
      } else {
        out.push(finite(100 - 100 / (1 + g / l)));
      }
    }
    return [makePlot('rsi', `RSI ${period}`, 'line', styleValue(plugin, inputs, 'line'), out)];
  }),

  new BuiltinExecutor(macdPlugin, (bars, inputs, plugin) => {
    const fast = positiveInt(inputs, 'fast', 12);
    const slow = positiveInt(inputs, 'slow', 26);
    const signal = positiveInt(inputs, 'signal', 9);
    const src = closes(bars);
    const fastEma = ema(src, fast);
    const slowEma = ema(src, slow);
    const macdLine: (number | null)[] = [];
    for (let i = 0; i < src.length; i++) {
      const f = fastEma[i] ?? null;
      const s = slowEma[i] ?? null;
      macdLine.push(f !== null && s !== null ? finite(f - s) : null);
    }
    const signalLine = ema(macdLine, signal);
    const histogram: (number | null)[] = [];
    for (let i = 0; i < src.length; i++) {
      const m = macdLine[i] ?? null;
      const s = signalLine[i] ?? null;
      histogram.push(m !== null && s !== null ? finite(m - s) : null);
    }
    return [
      makePlot('macd', `MACD ${fast}/${slow}`, 'line', styleValue(plugin, inputs, 'macd'), macdLine),
      makePlot('macd-signal', `Signal ${signal}`, 'line', styleValue(plugin, inputs, 'signal'), signalLine),
      makePlot('macd-histogram', 'Histogram', 'histogram', styleValue(plugin, inputs, 'histogram'), histogram),
    ];
  }),

  new BuiltinExecutor(atrPlugin, (bars, inputs, plugin) => {
    const period = positiveInt(inputs, 'period', 14);
    return [makePlot('atr', `ATR ${period}`, 'line', styleValue(plugin, inputs, 'line'), wilder(trueRanges(bars), period))];
  }),

  new BuiltinExecutor(stochasticPlugin, (bars, inputs, plugin) => {
    const kPeriod = positiveInt(inputs, 'kPeriod', 14);
    const dPeriod = positiveInt(inputs, 'dPeriod', 3);
    const highs = bars.map((bar) => finite(bar.high));
    const lows = bars.map((bar) => finite(bar.low));
    const src = closes(bars);
    const highest = rollingExtrema(highs, kPeriod, 'max');
    const lowest = rollingExtrema(lows, kPeriod, 'min');
    const rawK: (number | null)[] = [];
    for (let i = 0; i < src.length; i++) {
      const h = highest[i] ?? null;
      const l = lowest[i] ?? null;
      const c = src[i] ?? null;
      if (h === null || l === null || c === null) {
        rawK.push(null);
      } else {
        const range = h - l;
        // A flat window has no directional information; 50 is the neutral midpoint.
        rawK.push(range === 0 ? 50 : finite(((c - l) / range) * 100));
      }
    }
    const k = sma(rawK, 1);
    const d = sma(rawK, dPeriod);
    return [
      makePlot('stochastic-k', `%K ${kPeriod}`, 'line', styleValue(plugin, inputs, 'k'), k),
      makePlot('stochastic-d', `%D ${dPeriod}`, 'line', styleValue(plugin, inputs, 'd'), d),
    ];
  }),

  new BuiltinExecutor(volumePlugin, (bars, _inputs, plugin) => {
    const up: (number | null)[] = [];
    const down: (number | null)[] = [];
    for (const bar of bars) {
      if (![bar.open, bar.close, bar.volume].every(Number.isFinite) || bar.volume < 0) {
        up.push(null);
        down.push(null);
      } else if (bar.close >= bar.open) {
        up.push(bar.volume);
        down.push(null);
      } else {
        up.push(null);
        down.push(bar.volume);
      }
    }
    return [
      makePlot('volume-up', 'Volume Up', 'histogram', styleValue(plugin, _inputs, 'upColor'), up),
      makePlot('volume-down', 'Volume Down', 'histogram', styleValue(plugin, _inputs, 'downColor'), down),
    ];
  }),
];

export function builtinPlugins(): readonly IndicatorPlugin[] {
  return BUILTIN_EXECUTORS.map((executor) => executor.plugin);
}

export { sma, ema, wilder, trueRanges, rollingExtrema, populationStdDev };
