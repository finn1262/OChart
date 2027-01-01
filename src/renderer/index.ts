import { createChartController } from '../chart/index.js';
import { createDataEngine } from '../data/index.js';
import { bootstrapIndicatorService } from '../indicators/bootstrap.js';
import { mountIndicatorWorker } from '../indicators/index.js';
import { mountShell } from '../ui/shell.js';

// The same bundled entry point serves both the sandboxed renderer and the indicator
// Web Worker, so no extra build output is required and CSP worker-src 'self' is satisfied.
if (!mountIndicatorWorker()) {
  const root = document.getElementById('app');
  if (!root) throw new Error('O-Chart: missing #app root element');
  if (typeof window.ochart !== 'object') throw new Error('O-Chart: missing contextBridge API');

  // Probe worker availability and finish script restoration before the shell loads a
  // workspace, so saved studies resolve their plugin IDs on first apply.
  void bootstrapIndicatorService().then((indicators) => {
    const shell = mountShell(root, {
      createChart: createChartController,
      data: createDataEngine(window.ochart),
      indicators,
    });
    window.addEventListener('beforeunload', () => shell.destroy());
  });
}
