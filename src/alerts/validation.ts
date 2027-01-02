import { MAX_WEBHOOK_URL_LEN } from './ssrf.js';
import type { AlertRule, AlertSeriesKey } from './types.js';

const CONDITIONS: ReadonlySet<string> = new Set(['crossing_up', 'crossing_down', 'crossing_either']);
const FREQUENCIES: ReadonlySet<string> = new Set(['once', 'every_crossing']);
const ALLOWED_RULE_KEYS: ReadonlySet<string> = new Set([
  'id', 'series', 'level', 'condition', 'frequency', 'enabled', 'webhookUrl', 'secretId',
]);
const ALLOWED_SERIES_KEYS: ReadonlySet<string> = new Set(['venue', 'symbol', 'timeframe']);
const SAFE_ID = /^[A-Za-z0-9._:-]{1,64}$/;
const SAFE_SERIES_PART = /^[A-Za-z0-9._:/+-]{1,64}$/;
const TIMEFRAME_CODE = /^([1-9]\d*)([TsmhDWMH])$/;
// Mirrors src/data/timeframes.ts TIMEFRAME_BOUNDS without crossing module boundaries.
const TIMEFRAME_MAX: Readonly<Record<string, number>> = Object.freeze({
  T: 1000, s: 45, m: 45, h: 4, H: 4, D: 365, W: 52, M: 12,
});

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === 'object' && value !== null && !Array.isArray(value);
}

function assertNoUnknownKeys(record: Record<string, unknown>, allowed: ReadonlySet<string>, label: string): void {
  for (const key of Object.keys(record)) {
    if (!allowed.has(key)) throw new Error(`Disallowed ${label} field: ${key}`);
  }
}

/** Canonical comparison key for a series; canonicalizes venue case and hour suffix. */
export function canonicalSeriesKey(series: AlertSeriesKey): string {
  return `${series.venue.trim().toLowerCase()}|${series.symbol.trim().toUpperCase()}|${canonicalTimeframe(series.timeframe)}`;
}

/** UI uses uppercase H for hours while the data layer canonicalizes hours to lowercase h. */
export function canonicalTimeframe(code: string): string {
  return code.trim().replace(/^([1-9]\d*)H$/, '$1h');
}

export function sameAlertSeries(a: AlertSeriesKey, b: AlertSeriesKey): boolean {
  return canonicalSeriesKey(a) === canonicalSeriesKey(b);
}

/** Whitelists and bounds every field of an untrusted alert series key. */
export function parseAlertSeriesKey(raw: unknown): AlertSeriesKey {
  if (!isRecord(raw)) throw new Error('Invalid alert series');
  assertNoUnknownKeys(raw, ALLOWED_SERIES_KEYS, 'series');
  if (typeof raw.venue !== 'string' || !SAFE_SERIES_PART.test(raw.venue.trim())) throw new Error('Invalid alert series venue');
  if (typeof raw.symbol !== 'string' || !SAFE_SERIES_PART.test(raw.symbol.trim())) throw new Error('Invalid alert series symbol');
  if (typeof raw.timeframe !== 'string' || !TIMEFRAME_CODE.test(raw.timeframe.trim())) throw new Error('Invalid alert series timeframe');
  const parsed = TIMEFRAME_CODE.exec(raw.timeframe.trim());
  if (!parsed) throw new Error('Invalid alert series timeframe');
  const max = TIMEFRAME_MAX[parsed[2] as string];
  if (max === undefined || Number(parsed[1]) > max) throw new Error('Invalid alert series timeframe');
  return {
    venue: raw.venue.trim(),
    symbol: raw.symbol.trim(),
    timeframe: canonicalTimeframe(raw.timeframe),
  };
}

/** Whitelists and bounds every field of an untrusted alert rule (IPC or persisted state). */
export function parseAlertRule(raw: unknown): AlertRule {
  if (!isRecord(raw)) throw new Error('Invalid alert rule');
  assertNoUnknownKeys(raw, ALLOWED_RULE_KEYS, 'rule');
  if (typeof raw.id !== 'string' || !SAFE_ID.test(raw.id)) throw new Error('Invalid alert rule id');
  const series = parseAlertSeriesKey(raw.series);
  if (typeof raw.level !== 'number' || !Number.isFinite(raw.level) || raw.level <= 0 || raw.level > 1e15) {
    throw new Error('Invalid alert level');
  }
  if (typeof raw.condition !== 'string' || !CONDITIONS.has(raw.condition)) throw new Error('Invalid alert condition');
  if (typeof raw.frequency !== 'string' || !FREQUENCIES.has(raw.frequency)) throw new Error('Invalid alert frequency');
  if (typeof raw.enabled !== 'boolean') throw new Error('Invalid alert enabled flag');
  if (raw.webhookUrl !== undefined) {
    if (typeof raw.webhookUrl !== 'string' || raw.webhookUrl.length > MAX_WEBHOOK_URL_LEN
      || !/^https?:\/\//i.test(raw.webhookUrl)) throw new Error('Invalid webhook URL');
  }
  if (raw.secretId !== undefined) {
    if (typeof raw.secretId !== 'string' || raw.secretId.length > 128) throw new Error('Invalid secretId');
  }
  return {
    id: raw.id,
    series,
    level: raw.level,
    condition: raw.condition as AlertRule['condition'],
    frequency: raw.frequency as AlertRule['frequency'],
    enabled: raw.enabled,
    ...(raw.webhookUrl === undefined ? {} : { webhookUrl: raw.webhookUrl }),
    ...(raw.secretId === undefined ? {} : { secretId: raw.secretId }),
  };
}