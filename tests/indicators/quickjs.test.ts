import { describe, expect, it } from 'vitest';
import type { Bar } from '../../src/shared/types.js';
import { compileScript, createScriptExecutor, executeScript } from '../../src/indicators/quickjs-core.js';
import { handleQuickJSMessage } from '../../src/indicators/quickjs-worker.js';
import { createIndicatorService } from '../../src/indicators/index.js';
import { stripTypeScript } from '../../src/indicators/ts-strip.js';

const bars: Bar[] = [1, 2, 3, 4, 5, 6].map((close, i) => ({
  time: 1_700_000_000_000 + i * 60_000,
  open: close - 0.5,
  high: close + 1,
  low: close - 1,
  close,
  volume: 10,
}));

describe('QuickJS WASM sandbox', () => {
  it('exposes no fs, network, require, process, DOM, eval or Function globals', async () => {
    const source = `
      const forbidden = {
        fetch: typeof fetch,
        WebSocket: typeof WebSocket,
        require: typeof require,
        process: typeof process,
        document: typeof document,
        window: typeof window,
        eval: typeof eval,
        Function: typeof Function,
        Promise: typeof Promise,
        Date: typeof Date,
        importScripts: typeof importScripts,
        XMLHttpRequest: typeof XMLHttpRequest,
      };
      let requireThrows = false;
      try { require('fs'); } catch { requireThrows = true; }
      let fetchThrows = false;
      try { fetch('https://example.invalid'); } catch { fetchThrows = true; }
      for (const key of Object.keys(forbidden)) {
        if (forbidden[key] !== 'undefined') throw new Error('host global exposed: ' + key);
      }
      plot('probe', [requireThrows ? 1 : 0, fetchThrows ? 1 : 0], { color: '#ffffff' });
    `;
    const result = await executeScript({ source, language: 'javascript', bars });
    expect(result.error).toBeUndefined();
    expect(result.plots.length).toBe(1);
    expect(result.plots[0]?.values.slice(0, 2)).toEqual([1, 1]);
  });

  it('interrupts infinite loops and reports a structured error', async () => {
    const result = await executeScript({
      source: 'while (true) {}',
      language: 'javascript',
      bars,
      cpuTimeoutMs: 60,
    });
    expect(result.plots).toEqual([]);
    expect(result.error?.message).toMatch(/limit exceeded|interrupted/i);
    expect(typeof result.error?.line).toBe('number');
  });

  it('compiles and executes a JS indicator with defineStudy metadata, inputs and styles', async () => {
    const source = `
      defineStudy({
        name: 'My SMA',
        pane: 'overlay',
        inputs: [{ key: 'period', label: 'Length', type: 'integer', default: 3, min: 1, max: 100 }],
        styles: [{ key: 'line', label: 'Line color', default: '#f0b90b' }],
      });
      const sum = [];
      for (let i = 0; i < bars.length; i++) {
        let acc = 0;
        for (let j = Math.max(0, i - inputs.period + 1); j <= i; j++) acc += bars[j].close;
        sum.push(i >= inputs.period - 1 ? acc / inputs.period : null);
      }
      plot('My SMA', sum, { color: styles.line, kind: 'line', lineWidth: 3 });
      const upper = sum.map((v) => v === null ? null : v + 1);
      const lower = sum.map((v) => v === null ? null : v - 1);
      plot('My Band', upper, { kind: 'band', values2: lower, color: '#4f9cff' });
    `;
    const compiled = await compileScript(source, 'javascript');
    expect(compiled.error).toBeUndefined();
    expect(compiled.module?.name).toBe('My SMA');
    expect(compiled.module?.pane).toBe('overlay');
    expect(compiled.module?.inputs[0]?.default).toBe(3);
    expect(compiled.module?.styles[0]?.default).toBe('#f0b90b');

    const executor = createScriptExecutor(compiled.module as NonNullable<typeof compiled.module>, source);
    const result = executor.compute(bars, { period: 2, 'style.line': '#ff0000' });
    expect(result.error).toBeUndefined();
    expect(result.plots[0]?.color).toBe('#ff0000');
    expect(result.plots[0]?.lineWidth).toBe(3);
    expect(result.plots[0]?.values).toEqual([null, 1.5, 2.5, 3.5, 4.5, 5.5]);
    expect(result.plots[1]?.kind).toBe('band');
    expect(result.plots[1]?.values2).toEqual([null, 0.5, 1.5, 2.5, 3.5, 4.5]);
  });

  it('strips TypeScript annotations and executes a typed script', async () => {
    const source = `
      interface Settings { period: number; }
      defineStudy({ name: 'Typed EMA', inputs: [{ key: 'period', label: 'Length', type: 'integer', default: 3 }], styles: [] });
      const period: number = Number(inputs.period);
      const alpha: number = 2 / (period + 1);
      let prev: number | null = null;
      const values: Array<number | null> = [];
      for (const bar of bars) {
        const close: number = bar.close as number;
        prev = prev === null ? close : alpha * close + (1 - alpha) * prev;
        values.push(prev);
      }
      plot('EMA', values, '#26a69a');
    `;
    const stripped = stripTypeScript(source);
    expect(stripped.error).toBeUndefined();
    expect(stripped.code).not.toContain('interface');
    expect(stripped.code).not.toContain('period: number');

    const compiled = await compileScript(source, 'typescript');
    expect(compiled.error).toBeUndefined();
    const executor = createScriptExecutor(compiled.module as NonNullable<typeof compiled.module>, source);
    const result = executor.compute(bars, { period: 3 });
    expect(result.error).toBeUndefined();
    expect(result.plots[0]?.values[0]).toBe(1);
    expect(result.plots[0]?.values[1]).toBeCloseTo(1.5, 9);
    expect(result.plots[0]?.values[5]).toBeCloseTo(5.03125, 9);
  });

  it('rejects unsupported TypeScript constructs with line and unsupported fields', async () => {
    const result = await compileScript('class Foo { x: number = 1; }', 'typescript');
    expect(result.error?.message).toMatch(/not supported/);
    expect(result.error?.line).toBe(1);
    expect(result.error?.unsupported).toBe('class');
  });

  it('reports runtime errors with line numbers', async () => {
    const result = await executeScript({ source: "plot('ok', [1]);\nthrow new Error('boom');", language: 'javascript', bars });
    expect(result.plots).toEqual([]);
    expect(result.error?.message).toContain('boom');
    expect(result.error?.line).toBe(2);
  });

  it('handles worker compile/execute/dispose messages', async () => {
    const compiled = await handleQuickJSMessage({ id: 1, type: 'compile', source: "plot('Close', bars.map(b => b.close));", language: 'javascript' });
    expect(compiled.ok).toBe(true);
    const executed = await handleQuickJSMessage({ id: 2, type: 'execute', source: "plot('Close', bars.map(b => b.close));", language: 'javascript', bars, inputs: {} });
    expect(executed.ok).toBe(true);
    if (executed.ok) expect(executed.plots?.[0]?.values).toEqual([1, 2, 3, 4, 5, 6]);
    const disposed = await handleQuickJSMessage({ id: 3, type: 'dispose' });
    expect(disposed.ok).toBe(true);
  });
});

describe('metadata and constructor-chain sandbox hardening', () => {
  it('interrupts infinite loops in defineStudy metadata evaluation promptly', async () => {
    const source = 'defineStudy((() => { while (true) {} })());';
    const started = Date.now();
    const compiled = await compileScript(source, 'javascript');
    expect(Date.now() - started).toBeLessThan(3_000);
    expect(compiled.error?.message).toMatch(/limit|interrupted|CPU/i);

    const service = createIndicatorService();
    const registered = await service.registerScript(source, 'javascript');
    expect(registered.id).toBeUndefined();
    expect(registered.error).toMatch(/limit|interrupted|CPU/i);
  }, 10_000);

  it('neutralises the constructor chain so Function cannot be reached from objects', async () => {
    const result = await executeScript({
      source: `
        let escaped = false;
        try { ({}).constructor.constructor('return 7')(); escaped = true; } catch {}
        let arrayEscaped = false;
        try { [].constructor.constructor('return 7')(); arrayEscaped = true; } catch {}
        let fnEscaped = false;
        try { (() => {}).constructor('return 7')(); fnEscaped = true; } catch {}
        plot('escape', [escaped ? 1 : 0, arrayEscaped ? 1 : 0, fnEscaped ? 1 : 0]);
      `,
      language: 'javascript',
      bars,
    });
    expect(result.error).toBeUndefined();
    expect(result.plots[0]?.values.slice(0, 3)).toEqual([0, 0, 0]);
  });
});
