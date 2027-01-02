import type { Timeframe, TimeframeUnit } from '../shared/types.js';
import { parseRangeTimeframe, TIMEFRAME_BOUNDS } from '../data/timeframes.js';
import type { AnyTimeframe, RangeTimeframe } from '../data/timeframes.js';

/** Pure timeframe presets, favourites and custom interval parsing. */

const SUFFIX: Readonly<Record<string, TimeframeUnit>> = {
  T: 'ticks', t: 'ticks',
  s: 'seconds', S: 'seconds',
  m: 'minutes',
  M: 'months',
  H: 'hours', h: 'hours',
  D: 'days', d: 'days',
  W: 'weeks', w: 'weeks',
};

const LABEL: Readonly<Record<TimeframeUnit, string>> = {
  ticks: 'T',
  seconds: 's',
  minutes: 'm',
  hours: 'H',
  days: 'D',
  weeks: 'W',
  months: 'M',
};

const DATA_LABEL: Readonly<Record<TimeframeUnit, string>> = { ...LABEL, hours: 'h' };

function tf(value: number, unit: TimeframeUnit): Timeframe {
  return { id: formatTimeframe({ id: '', value, unit }), value, unit };
}

/** Every preset stays inside the shared data-layer `TIMEFRAME_BOUNDS`. */
export const TIMEFRAME_PRESETS: Readonly<Record<'ticks' | 'seconds' | 'minutes' | 'hours' | 'higher', readonly Timeframe[]>> = {
  ticks: [tf(1, 'ticks'), tf(10, 'ticks'), tf(100, 'ticks'), tf(1000, 'ticks')],
  seconds: [tf(1, 'seconds'), tf(5, 'seconds'), tf(10, 'seconds'), tf(15, 'seconds'), tf(30, 'seconds'), tf(45, 'seconds')],
  minutes: [tf(1, 'minutes'), tf(3, 'minutes'), tf(5, 'minutes'), tf(15, 'minutes'), tf(30, 'minutes'), tf(45, 'minutes')],
  hours: [tf(1, 'hours'), tf(2, 'hours'), tf(4, 'hours')],
  higher: [tf(1, 'days'), tf(3, 'days'), tf(1, 'weeks'), tf(1, 'months'), tf(3, 'months')],
};

export { RANGE_PRESETS } from '../data/timeframes.js';

export function formatTimeframe(timeframe: Timeframe): string {
  return `${timeframe.value}${LABEL[timeframe.unit]}`;
}

/** Canonical data-layer identifier (hours use lowercase `h` in the data/cache layer). */
export function toDataTimeframe(timeframe: Timeframe): Timeframe {
  return { ...timeframe, id: `${timeframe.value}${DATA_LABEL[timeframe.unit]}` };
}

/** Formats either a standard or a range timeframe for display in menus. */
export function formatInterval(timeframe: Timeframe | RangeTimeframe): string {
  return timeframe.unit === 'ranges' ? `${timeframe.value}R` : formatTimeframe(timeframe);
}

/** Accepts e.g. 1T, 15s, 5m, 4H, 1D, 1W, 3M. Enforces shared data-layer bounds. */
export function parseTimeframe(text: string): Timeframe | null {
  const match = /^\s*(\d+)\s*([TtSsMmHhDdWw])\s*$/.exec(text);
  if (!match) return null;
  const value = Number(match[1]);
  const suffix = match[2];
  if (!Number.isSafeInteger(value) || !suffix) return null;
  const unit = SUFFIX[suffix];
  if (!unit) return null;
  const bounds = TIMEFRAME_BOUNDS[unit];
  if (value < bounds.min || value > bounds.max) return null;
  const result: Timeframe = { id: '', value, unit };
  return { ...result, id: formatTimeframe(result) };
}

/** Parses a display/custom interval as either a standard Timeframe or a RangeTimeframe. */
export function parseInterval(text: string): Timeframe | RangeTimeframe | null {
  return parseTimeframe(text) ?? parseRangeTimeframe(text);
}

export function sameTimeframe(a: AnyTimeframe, b: AnyTimeframe): boolean {
  return a.value === b.value && a.unit === b.unit;
}

/** Minimal storage contract for persisting starred intervals. */
export interface FavouriteStorage {
  getItem(key: string): string | null;
  setItem(key: string, value: string): void;
}

export const FAVOURITES_STORAGE_KEY = 'ochart.favouriteTimeframes';
export const MAX_FAVOURITES = 16;
export const DEFAULT_FAVOURITE_IDS: readonly string[] = Object.freeze(['1m', '5m', '15m', '1H', '1D']);

function defaultStorage(): FavouriteStorage | null {
  try {
    const store = globalThis.localStorage;
    return store !== undefined && store !== null ? store : null;
  } catch {
    return null;
  }
}

/** Validates and canonicalizes persisted favourite ids; drops corrupt entries without throwing. */
export function normalizeFavouriteIds(raw: unknown, limit = MAX_FAVOURITES): string[] {
  const cap = Number.isFinite(limit) ? Math.max(0, Math.min(MAX_FAVOURITES, Math.floor(limit))) : MAX_FAVOURITES;
  const items = typeof raw === 'string' ? tryParseIds(raw) : Array.isArray(raw) ? raw : null;
  if (items === null) return [];
  const out: string[] = [];
  for (const entry of items) {
    if (typeof entry !== 'string') continue;
    const parsed = parseInterval(entry);
    if (parsed === null) continue;
    const id = formatInterval(parsed);
    if (!out.includes(id)) out.push(id);
    if (out.length >= cap) break;
  }
  return out;
}

function tryParseIds(raw: string): unknown[] | null {
  try {
    const parsed: unknown = JSON.parse(raw);
    return Array.isArray(parsed) ? parsed : null;
  } catch {
    return null;
  }
}

/** Loads favourite interval ids, falling back to defaults when storage is absent or corrupt. */
export function loadFavouriteTimeframes(store?: FavouriteStorage | null): readonly string[] {
  const target = store === undefined ? defaultStorage() : store;
  if (target === null) return DEFAULT_FAVOURITE_IDS.slice();
  try {
    const raw = target.getItem(FAVOURITES_STORAGE_KEY);
    if (raw === null) return DEFAULT_FAVOURITE_IDS.slice();
    const normalized = normalizeFavouriteIds(raw);
    return normalized.length > 0 || raw === '[]' ? normalized : DEFAULT_FAVOURITE_IDS.slice();
  } catch {
    return DEFAULT_FAVOURITE_IDS.slice();
  }
}

/** Persists canonical favourite ids and returns the normalized list actually saved. */
export function saveFavouriteTimeframes(ids: readonly string[], store?: FavouriteStorage | null): readonly string[] {
  const normalized = normalizeFavouriteIds(ids);
  const target = store === undefined ? defaultStorage() : store;
  if (target !== null) {
    try {
      target.setItem(FAVOURITES_STORAGE_KEY, JSON.stringify(normalized));
    } catch {
      // Private browsing or quota failure: keep the in-memory normalized list.
    }
  }
  return normalized;
}

/** Adds or removes one interval id from the favourites list. */
export function toggleFavouriteTimeframe(ids: readonly string[], id: string): readonly string[] {
  const parsed = parseInterval(id);
  if (parsed === null) return normalizeFavouriteIds(ids);
  const canonical = formatInterval(parsed);
  const current = normalizeFavouriteIds(ids);
  return current.includes(canonical) ? current.filter((item) => item !== canonical) : [...current, canonical].slice(0, MAX_FAVOURITES);
}