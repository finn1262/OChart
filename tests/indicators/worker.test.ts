import { afterEach, describe, expect, it, vi } from 'vitest';
import type { Bar } from '../../src/shared/types.js';
import {
  createIndicatorWorkerRuntimes, handleIndicatorWorkerMessage,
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
  readonly listeners = new Map<string, Set<Listener>>();
  terminated = false;
  failNext = false;
  hang: boolean;

  constructor(readonly url: string | URL, readonly options?: { type?: string }) {
    this.hang = FakeWorker.hangNext;
    FakeWorker.hangNext = false;
    FakeWorker.instances.push(this);
  }

  addEventListener(kind: string, listener: Listener): void {
    const set = this.listeners.get(kind) ?? new Set<Listener>();
    set.add(listener);
    this.listeners.set(kind, set);
  }

  emit(kind: string, event: { readonly data: unknown; readonly message?: string }): void {
    for (const listener of this.listeners.get(kind) ?? []) listener(event);
  }

  postMessage(request: IndicatorWorkerRequest): void {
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
});
