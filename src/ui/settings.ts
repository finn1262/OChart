import type { PriceScaleMode } from '../shared/types.js';

/** Pure chart appearance settings and CSS variable mapping. */

export interface ChartAppearance {
  readonly background: string;
  readonly panel: string;
  readonly up: string;
  readonly down: string;
  readonly grid: string;
  readonly crosshair: string;
  readonly text: string;
  readonly showGrid: boolean;
  readonly crosshairMode: 'normal' | 'magnet';
  readonly scaleMode: PriceScaleMode;
  readonly autoScale: boolean;
  readonly invertScale: boolean;
}

export const DEFAULT_APPEARANCE: ChartAppearance = {
  background: '#0b0f14',
  panel: '#111821',
  up: '#34d399',
  down: '#fb7185',
  grid: '#1a2431',
  crosshair: '#7b8ea5',
  text: '#e8eef5',
  showGrid: true,
  crosshairMode: 'normal',
  scaleMode: 'regular',
  autoScale: true,
  invertScale: false,
};

const HEX = /^#[0-9a-fA-F]{6}$/;
const SCALES: readonly string[] = ['regular', 'log', 'percent', 'indexed'];

function record(value: unknown): value is Record<string, unknown> {
  return typeof value === 'object' && value !== null && !Array.isArray(value);
}

export function validateAppearance(raw: unknown): ChartAppearance | null {
  if (!record(raw)) return null;
  const colors = ['background', 'panel', 'up', 'down', 'grid', 'crosshair', 'text'] as const;
  const result: Record<string, string | boolean> = {};
  for (const key of colors) {
    const value = raw[key];
    if (typeof value !== 'string' || !HEX.test(value)) return null;
    result[key] = value;
  }
  if (typeof raw.showGrid !== 'boolean' || typeof raw.autoScale !== 'boolean' || typeof raw.invertScale !== 'boolean') return null;
  if (raw.crosshairMode !== 'normal' && raw.crosshairMode !== 'magnet') return null;
  if (typeof raw.scaleMode !== 'string' || !SCALES.includes(raw.scaleMode)) return null;
  return {
    background: result.background as string,
    panel: result.panel as string,
    up: result.up as string,
    down: result.down as string,
    grid: result.grid as string,
    crosshair: result.crosshair as string,
    text: result.text as string,
    showGrid: raw.showGrid,
    crosshairMode: raw.crosshairMode,
    scaleMode: raw.scaleMode as PriceScaleMode,
    autoScale: raw.autoScale,
    invertScale: raw.invertScale,
  };
}

export function appearanceToCssVars(appearance: ChartAppearance): Record<string, string> {
  return {
    '--bg': appearance.background,
    '--panel': appearance.panel,
    '--up': appearance.up,
    '--down': appearance.down,
    '--grid': appearance.grid,
    '--crosshair': appearance.crosshair,
    '--text': appearance.text,
    '--grid-visible': appearance.showGrid ? '1' : '0',
  };
}
