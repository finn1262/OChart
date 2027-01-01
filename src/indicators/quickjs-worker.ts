/// <reference lib="webworker" />
import type { Bar, IndicatorInputs, Plot, ScriptLanguage, ScriptModule } from '../shared/types.js';
import type { ScriptCompileError } from '../shared/types.js';
import { compileScript, executeScript } from './quickjs-core.js';

/** Messages accepted by the sandboxed QuickJS WASM Web Worker. */
export type QuickJSWorkerRequest =
  | { readonly id: number; readonly type: 'compile'; readonly source: string; readonly language: 'javascript' | 'typescript'; readonly name?: string }
  | { readonly id: number; readonly type: 'execute'; readonly source: string; readonly language: 'javascript' | 'typescript'; readonly bars: readonly Bar[]; readonly inputs: IndicatorInputs; readonly styles?: Readonly<Record<string, string>>; readonly cpuTimeoutMs?: number; readonly memoryLimitBytes?: number }
  | { readonly id: number; readonly type: 'dispose' };

export type QuickJSWorkerResponse =
  | { readonly id: number; readonly ok: true; readonly module?: ScriptModule; readonly plots?: readonly Plot[] }
  | { readonly id: number; readonly ok: false; readonly error: ScriptCompileError };

const worker = globalThis as unknown as DedicatedWorkerGlobalScope;

/** Handles worker messages without ever touching host Node/Electron/DOM APIs. */
export async function handleQuickJSMessage(request: QuickJSWorkerRequest): Promise<QuickJSWorkerResponse> {
  if (request.type === 'dispose') {
    return { id: request.id, ok: true };
  }
  if (request.type === 'compile') {
    const result = await compileScript(request.source, request.language, request.name);
    if (result.error) return { id: request.id, ok: false, error: result.error };
    return { id: request.id, ok: true, ...(result.module ? { module: result.module } : {}) };
  }
  const result = await executeScript({
    source: request.source,
    language: request.language,
    bars: request.bars,
    inputs: request.inputs,
    ...(request.styles !== undefined ? { styles: request.styles } : {}),
    ...(request.cpuTimeoutMs !== undefined ? { cpuTimeoutMs: request.cpuTimeoutMs } : {}),
    ...(request.memoryLimitBytes !== undefined ? { memoryLimitBytes: request.memoryLimitBytes } : {}),
  });
  if (result.error) return { id: request.id, ok: false, error: result.error };
  return { id: request.id, ok: true, plots: result.plots };
}

let disposed = false;
if (typeof worker.addEventListener === 'function') {
  worker.addEventListener('message', (event: MessageEvent<QuickJSWorkerRequest>) => {
    const request = event.data;
    if (disposed || (request && (request as { channel?: unknown }).channel !== undefined)) return;
    if (request.type === 'dispose') disposed = true;
    void handleQuickJSMessage(request).then(
      (response) => worker.postMessage(response),
      (failure: unknown) => {
        const message = failure instanceof Error ? failure.message : String(failure);
        worker.postMessage({ id: request.id, ok: false, error: { message } } satisfies QuickJSWorkerResponse);
      },
    );
  });
}

export const WORKER_LANGUAGES: readonly ScriptLanguage[] = ['javascript', 'typescript'];
