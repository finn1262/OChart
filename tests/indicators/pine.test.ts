import { describe, expect, it } from 'vitest';
import type { Bar } from '../../src/shared/types.js';
import { createPineRuntime, transpilePine } from '../../src/indicators/pine/transpiler.js';
import { executeScript } from '../../src/indicators/quickjs-core.js';

const bars: Bar[] = [10, 12, 11, 13, 12, 14].map((close, i) => ({
  time: 1_700_000_000_000 + i * 60_000,
  open: close - 0.5,
  high: close + 1,
  low: close - 1,
  close,
  volume: 10,
}));

function runPine(source: string) {
  const compiled = transpilePine(source, 'Pine Test');
  expect(compiled.ok).toBe(true);
  if (!compiled.ok) throw new Error(compiled.error.message);
  const inputs = Object.fromEntries(compiled.module.inputs.map((input) => [input.key, input.default]));
  return executeScript({ source: compiled.code, language: 'javascript', bars, inputs });
}

describe('Pine Script v5 original transpiler', () => {
  it('transpiles indicator declarations, inputs, ta.sma/ema/rsi/macd/crossover and math.*', async () => {
    const source = `
//@version=5
indicator("Pine Suite", shorttitle="PS", overlay=true)
len = input.int(3, "Length", minval=1, maxval=100)
src = input.source(close, "Source")
mult = input.float(1.0, "Multiplier")
flag = input.bool(true, "Enabled")
smaVal = ta.sma(src, len)
emaVal = ta.ema(src, len)
rsiVal = ta.rsi(src, len)
hh = ta.highest(high, len)
ll = ta.lowest(low, len)
trVal = ta.tr()
cross = ta.crossover(smaVal, emaVal)
scaled = math.max(math.abs(smaVal * mult), 0) + math.round(trVal)
colorOverride = input.color(color.blue, "Color")
plot(smaVal, "SMA", color=color.blue, linewidth=2)
plot(emaVal, "EMA", color=color.orange)
plot(rsiVal, "RSI", color=color.purple)
plot(hh - ll, "Range")
plot(trVal, "TR")
plot(cross ? 1 : 0, "Cross")
plot(scaled, "Scaled")
plotshape(cross, title="Cross Marker", style="triangleup", location="abovebar", color=color.green)
hline(70, "Overbought", color=color.red)
bgcolor(close > open ? color.green : na)
`;
    const result = await runPine(source);
    expect(result.error).toBeUndefined();
    const byName = new Map(result.plots.map((p) => [p.name, p]));
    expect(byName.size).toBe(10);
    expect(byName.get('SMA')?.values).toEqual([null, null, 11, 12, 12, 13]);
    // EMA(3) alpha=0.5 seeded with SMA(10,12,11)=11 → 12, 12, 13
    expect(byName.get('EMA')?.values).toEqual([null, null, 11, 12, 12, 13]);
    expect(byName.get('RSI')?.values[5]).toBeCloseTo(100 - 100 / 4.4, 9);
    expect(byName.get('TR')?.values[0]).toBe(2);
    expect(byName.get('Cross')?.values.every((v) => v === 0 || v === null)).toBe(true);
    expect(byName.get('Overbought')?.values).toEqual(new Array(bars.length).fill(70));
    expect(byName.get('Cross Marker')?.kind).toBe('dots');
    expect(byName.get('Background')?.values).toEqual([1, 1, 1, 1, 1, 1]);
  });

  it('supports tuple destructuring of ta.macd, if/else, for, := and history indexing', async () => {
    const source = `
//@version=5
indicator("Flow", overlay=false)
[macdLine, signalLine, histLine] = ta.macd(close, 2, 3, 2)
total = 0.0
for i = 0 to 2 by 1
    total := total + i
if close[1] > close
    plot(-1, "Down")
else
    plot(1, "Up")
plot(macdLine, "MACD")
plot(signalLine, "Signal")
plot(histLine, "Hist")
plot(total, "Loop Sum")
`;
    const result = await runPine(source);
    expect(result.error).toBeUndefined();
    const byName = new Map(result.plots.map((p) => [p.name, p]));
    expect(byName.get('MACD')?.values[2]).toBeCloseTo(0, 9);
    expect(byName.get('MACD')?.values[3]).toBeCloseTo(1 / 3, 9);
    expect(byName.get('Loop Sum')?.values).toEqual(new Array(6).fill(3));
    expect(byName.get('Up')?.values[0]).toBe(1);
  });

  it('extracts inputs and pane metadata', () => {
    const compiled = transpilePine('//@version=5\nindicator("Inputs", overlay=true)\nlen = input.int(7, "Length")\nplot(ta.sma(close, len))');
    expect(compiled.ok).toBe(true);
    if (!compiled.ok) return;
    expect(compiled.module.name).toBe('Inputs');
    expect(compiled.module.pane).toBe('overlay');
    expect(compiled.module.inputs).toEqual([{ key: 'len', label: 'Length', type: 'integer', default: 7 }]);
  });

  it('implements the ScriptRuntime contract through createPineRuntime', async () => {
    const runtime = createPineRuntime();
    const compiled = await runtime.compile('//@version=5\nindicator("Runtime", overlay=false)\nplot(ta.sma(close, 3), "SMA")', 'Runtime');
    expect(compiled.error).toBeUndefined();
    const result = await runtime.execute(compiled.module as NonNullable<typeof compiled.module>, bars, {});
    expect(result.error).toBeUndefined();
    expect(result.plots[0]?.name).toBe('SMA');
    expect(result.plots[0]?.values.slice(2)).toEqual([11, 12, 12, 13]);
    runtime.dispose();
  });

  it('runs inside the QuickJS sandbox with no host globals', async () => {
    const result = await runPine('//@version=5\nindicator("Sandbox")\nplot(ta.sma(close, 2), "SMA")');
    expect(result.error).toBeUndefined();
    expect(result.plots[0]?.values[1]).toBe(11);
  });

  it('returns clear structured errors for unsupported versions, declarations and functions', () => {
    const cases: readonly { source: string; unsupported: string; message: RegExp; line: number }[] = [
      { source: '//@version=4\nindicator("Old")\nplot(close)', unsupported: 'version-4', message: /v5/, line: 1 },
      { source: '//@version=5\nstrategy("Bot")\nplot(close)', unsupported: 'strategy', message: /not supported/, line: 2 },
      { source: '//@version=5\nindicator("X", timeframe="1D")\nplot(close)', unsupported: 'indicator.timeframe', message: /timeframe/, line: 2 },
      { source: '//@version=5\nindicator("X")\nplot(ta.atr(14))', unsupported: 'ta.atr', message: /Unsupported function/, line: 3 },
      { source: '//@version=5\nindicator("X")\nplot(security("BTCUSD", "1D", close))', unsupported: 'identifier:security', message: /Unsupported identifier/, line: 3 },
      { source: '//@version=5\nindicator("X")\nplot(math.random())', unsupported: 'math.random', message: /Unsupported function/, line: 3 },
      { source: '//@version=5\nindicator("X")\nplot(foo)', unsupported: 'identifier:foo', message: /Unsupported identifier/, line: 3 },
      { source: '//@version=5\nindicator("X")\nplot(close)\nindicator("Y")', unsupported: 'multiple-indicators', message: /Only one indicator/, line: 4 },
    ];
    for (const testCase of cases) {
      const compiled = transpilePine(testCase.source);
      expect(compiled.ok).toBe(false);
      if (!compiled.ok) {
        expect(compiled.error.unsupported).toBe(testCase.unsupported);
        expect(compiled.error.message).toMatch(testCase.message);
        expect(compiled.error.line).toBe(testCase.line);
      }
    }
  });
});
