import { afterEach, describe, expect, it } from 'vitest';
import type { Bar } from '../../src/shared/types.js';
import {
  bootstrapIndicatorService, createIndicatorService, handleIndicatorWorkerMessage,
  type WorkspaceFileBridge,
} from '../../src/indicators/index.js';
import type { IndicatorWorkerRequest } from '../../src/indicators/worker-protocol.js';

const originalWorker = (globalThis as { Worker?: unknown }).Worker;
afterEach(() => {
  if (originalWorker === undefined) delete (globalThis as { Worker?: unknown }).Worker;
  else (globalThis as { Worker?: unknown }).Worker = originalWorker;
});

class FakeWorker {
  readonly listeners = new Map<string, ((event: { data: unknown }) => void)[]>();
  addEventListener(kind: string, listener: (event: { data: unknown }) => void): void {
    this.listeners.set(kind, [...(this.listeners.get(kind) ?? []), listener]);
  }
  removeEventListener(): void {}
  terminate(): void {}
  postMessage(request: IndicatorWorkerRequest): void {
    void handleIndicatorWorkerMessage(request).then((response) => {
      for (const listener of this.listeners.get('message') ?? []) listener({ data: response });
    });
  }
}

const bars: Bar[] = [1, 2, 3].map((close, i) => ({
  time: 1_700_000_000_000 + i * 60_000,
  open: close - 0.5, high: close + 1, low: close - 1, close, volume: 10,
}));

const source = "defineStudy({ name: 'Bootstrap', pane: 'overlay' });\nplot('Close', bars.map(b => b.close));";

function delayedBridge(initial: Record<string, string> = {}): WorkspaceFileBridge & {
  readonly files: Map<string, string>;
} {
  const files = new Map<string, string>(Object.entries(initial));
  return {
    files,
    async readWorkspaceFile(path) {
      await new Promise((resolve) => setTimeout(resolve, 5));
      const value = files.get(path);
      if (value === undefined) throw new Error(`ENOENT: ${path}`);
      return value;
    },
    async writeWorkspaceFile(path, content) {
      files.set(path, content);
    },
  };
}

describe('indicator startup bootstrap ordering', () => {
  it('awaits script restoration before returning a worker-backed service', async () => {
    (globalThis as { Worker?: unknown }).Worker = FakeWorker;
    const initial = createIndicatorService();
    const registered = await initial.registerScript(source, 'javascript', 'Bootstrap');
    const bridge = delayedBridge();
    await initial.persistScript(registered.id as string, bridge);

    let probeCompleted = false;
    const service = await bootstrapIndicatorService({
      bridge,
      probe: async () => {
        await new Promise((resolve) => setTimeout(resolve, 5));
        probeCompleted = true;
        return true;
      },
      onWarning: () => undefined,
    });
    expect(probeCompleted).toBe(true);
    // A caller mounting its shell right after bootstrap must already see restored studies.
    expect(service.getPlugin(registered.id as string)?.name).toBe('Bootstrap');
    expect(service.getScriptSource(registered.id as string)).toBe(source);
    expect((await service.compute(registered.id as string, bars, {}))[0]?.values).toEqual([1, 2, 3]);
  });

  it('uses the main-thread sandbox and still restores scripts when worker probing fails or throws', async () => {
    const initial = createIndicatorService();
    const registered = await initial.registerScript(source, 'javascript', 'Bootstrap');
    const bridge = delayedBridge();
    await initial.persistScript(registered.id as string, bridge);

    for (const probe of [async () => false, async () => { throw new Error('CSP blocked worker'); }]) {
      const service = await bootstrapIndicatorService({ bridge, probe, onWarning: () => undefined });
      expect(service.getPlugin(registered.id as string)?.name).toBe('Bootstrap');
      expect((await service.compute(registered.id as string, bars, {}))[0]?.values).toEqual([1, 2, 3]);
    }
  });
});
