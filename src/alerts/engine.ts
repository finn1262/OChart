import type { Bar } from '../shared/types.js';
import { timeframeMs, tryParseTimeframe } from '../data/timeframes.js';
import {
  ALERT_STATE_SCHEMA_VERSION, assertClosedBar, MAX_DEDUPE_KEYS, MAX_LOG_ENTRIES, MAX_RULES,
} from './types.js';
import type {
  AlertCondition, AlertEvent, AlertLogEntry, AlertLogKind, AlertRule, AlertSeriesKey,
  AlertState, DedupeKey, DeliveryAttempt, RuleStatus,
} from './types.js';
import { sanitizeDetail } from './redact.js';
import { canonicalSeriesKey, parseAlertRule, parseAlertSeriesKey, sameAlertSeries } from './validation.js';

function record(value: unknown): value is Record<string, unknown> {
  return typeof value === 'object' && value !== null && !Array.isArray(value);
}

function defaultStatus(): RuleStatus {
  return { onceTriggered: false, lastBarTime: null, lastClose: null, lastTriggeredMs: null, triggerCount: 0 };
}

/** Status is scoped by both rule and canonical series, never shared across symbols/timeframes. */
function statusKey(ruleId: string, series: AlertSeriesKey): string {
  return `${ruleId}@${canonicalSeriesKey(series)}`;
}

function dedupeId(key: DedupeKey): string {
  return `${canonicalSeriesKey(key.series)}|${key.barTime}|${key.ruleId}|${key.condition}`;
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
  const tf = tryParseTimeframe(code.trim());
  return tf === null ? null : timeframeMs(tf);
}

const LOG_KINDS: ReadonlySet<AlertLogKind> = new Set(['triggered', 'suppressed_duplicate', 'disabled', 'missed_offline', 'delivery']);

/**
 * Pure bar-close alert evaluation engine with persisted dedupe, baseline and log.
 *
 * Forming bars are rejected at the API boundary. Every evaluation is scoped to an
 * explicit `AlertSeriesKey` (venue/symbol/timeframe), so rules and baselines for
 * one series can never leak into another. Evaluation has no lookahead: it reads
 * only the supplied closed bar and the persisted baseline for the rule+series.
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
    const rules = raw.rules.map(parseAlertRule);
    const ids = new Set(rules.map((r) => r.id));
    if (ids.size !== rules.length) throw new Error('Duplicate alert rule id');

    const statuses: Record<string, RuleStatus> = {};
    for (const [key, value] of Object.entries(raw.statuses)) {
      const separator = key.indexOf('@');
      const ruleId = separator < 0 ? key : key.slice(0, separator);
      if (!ids.has(ruleId) || !record(value)) continue;
      let series: AlertSeriesKey;
      try {
        // Canonical status keys store `venue|SYMBOL|timeframe`; rebuild the object
        // shape expected by parseAlertSeriesKey so statuses survive restarts.
        const parts = key.slice(separator + 1).split('|');
        if (parts.length !== 3) continue;
        series = parseAlertSeriesKey({ venue: parts[0], symbol: parts[1], timeframe: parts[2] });
      } catch {
        continue;
      }
      if (key !== statusKey(ruleId, series)) continue;
      const status = defaultStatus();
      status.onceTriggered = value.onceTriggered === true;
      status.lastBarTime = typeof value.lastBarTime === 'number' && Number.isFinite(value.lastBarTime) ? value.lastBarTime : null;
      status.lastClose = typeof value.lastClose === 'number' && Number.isFinite(value.lastClose) ? value.lastClose : null;
      status.lastTriggeredMs = typeof value.lastTriggeredMs === 'number' && Number.isFinite(value.lastTriggeredMs) ? value.lastTriggeredMs : null;
      status.triggerCount = typeof value.triggerCount === 'number' && Number.isFinite(value.triggerCount) ? Math.max(0, Math.floor(value.triggerCount)) : 0;
      statuses[key] = status;
    }
    const dedupeKeys: DedupeKey[] = [];
    for (const item of raw.dedupeKeys.slice(-MAX_DEDUPE_KEYS)) {
      if (!record(item) || typeof item.ruleId !== 'string' || !ids.has(item.ruleId)
        || !Number.isInteger(item.barTime) || typeof item.condition !== 'string'
        || !['crossing_up', 'crossing_down', 'crossing_either'].includes(item.condition)) continue;
      try {
        dedupeKeys.push({
          barTime: item.barTime as number,
          ruleId: item.ruleId,
          series: parseAlertSeriesKey(item.series),
          condition: item.condition as AlertCondition,
        });
      } catch {
        // Quarantine a malformed dedupe record without aborting startup.
      }
    }
    const log: AlertLogEntry[] = raw.log.slice(-MAX_LOG_ENTRIES).filter((entry): entry is AlertLogEntry =>
      record(entry) && Number.isFinite(entry.time) && typeof entry.kind === 'string'
      && LOG_KINDS.has(entry.kind as AlertLogKind) && typeof entry.ruleId === 'string' && entry.ruleId.length <= 64);
    return new AlertEngine({ schemaVersion: ALERT_STATE_SCHEMA_VERSION, rules, statuses, dedupeKeys, log });
  }

  addRule(raw: AlertRule): void {
    const rule = parseAlertRule(raw);
    if (this.state.rules.some((r) => r.id === rule.id)) {
      throw new Error('Invalid or duplicate alert rule id');
    }
    if (this.state.rules.length >= MAX_RULES) throw new Error('Alert rule limit reached');
    this.state = { ...this.state, rules: [...this.state.rules, rule], statuses: { ...this.state.statuses, [statusKey(rule.id, rule.series)]: defaultStatus() } };
  }

  removeRule(ruleId: string): void {
    const statuses = { ...this.state.statuses };
    for (const key of Object.keys(statuses)) {
      if (key.startsWith(`${ruleId}@`)) delete statuses[key];
    }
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

  /** Rearms a once-mode rule across all series baselines. */
  rearmRule(ruleId: string): void {
    const statuses = { ...this.state.statuses };
    for (const [key, status] of Object.entries(statuses)) {
      if (key.startsWith(`${ruleId}@`)) statuses[key] = { ...status, onceTriggered: false };
    }
    this.state = { ...this.state, statuses };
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

  /** Evaluates one closed bar for rules matching `series`, returning newly triggered events. */
  evaluateClosed(bar: Bar, series: AlertSeriesKey, nowMs = Date.now()): readonly AlertEvent[] {
    assertClosedBar(bar);
    const canonical = parseAlertSeriesKey(series);
    const key = (ruleId: string): string => statusKey(ruleId, canonical);
    const events: AlertEvent[] = [];
    const log: AlertLogEntry[] = [];
    const statuses = { ...this.state.statuses };
    const dedupe = new Map(this.state.dedupeKeys.map((item) => [dedupeId(item), item]));

    for (const rule of this.state.rules) {
      if (!sameAlertSeries(rule.series, canonical)) continue;
      const statusKeyForRule = key(rule.id);
      const status = statuses[statusKeyForRule] ?? defaultStatus();
      const previousClose = status.lastClose;
      const previousTime = status.lastBarTime;
      if (previousTime !== null && bar.time <= previousTime) {
        log.push({ time: nowMs, kind: 'suppressed_duplicate', ruleId: rule.id, barTime: bar.time });
        continue;
      }
      const skippedGap = previousTime !== null && previousClose !== null
        && bar.time - previousTime > (intervalMs(rule.series.timeframe) ?? Number.POSITIVE_INFINITY);
      if (skippedGap) {
        log.push({ time: nowMs, kind: 'missed_offline', ruleId: rule.id, barTime: bar.time });
        // The previous close is still the most recent known baseline: no lookahead is introduced.
      }
      statuses[statusKeyForRule] = { ...status, lastBarTime: bar.time, lastClose: bar.close };
      if (previousClose === null) continue; // bootstrap: never trigger on first observed bar

      const didCross = crossing(previousClose, bar.close, rule.level, rule.condition);
      if (!didCross) continue;
      if (!rule.enabled) {
        log.push({ time: nowMs, kind: 'disabled', ruleId: rule.id, barTime: bar.time });
        continue;
      }
      if (rule.frequency === 'once' && status.onceTriggered) continue;
      const dedupeItem: DedupeKey = { barTime: bar.time, ruleId: rule.id, series: canonical, condition: rule.condition };
      if (dedupe.has(dedupeId(dedupeItem))) {
        log.push({ time: nowMs, kind: 'suppressed_duplicate', ruleId: rule.id, barTime: bar.time });
        continue;
      }
      dedupe.set(dedupeId(dedupeItem), dedupeItem);
      statuses[statusKeyForRule] = {
        ...(statuses[statusKeyForRule] as RuleStatus),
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