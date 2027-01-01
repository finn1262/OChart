import { createChartController } from '../chart/index.js';
import { createDataEngine } from '../data/index.js';
import { createIndicatorService } from '../indicators/index.js';
import { mountShell } from '../ui/shell.js';

const root = document.getElementById('app');
if (!root) throw new Error('O-Chart: missing #app root element');
if (typeof window.ochart !== 'object') throw new Error('O-Chart: missing contextBridge API');

const shell = mountShell(root, {
  createChart: createChartController,
  data: createDataEngine(window.ochart),
  indicators: createIndicatorService(),
});

window.addEventListener('beforeunload', () => shell.destroy());