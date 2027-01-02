import {
  createIndicatorService, type IndicatorScriptApi,
} from './index.js';
import type { IndicatorService } from '../shared/controller.js';
import {
  createIndicatorWorkerRuntimes, probeIndicatorWorker,
} from './worker-runtime.js';
import type { ScriptError } from './errors.js';
import type { WorkspaceFileBridge } from './index.js';

export interface IndicatorBootstrapOptions {
  readonly workerUrl?: string | URL;
  readonly bridge?: WorkspaceFileBridge;
  readonly knownIds?: readonly string[];
  readonly probe?: (workerUrl: string | URL) => Promise<boolean>;
  readonly onWarning?: (message: string, detail?: unknown) => void;
}

/**
 * Probes the indicator Web Worker before selecting worker-backed runtimes, then awaits
 * script restoration so the caller can mount its workspace shell only after saved study
 * plugin IDs resolve. Async worker failures still switch to main-thread fallback via
 * createIndicatorWorkerRuntimes.
 */
export async function bootstrapIndicatorService(
  options: IndicatorBootstrapOptions = {},
): Promise<IndicatorService & IndicatorScriptApi> {
  const warn = options.onWarning ?? ((message: string, detail?: unknown) => {
    console.warn(message, detail ?? '');
  });
  const workerUrl = options.workerUrl ?? new URL('./bundle.js', import.meta.url);
  let indicators = createIndicatorService(options.bridge === undefined ? {} : { bridge: options.bridge });
  try {
    const probe = options.probe ?? ((url: string | URL) => probeIndicatorWorker(url));
    if (await probe(workerUrl)) {
      const workers = createIndicatorWorkerRuntimes({
        workerUrl,
        onFallback: (runtime, error: ScriptError) => {
          warn(`O-Chart: ${runtime} indicator worker failed; using main-thread sandbox`, error);
        },
      });
      indicators = createIndicatorService({
        ...(options.bridge === undefined ? {} : { bridge: options.bridge }),
        javascriptRuntime: workers.javascript,
        typescriptRuntime: workers.typescript,
        pineRuntime: workers.pine,
        pythonRuntime: workers.python,
      });
    } else {
      warn('O-Chart: indicator worker unavailable; using main-thread sandbox');
    }
  } catch (failure) {
    warn('O-Chart: indicator worker unavailable; using main-thread sandbox', failure);
  }
  try {
    await indicators.restoreScripts(options.knownIds === undefined ? {} : { knownIds: options.knownIds });
  } catch (failure) {
    warn('O-Chart: failed to restore indicator scripts', failure);
  }
  return indicators;
}
