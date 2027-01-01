import type {
  Bar, IndicatorInputs, IndicatorResult, Plot, ScriptLanguage, ScriptModule,
} from '../shared/types.js';
import type { ScriptRuntime } from '../shared/contracts.js';
import { handleQuickJSMessage, type QuickJSWorkerResponse } from './quickjs-worker.js';
import { handlePythonMessage, type PythonWorkerResponse } from './python-worker.js';
import { ScriptComputeError, toScriptError, type ScriptError } from './errors.js';
import { resolveIndicatorConfiguration } from './settings.js';
import {
  INDICATOR_WORKER_CHANNEL, isIndicatorWorkerRequest,
  type IndicatorWorkerCompileRequest, type IndicatorWorkerExecuteRequest,
  type IndicatorWorkerRequest, type IndicatorWorkerResponse,
} from './worker-protocol.js';

export const DEFAULT_WORKER_TIMEOUT_MS = 15_000;

function toChannelResponse(response: QuickJSWorkerResponse | PythonWorkerResponse): IndicatorWorkerResponse {
  if (response.ok) {
    return {
      channel: INDICATOR_WORKER_CHANNEL,
      id: response.id,
      ok: true,
      ...(response.module ? { module: response.module } : {}),
      ...(response.plots ? { plots: response.plots } : {}),
    };
  }
  return {
    channel: INDICATOR_WORKER_CHANNEL,
    id: response.id,
    ok: false,
    error: {
      message: response.error.message,
      ...(response.error.line === undefined ? {} : { line: response.error.line }),
      ...(response.error.unsupported === undefined ? {} : { unsupported: response.error.unsupported }),
    },
  };
}

/** Executes channel-tagged compile/execute requests in a worker without host or DOM APIs. */
export async function handleIndicatorWorkerMessage(
  request: IndicatorWorkerRequest,
): Promise<IndicatorWorkerResponse> {
  try {
    if (request.runtime === 'quickjs') {
      const language = request.language === 'typescript' ? 'typescript' : 'javascript';
      const response = request.kind === 'compile'
        ? await handleQuickJSMessage({
            id: request.id, type: 'compile', source: request.source, language,
            ...(request.name === undefined ? {} : { name: request.name }),
          })
        : await handleQuickJSMessage({
            id: request.id, type: 'execute', source: request.source, language,
            bars: request.bars, inputs: request.inputs,
            ...(request.styles === undefined ? {} : { styles: request.styles }),
          });
      return toChannelResponse(response);
    }
    const response = request.kind === 'compile'
      ? await handlePythonMessage({
          id: request.id, type: 'compile', source: request.source,
          ...(request.name === undefined ? {} : { name: request.name }),
          ...(request.indexURL === undefined ? {} : { indexURL: request.indexURL }),
        })
      : await handlePythonMessage({
          id: request.id, type: 'execute', source: request.source,
          bars: request.bars, inputs: request.inputs,
          ...(request.styles === undefined ? {} : { styles: request.styles }),
          ...(request.indexURL === undefined ? {} : { indexURL: request.indexURL }),
          ...(request.interruptBuffer === undefined ? {} : { interruptBuffer: request.interruptBuffer }),
        });
    return toChannelResponse(response);
  } catch (failure) {
    return {
      channel: INDICATOR_WORKER_CHANNEL,
      id: request.id,
      ok: false,
      error: toScriptError(failure),
    };
  }
}

/** Mounts the unified indicator worker message loop when running inside a Web Worker. */
export function mountIndicatorWorker(): boolean {
  const scope = globalThis as unknown as DedicatedWorkerGlobalScope;
  if (typeof window !== 'undefined' || typeof document !== 'undefined' ||
      typeof scope.addEventListener !== 'function' || typeof scope.postMessage !== 'function') {
    return false;
  }
  scope.addEventListener('message', (event: MessageEvent<unknown>) => {
    const request = event.data;
    if (!isIndicatorWorkerRequest(request)) return;
    void handleIndicatorWorkerMessage(request).then(
      (response) => scope.postMessage(response),
      (failure: unknown) => {
        const response: IndicatorWorkerResponse = {
          channel: INDICATOR_WORKER_CHANNEL,
          id: request.id,
          ok: false,
          error: toScriptError(failure),
        };
        scope.postMessage(response);
      },
    );
  });
  return true;
}

type PendingRequest = {
  readonly resolve: (value: { readonly module?: ScriptModule; readonly plots?: readonly Plot[] }) => void;
  readonly reject: (reason: unknown) => void;
  readonly timer: ReturnType<typeof setTimeout>;
};

type WorkerRequestPayload =
  | Omit<IndicatorWorkerCompileRequest, 'channel' | 'id'>
  | Omit<IndicatorWorkerExecuteRequest, 'channel' | 'id'>;
/** Request/response bridge to lazily spawned QuickJS and Pyodide Web Workers. */
export class IndicatorWorkerBridge {
  private readonly workers = new Map<'quickjs' | 'python', Worker>();
  private readonly pending = new Map<number, PendingRequest>();
  private sequence = 0;
  private disposed = false;

  constructor(
    private readonly workerUrl: string | URL,
    private readonly timeoutMs = DEFAULT_WORKER_TIMEOUT_MS,
  ) {}

  private workerFor(runtime: 'quickjs' | 'python'): Worker {
    const existing = this.workers.get(runtime);
    if (existing) return existing;
    const worker = new Worker(this.workerUrl, { type: 'module' });
    worker.addEventListener('message', (event: MessageEvent<unknown>) => {
      const response = event.data;
      if (!response || typeof response !== 'object') return;
      const obj = response as Record<string, unknown>;
      if (obj['channel'] !== INDICATOR_WORKER_CHANNEL || typeof obj['id'] !== 'number') return;
      const entry = this.pending.get(obj['id']);
      if (!entry) return;
      clearTimeout(entry.timer);
      this.pending.delete(obj['id']);
      if (obj['ok'] === true) {
        entry.resolve({
          ...(obj['module'] ? { module: obj['module'] as ScriptModule } : {}),
          ...(obj['plots'] ? { plots: obj['plots'] as readonly Plot[] } : {}),
        });
      } else {
        const error = obj['error'] as ScriptError | undefined;
        entry.reject(new ScriptComputeError(error ?? { message: 'Indicator worker failed' }));
      }
    });
    worker.addEventListener('error', (event) => {
      const message = event.message || 'Indicator worker crashed';
      this.failWorker(runtime, { message, unsupported: 'worker-crash' });
    });
    worker.addEventListener('messageerror', () => {
      this.failWorker(runtime, { message: 'Indicator worker message could not be deserialized', unsupported: 'worker-message-error' });
    });
    this.workers.set(runtime, worker);
    return worker;
  }

  private failWorker(runtime: 'quickjs' | 'python', detail: ScriptError): void {
    const worker = this.workers.get(runtime);
    if (worker) {
      worker.terminate();
      this.workers.delete(runtime);
    }
    for (const [id, entry] of [...this.pending]) {
      clearTimeout(entry.timer);
      this.pending.delete(id);
      entry.reject(new ScriptComputeError(detail));
    }
  }

  request(payload: WorkerRequestPayload): Promise<{ readonly module?: ScriptModule; readonly plots?: readonly Plot[] }> {
    if (this.disposed) return Promise.reject(new ScriptComputeError({ message: 'Indicator worker disposed', unsupported: 'worker-disposed' }));
    const worker = this.workerFor(payload.runtime);
    const id = ++this.sequence;
    const message: IndicatorWorkerRequest = {
      ...payload,
      channel: INDICATOR_WORKER_CHANNEL,
      id,
    } as IndicatorWorkerRequest;
    return new Promise((resolve, reject) => {
      const timer = setTimeout(() => {
        this.pending.delete(id);
        worker.terminate();
        this.workers.delete(payload.runtime);
        reject(new ScriptComputeError({
          message: `Indicator worker timed out after ${this.timeoutMs} ms`,
          unsupported: 'worker-timeout',
        }));
      }, this.timeoutMs);
      this.pending.set(id, { resolve, reject, timer });
      try {
        worker.postMessage(message);
      } catch (failure) {
        clearTimeout(timer);
        this.pending.delete(id);
        reject(failure);
      }
    });
  }

  dispose(): void {
    this.disposed = true;
    for (const entry of this.pending.values()) clearTimeout(entry.timer);
    this.pending.clear();
    for (const worker of this.workers.values()) worker.terminate();
    this.workers.clear();
  }
}

/** Creates ScriptRuntime adapters that execute user scripts in Web Workers. */
export function createIndicatorWorkerRuntimes(options?: {
  readonly workerUrl?: string | URL;
  readonly timeoutMs?: number;
}): {
  readonly javascript: ScriptRuntime;
  readonly typescript: ScriptRuntime;
  readonly python: ScriptRuntime;
  readonly bridge: IndicatorWorkerBridge;
} {
  const bridge = new IndicatorWorkerBridge(
    options?.workerUrl ?? new URL('./bundle.js', import.meta.url),
    options?.timeoutMs,
  );

  const adapter = (language: ScriptLanguage, runtime: 'quickjs' | 'python'): ScriptRuntime => {
    const sources = new Map<string, { readonly source: string; readonly name?: string }>();
    return {
      language,
      async compile(source, name) {
        try {
          const response = await bridge.request({
            runtime, kind: 'compile', language, source,
            ...(name === undefined ? {} : { name }),
          });
          if (!response.module) return { error: { message: 'Script compilation produced no module' } };
          sources.set(response.module.id, { source, ...(name === undefined ? {} : { name }) });
          return { module: response.module };
        } catch (failure) {
          return { error: failure instanceof ScriptComputeError ? failure.detail : toScriptError(failure) };
        }
      },
      async execute(module: ScriptModule, bars: readonly Bar[], inputs: IndicatorInputs): Promise<IndicatorResult> {
        const stored = sources.get(module.id);
        if (!stored) {
          const error: ScriptError = { message: 'Script has not been compiled', unsupported: 'missing-source' };
          return { plots: [], error };
        }
        const resolved = resolveIndicatorConfiguration(module, inputs);
        try {
          const response = await bridge.request({
            runtime, kind: 'execute', language,
            source: stored.source,
            bars,
            inputs: resolved.inputs,
            styles: resolved.styles,
          });
          return { plots: response.plots ?? [] };
        } catch (failure) {
          return { plots: [], error: failure instanceof ScriptComputeError ? failure.detail : toScriptError(failure) };
        }
      },
      dispose() {
        sources.clear();
        bridge.dispose();
      },
    };
  };

  return {
    javascript: adapter('javascript', 'quickjs'),
    typescript: adapter('typescript', 'quickjs'),
    python: adapter('python', 'python'),
    bridge,
  };
}
