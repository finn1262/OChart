import type { PriceScaleMode } from '../shared/types.js';
import { clampBarSpacing, DEFAULT_BAR_SPACING, isValidDisplayTimezone } from '../chart/viewport.js';
import { normalizeRailFavorites, normalizeRailUsage } from './rail-model.js';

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
  /** Propagate the crosshair to sibling panes; default true. */
  readonly syncCrosshair?: boolean;
  /** OHLC anchor strength for new drawing anchors; default weak. */
  readonly magnetStrength?: 'weak' | 'strong';
  /** Explicit magnet mode persisted by the shell; 'off' must survive reloads. */
  readonly magnetMode?: 'off' | 'weak' | 'strong';
  /** View-only IANA zone used for axis labels; default UTC. */
  readonly displayTimezone?: string;
  /** Visible bar width in pixels; default 8. */
  readonly barSpacing?: number;
  /** Keep the active drawing tool armed after a drawing completes; default false. */
  readonly stayInDrawingMode?: boolean;
  /** Pinned rail tools/actions in display order (tool ids or `action:<id>`); max 5. */
  readonly railFavorites?: readonly string[];
  /** Tool activation counters used to surface most-used tools first. */
  readonly railUsage?: Readonly<Record<string, number>>;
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
  syncCrosshair: true,
  magnetStrength: 'weak',
  displayTimezone: 'UTC',
  barSpacing: DEFAULT_BAR_SPACING,
  stayInDrawingMode: false,
  railFavorites: Object.freeze([]) as readonly string[],
  railUsage: Object.freeze({}),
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
  if (raw.syncCrosshair !== undefined && typeof raw.syncCrosshair !== 'boolean') return null;
  if (raw.magnetStrength !== undefined && raw.magnetStrength !== 'weak' && raw.magnetStrength !== 'strong') return null;
  if (raw.magnetMode !== undefined && raw.magnetMode !== 'off' && raw.magnetMode !== 'weak' && raw.magnetMode !== 'strong') return null;
  if (raw.displayTimezone !== undefined && !isValidDisplayTimezone(raw.displayTimezone)) return null;
  if (raw.barSpacing !== undefined && (typeof raw.barSpacing !== 'number' || !Number.isFinite(raw.barSpacing) || raw.barSpacing <= 0)) return null;
  if (raw.stayInDrawingMode !== undefined && typeof raw.stayInDrawingMode !== 'boolean') return null;
  if (raw.railFavorites !== undefined && !Array.isArray(raw.railFavorites)) return null;
  if (raw.railUsage !== undefined && (typeof raw.railUsage !== 'object' || raw.railUsage === null || Array.isArray(raw.railUsage))) return null;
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
    ...(raw.syncCrosshair !== undefined ? { syncCrosshair: raw.syncCrosshair } : {}),
    ...(raw.magnetStrength === 'weak' || raw.magnetStrength === 'strong' ? { magnetStrength: raw.magnetStrength } : {}),
    ...(raw.magnetMode === 'off' || raw.magnetMode === 'weak' || raw.magnetMode === 'strong'
      ? { magnetMode: raw.magnetMode } : {}),
    ...(isValidDisplayTimezone(raw.displayTimezone) ? { displayTimezone: raw.displayTimezone } : {}),
    ...(typeof raw.barSpacing === 'number' && Number.isFinite(raw.barSpacing)
      ? { barSpacing: clampBarSpacing(raw.barSpacing) } : {}),
    ...(typeof raw.stayInDrawingMode === 'boolean' ? { stayInDrawingMode: raw.stayInDrawingMode } : {}),
    ...(Array.isArray(raw.railFavorites) ? { railFavorites: normalizeRailFavorites(raw.railFavorites) } : {}),
    ...(typeof raw.railUsage === 'object' && raw.railUsage !== null && !Array.isArray(raw.railUsage)
      ? { railUsage: normalizeRailUsage(raw.railUsage) } : {}),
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
    '--crosshair-magnet': appearance.crosshairMode === 'magnet' ? '1' : '0',
    '--sync-crosshair': (appearance.syncCrosshair ?? true) ? '1' : '0',
    '--magnet-strength': appearance.magnetStrength === 'strong' ? 'strong' : 'weak',
    '--magnet-mode': appearance.magnetMode ?? 'off',
    '--display-timezone': isValidDisplayTimezone(appearance.displayTimezone) ? appearance.displayTimezone : 'UTC',
    '--bar-spacing': String(clampBarSpacing(appearance.barSpacing ?? DEFAULT_BAR_SPACING)),
  };
}

/** Chart behaviour read back from CSS custom properties set by appearanceToCssVars. */
export interface ChartAppearanceVars {
  readonly showGrid: boolean;
  readonly crosshairMode: 'normal' | 'magnet';
  readonly syncCrosshair: boolean;
  readonly magnetStrength: 'weak' | 'strong';
  readonly displayTimezone: string;
  readonly barSpacing: number;
}

export const DEFAULT_APPEARANCE_VARS: ChartAppearanceVars = {
  showGrid: true,
  crosshairMode: 'normal',
  syncCrosshair: true,
  magnetStrength: 'weak',
  displayTimezone: 'UTC',
  barSpacing: DEFAULT_BAR_SPACING,
};

/** Reads appearance CSS variables from an element (computed styles inherit from the shell). */
export function readAppearanceVars(element: HTMLElement | null): ChartAppearanceVars {
  if (!element || typeof getComputedStyle !== 'function') return DEFAULT_APPEARANCE_VARS;
  let vars: CSSStyleDeclaration;
  try {
    vars = getComputedStyle(element);
  } catch {
    return DEFAULT_APPEARANCE_VARS;
  }
  const read = (name: string): string => {
    try {
      return vars.getPropertyValue(name).trim();
    } catch {
      return '';
    }
  };
  const spacing = Number(read('--bar-spacing'));
  return {
    showGrid: read('--grid-visible') !== '0',
    crosshairMode: read('--crosshair-magnet') === '1' ? 'magnet' : 'normal',
    syncCrosshair: read('--sync-crosshair') !== '0',
    magnetStrength: read('--magnet-strength') === 'strong' ? 'strong' : 'weak',
    displayTimezone: isValidDisplayTimezone(read('--display-timezone')) ? read('--display-timezone') : 'UTC',
    barSpacing: Number.isFinite(spacing) && spacing > 0 ? clampBarSpacing(spacing) : DEFAULT_BAR_SPACING,
  };
}
