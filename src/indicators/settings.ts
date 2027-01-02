import type {
  IndicatorInputDef, IndicatorInputType, IndicatorInputs, IndicatorPlugin, IndicatorStyleDef, IndicatorStyles,
} from '../shared/types.js';
/** Prefix used in IndicatorInputs to override a plugin's default style value. */
export const STYLE_INPUT_PREFIX = 'style.';

const MAX_STRING_LENGTH = 200;
export const MIN_LINE_WIDTH = 1;
export const MAX_LINE_WIDTH = 6;

/** Parses an indicator line-width style value (whole number 1..6) or returns undefined. */
export function parseLineWidth(value: unknown): number | undefined {
  let parsed: number | undefined;
  if (typeof value === 'number') parsed = value;
  else if (typeof value === 'string' && value.trim().length > 0) parsed = Number(value.trim());
  if (parsed === undefined || !Number.isFinite(parsed) || !Number.isInteger(parsed)) return undefined;
  if (parsed < MIN_LINE_WIDTH || parsed > MAX_LINE_WIDTH) return undefined;
  return parsed;
}
const NAMED_COLORS = new Set([
  'black', 'white', 'red', 'green', 'blue', 'gray', 'grey', 'silver', 'orange',
  'yellow', 'purple', 'aqua', 'teal', 'lime', 'navy', 'maroon', 'transparent',
]);

/** Accepts hex, rgb(a) and a small CSS named-colour set; safe for Canvas2D style properties. */
export function isValidColor(value: unknown): value is string {
  if (typeof value !== 'string' || value.length === 0 || value.length > 64) return false;
  const text = value.trim();
  if (/^#[0-9a-fA-F]{3}(?:[0-9a-fA-F]{3})?(?:[0-9a-fA-F]{2})?$/.test(text)) return true;
  const rgb = /^rgba?\(\s*(\d{1,3})\s*,\s*(\d{1,3})\s*,\s*(\d{1,3})(?:\s*,\s*(0|1|0?\.\d+))?\s*\)$/.exec(text);
  if (rgb) {
    const [, r, g, b, a] = rgb;
    if (Number(r) > 255 || Number(g) > 255 || Number(b) > 255) return false;
    return a === undefined || Number(a) >= 0 && Number(a) <= 1;
  }
  return NAMED_COLORS.has(text.toLowerCase());
}

function numeric(value: unknown): number | undefined {
  if (typeof value === 'number') return Number.isFinite(value) ? value : undefined;
  if (typeof value === 'string' && value.trim().length > 0) {
    const parsed = Number(value.trim());
    return Number.isFinite(parsed) ? parsed : undefined;
  }
  return undefined;
}

/** Returns a user-facing validation error for one input value, or undefined when valid. */
export function validateIndicatorInput(def: IndicatorInputDef, raw: unknown): string | undefined {
  if (raw === undefined) return undefined;
  const type: IndicatorInputType = def.type;
  if (type === 'boolean') {
    if (typeof raw === 'boolean' || raw === 'true' || raw === 'false') return undefined;
    return def.label + ' must be a boolean';
  }
  if (type === 'number' || type === 'integer') {
    const parsed = numeric(raw);
    if (parsed === undefined) return def.label + ' must be a finite number';
    if (type === 'integer' && !Number.isInteger(parsed)) return def.label + ' must be a whole number';
    if (def.min !== undefined && parsed < def.min) return def.label + ' must be >= ' + def.min;
    if (def.max !== undefined && parsed > def.max) return def.label + ' must be <= ' + def.max;
    return undefined;
  }
  if (typeof raw !== 'string') return def.label + ' must be text';
  if (raw.trim().length === 0 || raw.length > MAX_STRING_LENGTH) {
    return def.label + ' must be 1..' + MAX_STRING_LENGTH + ' characters';
  }
  if (type === 'color' && !isValidColor(raw)) return def.label + ' must be a valid colour';
  return undefined;
}

function coerceStyle(def: IndicatorStyleDef, overrides?: IndicatorInputs | IndicatorStyles): string {
  const bare = overrides?.[def.key];
  const prefixed = overrides?.[STYLE_INPUT_PREFIX + def.key];
  if (def.kind === 'width') {
    const width = parseLineWidth(prefixed) ?? parseLineWidth(bare) ?? parseLineWidth(def.default) ?? 2;
    return String(width);
  }
  const candidate = isValidColor(prefixed) ? prefixed : isValidColor(bare) ? bare : def.default;
  return isValidColor(candidate) ? candidate.trim() : '#d1d4dc';
}

function coerceInput(def: IndicatorInputDef, raw: unknown): number | boolean | string {
  const fallback = def.default;
  if (def.type === 'boolean') {
    if (typeof raw === 'boolean') return raw;
    if (raw === 'true') return true;
    if (raw === 'false') return false;
    return typeof fallback === 'boolean' ? fallback : false;
  }
  if (def.type === 'number' || def.type === 'integer') {
    const parsed = numeric(raw);
    if (parsed === undefined) return typeof fallback === 'number' && Number.isFinite(fallback) ? fallback : 1;
    let value = def.type === 'integer' ? Math.round(parsed) : parsed;
    if (def.min !== undefined && Number.isFinite(def.min)) value = Math.max(def.min, value);
    if (def.max !== undefined && Number.isFinite(def.max)) value = Math.min(def.max, value);
    return Number.isFinite(value) ? value : 1;
  }
  if (typeof raw === 'string' && raw.trim().length > 0 && raw.length <= MAX_STRING_LENGTH) {
    if (def.type !== 'color' || isValidColor(raw)) return raw.trim();
  }
  return typeof fallback === 'string' ? fallback : '';
}

/**
 * Resolves every declared input of a plugin from defaults plus validated overrides.
 * Unknown keys in overrides are ignored so inputs stay descriptor-driven.
 */
export function resolveIndicatorInputs(
  plugin: Pick<IndicatorPlugin, 'inputs'>,
  overrides?: IndicatorInputs,
): IndicatorInputs {
  const out: IndicatorInputs = {};
  for (const def of plugin.inputs) {
    out[def.key] = coerceInput(def, overrides?.[def.key]);
  }
  return out;
}

/**
 * Normalizes every declared style of a plugin from defaults plus validated overrides.
 * Accepts either bare style keys or the canonical `style.<key>` override prefix.
 */
export function normalizeIndicatorStyles(
  plugin: Pick<IndicatorPlugin, 'styles'>,
  overrides?: IndicatorInputs | IndicatorStyles,
): IndicatorStyles {
  const out: IndicatorStyles = {};
  for (const def of plugin.styles) {
    out[def.key] = coerceStyle(def, overrides);
  }
  return out;
}

/** Converts a style map into `style.<key>` entries for IndicatorInputs. */
export function styleInputsFromStyles(styles: IndicatorStyles): IndicatorInputs {
  const out: IndicatorInputs = {};
  for (const [key, value] of Object.entries(styles)) {
    if (isValidColor(value)) out[STYLE_INPUT_PREFIX + key] = value.trim();
    else if (parseLineWidth(value) !== undefined) out[STYLE_INPUT_PREFIX + key] = String(parseLineWidth(value));
  }
  return out;
}

/** Resolved inputs, styles and the combined IndicatorInputs payload passed to compute(). */
export interface ResolvedIndicatorConfiguration {
  readonly inputs: IndicatorInputs;
  readonly styles: IndicatorStyles;
  readonly computeInputs: IndicatorInputs;
}

export function resolveIndicatorConfiguration(
  plugin: IndicatorPlugin,
  overrides?: IndicatorInputs,
  styleOverrides?: IndicatorStyles,
): ResolvedIndicatorConfiguration {
  const combined: IndicatorInputs = {
    ...overrides,
    ...styleInputsFromStyles(styleOverrides ?? {}),
  };
  const inputs = resolveIndicatorInputs(plugin, combined);
  const styles = normalizeIndicatorStyles(plugin, combined);
  return { inputs, styles, computeInputs: { ...inputs, ...styleInputsFromStyles(styles) } };
}

/** Validates a full candidate override map; returns the first error message or undefined. */
export function validateIndicatorInputs(
  plugin: Pick<IndicatorPlugin, 'inputs' | 'styles'>,
  overrides: IndicatorInputs,
): string | undefined {
  for (const def of plugin.inputs) {
    const error = validateIndicatorInput(def, overrides[def.key]);
    if (error) return error;
  }
  for (const def of plugin.styles) {
    const candidate = overrides[STYLE_INPUT_PREFIX + def.key] ?? overrides[def.key];
    if (candidate === undefined) continue;
    if (def.kind === 'width') {
      if (parseLineWidth(candidate) === undefined) {
        return def.label + ' must be a whole number between ' + MIN_LINE_WIDTH + ' and ' + MAX_LINE_WIDTH;
      }
    } else if (!isValidColor(candidate)) {
      return def.label + ' must be a valid colour';
    }
  }
  return undefined;
}
