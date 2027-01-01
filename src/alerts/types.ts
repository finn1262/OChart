import type { Bar } from '../shared/types.js';

/** Bar-close price-cross direction. A close exactly at `level` is a touch, not a cross. */
export type AlertCondition = 'crossing_up' | 'crossing_down' | 'crossing_either';
/** `once` fires until explicitly re-armed; `every_crossing` fires on each new crossing. */
export type AlertFrequency = 'once' | 'every_crossing';

export interface AlertSeriesKey {
  readonly venue: string;
  readonly symbol: string;
  readonly timeframe: string;
}

export interface AlertRule {
  readonly id: string;
  readonly series: AlertSeriesKey;
  readonly level: number;
  readonly condition: AlertCondition;
  readonly frequency: AlertFrequency;
  readonly enabled: boolean;
  /** User-configured webhook destination; never stored in delivery logs. */
  readonly webhookUrl?: string;
  /** Opaque handle to an in-memory/env secret; secret material is never persisted. */
  readonly secretId?: string;
}

export interface AlertEvent {
  readonly ruleId: string;
  readonly series: AlertSeriesKey;
  readonly condition: AlertCondition;
  readonly barTime: number;
  readonly close: number;
  readonly previousClose: number;
  readonly triggeredAt: number;
}

export interface RuleStatus {
  onceTriggered: boolean;
  lastBarTime: number | null;
  lastClose: number | null;
  lastTriggeredMs: number | null;
  triggerCount: number;
}

export interface DedupeKey {
  readonly barTime: number;
  readonly ruleId: string;
  readonly series: AlertSeriesKey;
  readonly condition: AlertCondition;
}

export type AlertLogKind = 'triggered' | 'suppressed_duplicate' | 'disabled' | 'missed_offline' | 'delivery';

export type DeliveryOutcome =
  | { readonly kind: 'success'; readonly status: number }
  | { readonly kind: 'http_status'; readonly status: number }
  | { readonly kind: 'transport_error'; readonly detail: string }
  | { readonly kind: 'blocked'; readonly detail: string };

export interface DeliveryAttempt {
  readonly attempt: number;
  readonly outcome: DeliveryOutcome;
}

export interface AlertLogEntry {
  readonly time: number;
  readonly kind: AlertLogKind;
  readonly ruleId: string;
  readonly barTime: number | null;
  readonly detail?: string;
  readonly deliveries?: readonly DeliveryAttempt[];
}

export interface AlertState {
  readonly schemaVersion: 1;
  readonly rules: readonly AlertRule[];
  readonly statuses: Readonly<Record<string, RuleStatus>>;
  readonly dedupeKeys: readonly DedupeKey[];
  readonly log: readonly AlertLogEntry[];
}

export interface WebhookConfig {
  readonly timeoutMs: number;
  readonly maxAttempts: number;
  readonly backoffBaseMs: number;
  readonly maxBackoffMs: number;
  readonly allowLocal: boolean;
  readonly maxResponseBytes: number;
}

export const DEFAULT_WEBHOOK_CONFIG: WebhookConfig = Object.freeze({
  timeoutMs: 10_000,
  maxAttempts: 3,
  backoffBaseMs: 500,
  maxBackoffMs: 8_000,
  allowLocal: false,
  maxResponseBytes: 64 * 1024,
});

export const ALERT_STATE_SCHEMA_VERSION = 1 as const;
export const MAX_RULES = 1000;
export const MAX_DEDUPE_KEYS = 4096;
export const MAX_LOG_ENTRIES = 512;
export const MAX_DETAIL_LEN = 240;

/** Pure closed-bar guard: forming bars can never be evaluated by the alert engine. */
export function assertClosedBar(bar: Bar): void {
  if (bar.forming === true) throw new Error('Forming bars cannot trigger alerts');
  if (!Number.isFinite(bar.time) || !Number.isInteger(bar.time) || bar.time < 0 || !Number.isFinite(bar.close)) {
    throw new Error('Invalid closed bar');
  }
}