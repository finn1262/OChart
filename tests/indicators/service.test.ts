import type { ScriptRuntime } from '../src/shared/contracts.js';
import { describe, expect, it } from 'vitest';
import type { Bar } from '../../src/shared/types.js';
import { createIndicatorService, IndicatorRegistry } from '../../src/indicators/index.js';

const bars: Bar[] = [1, 2, 3, 4, 5].map((close, i) => ({
  time: 1_700_000_000_000 + i * 60_000,
  open: close - 0.5,
  high: close + 1,
  low: close - 1,
  close,
  volume: 10,
}));

describe('IndicatorService contract', () => {
  it('lists the built-ins and computes a built-in study', async () => {
    const service = createIndicatorService();
    const plugins = service.listPlugins();
    expect(plugins.map((p) => p.id)).toEqual([
      'sma', 'ema', 'wma', 'hma', 'vwma', 'vwap', 'session-vwap', 'bollinger', 'keltner', 'donchian', 'supertrend', 'ichimoku', 'rsi', 'macd', 'stochastic', 'stoch-rsi', 'cci', 'williams-r', 'roc', 'adx', 'atr', 'obv', 'mfi', 'volume',
    ]);
    expect(plugins.find((p) => p.id === 'rsi')?.pane).toBe('pane');
    const plots = await service.compute('sma', bars, { period: 3 });
    expect(plots[0]?.values).toEqual([null, null, 2, 3, 4]);
  });

  it('registers and computes JavaScript, TypeScript and Pine scripts through one interface', async () => {
    const service = createIndicatorService();
    const js = await service.registerScript("plot('Close', bars.map(b => b.close));", 'javascript', 'Close JS');
    expect(js.error).toBeUndefined();
    expect(js.id).toBeDefined();
    expect(service.listPlugins().some((p) => p.id === js.id)).toBe(true);
    expect((await service.compute(js.id as string, bars, {}))[0]?.values).toEqual([1, 2, 3, 4, 5]);

    const ts = await service.registerScript("const period: number = 3;\nplot('Avg', bars.map((b, i) => i >= period - 1 ? b.close : null));", 'typescript', 'Avg TS');
    expect(ts.error).toBeUndefined();
    expect((await service.compute(ts.id as string, bars, {}))[0]?.values).toEqual([null, null, 3, 4, 5]);

    const pine = await service.registerScript('//@version=5\nindicator("Pine SMA", overlay=true)\nplot(ta.sma(close, 3), "SMA")', 'pine', 'Pine SMA');
    expect(pine.error).toBeUndefined();
    expect((await service.compute(pine.id as string, bars, {}))[0]?.values).toEqual([null, null, 2, 3, 4]);
  });

  it('returns structured compile errors for scripts and rejects unknown plugins', async () => {
    const service = createIndicatorService();
    const pineError = await service.registerScript('//@version=4\nindicator("Old")\nplot(close)', 'pine');
    expect(pineError.id).toBeUndefined();
    expect(pineError.error).toContain('v5');
    expect(pineError.error).toContain('line 1');
    expect(pineError.error).toContain('unsupported: version-4');

    const pyError = await service.registerScript('import os\n', 'python');
    expect(pyError.id).toBeUndefined();
    expect(pyError.error).toContain('blocked');
    expect(pyError.error).toContain('line 1');

    await expect(service.compute('does-not-exist', bars, {})).rejects.toThrow(/Unknown indicator plugin/);
  });

  it('exposes a single registry for built-ins and custom executors', () => {
    const registry = new IndicatorRegistry();
    expect(registry.getPlugin('ema')?.name).toBe('Exponential Moving Average');
    registry.registerExecutor({
      plugin: { id: 'custom', name: 'Custom', inputs: [], styles: [], pane: 'overlay' },
      compute: () => ({ plots: [{ id: 'c', name: 'C', kind: 'line', color: '#fff', values: [1] }] }),
    });
    expect(registry.listPlugins().some((p) => p.id === 'custom')).toBe(true);
    registry.dispose();
  });
});

it('registered Python script uses runtime.compile so execution has its source', async () => {
  const compiledSources = new Map<string, string>();
  const pythonRuntime: ScriptRuntime = {
    language: 'python',
    async compile(source, name) {
      const id = 'python-test';
      compiledSources.set(id, source);
      return { module: { id, language: 'python', name: name ?? 'Test', inputs: [], styles: [], pane: 'overlay' } };
    },
    async execute(_module, bars) {
      const source = compiledSources.get('python-test');
      if (!source) return { plots: [], error: { message: 'Python script has not been compiled' } };
      return { plots: [{ id: 'p', name: 'Test', kind: 'line', color: '#2dd4bf', values: bars.map((b) => b.close) }] };
    },
    dispose() { compiledSources.clear(); },
  };
  const service = createIndicatorService({ pythonRuntime });
  const registered = await service.registerScript('ochart_plot("Test", [1, 2])', 'python', 'Test');
  expect(registered.error).toBeUndefined();
  const plots = await service.compute(registered.id!, [
    { time: 60_000, open: 1, high: 2, low: 1, close: 1.5, volume: 10 },
    { time: 120_000, open: 1.5, high: 3, low: 1.5, close: 2.5, volume: 10 },
  ], {});
  expect(plots[0]?.values).toEqual([1.5, 2.5]);
});
