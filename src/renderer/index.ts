import { createChartController } from '../chart/index.js';
import { createDataEngine } from '../data/index.js';
import {
  createIndicatorService, createIndicatorWorkerRuntimes, mountIndicatorWorker,
} from '../indicators/index.js';
import { mountShell } from '../ui/shell.js';

// The same bundled entry point serves both the sandboxed renderer and the indicator
// Web Worker, so no extra build output is required and CSP worker-src 'self' is satisfied.
if (!mountIndicatorWorker()) {
  const root = document.getElementById('app');
  if (!root) throw new Error('O-Chart: missing #app root element');
  if (typeof window.ochart !== 'object') throw new Error('O-Chart: missing contextBridge API');

  let indicators = createIndicatorService();
  try {
    const workers = createIndicatorWorkerRuntimes();
    indicators = createIndicatorService({
      javascriptRuntime: workers.javascript,
      typescriptRuntime: workers.typescript,
      pythonRuntime: workers.python,
    });
  } catch (failure) {
    console.warn('O-Chart: indicator worker unavailable; using main-thread sandbox', failure);
  }

  // Reload previously compiled scripts with their deterministic IDs before studies are applied.
  void indicators.restoreScripts().catch((failure: unknown) => {
    console.warn('O-Chart: failed to restore indicator scripts', failure);
  });

  const shell = mountShell(root, {
    createChart: createChartController,
    data: createDataEngine(window.ochart),
    indicators,
  });

  window.addEventListener('beforeunload', () => shell.destroy());
}
