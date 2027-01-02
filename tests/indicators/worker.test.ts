import { afterEach, describe, expect, it, vi } from 'vitest';
import type { Bar } from '../../src/shared/types.js';
import {
  createIndicatorWorkerRuntimes, handleIndicatorWorkerMessage, probeIndicatorWorker,
} from '../../src/indicators/worker-runtime.js';
import {
  INDICATOR_WORKER_CHANNEL, isIndicatorWorkerRequest, type IndicatorWorkerRequest,
  type IndicatorWorkerResponse,
} from '../../src/indicators/worker-protocol.js';
import { ScriptComputeError } from '../../src/indicators/errors.js';

const bars: Bar[] = [1, 2, 3, 4].map((close, i) => ({
  time: 1_700_000_000_000 + i * 60_000,
  open: close - 0.5,
  high: close + 1,
  low: close - 1,
  close,
  volume: 10,
}));

const styledSource = `defineStudy({
  name: 'Styled',
  inputs: [{ key: 'period', label: 'Length', type: 'integer', default: 2 }],
  styles: [{ key: 'line', label: 'Line', default: '#26a69a' }],
});
plot('Value', bars.map(b => b.close), { color: styles.line });
`;

type Listener = (event: { readonly data: unknown; readonly message?: string }) => void;

class FakeWorker {
  static instances: FakeWorker[] = [];
  static hangNext = false;
  static throwOnConstruct = false;
  static errorOnProbe = false;
  readonly listeners = new Map<string, Set<Listener>>();
  terminated = false;
  failNext = false;
  hang: boolean;

  constructor(readonly url: string | URL, readonly options?: { type?: string }) {
    if (FakeWorker.throwOnConstruct) {
      FakeWorker.throwOnConstruct = false;
      throw new Error('worker blocked by CSP');
    }
    this.hang = FakeWorker.hangNext;
    FakeWorker.hangNext = false;
    FakeWorker.instances.push(this);
  }

  emitError(message: string): void {
    this.emit('error', { data: undefined, message });
  }

  addEventListener(kind: string, listener: Listener): void {
    const set = this.listeners.get(kind) ?? new Set<Listener>();
    set.add(listener);
    this.listeners.set(kind, set);
  }

  removeEventListener(kind: string, listener: Listener): void {
    this.listeners.get(kind)?.delete(listener);
  }

  emit(kind: string, event: { readonly data: unknown; readonly message?: string }): void {
    for (const listener of this.listeners.get(kind) ?? []) listener(event);
  }

  postMessage(request: IndicatorWorkerRequest): void {
    if (request.kind === 'probe' && FakeWorker.errorOnProbe) {
      FakeWorker.errorOnProbe = false;
      queueMicrotask(() => this.emitError('worker script blocked by CSP'));
      return;
    }
    if (this.hang) return;
    if (this.failNext) {
      this.failNext = false;
      this.emit('error', { data: undefined, message: 'sandbox crashed' });
      return;
    }
    void handleIndicatorWorkerMessage(request).then(
      (response) => this.emit('message', { data: response }),
      (failure: unknown) => {
        const response: IndicatorWorkerResponse = {
          channel: INDICATOR_WORKER_CHANNEL,
          id: request.id,
          ok: false,
          error: {
            message: failure instanceof Error ? failure.message : String(failure),
            unsupported: 'worker-error',
          },
        };
        this.emit('message', { data: response });
      },
    );
  }

  terminate(): void {
    this.terminated = true;
  }
}

const originalWorker = globalThis.Worker;
afterEach(() => {
  FakeWorker.instances = [];
  FakeWorker.hangNext = false;
  FakeWorker.throwOnConstruct = false;
  FakeWorker.errorOnProbe = false;
  if (originalWorker === undefined) delete (globalThis as { Worker?: unknown }).Worker;
  else (globalThis as { Worker?: unknown }).Worker = originalWorker;
  vi.useRealTimers();
});

describe('indicator Web Worker runtime', () => {
  it('handles channel-tagged compile and execute requests and tags structured errors', async () => {
    const compile = await handleIndicatorWorkerMessage({
      channel: INDICATOR_WORKER_CHANNEL, id: 1, runtime: 'quickjs', kind: 'compile',
      language: 'javascript', source: styledSource, name: 'Styled',
    });
    expect(compile.ok).toBe(true);
    expect(compile.channel).toBe(INDICATOR_WORKER_CHANNEL);
    if (!compile.ok || !compile.module) throw new Error('expected module');
    expect(compile.module.inputs[0]?.key).toBe('period');

    const executed = await handleIndicatorWorkerMessage({
      channel: INDICATOR_WORKER_CHANNEL, id: 2, runtime: 'quickjs', kind: 'execute',
      language: 'javascript', source: styledSource, bars,
      inputs: { period: 2 }, styles: { line: '#ff0000' },
    });
    expect(executed.ok).toBe(true);
    if (!executed.ok) throw new Error('expected plots');
    expect(executed.plots?.[0]?.color).toBe('#ff0000');
    expect(executed.plots?.[0]?.values).toEqual([1, 2, 3, 4]);

    const failed = await handleIndicatorWorkerMessage({
      channel: INDICATOR_WORKER_CHANNEL, id: 3, runtime: 'quickjs', kind: 'execute',
      language: 'javascript', source: "plot('ok', [1]);\nthrow new Error('worker boom');", bars, inputs: {},
    });
    expect(failed.ok).toBe(false);
    if (failed.ok) throw new Error('expected error');
    expect(failed.error.message).toContain('worker boom');
    expect(failed.error.line).toBe(2);
    expect(isIndicatorWorkerRequest({ runtime: 'quickjs', kind: 'compile' })).toBe(false);
  });

  it('runs user scripts off the UI thread via ScriptRuntime adapters', async () => {
    (globalThis as { Worker?: unknown }).Worker = FakeWorker;
    const runtimes = createIndicatorWorkerRuntimes();
    const compiled = await runtimes.javascript.compile(styledSource, 'Styled');
    expect(compiled.error).toBeUndefined();
    const module = compiled.module as NonNullable<typeof compiled.module>;
    expect(FakeWorker.instances.length).toBe(1);
    expect(FakeWorker.instances[0]?.options?.type).toBe('module');

    const result = await runtimes.javascript.execute(module, bars, { period: 2, 'style.line': '#00ff00' });
    expect(result.error).toBeUndefined();
    expect(result.plots[0]?.color).toBe('#00ff00');
    expect(result.plots[0]?.values).toEqual([1, 2, 3, 4]);
    runtimes.bridge.dispose();
    expect(FakeWorker.instances[0]?.terminated).toBe(true);
  });

  it('surfaces worker crashes and timeouts as structured ScriptError', async () => {
    (globalThis as { Worker?: unknown }).Worker = FakeWorker;
    const bridge = createIndicatorWorkerRuntimes().bridge;
    await bridge.request({
      runtime: 'quickjs', kind: 'compile', language: 'javascript',
      source: styledSource, name: 'Styled',
    });
    FakeWorker.instances[0]!.failNext = true;
    const crashed = await bridge.request({
      runtime: 'quickjs', kind: 'compile', language: 'javascript',
      source: styledSource, name: 'Styled',
    }).catch((failure: unknown) => failure);
    expect(crashed).toBeInstanceOf(ScriptComputeError);
    expect((crashed as ScriptComputeError).detail.unsupported).toBe('worker-crash');

    vi.useFakeTimers();
    FakeWorker.hangNext = true;
    const timedOut = bridge.request({
      runtime: 'quickjs', kind: 'compile', language: 'javascript',
      source: styledSource, name: 'Styled',
    });
    const assertion = expect(timedOut).rejects.toMatchObject({
      detail: { unsupported: 'worker-timeout' },
    });
    await vi.advanceTimersByTimeAsync(15_001);
    await assertion;
    bridge.dispose();
  });

  it('probes worker availability before use and detects async CSP/scheme load failures', async () => {
    (globalThis as { Worker?: unknown }).Worker = FakeWorker;
    expect(await probeIndicatorWorker('ochart://renderer/bundle.js', 1_000)).toBe(true);
    expect(FakeWorker.instances[0]?.terminated).toBe(true);

    FakeWorker.throwOnConstruct = true;
    expect(await probeIndicatorWorker('ochart://renderer/bundle.js', 1_000)).toBe(false);

    FakeWorker.errorOnProbe = true;
    expect(await probeIndicatorWorker('ochart://renderer/bundle.js', 1_000)).toBe(false);

    vi.useFakeTimers();
    FakeWorker.hangNext = true;
    const probe = probeIndicatorWorker('ochart://renderer/bundle.js', 250);
    const check = expect(probe).resolves.toBe(false);
    await vi.advanceTimersByTimeAsync(251);
    await check;
  });

  it('falls back to the main-thread sandbox after an async worker error, preserving compiled scripts', async () => {
    (globalThis as { Worker?: unknown }).Worker = FakeWorker;
    const fallbacks: string[] = [];
    const runtimes = createIndicatorWorkerRuntimes({
      onFallback: (runtime) => fallbacks.push(runtime),
    });
    const js = await runtimes.javascript.compile(styledSource, 'Styled');
    const ts = await runtimes.typescript.compile(
      'const p: number = 2;\nplot("Close", bars.map(b => b.close / p));',
      'TS',
    );
    const pine = await runtimes.pine.compile(
      '//@version=5\nindicator("Pine SMA", overlay=true)\nplot(ta.sma(close, 2), "SMA")',
      'Pine SMA',
    );
    expect([js.error, ts.error, pine.error]).toEqual([undefined, undefined, undefined]);
    expect(runtimes.isFallback('quickjs')).toBe(false);

    // Simulate an async CSP/scheme worker failure after the worker was already used.
    FakeWorker.instances[0]!.emitError('worker blocked by CSP');
    expect(fallbacks).toEqual(['quickjs']);
    expect(runtimes.isFallback('quickjs')).toBe(true);

    const jsAfter = await runtimes.javascript.execute(js.module as NonNullable<typeof js.module>, bars, {
      period: 3, 'style.line': '#ff0000',
    });
    expect(jsAfter.error).toBeUndefined();
    expect(jsAfter.plots[0]?.color).toBe('#ff0000');
    expect(jsAfter.plots[0]?.values).toEqual([1, 2, 3, 4]);

    const tsAfter = await runtimes.typescript.execute(ts.module as NonNullable<typeof ts.module>, bars, {});
    expect(tsAfter.error).toBeUndefined();
    expect(tsAfter.plots[0]?.values).toEqual([0.5, 1, 1.5, 2]);

    const pineAfter = await runtimes.pine.execute(pine.module as NonNullable<typeof pine.module>, bars, {});
    expect(pineAfter.error).toBeUndefined();
    expect(pineAfter.plots[0]?.values).toEqual([null, 1.5, 2.5, 3.5]);
    runtimes.bridge.dispose();
  });

  it('routes Pine compile/execute through the QuickJS worker channel', async () => {
    const source = '//@version=5\nindicator("Worker Pine", overlay=true)\nplot(ta.sma(close, 2), "SMA")';
    const compiled = await handleIndicatorWorkerMessage({
      channel: INDICATOR_WORKER_CHANNEL, id: 10, runtime: 'quickjs', kind: 'compile',
      language: 'pine', source, name: 'Worker Pine',
    });
    expect(compiled.ok).toBe(true);
    expect(compiled.module?.id).toMatch(/^pine-[0-9a-f]{8}$/);
    const executed = await handleIndicatorWorkerMessage({
      channel: INDICATOR_WORKER_CHANNEL, id: 11, runtime: 'quickjs', kind: 'execute',
      language: 'pine', source, bars, inputs: {},
    });
    expect(executed.ok).toBe(true);
    if (!executed.ok) throw new Error('expected plots');
    expect(executed.plots?.[0]?.values).toEqual([null, 1.5, 2.5, 3.5]);
  });

  it('rejects only the failing runtime pending requests and clears sibling timers', async () => {
    (globalThis as { Worker?: unknown }).Worker = FakeWorker;
    const bridge = createIndicatorWorkerRuntimes().bridge;
    vi.useFakeTimers();
    FakeWorker.hangNext = true;
    const quickjsA = bridge.request({
      runtime: 'quickjs', kind: 'compile', language: 'javascript', source: styledSource, name: 'A',
    });
    const quickjsB = bridge.request({
      runtime: 'quickjs', kind: 'compile', language: 'javascript', source: styledSource, name: 'B',
    });
    const python = bridge.request({
      runtime: 'python', kind: 'compile', language: 'python',
      source: 'ochart_plot("ok", [1, 2])', name: 'Py',
    });

    // The hung quickjs worker times out; both quickjs pending entries must be rejected
    // and their timers cleared, while the python request stays alive and resolves.
    const checkA = expect(quickjsA).rejects.toMatchObject({ detail: { unsupported: 'worker-timeout' } });
    const checkB = expect(quickjsB).rejects.toMatchObject({ detail: { unsupported: 'worker-timeout' } });
    await vi.advanceTimersByTimeAsync(15_001);
    await Promise.all([checkA, checkB]);
    vi.useRealTimers();
    const py = await python;
    expect(py.module?.language).toBe('python');
    bridge.dispose();
  });
});
