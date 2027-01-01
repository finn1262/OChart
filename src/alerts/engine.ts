import type { Bar } from '../shared/types.js';
import { timeframeMs } from '../data/timeframes.js';
import {
  ALERT_STATE_SCHEMA_VERSION, assertClosedBar, MAX_DEDUPE_KEYS, MAX_LOG_ENTRIES, MAX_RULES,
} from './types.js';
import type {
  AlertCondition, AlertEvent, AlertLogEntry, AlertRule, AlertState, DedupeKey, DeliveryAttempt, RuleStatus,
} from './types.js';
import { sanitizeDetail } from './redact.js';

function record(value: unknown): value is Record<string, unknown> {
  return typeof value === 'object' && value !== null && !Array.isArray(value);
}

function defaultStatus(): RuleStatus {
  return { onceTriggered: false, lastBarTime: null, lastClose: null, lastTriggeredMs: null, triggerCount: 0 };
}

function dedupeId(key: DedupeKey): string {
  return `${key.barTime}|${key.ruleId}|${key.condition}`;
}

function crossing(
  previousClose: number,
  close: number,
  level: number,
  condition: AlertCondition,
): boolean {
  const up = previousClose <= level && close > level;
  const down = previousClose >= level && close < level;
  if (condition === 'crossing_up') return up;
  if (condition === 'crossing_down') return down;
  return up || down;
}

/** Parses a stored timeframe code for gap detection; unknown/count-based codes disable gap checks. */
function intervalMs(code: string): number | null {
  // UI uses uppercase H for hours while the data layer canonicalizes to lowercase h.
  const normalized = code.replace(/(\d+)H$/, '$1h');
  try {
    return timeframeMs(parseStoredTimeframe(normalized));
  } catch {
    return null;
  }
}

function parseStoredTimeframe(code: string): { id: string; value: number; unit: 'seconds' | 'minutes' | 'hours' | 'days' | 'weeks' | 'months' } {
  const match = /^([1-9]\d*)([smhDWM])$/.exec(code.trim());
  if (!match) throw new Error('Unsupported timeframe');
  const value = Number(match[1]);
  const suffix = match[2];
  const units: Record<string, 'seconds' | 'minutes' | 'hours' | 'days' | 'weeks' | 'months'> = {
    s: 'seconds', m: 'minutes', h: 'hours', D: 'days', W: 'weeks', M: 'months',
  };
  const unit = units[suffix ?? ''];
  if (!unit) throw new Error('Unsupported timeframe');
  return { id: code, value, unit };
}

/**
 * Pure bar-close alert evaluation engine with persisted dedupe, baseline and log.
 *
 * Forming bars are rejected at the API boundary. Evaluation has no lookahead:
 * it reads only the supplied closed bar and the persisted baseline for the rule.
 * A touch of `level` (close === level) is not a cross.
 */
export class AlertEngine {
  private state: AlertState;

  constructor(initial?: AlertState) {
    this.state = initial ?? { schemaVersion: ALERT_STATE_SCHEMA_VERSION, rules: [], statuses: {}, dedupeKeys: [], log: [] };
  }

  get stateSnapshot(): AlertState { return this.state; }
  get rules(): readonly AlertRule[] { return this.state.rules; }
  get log(): readonly AlertLogEntry[] { return this.state.log; }

  toJSON(): string {
    return JSON.stringify(this.state);
  }

  /** Validates and loads a persisted state document, dropping orphaned status/dedupe records. */
  static fromJSON(json: string): AlertEngine {
    let raw: unknown;
    try {
      raw = JSON.parse(json);
    } catch {
      throw new Error('Malformed alert state JSON');
    }
    if (!record(raw) || raw.schemaVersion !== ALERT_STATE_SCHEMA_VERSION) {
      throw new Error('Unsupported alert state schema version');
    }
    if (!Array.isArray(raw.rules) || raw.rules.length > MAX_RULES) throw new Error('Invalid alert rules');
    if (!record(raw.statuses) || !Array.isArray(raw.dedupeKeys) || !Array.isArray(raw.log)) {
      throw new Error('Invalid alert state fields');
    }
    const rules: AlertRule[] = [];
    const ids = new Set<string>();
    for (const item of raw.rules) {
      if (!record(item) || typeof item.id !== 'string' || item.id.length === 0 || item.id.length > 64 || ids.has(item.id)) {
        throw new Error('Invalid alert rule id');
      }
      if (!record(item.series) || typeof item.series.venue !== 'string' || typeof item.series.symbol !== 'string'
        || typeof item.series.timeframe !== 'string') throw new Error('Invalid alert series');
      if (!Number.isFinite(item.level) || (item.level as number) <= 0) throw new Error('Invalid alert level');
      if (!['crossing_up', 'crossing_down', 'crossing_either'].includes(String(item.condition))
        || !['once', 'every_crossing'].includes(String(item.frequency)) || typeof item.enabled !== 'boolean') {
        throw new Error('Invalid alert rule fields');
      }
      ids.add(item.id);
      rules.push({ ...(item as unknown as AlertRule) });
    }
    const statuses: Record<string, RuleStatus> = {};
    for (const [id, value] of Object.entries(raw.statuses)) {
      if (!ids.has(id) || !record(value)) continue;
      const status = defaultStatus();
      status.onceTriggered = value.onceTriggered === true;
      status.lastBarTime = typeof value.lastBarTime === 'number' && Number.isFinite(value.lastBarTime) ? value.lastBarTime : null;
      status.lastClose = typeof value.lastClose === 'number' && Number.isFinite(value.lastClose) ? value.lastClose : null;
      status.lastTriggeredMs = typeof value.lastTriggeredMs === 'number' && Number.isFinite(value.lastTriggeredMs) ? value.lastTriggeredMs : null;
      status.triggerCount = typeof value.triggerCount === 'number' && Number.isFinite(value.triggerCount) ? Math.max(0, Math.floor(value.triggerCount)) : 0;
      statuses[id] = status;
    }
    const dedupeKeys: DedupeKey[] = raw.dedupeKeys.slice(-MAX_DEDUPE_KEYS).filter((key): key is DedupeKey =>
      record(key) && ids.has(String(key.ruleId)) && Number.isInteger(key.barTime)
      && ['crossing_up', 'crossing_down', 'crossing_either'].includes(String(key.condition)));
    const log: AlertLogEntry[] = raw.log.slice(-MAX_LOG_ENTRIES).filter((entry): entry is AlertLogEntry =>
      record(entry) && Number.isFinite(entry.time) && typeof entry.kind === 'string' && typeof entry.ruleId === 'string');
    return new AlertEngine({ schemaVersion: ALERT_STATE_SCHEMA_VERSION, rules, statuses, dedupeKeys, log });
  }

  addRule(rule: AlertRule): void {
    if (!rule.id || rule.id.length > 64 || this.state.rules.some((r) => r.id === rule.id)) {
      throw new Error('Invalid or duplicate alert rule id');
    }
    if (!Number.isFinite(rule.level) || rule.level <= 0) throw new Error('Alert level must be positive and finite');
    if (this.state.rules.length >= MAX_RULES) throw new Error('Alert rule limit reached');
    this.state = { ...this.state, rules: [...this.state.rules, { ...rule }], statuses: { ...this.state.statuses, [rule.id]: defaultStatus() } };
  }

  removeRule(ruleId: string): void {
    const statuses = { ...this.state.statuses };
    delete statuses[ruleId];
    this.state = {
      ...this.state,
      rules: this.state.rules.filter((r) => r.id !== ruleId),
      statuses,
      dedupeKeys: this.state.dedupeKeys.filter((k) => k.ruleId !== ruleId),
    };
  }

  setEnabled(ruleId: string, enabled: boolean): void {
    this.updateRule(ruleId, (rule) => ({ ...rule, enabled }));
  }

  rearmRule(ruleId: string): void {
    const status = this.state.statuses[ruleId];
    if (status === undefined) return;
    this.state = { ...this.state, statuses: { ...this.state.statuses, [ruleId]: { ...status, onceTriggered: false } } };
  }

  private updateRule(ruleId: string, update: (rule: AlertRule) => AlertRule): void {
    let found = false;
    const rules = this.state.rules.map((rule) => {
      if (rule.id !== ruleId) return rule;
      found = true;
      return update(rule);
    });
    if (!found) throw new Error(`Unknown alert rule: ${ruleId}`);
    this.state = { ...this.state, rules };
  }

  /** Evaluates one closed bar for all rules, returning newly triggered events. */
  evaluateClosed(bar: Bar, nowMs = Date.now()): readonly AlertEvent[] {
    assertClosedBar(bar);
    const events: AlertEvent[] = [];
    const log: AlertLogEntry[] = [];
    const statuses = { ...this.state.statuses };
    const dedupe = new Map(this.state.dedupeKeys.map((key) => [dedupeId(key), key]));

    for (const rule of this.state.rules) {
      const status = statuses[rule.id] ?? defaultStatus();
      const previousClose = status.lastClose;
      const previousTime = status.lastBarTime;
      if (previousTime !== null && bar.time < previousTime) {
        log.push({ time: nowMs, kind: 'suppressed_duplicate', ruleId: rule.id, barTime: bar.time });
        continue;
      }
      if (previousTime !== null && bar.time === previousTime) {
        log.push({ time: nowMs, kind: 'suppressed_duplicate', ruleId: rule.id, barTime: bar.time });
        continue;
      }
      const skippedGap = previousTime !== null && previousClose !== null && bar.time - previousTime > (intervalMs(rule.series.timeframe) ?? Number.POSITIVE_INFINITY);
      if (skippedGap) {
        log.push({ time: nowMs, kind: 'missed_offline', ruleId: rule.id, barTime: bar.time });
        // The previous close is still the most recent known baseline: no lookahead is introduced.
      }
      statuses[rule.id] = { ...status, lastBarTime: bar.time, lastClose: bar.close };
      if (previousClose === null) continue; // bootstrap: never trigger on first observed bar

      const didCross = crossing(previousClose, bar.close, rule.level, rule.condition);
      if (!didCross) continue;
      if (!rule.enabled) {
        log.push({ time: nowMs, kind: 'disabled', ruleId: rule.id, barTime: bar.time });
        continue;
      }
      if (rule.frequency === 'once' && status.onceTriggered) continue;
      const key: DedupeKey = { barTime: bar.time, ruleId: rule.id, condition: rule.condition };
      if (dedupe.has(dedupeId(key))) {
        log.push({ time: nowMs, kind: 'suppressed_duplicate', ruleId: rule.id, barTime: bar.time });
        continue;
      }
      dedupe.set(dedupeId(key), key);
      statuses[rule.id] = {
        ...(statuses[rule.id] as RuleStatus),
        onceTriggered: rule.frequency === 'once' ? true : status.onceTriggered,
        lastTriggeredMs: nowMs,
        triggerCount: status.triggerCount + 1,
      };
      log.push({ time: nowMs, kind: 'triggered', ruleId: rule.id, barTime: bar.time });
      events.push({
        ruleId: rule.id,
        series: rule.series,
        condition: rule.condition,
        barTime: bar.time,
        close: bar.close,
        previousClose,
        triggeredAt: nowMs,
      });
    }

    // Evict oldest dedupe keys by bar time first, bounded log to newest entries.
    const sortedKeys = [...dedupe.values()].sort((a, b) => a.barTime - b.barTime || a.ruleId.localeCompare(b.ruleId));
    this.state = {
      ...this.state,
      statuses,
      dedupeKeys: sortedKeys.slice(-MAX_DEDUPE_KEYS),
      log: [...this.state.log, ...log].slice(-MAX_LOG_ENTRIES),
    };
    return events;
  }

  /** Records redacted webhook delivery attempts on the alert log. */
  recordDelivery(event: AlertEvent, deliveries: readonly DeliveryAttempt[]): void {
    if (deliveries.length === 0) return;
    const safe: DeliveryAttempt[] = deliveries.slice(0, 8).map((d) => {
      const outcome = d.outcome;
      if (outcome.kind === 'success' || outcome.kind === 'http_status') {
        return { attempt: d.attempt, outcome: { kind: outcome.kind, status: outcome.status } };
      }
      return { attempt: d.attempt, outcome: { kind: outcome.kind, detail: sanitizeDetail(outcome.detail) } };
    });
    const entry: AlertLogEntry = {
      time: event.triggeredAt,
      kind: 'delivery',
      ruleId: event.ruleId,
      barTime: event.barTime,
      deliveries: safe,
    };
    this.state = { ...this.state, log: [...this.state.log, entry].slice(-MAX_LOG_ENTRIES) };
  }
}
