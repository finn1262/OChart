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
import { parseLineWidth, resolveIndicatorConfiguration, STYLE_INPUT_PREFIX } from './settings.js';

export { STYLE_INPUT_PREFIX };

type Series = readonly (number | null)[];

function positiveInt(inputs: IndicatorInputs, key: string, fallback: number, max = 10_000): number {
  const raw = inputs[key];
  const value = typeof raw === 'number' && Number.isFinite(raw) ? Math.floor(raw) : fallback;
  return Math.min(max, Math.max(1, value));
}

function nonNegativeInt(inputs: IndicatorInputs, key: string, fallback: number, max = 10_000): number {
  const raw = inputs[key];
  const value = typeof raw === 'number' && Number.isFinite(raw) ? Math.floor(raw) : fallback;
  return Math.min(max, Math.max(0, value));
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

/** Resolves the declared `lineWidth` style (whole number 1..6, default 2). */
function styleWidth(plugin: IndicatorPlugin, inputs: IndicatorInputs, key = 'lineWidth'): number {
  const override = inputs[STYLE_INPUT_PREFIX + key];
  const fallback = plugin.styles.find((style) => style.key === key)?.default;
  return parseLineWidth(override) ?? parseLineWidth(fallback) ?? 2;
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

function nullSeries(length: number): (number | null)[] {
  return new Array<number | null>(length).fill(null);
}

function sma(values: Series, period: number): Series {
  const out = nullSeries(values.length);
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
  const out = nullSeries(values.length);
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

function typicalPrices(bars: readonly Bar[]): Series {
  return bars.map((bar) =>
    ([bar.high, bar.low, bar.close].every(Number.isFinite)
      ? finite((bar.high + bar.low + bar.close) / 3)
      : null));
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
  const out = nullSeries(values.length);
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
  const out = nullSeries(values.length);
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
  const out = nullSeries(values.length);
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

/** Linearly weighted moving average: weights 1..period, divisor period*(period+1)/2. */
function wma(values: Series, period: number): Series {
  const out = nullSeries(values.length);
  const divisor = (period * (period + 1)) / 2;
  for (let i = period - 1; i < values.length; i++) {
    let sum = 0;
    let weight = 1;
    let valid = true;
    for (let j = i - period + 1; j <= i; j++) {
      const v = values[j] ?? null;
      if (v === null) {
        valid = false;
        break;
      }
      sum += v * weight;
      weight++;
    }
    if (valid) out[i] = finite(sum / divisor);
  }
  return out;
}

/** Hull MA: WMA(2 * WMA(n/2) - WMA(n), round(sqrt(n))) with n/2 rounded down. */
function hma(values: Series, period: number): Series {
  const half = Math.max(1, Math.floor(period / 2));
  const root = Math.max(1, Math.round(Math.sqrt(period)));
  const halfWma = wma(values, half);
  const fullWma = wma(values, period);
  const diff: (number | null)[] = values.map((_, i) => {
    const h = halfWma[i] ?? null;
    const f = fullWma[i] ?? null;
    return h !== null && f !== null ? finite(2 * h - f) : null;
  });
  return wma(diff, root);
}

function rsiSeries(src: Series, period: number): Series {
  const gains = nullSeries(src.length);
  const losses = nullSeries(src.length);
  for (let i = 1; i < src.length; i++) {
    const a = src[i - 1] ?? null;
    const b = src[i] ?? null;
    if (a === null || b === null) continue;
    const delta = b - a;
    gains[i] = finite(Math.max(delta, 0));
    losses[i] = finite(Math.max(-delta, 0));
  }
  const avgGain = wilder(gains, period);
  const avgLoss = wilder(losses, period);
  const out = nullSeries(src.length);
  for (let i = 0; i < src.length; i++) {
    const g = avgGain[i] ?? null;
    const l = avgLoss[i] ?? null;
    if (g === null || l === null) continue;
    if (l === 0) out[i] = g === 0 ? 50 : 100;
    else out[i] = finite(100 - 100 / (1 + g / l));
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

const intInputDef = (
  key: string,
  label: string,
  defaultValue: number,
  min = 1,
  max = 10_000,
): IndicatorInputDef => ({ key, label, type: 'integer', default: defaultValue, min, max });

const styleDef = (key: string, label: string, defaultValue: string): IndicatorStyleDef => ({ key, label, default: defaultValue });

const widthStyleDef = (defaultValue = 2): IndicatorStyleDef => ({
  key: 'lineWidth', label: 'Line width', default: String(defaultValue), kind: 'width',
});

const smaPlugin: IndicatorPlugin = {
  id: 'sma',
  name: 'Simple Moving Average',
  pane: 'overlay',
  category: 'Moving Averages',
  description: 'Arithmetic mean of the last N closes.',
  inputs: [intInputDef('period', 'Length', 20)],
  styles: [styleDef('line', 'Line color', '#f0b90b'), widthStyleDef()],
};

const emaPlugin: IndicatorPlugin = {
  id: 'ema',
  name: 'Exponential Moving Average',
  pane: 'overlay',
  category: 'Moving Averages',
  description: 'EMA seeded with the SMA of the first N closes.',
  inputs: [intInputDef('period', 'Length', 20)],
  styles: [styleDef('line', 'Line color', '#26a69a'), widthStyleDef()],
};

const wmaPlugin: IndicatorPlugin = {
  id: 'wma',
  name: 'Weighted Moving Average',
  pane: 'overlay',
  category: 'Moving Averages',
  description: 'Linearly weighted mean of the last N closes (newest bar has weight N).',
  inputs: [intInputDef('period', 'Length', 20)],
  styles: [styleDef('line', 'Line color', '#42a5f5'), widthStyleDef()],
};

const hmaPlugin: IndicatorPlugin = {
  id: 'hma',
  name: 'Hull Moving Average',
  pane: 'overlay',
  category: 'Moving Averages',
  description: 'Hull MA: WMA(2 * WMA(n/2) - WMA(n), round(sqrt(n))).',
  inputs: [intInputDef('period', 'Length', 20)],
  styles: [styleDef('line', 'Line color', '#26c6da'), widthStyleDef()],
};

const vwmaPlugin: IndicatorPlugin = {
  id: 'vwma',
  name: 'Volume Weighted Moving Average',
  pane: 'overlay',
  category: 'Moving Averages',
  description: 'Rolling sum(close * volume) / sum(volume); null when window volume is zero.',
  inputs: [intInputDef('period', 'Length', 20)],
  styles: [styleDef('line', 'Line color', '#ab47bc'), widthStyleDef()],
};

const vwapPlugin: IndicatorPlugin = {
  id: 'vwap',
  name: 'Volume Weighted Average Price',
  pane: 'overlay',
  category: 'Moving Averages',
  description: 'Cumulative typical price weighted by volume.',
  inputs: [],
  styles: [styleDef('line', 'Line color', '#9b6dff'), widthStyleDef()],
};

const sessionVwapPlugin: IndicatorPlugin = {
  id: 'session-vwap',
  name: 'Session VWAP',
  pane: 'overlay',
  category: 'Moving Averages',
  description: 'Volume weighted typical price that resets at each UTC day boundary.',
  inputs: [],
  styles: [styleDef('line', 'Line color', '#7e57c2'), widthStyleDef()],
};

const bollingerPlugin: IndicatorPlugin = {
  id: 'bollinger',
  name: 'Bollinger Bands',
  pane: 'overlay',
  category: 'Volatility',
  description: 'SMA basis with population standard deviation bands.',
  inputs: [intInputDef('period', 'Length', 20), inputDef('stdDev', 'Std Dev', 2, 0.000001, 100)],
  styles: [styleDef('basis', 'Basis color', '#f0b90b'), styleDef('band', 'Band color', '#4f9cff'), widthStyleDef()],
};

const keltnerPlugin: IndicatorPlugin = {
  id: 'keltner',
  name: 'Keltner Channels',
  pane: 'overlay',
  category: 'Volatility',
  description: 'EMA basis with Wilder ATR bands (basis +/- multiplier * ATR).',
  inputs: [
    intInputDef('period', 'Length', 20),
    inputDef('multiplier', 'Multiplier', 2, 0.000001, 100),
    intInputDef('atrPeriod', 'ATR length', 10),
  ],
  styles: [styleDef('basis', 'Basis color', '#f0b90b'), styleDef('band', 'Band color', '#4f9cff'), widthStyleDef()],
};

const donchianPlugin: IndicatorPlugin = {
  id: 'donchian',
  name: 'Donchian Channels',
  pane: 'overlay',
  category: 'Volatility',
  description: 'Highest high and lowest low over N bars with a midpoint line.',
  inputs: [intInputDef('period', 'Length', 20)],
  styles: [styleDef('band', 'Channel color', '#4f9cff'), styleDef('middle', 'Middle color', '#f0b90b'), widthStyleDef()],
};

const supertrendPlugin: IndicatorPlugin = {
  id: 'supertrend',
  name: 'SuperTrend',
  pane: 'overlay',
  category: 'Volatility',
  description: 'ATR trailing stop that flips between upper and lower bands.',
  inputs: [
    intInputDef('atrPeriod', 'ATR length', 10),
    inputDef('multiplier', 'Multiplier', 3, 0.000001, 100),
  ],
  styles: [
    styleDef('up', 'Up trend color', '#26a69a'),
    styleDef('down', 'Down trend color', '#ef5350'),
    widthStyleDef(),
  ],
};

const ichimokuPlugin: IndicatorPlugin = {
  id: 'ichimoku',
  name: 'Ichimoku Cloud',
  pane: 'overlay',
  category: 'Trend',
  description: 'Conversion/base lines and the forward-displaced Senkou cloud (no lagging span: no lookahead).',
  inputs: [
    intInputDef('conversionPeriod', 'Conversion length', 9),
    intInputDef('basePeriod', 'Base length', 26),
    intInputDef('spanBPeriod', 'Span B length', 52),
    intInputDef('displacement', 'Displacement', 26, 0, 10_000),
  ],
  styles: [
    styleDef('conversion', 'Conversion color', '#4f9cff'),
    styleDef('base', 'Base color', '#ff9f43'),
    styleDef('cloud', 'Cloud color', '#9b6dff'),
    widthStyleDef(),
  ],
};

const rsiPlugin: IndicatorPlugin = {
  id: 'rsi',
  name: 'Relative Strength Index',
  pane: 'pane',
  category: 'Momentum',
  description: "Wilder's RSI on closes.",
  inputs: [intInputDef('period', 'Length', 14)],
  styles: [styleDef('line', 'Line color', '#b47cff'), widthStyleDef()],
};

const macdPlugin: IndicatorPlugin = {
  id: 'macd',
  name: 'MACD',
  pane: 'pane',
  category: 'Momentum',
  description: 'Fast EMA minus slow EMA, signal EMA and histogram.',
  inputs: [
    intInputDef('fast', 'Fast length', 12),
    intInputDef('slow', 'Slow length', 26),
    intInputDef('signal', 'Signal length', 9),
  ],
  styles: [
    styleDef('macd', 'MACD color', '#4f9cff'),
    styleDef('signal', 'Signal color', '#ff9f43'),
    styleDef('histogram', 'Histogram color', '#26a69a'),
    widthStyleDef(),
  ],
};

const stochasticPlugin: IndicatorPlugin = {
  id: 'stochastic',
  name: 'Stochastic Oscillator',
  pane: 'pane',
  category: 'Momentum',
  description: '%K and %D over the highest high / lowest low window.',
  inputs: [
    intInputDef('kPeriod', '%K length', 14),
    intInputDef('dPeriod', '%D length', 3),
  ],
  styles: [styleDef('k', '%K color', '#4f9cff'), styleDef('d', '%D color', '#f0b90b')],
};

const stochRsiPlugin: IndicatorPlugin = {
  id: 'stoch-rsi',
  name: 'Stochastic RSI',
  pane: 'pane',
  category: 'Momentum',
  description: 'Stochastic transform of Wilder RSI with SMA smoothing of %K and %D.',
  inputs: [
    intInputDef('rsiPeriod', 'RSI length', 14),
    intInputDef('stochPeriod', 'Stochastic length', 14),
    intInputDef('kSmooth', 'K smoothing', 3),
    intInputDef('dSmooth', 'D smoothing', 3),
  ],
  styles: [styleDef('k', '%K color', '#4f9cff'), styleDef('d', '%D color', '#f0b90b')],
};

const cciPlugin: IndicatorPlugin = {
  id: 'cci',
  name: 'Commodity Channel Index',
  pane: 'pane',
  category: 'Momentum',
  description: 'Typical price deviation from its SMA scaled by 0.015 * mean absolute deviation.',
  inputs: [intInputDef('period', 'Length', 20)],
  styles: [styleDef('line', 'Line color', '#ff9f43'), widthStyleDef()],
};

const williamsRPlugin: IndicatorPlugin = {
  id: 'williams-r',
  name: 'Williams %R',
  pane: 'pane',
  category: 'Momentum',
  description: 'Close relative to the highest high / lowest low window, scaled -100..0.',
  inputs: [intInputDef('period', 'Length', 14)],
  styles: [styleDef('line', 'Line color', '#b47cff'), widthStyleDef()],
};

const rocPlugin: IndicatorPlugin = {
  id: 'roc',
  name: 'Rate of Change',
  pane: 'pane',
  category: 'Momentum',
  description: 'Percentage change of close versus N bars ago.',
  inputs: [intInputDef('period', 'Length', 9)],
  styles: [styleDef('line', 'Line color', '#4f9cff'), widthStyleDef()],
};

const adxPlugin: IndicatorPlugin = {
  id: 'adx',
  name: 'ADX / DMI',
  pane: 'pane',
  category: 'Trend',
  description: "Wilder's Average Directional Index with +DI and -DI lines.",
  inputs: [
    intInputDef('diLength', 'DI length', 14),
    intInputDef('adxSmoothing', 'ADX smoothing', 14),
  ],
  styles: [
    styleDef('adx', 'ADX color', '#f0b90b'),
    styleDef('plusDi', '+DI color', '#26a69a'),
    styleDef('minusDi', '-DI color', '#ef5350'),
    widthStyleDef(),
  ],
};

const atrPlugin: IndicatorPlugin = {
  id: 'atr',
  name: 'Average True Range',
  pane: 'pane',
  category: 'Volatility',
  description: "Wilder's average of true range.",
  inputs: [intInputDef('period', 'Length', 14)],
  styles: [styleDef('line', 'Line color', '#ff9f43'), widthStyleDef()],
};

const obvPlugin: IndicatorPlugin = {
  id: 'obv',
  name: 'On-Balance Volume',
  pane: 'pane',
  category: 'Volume',
  description: 'Cumulative volume added on up closes and subtracted on down closes.',
  inputs: [],
  styles: [styleDef('line', 'Line color', '#4f9cff'), widthStyleDef()],
};

const mfiPlugin: IndicatorPlugin = {
  id: 'mfi',
  name: 'Money Flow Index',
  pane: 'pane',
  category: 'Volume',
  description: 'Volume-weighted RSI of typical-price money flow over N bars.',
  inputs: [intInputDef('period', 'Length', 14)],
  styles: [styleDef('line', 'Line color', '#26a69a'), widthStyleDef()],
};

const volumePlugin: IndicatorPlugin = {
  id: 'volume',
  name: 'Volume',
  pane: 'pane',
  category: 'Volume',
  description: 'Up/down coloured volume histogram.',
  inputs: [],
  styles: [styleDef('upColor', 'Up color', '#26a69a'), styleDef('downColor', 'Down color', '#ef5350')],
};

export const BUILTIN_EXECUTORS: readonly IndicatorExecutor[] = [
  new BuiltinExecutor(smaPlugin, (bars, inputs, plugin) => {
    const period = positiveInt(inputs, 'period', 20);
    return [makePlot('sma', `SMA ${period}`, 'line', styleValue(plugin, inputs, 'line'), sma(closes(bars), period), styleWidth(plugin, inputs))];
  }),

  new BuiltinExecutor(emaPlugin, (bars, inputs, plugin) => {
    const period = positiveInt(inputs, 'period', 20);
    return [makePlot('ema', `EMA ${period}`, 'line', styleValue(plugin, inputs, 'line'), ema(closes(bars), period), styleWidth(plugin, inputs))];
  }),

  new BuiltinExecutor(wmaPlugin, (bars, inputs, plugin) => {
    const period = positiveInt(inputs, 'period', 20);
    return [makePlot('wma', `WMA ${period}`, 'line', styleValue(plugin, inputs, 'line'), wma(closes(bars), period), styleWidth(plugin, inputs))];
  }),

  new BuiltinExecutor(hmaPlugin, (bars, inputs, plugin) => {
    const period = positiveInt(inputs, 'period', 20);
    return [makePlot('hma', `HMA ${period}`, 'line', styleValue(plugin, inputs, 'line'), hma(closes(bars), period), styleWidth(plugin, inputs))];
  }),

  new BuiltinExecutor(vwmaPlugin, (bars, inputs, plugin) => {
    const period = positiveInt(inputs, 'period', 20);
    const out = nullSeries(bars.length);
    for (let i = period - 1; i < bars.length; i++) {
      let pv = 0;
      let vol = 0;
      let valid = true;
      for (let j = i - period + 1; j <= i; j++) {
        const bar = bars[j] as Bar;
        if (![bar.close, bar.volume].every(Number.isFinite) || bar.volume < 0) {
          valid = false;
          break;
        }
        pv += bar.close * bar.volume;
        vol += bar.volume;
      }
      if (valid && vol > 0) out[i] = finite(pv / vol);
    }
    return [makePlot('vwma', `VWMA ${period}`, 'line', styleValue(plugin, inputs, 'line'), out, styleWidth(plugin, inputs))];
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
    return [makePlot('vwap', 'VWAP', 'line', styleValue(plugin, inputs, 'line'), out, styleWidth(plugin, inputs))];
  }),

  new BuiltinExecutor(sessionVwapPlugin, (bars, inputs, plugin) => {
    const out = nullSeries(bars.length);
    let pv = 0;
    let vol = 0;
    let currentDay: number | null = null;
    for (let i = 0; i < bars.length; i++) {
      const bar = bars[i] as Bar;
      if (!Number.isFinite(bar.time)) continue;
      const day = Math.floor(bar.time / 86_400_000);
      if (day !== currentDay) {
        currentDay = day;
        pv = 0;
        vol = 0;
      }
      if (![bar.high, bar.low, bar.close, bar.volume].every(Number.isFinite) || bar.volume < 0) continue;
      pv += ((bar.high + bar.low + bar.close) / 3) * bar.volume;
      vol += bar.volume;
      if (vol > 0) out[i] = finite(pv / vol);
    }
    return [makePlot('session-vwap', 'Session VWAP', 'line', styleValue(plugin, inputs, 'line'), out, styleWidth(plugin, inputs))];
  }),

  new BuiltinExecutor(bollingerPlugin, (bars, inputs, plugin) => {
    const period = positiveInt(inputs, 'period', 20);
    const mult = positiveNumber(inputs, 'stdDev', 2, 100);
    const width = styleWidth(plugin, inputs);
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
      makePlot('bollinger-basis', 'Basis', 'line', styleValue(plugin, inputs, 'basis'), basis, width),
      makePlot('bollinger-band', `Bollinger ${period} (${mult})`, 'band', styleValue(plugin, inputs, 'band'), upper, width, lower),
    ];
  }),

  new BuiltinExecutor(keltnerPlugin, (bars, inputs, plugin) => {
    const period = positiveInt(inputs, 'period', 20);
    const mult = positiveNumber(inputs, 'multiplier', 2, 100);
    const atrPeriod = positiveInt(inputs, 'atrPeriod', 10);
    const width = styleWidth(plugin, inputs);
    const basis = ema(closes(bars), period);
    const atr = wilder(trueRanges(bars), atrPeriod);
    const upper = nullSeries(bars.length);
    const lower = nullSeries(bars.length);
    for (let i = 0; i < bars.length; i++) {
      const b = basis[i] ?? null;
      const a = atr[i] ?? null;
      if (b === null || a === null) continue;
      upper[i] = finite(b + mult * a);
      lower[i] = finite(b - mult * a);
    }
    return [
      makePlot('keltner-basis', 'Basis', 'line', styleValue(plugin, inputs, 'basis'), basis, width),
      makePlot('keltner-band', `Keltner ${period} (${mult})`, 'band', styleValue(plugin, inputs, 'band'), upper, width, lower),
    ];
  }),

  new BuiltinExecutor(donchianPlugin, (bars, inputs, plugin) => {
    const period = positiveInt(inputs, 'period', 20);
    const width = styleWidth(plugin, inputs);
    const upper = rollingExtrema(bars.map((bar) => finite(bar.high)), period, 'max');
    const lower = rollingExtrema(bars.map((bar) => finite(bar.low)), period, 'min');
    const middle = upper.map((u, i) => {
      const l = lower[i] ?? null;
      return u !== null && l !== null ? finite((u + l) / 2) : null;
    });
    return [
      makePlot('donchian-band', `Donchian ${period}`, 'band', styleValue(plugin, inputs, 'band'), upper, width, lower),
      makePlot('donchian-middle', 'Middle', 'line', styleValue(plugin, inputs, 'middle'), middle, width),
    ];
  }),

  new BuiltinExecutor(supertrendPlugin, (bars, inputs, plugin) => {
    const atrPeriod = positiveInt(inputs, 'atrPeriod', 10);
    const mult = positiveNumber(inputs, 'multiplier', 3, 100);
    const width = styleWidth(plugin, inputs);
    const atr = wilder(trueRanges(bars), atrPeriod);
    const up = nullSeries(bars.length);
    const down = nullSeries(bars.length);
    let finalUpper: number | null = null;
    let finalLower: number | null = null;
    let trend: 1 | -1 = 1;
    for (let i = 0; i < bars.length; i++) {
      const bar = bars[i] as Bar;
      const a = atr[i] ?? null;
      if (a === null || !Number.isFinite(bar.high) || !Number.isFinite(bar.low) || !Number.isFinite(bar.close)) continue;
      const hl2 = (bar.high + bar.low) / 2;
      const basicUpper = hl2 + mult * a;
      const basicLower = hl2 - mult * a;
      if (finalUpper === null || finalLower === null) {
        finalUpper = basicUpper;
        finalLower = basicLower;
        trend = bar.close >= hl2 ? 1 : -1;
      } else {
        const prevClose = bars[i - 1]?.close ?? bar.close;
        finalUpper = basicUpper < finalUpper || prevClose > finalUpper ? basicUpper : finalUpper;
        finalLower = basicLower > finalLower || prevClose < finalLower ? basicLower : finalLower;
        if (trend === 1 && bar.close < finalLower) trend = -1;
        else if (trend === -1 && bar.close > finalUpper) trend = 1;
      }
      const line = trend === 1 ? finalLower : finalUpper;
      if (trend === 1) up[i] = finite(line);
      else down[i] = finite(line);
    }
    return [
      makePlot('supertrend-up', 'SuperTrend Up', 'line', styleValue(plugin, inputs, 'up'), up, width),
      makePlot('supertrend-down', 'SuperTrend Down', 'line', styleValue(plugin, inputs, 'down'), down, width),
    ];
  }),

  new BuiltinExecutor(ichimokuPlugin, (bars, inputs, plugin) => {
    const conversionPeriod = positiveInt(inputs, 'conversionPeriod', 9);
    const basePeriod = positiveInt(inputs, 'basePeriod', 26);
    const spanBPeriod = positiveInt(inputs, 'spanBPeriod', 52);
    const displacement = nonNegativeInt(inputs, 'displacement', 26);
    const width = styleWidth(plugin, inputs);
    const highs = bars.map((bar) => finite(bar.high));
    const lows = bars.map((bar) => finite(bar.low));
    const midpoint = (period: number): Series => {
      const high = rollingExtrema(highs, period, 'max');
      const low = rollingExtrema(lows, period, 'min');
      return high.map((h, i) => {
        const l = low[i] ?? null;
        return h !== null && l !== null ? finite((h + l) / 2) : null;
      });
    };
    const conversion = midpoint(conversionPeriod);
    const base = midpoint(basePeriod);
    const spanARaw = conversion.map((c, i) => {
      const b = base[i] ?? null;
      return c !== null && b !== null ? finite((c + b) / 2) : null;
    });
    const spanBRaw = midpoint(spanBPeriod);
    const shift = (series: Series): Series => series.map((_, i) => {
      const source = i - displacement;
      return source >= 0 ? (series[source] ?? null) : null;
    });
    const spanA = shift(spanARaw);
    const spanB = shift(spanBRaw);
    return [
      makePlot('ichimoku-conversion', `Conversion ${conversionPeriod}`, 'line', styleValue(plugin, inputs, 'conversion'), conversion, width),
      makePlot('ichimoku-base', `Base ${basePeriod}`, 'line', styleValue(plugin, inputs, 'base'), base, width),
      makePlot('ichimoku-cloud', `Senkou Span A/B ${displacement}`, 'band', styleValue(plugin, inputs, 'cloud'), spanA, width, spanB),
    ];
  }),

  new BuiltinExecutor(rsiPlugin, (bars, inputs, plugin) => {
    const period = positiveInt(inputs, 'period', 14);
    return [makePlot('rsi', `RSI ${period}`, 'line', styleValue(plugin, inputs, 'line'), rsiSeries(closes(bars), period), styleWidth(plugin, inputs))];
  }),

  new BuiltinExecutor(macdPlugin, (bars, inputs, plugin) => {
    const fast = positiveInt(inputs, 'fast', 12);
    const slow = positiveInt(inputs, 'slow', 26);
    const signal = positiveInt(inputs, 'signal', 9);
    const width = styleWidth(plugin, inputs);
    const src = closes(bars);
    const fastEma = ema(src, fast);
    const slowEma = ema(src, slow);
    const macdLine = nullSeries(src.length);
    for (let i = 0; i < src.length; i++) {
      const f = fastEma[i] ?? null;
      const s = slowEma[i] ?? null;
      if (f !== null && s !== null) macdLine[i] = finite(f - s);
    }
    const signalLine = ema(macdLine, signal);
    const histogram = nullSeries(src.length);
    for (let i = 0; i < src.length; i++) {
      const m = macdLine[i] ?? null;
      const s = signalLine[i] ?? null;
      if (m !== null && s !== null) histogram[i] = finite(m - s);
    }
    return [
      makePlot('macd', `MACD ${fast}/${slow}`, 'line', styleValue(plugin, inputs, 'macd'), macdLine, width),
      makePlot('macd-signal', `Signal ${signal}`, 'line', styleValue(plugin, inputs, 'signal'), signalLine, width),
      makePlot('macd-histogram', 'Histogram', 'histogram', styleValue(plugin, inputs, 'histogram'), histogram, width),
    ];
  }),

  new BuiltinExecutor(stochasticPlugin, (bars, inputs, plugin) => {
    const kPeriod = positiveInt(inputs, 'kPeriod', 14);
    const dPeriod = positiveInt(inputs, 'dPeriod', 3);
    const highs = bars.map((bar) => finite(bar.high));
    const lows = bars.map((bar) => finite(bar.low));
    const src = closes(bars);
    const highest = rollingExtrema(highs, kPeriod, 'max');
    const lowest = rollingExtrema(lows, kPeriod, 'min');
    const rawK = nullSeries(src.length);
    for (let i = 0; i < src.length; i++) {
      const h = highest[i] ?? null;
      const l = lowest[i] ?? null;
      const c = src[i] ?? null;
      if (h === null || l === null || c === null) continue;
      const range = h - l;
      // A flat window has no directional information; 50 is the neutral midpoint.
      rawK[i] = range === 0 ? 50 : finite(((c - l) / range) * 100);
    }
    const k = sma(rawK, 1);
    const d = sma(rawK, dPeriod);
    return [
      makePlot('stochastic-k', `%K ${kPeriod}`, 'line', styleValue(plugin, inputs, 'k'), k),
      makePlot('stochastic-d', `%D ${dPeriod}`, 'line', styleValue(plugin, inputs, 'd'), d),
    ];
  }),

  new BuiltinExecutor(stochRsiPlugin, (bars, inputs, plugin) => {
    const rsiPeriod = positiveInt(inputs, 'rsiPeriod', 14);
    const stochPeriod = positiveInt(inputs, 'stochPeriod', 14);
    const kSmooth = positiveInt(inputs, 'kSmooth', 3);
    const dSmooth = positiveInt(inputs, 'dSmooth', 3);
    const rsi = rsiSeries(closes(bars), rsiPeriod);
    const highest = rollingExtrema(rsi, stochPeriod, 'max');
    const lowest = rollingExtrema(rsi, stochPeriod, 'min');
    const raw = rsi.map((value, i) => {
      const h = highest[i] ?? null;
      const l = lowest[i] ?? null;
      if (value === null || h === null || l === null) return null;
      const range = h - l;
      if (range === 0) return 50;
      return finite(((value - l) / range) * 100);
    });
    const k = sma(raw, kSmooth);
    const d = sma(k, dSmooth);
    return [
      makePlot('stoch-rsi-k', `%K ${stochPeriod}`, 'line', styleValue(plugin, inputs, 'k'), k),
      makePlot('stoch-rsi-d', `%D ${dSmooth}`, 'line', styleValue(plugin, inputs, 'd'), d),
    ];
  }),

  new BuiltinExecutor(cciPlugin, (bars, inputs, plugin) => {
    const period = positiveInt(inputs, 'period', 20);
    const tp = typicalPrices(bars);
    const mean = sma(tp, period);
    const out = nullSeries(bars.length);
    for (let i = period - 1; i < bars.length; i++) {
      const m = mean[i] ?? null;
      const current = tp[i] ?? null;
      if (m === null || current === null) continue;
      let deviation = 0;
      let valid = true;
      for (let j = i - period + 1; j <= i; j++) {
        const v = tp[j] ?? null;
        if (v === null) {
          valid = false;
          break;
        }
        deviation += Math.abs(v - m);
      }
      if (!valid) continue;
      const meanDeviation = deviation / period;
      out[i] = meanDeviation === 0 ? 0 : finite((current - m) / (0.015 * meanDeviation));
    }
    return [makePlot('cci', `CCI ${period}`, 'line', styleValue(plugin, inputs, 'line'), out, styleWidth(plugin, inputs))];
  }),

  new BuiltinExecutor(williamsRPlugin, (bars, inputs, plugin) => {
    const period = positiveInt(inputs, 'period', 14);
    const highest = rollingExtrema(bars.map((bar) => finite(bar.high)), period, 'max');
    const lowest = rollingExtrema(bars.map((bar) => finite(bar.low)), period, 'min');
    const out = nullSeries(bars.length);
    for (let i = 0; i < bars.length; i++) {
      const h = highest[i] ?? null;
      const l = lowest[i] ?? null;
      const c = finite(bars[i]?.close ?? NaN);
      if (h === null || l === null || c === null) continue;
      const range = h - l;
      out[i] = range === 0 ? -50 : finite(((h - c) / range) * -100);
    }
    return [makePlot('williams-r', `Williams %R ${period}`, 'line', styleValue(plugin, inputs, 'line'), out, styleWidth(plugin, inputs))];
  }),

  new BuiltinExecutor(rocPlugin, (bars, inputs, plugin) => {
    const period = positiveInt(inputs, 'period', 9);
    const src = closes(bars);
    const out = nullSeries(src.length);
    for (let i = period; i < src.length; i++) {
      const prev = src[i - period] ?? null;
      const current = src[i] ?? null;
      if (prev === null || current === null || prev === 0) continue;
      out[i] = finite(((current - prev) / prev) * 100);
    }
    return [makePlot('roc', `ROC ${period}`, 'line', styleValue(plugin, inputs, 'line'), out, styleWidth(plugin, inputs))];
  }),

  new BuiltinExecutor(adxPlugin, (bars, inputs, plugin) => {
    const diLength = positiveInt(inputs, 'diLength', 14);
    const adxSmoothing = positiveInt(inputs, 'adxSmoothing', 14);
    const width = styleWidth(plugin, inputs);
    const length = bars.length;
    const tr = nullSeries(length);
    const plusDm = nullSeries(length);
    const minusDm = nullSeries(length);
    for (let i = 1; i < length; i++) {
      const cur = bars[i] as Bar;
      const prev = bars[i - 1] as Bar;
      if (![cur.high, cur.low, cur.close, prev.high, prev.low, prev.close].every(Number.isFinite)) continue;
      tr[i] = finite(Math.max(cur.high - cur.low, Math.abs(cur.high - prev.close), Math.abs(cur.low - prev.close)));
      const upMove = cur.high - prev.high;
      const downMove = prev.low - cur.low;
      plusDm[i] = upMove > downMove && upMove > 0 ? finite(upMove) : 0;
      minusDm[i] = downMove > upMove && downMove > 0 ? finite(downMove) : 0;
    }
    const smoothTr = wilder(tr, diLength);
    const smoothPlus = wilder(plusDm, diLength);
    const smoothMinus = wilder(minusDm, diLength);
    const plusDi = nullSeries(length);
    const minusDi = nullSeries(length);
    const dx = nullSeries(length);
    for (let i = 0; i < length; i++) {
      const st = smoothTr[i] ?? null;
      const sp = smoothPlus[i] ?? null;
      const sm = smoothMinus[i] ?? null;
      if (st === null || sp === null || sm === null) continue;
      const pdi = st > 0 ? (100 * sp) / st : 0;
      const mdi = st > 0 ? (100 * sm) / st : 0;
      plusDi[i] = finite(pdi);
      minusDi[i] = finite(mdi);
      const sum = pdi + mdi;
      dx[i] = sum === 0 ? 0 : finite((100 * Math.abs(pdi - mdi)) / sum);
    }
    const adx = wilder(dx, adxSmoothing);
    return [
      makePlot('adx', `ADX ${adxSmoothing}`, 'line', styleValue(plugin, inputs, 'adx'), adx, width),
      makePlot('adx-plus-di', `+DI ${diLength}`, 'line', styleValue(plugin, inputs, 'plusDi'), plusDi, width),
      makePlot('adx-minus-di', `-DI ${diLength}`, 'line', styleValue(plugin, inputs, 'minusDi'), minusDi, width),
    ];
  }),

  new BuiltinExecutor(atrPlugin, (bars, inputs, plugin) => {
    const period = positiveInt(inputs, 'period', 14);
    return [makePlot('atr', `ATR ${period}`, 'line', styleValue(plugin, inputs, 'line'), wilder(trueRanges(bars), period), styleWidth(plugin, inputs))];
  }),

  new BuiltinExecutor(obvPlugin, (bars, inputs, plugin) => {
    const out = nullSeries(bars.length);
    let running = 0;
    for (let i = 0; i < bars.length; i++) {
      const bar = bars[i] as Bar;
      if (![bar.close, bar.volume].every(Number.isFinite) || bar.volume < 0) continue;
      if (i === 0) {
        out[i] = 0;
        continue;
      }
      const prevClose = finite(bars[i - 1]?.close ?? NaN);
      if (prevClose === null) continue;
      if (bar.close > prevClose) running += bar.volume;
      else if (bar.close < prevClose) running -= bar.volume;
      out[i] = finite(running);
    }
    return [makePlot('obv', 'OBV', 'line', styleValue(plugin, inputs, 'line'), out, styleWidth(plugin, inputs))];
  }),

  new BuiltinExecutor(mfiPlugin, (bars, inputs, plugin) => {
    const period = positiveInt(inputs, 'period', 14);
    const length = bars.length;
    const tp = typicalPrices(bars);
    const positive = nullSeries(length);
    const negative = nullSeries(length);
    for (let i = 1; i < length; i++) {
      const bar = bars[i] as Bar;
      const current = tp[i] ?? null;
      const prev = tp[i - 1] ?? null;
      if (current === null || prev === null || !Number.isFinite(bar.volume) || bar.volume < 0) continue;
      const flow = current * bar.volume;
      if (current > prev) {
        positive[i] = finite(flow);
        negative[i] = 0;
      } else if (current < prev) {
        positive[i] = 0;
        negative[i] = finite(flow);
      } else {
        positive[i] = 0;
        negative[i] = 0;
      }
    }
    const out = nullSeries(length);
    for (let i = period; i < length; i++) {
      let posSum = 0;
      let negSum = 0;
      let valid = true;
      for (let j = i - period + 1; j <= i; j++) {
        const p = positive[j] ?? null;
        const n = negative[j] ?? null;
        if (p === null || n === null) {
          valid = false;
          break;
        }
        posSum += p;
        negSum += n;
      }
      if (!valid) continue;
      const total = posSum + negSum;
      out[i] = total <= 0 ? 50 : finite((100 * posSum) / total);
    }
    return [makePlot('mfi', `MFI ${period}`, 'line', styleValue(plugin, inputs, 'line'), out, styleWidth(plugin, inputs))];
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
