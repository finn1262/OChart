import type {
  Bar, IndicatorInputs, IndicatorResult, Plot, ScriptLanguage, ScriptModule,
} from '../shared/types.js';
import type { IndicatorExecutor, ScriptRuntime } from '../shared/contracts.js';
import { handleQuickJSMessage, type QuickJSWorkerResponse } from './quickjs-worker.js';
import { handlePythonMessage, type PythonWorkerResponse } from './python-worker.js';
import { compileScript, createScriptExecutor } from './quickjs-core.js';
import { createPineRuntime, transpilePine } from './pine/transpiler.js';
import { createPythonRuntime } from './python-worker.js';
import { ScriptComputeError, toCompileError, toScriptError, type ScriptError } from './errors.js';
import { resolveIndicatorConfiguration } from './settings.js';
import {
  INDICATOR_WORKER_CHANNEL, isIndicatorWorkerRequest,
  type IndicatorWorkerCompileRequest, type IndicatorWorkerExecuteRequest,
  type IndicatorWorkerRequest, type IndicatorWorkerResponse,
} from './worker-protocol.js';

export const DEFAULT_WORKER_TIMEOUT_MS = 15_000;
export const DEFAULT_WORKER_PROBE_MS = 3_000;

type WorkerRuntime = 'quickjs' | 'python';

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

/** Executes channel-tagged compile/execute/probe requests in a worker without host or DOM APIs. */
export async function handleIndicatorWorkerMessage(
  request: IndicatorWorkerRequest,
): Promise<IndicatorWorkerResponse> {
  if (request.kind === 'probe') {
    return { channel: INDICATOR_WORKER_CHANNEL, id: request.id, ok: true };
  }
  try {
    if (request.runtime === 'quickjs' && request.language === 'pine') {
      const compiled = transpilePine(request.source, request.kind === 'compile' ? request.name : undefined);
      if (!compiled.ok) {
        return {
          channel: INDICATOR_WORKER_CHANNEL,
          id: request.id,
          ok: false,
          error: {
            message: compiled.error.message,
            ...(compiled.error.line === undefined ? {} : { line: compiled.error.line }),
            ...(compiled.error.unsupported === undefined ? {} : { unsupported: compiled.error.unsupported }),
          },
        };
      }
      if (request.kind === 'compile') {
        return { channel: INDICATOR_WORKER_CHANNEL, id: request.id, ok: true, module: compiled.module };
      }
      const resolved = resolveIndicatorConfiguration(compiled.module, request.inputs);
      const response = await handleQuickJSMessage({
        id: request.id, type: 'execute', source: compiled.code, language: 'javascript',
        bars: request.bars, inputs: resolved.inputs, styles: resolved.styles,
      });
      return toChannelResponse(response);
    }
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

/**
 * Verifies that a Web Worker can actually load and respond before the renderer
 * switches to worker-backed runtimes. CSP / custom-scheme failures arrive as async
 * error events, which a synchronous try/catch around new Worker() would miss.
 */
export function probeIndicatorWorker(
  workerUrl: string | URL,
  timeoutMs = DEFAULT_WORKER_PROBE_MS,
): Promise<boolean> {
  try {
    const worker = new Worker(workerUrl, { type: 'module' });
    return new Promise<boolean>((resolve) => {
      let settled = false;
      const finish = (ok: boolean): void => {
        if (settled) return;
        settled = true;
        clearTimeout(timer);
        worker.removeEventListener('message', onMessage);
        worker.removeEventListener('error', onError);
        worker.removeEventListener('messageerror', onError);
        worker.terminate();
        resolve(ok);
      };
      const onError = (): void => finish(false);
      const onMessage = (event: MessageEvent<unknown>): void => {
        const data = event.data;
        if (data && typeof data === 'object' && (data as Record<string, unknown>)['channel'] === INDICATOR_WORKER_CHANNEL) {
          finish(true);
        }
      };
      const timer = setTimeout(() => finish(false), timeoutMs);
      worker.addEventListener('message', onMessage);
      worker.addEventListener('error', onError);
      worker.addEventListener('messageerror', onError);
      try {
        worker.postMessage({
          channel: INDICATOR_WORKER_CHANNEL, id: 0, runtime: 'quickjs', kind: 'probe',
        });
      } catch {
        finish(false);
      }
    });
  } catch {
    return Promise.resolve(false);
  }
}

type PendingRequest = {
  readonly runtime: WorkerRuntime;
  readonly resolve: (value: { readonly module?: ScriptModule; readonly plots?: readonly Plot[] }) => void;
  readonly reject: (reason: unknown) => void;
  readonly timer: ReturnType<typeof setTimeout>;
};

type WorkerRequestPayload =
  | Omit<IndicatorWorkerCompileRequest, 'channel' | 'id'>
  | Omit<IndicatorWorkerExecuteRequest, 'channel' | 'id'>;

/** Request/response bridge to lazily spawned QuickJS and Pyodide Web Workers. */
export class IndicatorWorkerBridge {
  private readonly workers = new Map<WorkerRuntime, Worker>();
  private readonly pending = new Map<number, PendingRequest>();
  private sequence = 0;
  private disposed = false;

  constructor(
    private readonly workerUrl: string | URL,
    private readonly timeoutMs = DEFAULT_WORKER_TIMEOUT_MS,
    private readonly onFatal?: (runtime: WorkerRuntime, error: ScriptError) => void,
  ) {}

  private workerFor(runtime: WorkerRuntime): Worker {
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
      const message = event.message || 'Indicator worker failed to load';
      this.failWorker(runtime, { message, unsupported: 'worker-crash' }, true);
    });
    worker.addEventListener('messageerror', () => {
      this.failWorker(runtime, {
        message: 'Indicator worker message could not be deserialized',
        unsupported: 'worker-message-error',
      }, true);
    });
    this.workers.set(runtime, worker);
    return worker;
  }

  private failWorker(runtime: WorkerRuntime, detail: ScriptError, fatal = false): void {
    const worker = this.workers.get(runtime);
    if (worker) {
      worker.terminate();
      this.workers.delete(runtime);
    }
    for (const [id, entry] of [...this.pending]) {
      if (entry.runtime !== runtime) continue;
      clearTimeout(entry.timer);
      this.pending.delete(id);
      entry.reject(new ScriptComputeError(detail));
    }
    if (fatal) this.onFatal?.(runtime, detail);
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
        this.failWorker(payload.runtime, {
          message: `Indicator worker timed out after ${this.timeoutMs} ms`,
          unsupported: 'worker-timeout',
        });
      }, this.timeoutMs);
      this.pending.set(id, { runtime: payload.runtime, resolve, reject, timer });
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

/** Main-thread ScriptRuntime used when a Web Worker cannot load or crashes. */
export function createMainThreadScriptRuntime(language: 'javascript' | 'typescript'): ScriptRuntime {
  const executors = new Map<string, IndicatorExecutor>();
  return {
    language,
    async compile(source, name) {
      const compiled = await compileScript(source, language, name);
      if (compiled.error) return { error: toCompileError(compiled.error) };
      if (!compiled.module) return {};
      executors.set(compiled.module.id, createScriptExecutor(compiled.module, source));
      return { module: compiled.module };
    },
    async execute(module: ScriptModule, bars: readonly Bar[], inputs: IndicatorInputs): Promise<IndicatorResult> {
      const executor = executors.get(module.id);
      if (!executor) {
        const error: ScriptError = { message: 'Script has not been compiled', unsupported: 'missing-source' };
        return { plots: [], error };
      }
      return executor.compute(bars, inputs);
    },
    dispose() { executors.clear(); },
  };
}

export interface IndicatorWorkerRuntimes {
  readonly javascript: ScriptRuntime;
  readonly typescript: ScriptRuntime;
  readonly pine: ScriptRuntime;
  readonly python: ScriptRuntime;
  readonly bridge: IndicatorWorkerBridge;
  readonly isFallback: (runtime: WorkerRuntime) => boolean;
}

/** Creates ScriptRuntime adapters that execute user scripts in Web Workers with main-thread fallback. */
export function createIndicatorWorkerRuntimes(options?: {
  readonly workerUrl?: string | URL;
  readonly timeoutMs?: number;
  readonly onFallback?: (runtime: WorkerRuntime, error: ScriptError) => void;
}): IndicatorWorkerRuntimes {
  const sources = new Map<string, { readonly source: string; readonly language: ScriptLanguage; readonly name?: string }>();
  const fallbackActive: Record<WorkerRuntime, boolean> = { quickjs: false, python: false };
  let fallbackReady: Promise<void> = Promise.resolve();
  const fallback: Record<ScriptLanguage, ScriptRuntime> = {
    javascript: createMainThreadScriptRuntime('javascript'),
    typescript: createMainThreadScriptRuntime('typescript'),
    pine: createPineRuntime(),
    python: createPythonRuntime(),
  };
  const bridge = new IndicatorWorkerBridge(
    options?.workerUrl ?? new URL('./bundle.js', import.meta.url),
    options?.timeoutMs,
    (runtime, error) => {
      if (fallbackActive[runtime]) return;
      fallbackActive[runtime] = true;
      options?.onFallback?.(runtime, error);
      // Re-compile any scripts already loaded via the worker into the fallback runtime
      // so restored studies keep resolving with their original deterministic IDs.
      const pending: Promise<unknown>[] = [];
      for (const entry of sources.values()) {
        const belongs = runtime === 'python' ? entry.language === 'python' : entry.language !== 'python';
        if (!belongs) continue;
        pending.push(fallback[entry.language].compile(entry.source, entry.name).catch(() => undefined));
      }
      fallbackReady = Promise.all([fallbackReady, ...pending]).then(() => undefined);
    },
  );

  const adapter = (language: ScriptLanguage, runtime: WorkerRuntime): ScriptRuntime => {
    const workerRuntime: ScriptRuntime = {
      language,
      async compile(source, name) {
        try {
          const response = await bridge.request({
            runtime, kind: 'compile', language, source,
            ...(name === undefined ? {} : { name }),
          });
          if (!response.module) return { error: { message: 'Script compilation produced no module' } };
          sources.set(response.module.id, {
            source, language,
            ...(name === undefined ? {} : { name }),
          });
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
      dispose() { bridge.dispose(); },
    };
    return {
      language,
      compile(source, name) {
        return fallbackActive[runtime]
          ? fallbackReady.then(() => fallback[language].compile(source, name))
          : workerRuntime.compile(source, name);
      },
      execute(module, bars, inputs) {
        return fallbackActive[runtime]
          ? fallbackReady.then(() => fallback[language].execute(module, bars, inputs))
          : workerRuntime.execute(module, bars, inputs);
      },
      dispose() {
        workerRuntime.dispose();
        for (const runtimeFallback of Object.values(fallback)) runtimeFallback.dispose();
      },
    };
  };

  return {
    javascript: adapter('javascript', 'quickjs'),
    typescript: adapter('typescript', 'quickjs'),
    pine: adapter('pine', 'quickjs'),
    python: adapter('python', 'python'),
    bridge,
    isFallback: (runtime) => fallbackActive[runtime],
  };
}
