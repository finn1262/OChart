import { fileURLToPath } from 'node:url';
import { describe, expect, it } from 'vitest';
import type { Bar, StudyInstance } from '../../src/shared/types.js';
import {
  createIndicatorService, handleIndicatorWorkerMessage, type WorkspaceFileBridge,
} from '../../src/indicators/index.js';
import { computeStudyPanes } from '../../src/indicators/panes.js';
import { createPythonRuntime } from '../../src/indicators/python-worker.js';
import { INDICATOR_WORKER_CHANNEL, type IndicatorWorkerExecuteRequest } from '../../src/indicators/worker-protocol.js';

const pyodideIndexURL = fileURLToPath(new URL('../../node_modules/pyodide/', import.meta.url));

function seededBars(count: number): Bar[] {
  let state = 424242;
  const next = (): number => {
    state = (Math.imul(state, 1664525) + 1013904223) >>> 0;
    return state / 0x1_0000_0000;
  };
  const bars: Bar[] = [];
  let close = 50;
  for (let i = 0; i < count; i++) {
    const open = close;
    close = Math.max(1, open + (next() - 0.48) * 2);
    bars.push({
      time: 1_700_000_000_000 + i * 60_000,
      open,
      high: Math.max(open, close) + next(),
      low: Math.min(open, close) - next(),
      close,
      volume: Math.round(10 + next() * 90),
    });
  }
  return bars;
}

const bars = seededBars(60);

function memoryBridge(initial: Record<string, string> = {}): WorkspaceFileBridge & { readonly files: Map<string, string> } {
  const files = new Map<string, string>(Object.entries(initial));
  return {
    files,
    async readWorkspaceFile(path) {
      const value = files.get(path);
      if (value === undefined) throw new Error(`ENOENT: ${path}`);
      return value;
    },
    async writeWorkspaceFile(path, content) { files.set(path, content); },
  };
}

function smaReference(closes: readonly number[], period: number): (number | null)[] {
  return closes.map((_, i) => {
    if (i < period - 1) return null;
    let sum = 0;
    for (let j = i - period + 1; j <= i; j++) sum += closes[j] as number;
    return sum / period;
  });
}

function expectClose(actual: readonly (number | null)[], expected: readonly (number | null)[]): void {
  expect(actual.length).toBe(expected.length);
  for (let i = 0; i < expected.length; i++) {
    const a = actual[i];
    const e = expected[i];
    if (e === null) { expect(a, `index ${i}`).toBeNull(); continue; }
    expect(typeof a, `index ${i}`).toBe('number');
    expect(Math.abs((a as number) - e)).toBeLessThanOrEqual(1e-9 * Math.max(1, Math.abs(e)));
  }
}

const jsPaneScript = `defineStudy({
  name: 'Verify JS Range',
  pane: 'pane',
  inputs: [
    { key: 'period', label: 'Length', type: 'integer', default: 3, min: 1, max: 50 },
    { key: 'scale', label: 'Scale', type: 'number', default: 1, min: 0.1, max: 10 },
  ],
  styles: [{ key: 'line', label: 'Line color', default: '#4f9cff' }],
});
const out = [];
for (let i = 0; i < bars.length; i++) {
  let hi = -Infinity, lo = Infinity;
  for (let j = Math.max(0, i - inputs.period + 1); j <= i; j++) {
    hi = Math.max(hi, bars[j].high);
    lo = Math.min(lo, bars[j].low);
  }
  out.push((hi - lo) * inputs.scale);
}
plot('Range', out, { color: styles.line, kind: 'line', lineWidth: 3 });
`;

const jsOverlayScript = `defineStudy({
  name: 'Verify JS EMA',
  pane: 'overlay',
  inputs: [{ key: 'period', label: 'Length', type: 'integer', default: 4, min: 1, max: 50 }],
  styles: [{ key: 'line', label: 'Line color', default: '#26a69a' }],
});
const period = inputs.period;
const alpha = 2 / (period + 1);
const out = new Array(bars.length).fill(null);
let seed = 0, count = 0, prev = null;
for (let i = 0; i < bars.length; i++) {
  const c = bars[i].close;
  if (prev === null) {
    seed += c; count++;
    if (count === period) { prev = seed / period; out[i] = prev; }
  } else {
    prev = alpha * c + (1 - alpha) * prev;
    out[i] = prev;
  }
}
plot('EMA', out, { color: styles.line, kind: 'line' });
`;

const tsScript = `defineStudy({
  name: 'Verify TS Momentum',
  pane: 'pane',
  inputs: [{ key: 'lookback', label: 'Lookback', type: 'integer', default: 5, min: 1, max: 50 }],
  styles: [{ key: 'line', label: 'Line color', default: '#f0b90b' }],
});
const lookback: number = inputs.lookback;
const values: number[] = [];
for (let i = 0; i < bars.length; i++) {
  if (i < lookback) { values.push(null as unknown as number); }
  else { values.push(bars[i].close - bars[i - lookback].close); }
}
plot('Momentum', values, { color: styles.line, kind: 'line' });
`;

const pineOscScript = [
  '//@version=5',
  'indicator("Verify Pine Osc", overlay=false)',
  'len = input.int(3, "Length", minval=1, maxval=50)',
  'diff = ta.sma(close, len) - close',
  'plot(diff, "Diff", color=color.orange, linewidth=2)',
].join('\n');

const pineOverlayScript = [
  '//@version=5',
  'indicator("Verify Pine Overlay", overlay=true)',
  'len = input.int(4, "Length", minval=1, maxval=50)',
  'tint = input.color(color.teal, "Line tint")',
  'plot(ta.sma(close, len), "SMA", color=color.teal)',
  'plot(close, "Close", color=color.blue)',
  'plotshape(close > open, title="Up", style="triangleup", location="belowbar", color=color.green)',
  'hline(100, "Level", color=color.gray)',
].join('\n');

const pineColourInputScript = [
  '//@version=5',
  'indicator("Verify Pine Tint", overlay=true)',
  'tint = input.color(color.red, "Tint")',
  'plot(close, "Close", color=tint)',
].join('\n');

const pythonScript = [
  "STUDY = {",
  "    'name': 'Verify Python SMA',",
  "    'pane': 'pane',",
  "    'inputs': [{'key': 'period', 'label': 'Length', 'type': 'integer', 'default': 3, 'min': 1, 'max': 50}],",
  "    'styles': [{'key': 'line', 'label': 'Line color', 'default': '#26a69a'}],",
  '}',
  '',
  'def compute(bars, inputs):',
  "    period = int(inputs['period'])",
  '    values = []',
  '    for i, bar in enumerate(bars):',
  '        if i < period - 1:',
  '            values.append(None)',
  '        else:',
  "            window = bars[i - period + 1:i + 1]",
  "            values.append(sum(b['close'] for b in window) / period)",
  "    ochart_plot('SMA', values, {'color': styles['line'], 'kind': 'line', 'lineWidth': 2})",
].join('\n');

function pythonService(bridge?: WorkspaceFileBridge) {
  return createIndicatorService({
    pythonRuntime: createPythonRuntime({ indexURL: pyodideIndexURL }),
    ...(bridge === undefined ? {} : { bridge }),
  });
}

describe('sandboxed custom scripts produce aligned plots and resolved styles', () => {
  it('JavaScript pane script: outputs align with bars, inputs/styles resolve, pane metadata is correct', async () => {
    const service = createIndicatorService();
    const registered = await service.registerScript(jsPaneScript, 'javascript', 'Verify JS Range');
    expect(registered.error).toBeUndefined();
    const id = registered.id as string;
    expect(id).toMatch(/^script-javascript-/);
    expect(service.getPlugin(id)?.pane).toBe('pane');
    expect(service.getPlugin(id)?.inputs.map((i) => i.key)).toEqual(['period', 'scale']);
    expect(service.getPlugin(id)?.styles).toEqual([{ key: 'line', label: 'Line color', default: '#4f9cff' }]);

    const plots = await service.compute(id, bars, {});
    expect(plots.length).toBe(1);
    expect(plots[0]?.values.length).toBe(bars.length);
    expect(plots[0]?.color).toBe('#4f9cff');
    expect(plots[0]?.lineWidth).toBe(3);
    expect(plots[0]?.kind).toBe('line');
    // Default period 3, scale 1: range over the last 3 bars including current.
    for (const index of [0, 1, 10, bars.length - 1]) {
      let hi = -Infinity;
      let lo = Infinity;
      for (let j = Math.max(0, index - 2); j <= index; j++) {
        hi = Math.max(hi, (bars[j] as Bar).high);
        lo = Math.min(lo, (bars[j] as Bar).low);
      }
      expect(plots[0]?.values[index] as number).toBeCloseTo(hi - lo, 9);
    }
    const edited = await service.compute(id, bars, { period: 5, scale: 2.5, 'style.line': '#ff00aa' });
    expect(edited[0]?.color).toBe('#ff00aa');
    let hi = -Infinity;
    let lo = Infinity;
    for (let j = bars.length - 5; j < bars.length; j++) {
      hi = Math.max(hi, (bars[j] as Bar).high);
      lo = Math.min(lo, (bars[j] as Bar).low);
    }
    expect(edited[0]?.values[bars.length - 1] as number).toBeCloseTo((hi - lo) * 2.5, 9);
  });

  it('JavaScript overlay script matches an independent EMA reference and records no lookahead', async () => {
    const service = createIndicatorService();
    const registered = await service.registerScript(jsOverlayScript, 'javascript', 'Verify JS EMA');
    const id = registered.id as string;
    expect(service.getPlugin(id)?.pane).toBe('overlay');
    const plots = await service.compute(id, bars, { period: 4 });
    const closes = bars.map((b) => b.close);
    const expected: (number | null)[] = new Array(bars.length).fill(null);
    let prev: number | null = null;
    for (let i = 0; i < closes.length; i++) {
      const c = closes[i] as number;
      if (prev === null) {
        if (i === 3) { prev = closes.slice(0, 4).reduce((a, b) => a + b, 0) / 4; expected[i] = prev; }
      } else {
        prev = (2 / 5) * c + (3 / 5) * prev;
        expected[i] = prev;
      }
    }
    expectClose(plots[0]?.values ?? [], expected);
    // Appending a bar does not change earlier values.
    const appended = [...bars, { ...(bars[bars.length - 1] as Bar), time: (bars[bars.length - 1] as Bar).time + 60_000, close: 999, high: 1000, low: 998 }];
    const longer = await service.compute(id, appended, { period: 4 });
    expectClose(longer[0]?.values.slice(0, bars.length) ?? [], expected);
  });

  it('TypeScript script strips types, runs in QuickJS and returns bar-aligned values', async () => {
    const service = createIndicatorService();
    const registered = await service.registerScript(tsScript, 'typescript', 'Verify TS Momentum');
    expect(registered.error).toBeUndefined();
    const id = registered.id as string;
    expect(id).toMatch(/^script-typescript-/);
    expect(service.getPlugin(id)?.pane).toBe('pane');
    const plots = await service.compute(id, bars, { lookback: 5 });
    expect(plots[0]?.values.length).toBe(bars.length);
    for (let i = 0; i < bars.length; i++) {
      if (i < 5) expect(plots[0]?.values[i]).toBeNull();
      else expect(plots[0]?.values[i] as number).toBeCloseTo((bars[i] as Bar).close - (bars[i - 5] as Bar).close, 9);
    }
    const custom = await service.compute(id, bars, { lookback: 2, 'style.line': '#00ff00' });
    expect(custom[0]?.color).toBe('#00ff00');
    expect(custom[0]?.values[2] as number).toBeCloseTo((bars[2] as Bar).close - (bars[0] as Bar).close, 9);
  });

  it('Pine Script v5 subset executes with pane routing, inputs and editable plot styles', async () => {
    const service = createIndicatorService();
    const registered = await service.registerScript(pineOscScript, 'pine', 'Verify Pine Osc');
    expect(registered.error).toBeUndefined();
    const id = registered.id as string;
    expect(id).toMatch(/^pine-/);
    const plugin = service.getPlugin(id);
    expect(plugin?.pane).toBe('pane');
    expect(plugin?.inputs).toEqual([{ key: 'len', label: 'Length', type: 'integer', default: 3, min: 1, max: 50 }]);
    expect(plugin?.styles).toEqual([{ key: 'p0', label: 'Diff color', default: '#ff9800' }]);
    const plots = await service.compute(id, bars, {});
    const closes = bars.map((b) => b.close);
    const sma = smaReference(closes, 3);
    expect(plots[0]?.name).toBe('Diff');
    expect(plots[0]?.color).toBe('#ff9800');
    expect(plots[0]?.lineWidth).toBe(2);
    expect(plots[0]?.values.length).toBe(bars.length);
    expectClose(plots[0]?.values ?? [], sma.map((v, i) => (v === null ? null : v - (closes[i] as number))));
    const styled = await service.compute(id, bars, { len: 5, 'style.p0': '#123456' });
    expect(styled[0]?.color).toBe('#123456');
    expectClose(styled[0]?.values ?? [], smaReference(closes, 5).map((v, i) => (v === null ? null : v - (closes[i] as number))));
    service.dispose?.();
  });

  it('Pine overlay script exposes a style descriptor per static plot/hline/shape and applies only the edited one', async () => {
    const service = createIndicatorService();
    const registered = await service.registerScript(pineOverlayScript, 'pine', 'Verify Pine Overlay');
    expect(registered.error).toBeUndefined();
    const id = registered.id as string;
    const plugin = service.getPlugin(id);
    expect(plugin?.pane).toBe('overlay');
    expect(plugin?.styles).toEqual([
      { key: 'p0', label: 'SMA color', default: '#009688' },
      { key: 'p1', label: 'Close color', default: '#42a5f5' },
      { key: 'p2', label: 'Up color', default: '#26a69a' },
      { key: 'p3', label: 'Level color', default: '#9e9e9e' },
    ]);
    const plots = await service.compute(id, bars, { 'style.p1': '#ff00aa', 'style.p3': '#abcdef' });
    const byName = new Map(plots.map((p) => [p.name, p]));
    expect(byName.get('SMA')?.color).toBe('#009688');
    expect(byName.get('Close')?.color).toBe('#ff00aa');
    expect(byName.get('Up')?.color).toBe('#26a69a');
    expect(byName.get('Up')?.kind).toBe('dots');
    expect(byName.get('Level')?.color).toBe('#abcdef');
    expect(byName.get('Level')?.values.every((v) => v === 100)).toBe(true);
    expect(byName.get('SMA')?.values.length).toBe(bars.length);
  });

  it('Pine plot colored by an input.color keeps the input colour (no style descriptor needed)', async () => {
    const service = createIndicatorService();
    const registered = await service.registerScript(pineColourInputScript, 'pine', 'Verify Pine Tint');
    expect(registered.error).toBeUndefined();
    const id = registered.id as string;
    const plugin = service.getPlugin(id);
    expect(plugin?.inputs.find((i) => i.key === 'tint')?.type).toBe('color');
    expect(plugin?.inputs.find((i) => i.key === 'tint')?.default).toBe('#ef5350');
    expect(plugin?.styles).toEqual([]);
    expect((await service.compute(id, bars, {}))[0]?.color).toBe('#ef5350');
    expect((await service.compute(id, bars, { tint: '#00ff00' }))[0]?.color).toBe('#00ff00');
  });

  it('worker-channel Pine execution applies resolved style overrides', async () => {
    const request: IndicatorWorkerExecuteRequest = {
      channel: INDICATOR_WORKER_CHANNEL, id: 7, runtime: 'quickjs', kind: 'execute', language: 'pine',
      source: pineOscScript, bars, inputs: { len: 3, 'style.p0': '#ff00aa' },
    };
    const response = await handleIndicatorWorkerMessage(request);
    expect(response.ok).toBe(true);
    if (response.ok) {
      expect(response.plots?.[0]?.color).toBe('#ff00aa');
      expect(response.plots?.[0]?.values.length).toBe(bars.length);
      const closes = bars.map((b) => b.close);
      const expectedDiff = smaReference(closes, 3).map((v, i) => (v === null ? null : v - (closes[i] as number)));
      expectClose(response.plots?.[0]?.values ?? [], expectedDiff);
    }
    const compile = await handleIndicatorWorkerMessage({
      channel: INDICATOR_WORKER_CHANNEL, id: 8, runtime: 'quickjs', kind: 'compile', language: 'pine',
      source: pineOscScript, name: 'Worker Pine',
    });
    expect(compile.ok).toBe(true);
    if (compile.ok) {
      expect(compile.module?.styles).toEqual([{ key: 'p0', label: 'Diff color', default: '#ff9800' }]);
    }
  });

  it('Python Pyodide script runs in the sandbox with pane metadata, inputs and styles', async () => {
    const service = pythonService();
    const registered = await service.registerScript(pythonScript, 'python', 'Verify Python SMA');
    expect(registered.error).toBeUndefined();
    const id = registered.id as string;
    expect(id).toMatch(/^python-/);
    const plugin = service.getPlugin(id);
    expect(plugin?.pane).toBe('pane');
    expect(plugin?.inputs.map((i) => i.key)).toEqual(['period']);
    expect(plugin?.styles).toEqual([{ key: 'line', label: 'Line color', default: '#26a69a' }]);
    const plots = await service.compute(id, bars, {});
    const closes = bars.map((b) => b.close);
    expect(plots.length).toBe(1);
    expect(plots[0]?.values.length).toBe(bars.length);
    expect(plots[0]?.color).toBe('#26a69a');
    expectClose(plots[0]?.values ?? [], smaReference(closes, 3));
    const edited = await service.compute(id, bars, { period: 7, 'style.line': '#ff00aa' });
    expect(edited[0]?.color).toBe('#ff00aa');
    expectClose(edited[0]?.values ?? [], smaReference(closes, 7));
    service.dispose?.();
  }, 60_000);

  it('Python script errors are clear and include a line number when available', async () => {
    const service = pythonService();
    const broken = [
      "STUDY = {'name': 'Broken Python', 'pane': 'overlay'}",
      'def compute(bars, inputs):',
      '    raise ValueError("python boom")',
    ].join('\n');
    const registered = await service.registerScript(broken, 'python', 'Broken Python');
    expect(registered.error).toBeUndefined();
    const result = await service.computeResult(registered.id as string, bars, {});
    expect(result.plots).toEqual([]);
    expect(result.error?.message).toMatch(/python boom/);
    expect(result.error?.line).toBe(3);
    const blocked = await service.registerScript('import os\n', 'python', 'Blocked');
    expect(blocked.id).toBeUndefined();
    expect(blocked.error).toMatch(/blocked/i);
    expect(blocked.error).toMatch(/line 1/);
    service.dispose?.();
  }, 60_000);
});

describe('pane routing with custom scripts and clear error surfacing', () => {
  it('routes overlay and pane scripts to the price rect and stacked oscillator lanes', async () => {
    const service = createIndicatorService();
    const jsPane = (await service.registerScript(jsPaneScript, 'javascript')).id as string;
    const jsOverlay = (await service.registerScript(jsOverlayScript, 'javascript')).id as string;
    const pinePane = (await service.registerScript(pineOscScript, 'pine')).id as string;
    const pineOverlay = (await service.registerScript(pineOverlayScript, 'pine')).id as string;
    const plugins = service.listPlugins()
      .map((entry) => service.getPlugin(entry.id))
      .filter((plugin): plugin is NonNullable<typeof plugin> => plugin !== undefined);
    const studies: StudyInstance[] = [
      { id: 'st-js-pane', pluginId: jsPane, pane: 1, inputs: {}, styles: {}, visible: true },
      { id: 'st-overlay', pluginId: jsOverlay, pane: 'overlay', inputs: {}, styles: {}, visible: true },
      { id: 'st-pine-pane', pluginId: pinePane, pane: 1, inputs: {}, styles: {}, visible: true },
      { id: 'st-pine-overlay', pluginId: pineOverlay, pane: 'overlay', inputs: {}, styles: {}, visible: true },
      { id: 'st-hidden', pluginId: jsPane, pane: 1, inputs: {}, styles: {}, visible: false },
    ];
    const plotsByStudy = new Map<string, readonly import('../../src/shared/types.js').Plot[]>([
      ['st-js-pane', await service.compute(jsPane, bars, {})],
      ['st-overlay', await service.compute(jsOverlay, bars, {})],
      ['st-pine-pane', await service.compute(pinePane, bars, {})],
      ['st-pine-overlay', await service.compute(pineOverlay, bars, {})],
    ]);
    const layout = computeStudyPanes(studies, { plugins, plotsByStudy });
    expect([...layout.assignments.entries()]).toEqual([
      ['st-js-pane', 1], ['st-overlay', 'overlay'], ['st-pine-pane', 2], ['st-pine-overlay', 'overlay'],
    ]);
    expect(layout.panes.map((p) => p.pluginId)).toEqual([jsPane, pinePane]);
    expect(layout.panes.map((p) => p.index)).toEqual([1, 2]);
    expect(layout.overlayPlots.map((p) => p.name)).toEqual(['EMA', 'SMA', 'Close', 'Up', 'Level']);

    // Hiding the first oscillator script renumbers the remaining lane to 1.
    const withoutFirst = computeStudyPanes(studies.filter((s) => s.id !== 'st-js-pane'), { plugins, plotsByStudy });
    expect([...withoutFirst.assignments.entries()]).toEqual([
      ['st-overlay', 'overlay'], ['st-pine-pane', 1], ['st-pine-overlay', 'overlay'],
    ]);
    // Every plot is aligned with the bar array.
    for (const pane of layout.panes) {
      for (const item of pane.plots) expect(item.normalizedValues.length).toBe(bars.length);
    }
    service.dispose?.();
  });

  it('surfaces JS runtime errors with line numbers and keeps other studies computable', async () => {
    const service = createIndicatorService();
    const broken = "defineStudy({ name: 'Broken', pane: 'overlay' });\nconst x = 1;\nthrow new Error('js boom');";
    const registered = await service.registerScript(broken, 'javascript', 'Broken');
    expect(registered.error).toBeUndefined();
    const result = await service.computeResult(registered.id as string, bars, {});
    expect(result.plots).toEqual([]);
    expect(result.error?.message).toMatch(/js boom/);
    expect(result.error?.line).toBe(3);
    // compile-time errors are structured and do not register a plugin
    const compileError = await service.registerScript('defineStudy({ name: 1 });\nconst x: = ;', 'typescript', 'Bad TS');
    expect(compileError.id).toBeUndefined();
    expect(compileError.error).toBeTruthy();
    // sibling built-in stays unaffected
    expect((await service.compute('sma', bars, { period: 5 })).length).toBe(1);
  });

  it('flags non-finite and mis-sized script plot values at the host boundary', async () => {
    const service = createIndicatorService();
    const tooLong = "defineStudy({ name: 'Too Long' });\nplot('Long', [...bars.map(b => b.close), 1]);";
    const idLong = (await service.registerScript(tooLong, 'javascript')).id as string;
    const longResult = await service.computeResult(idLong, bars, {});
    expect(longResult.error?.message).toMatch(/exceeds bars length/);

    const nonFinite = "defineStudy({ name: 'Non Finite' });\nplot('Mixed', bars.map((b, i) => i === 0 ? 0 / 0 : i === 1 ? 1 / 0 : b.close));";
    const idNonFinite = (await service.registerScript(nonFinite, 'javascript')).id as string;
    const plots = await service.compute(idNonFinite, bars, {});
    expect(plots[0]?.values[0]).toBeNull();
    expect(plots[0]?.values[1]).toBeNull();
    expect(plots[0]?.values[2] as number).toBeCloseTo((bars[2] as Bar).close, 12);
    expect(plots[0]?.values.length).toBe(bars.length);
  });
});

describe('script persistence, edit, delete and restore across restarts', () => {
  it('persists and restores JS, Pine and Python scripts with identical deterministic IDs and values', async () => {
    const bridge = memoryBridge();
    const first = pythonService(bridge);
    const jsId = (await first.registerScript(jsPaneScript, 'javascript', 'Verify JS Range')).id as string;
    const pineId = (await first.registerScript(pineOscScript, 'pine', 'Verify Pine Osc')).id as string;
    const pyId = (await first.registerScript(pythonScript, 'python', 'Verify Python SMA')).id as string;
    for (const id of [jsId, pineId, pyId]) {
      const written = await first.persistScript(id, bridge);
      expect(written.ok).toBe(true);
    }
    const manifest = JSON.parse(bridge.files.get('scripts/index.json') ?? '{}') as { entries: { id: string; file: string }[] };
    expect(manifest.entries.map((entry) => entry.id)).toEqual([jsId, pineId, pyId]);
    expect(manifest.entries.map((entry) => entry.file)).toEqual([
      `scripts/${jsId}.js`, `scripts/${pineId}.pine`, `scripts/${pyId}.py`,
    ]);

    const jsValues = (await first.compute(jsId, bars, {})).map((p) => p.values);
    const pyValues = (await first.compute(pyId, bars, {})).map((p) => p.values);
    first.dispose?.();

    // Restart: brand-new service instance restores every script from the workspace files.
    const restarted = pythonService(bridge);
    const report = await restarted.restoreScripts({ bridge });
    expect(report.failed).toEqual([]);
    expect(report.restored.sort()).toEqual([jsId, pineId, pyId].sort());
    expect(restarted.getPlugin(jsId)?.pane).toBe('pane');
    expect(restarted.getPlugin(pineId)?.pane).toBe('pane');
    expect(restarted.getPlugin(pyId)?.pane).toBe('pane');
    expect(restarted.getPlugin(pyId)?.styles).toEqual([{ key: 'line', label: 'Line color', default: '#26a69a' }]);
    expect((await restarted.compute(jsId, bars, {})).map((p) => p.values)).toEqual(jsValues);
    expect((await restarted.compute(pyId, bars, {})).map((p) => p.values)).toEqual(pyValues);

    // Editing source yields a new deterministic ID; persisting + deleting the old one updates the manifest.
    const editedSource = jsPaneScript.replace("name: 'Verify JS Range'", "name: 'Verify JS Range v2'");
    const editedId = (await restarted.registerScript(editedSource, 'javascript')).id as string;
    expect(editedId).not.toBe(jsId);
    expect((await restarted.persistScript(editedId, bridge)).ok).toBe(true);
    expect((await restarted.deleteScript(jsId, bridge)).ok).toBe(true);
    const updated = JSON.parse(bridge.files.get('scripts/index.json') ?? '{}') as { entries: { id: string }[] };
    expect(updated.entries.map((entry) => entry.id).sort()).toEqual([editedId, pineId, pyId].sort());
    // The old source remains referencable through recovery if a workspace still cites it.
    const legacy = pythonService(bridge);
    const legacyReport = await legacy.restoreScripts({ bridge, knownIds: [jsId] });
    expect(legacyReport.restored).toEqual(expect.arrayContaining([jsId, editedId, pineId, pyId]));
    restarted.dispose?.();
    legacy.dispose?.();
  }, 60_000);

  it('recompiling an edited script keeps plots aligned and errors persist without corrupting the manifest', async () => {
    const service = createIndicatorService();
    const original = "defineStudy({ name: 'Recalc', pane: 'overlay' });\nplot('V', bars.map(b => b.close));";
    const first = await service.registerScript(original, 'javascript', 'Recalc');
    expect(first.error).toBeUndefined();
    const plots1 = await service.compute(first.id as string, bars, {});
    expectClose(plots1[0]?.values ?? [], bars.map((b) => b.close));
    const v2 = "defineStudy({ name: 'Recalc', pane: 'overlay' });\nplot('V', bars.map(b => b.close * 2));";
    const second = await service.registerScript(v2, 'javascript', 'Recalc');
    expect(second.id).not.toBe(first.id);
    const plots2 = await service.compute(second.id as string, bars, {});
    expectClose(plots2[0]?.values ?? [], bars.map((b) => b.close * 2));
    const broken = "defineStudy({ name: 'Recalc', pane: 'overlay' });\nthrow new Error('bad edit');";
    const third = await service.registerScript(broken, 'javascript', 'Recalc');
    const failed = await service.computeResult(third.id as string, bars, {});
    expect(failed.error?.message).toMatch(/bad edit/);
    // Original registrations still compute unaffected.
    expectClose((await service.compute(first.id as string, bars, {}))[0]?.values ?? [], bars.map((b) => b.close));
  });
});
