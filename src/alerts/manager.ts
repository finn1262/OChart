import { randomBytes } from 'node:crypto';
import { mkdirSync, readFileSync, renameSync, unlinkSync, writeFileSync } from 'node:fs';
import path from 'node:path';
import type { Bar } from '../shared/types.js';
import { AlertEngine } from './engine.js';
import type { AlertEvent, AlertRule, AlertSeriesKey, DeliveryAttempt, WebhookConfig } from './types.js';
import { DEFAULT_WEBHOOK_CONFIG } from './types.js';
import { WebhookSender } from './webhook.js';
import { sanitizeDetail } from './redact.js';

export interface AlertManagerOptions {
  readonly initialStateJson?: string | null;
  readonly persist?: (json: string) => void;
  readonly sender?: WebhookSender;
  readonly config?: WebhookConfig;
}

export interface AlertDiskLoadResult {
  readonly initialStateJson: string | null;
  readonly warnings: readonly string[];
}

const ALERT_STATE_FILE = 'alerts.json';
const ALERT_QUARANTINE_PREFIX = 'alerts.corrupt.';
const MAX_RUNTIME_WARNINGS = 16;
const runtimeWarnings: string[] = [];
let alertWriteSequence = 0;

function pushWarning(warning: string): void {
  runtimeWarnings.push(warning);
  while (runtimeWarnings.length > MAX_RUNTIME_WARNINGS) runtimeWarnings.shift();
}

/** Visible runtime warnings for quarantined files and failed alert persistence. */
export function alertRuntimeWarnings(): readonly string[] {
  return [...runtimeWarnings];
}

/** Loads alert state, quarantining corrupt files instead of aborting app startup. */
export function loadAlertStateFromDisk(dir: string): AlertDiskLoadResult {
  const file = path.join(dir, ALERT_STATE_FILE);
  let raw: string;
  try {
    raw = readFileSync(file, 'utf8');
  } catch {
    return { initialStateJson: null, warnings: [] };
  }
  try {
    AlertEngine.fromJSON(raw);
    return { initialStateJson: raw, warnings: [] };
  } catch {
    // Timestamp + pid + sequence + random suffix prevents same-millisecond collisions.
    const name = `${ALERT_QUARANTINE_PREFIX}${Date.now()}.${process.pid}.${++alertWriteSequence}.${randomBytes(4).toString('hex')}.json`;
    const quarantine = path.join(dir, name);
    let quarantined = false;
    try {
      mkdirSync(dir, { recursive: true });
      writeFileSync(quarantine, raw, { encoding: 'utf8', flag: 'wx' });
      quarantined = true;
      unlinkSync(file);
    } catch {
      // Leaving the original file is safe: the next load quarantines it again.
    }
    const warning = quarantined
      ? `Corrupt alert state was quarantined as ${name}; alerts started empty.`
      : 'Corrupt alert state could not be quarantined; alerts started empty.';
    pushWarning(warning);
    return { initialStateJson: null, warnings: [warning] };
  }
}

/** Synchronous atomic persister that records visible warnings instead of failing silently. */
export function createAlertDiskPersister(dir: string): (json: string) => void {
  return (json: string): void => {
    const target = path.join(dir, ALERT_STATE_FILE);
    const temp = `${target}.${process.pid}.${Date.now()}.${++alertWriteSequence}.tmp`;
    try {
      mkdirSync(dir, { recursive: true });
      writeFileSync(temp, json, 'utf8');
      renameSync(temp, target);
    } catch (error) {
      try {
        unlinkSync(temp);
      } catch {
        // Temp file may not exist if mkdir/write itself failed.
      }
      pushWarning(`Failed to persist alert state: ${sanitizeDetail(String(error))}`);
    }
  };
}

/** Main-process alert manager factory used by `registerIpc`. */
export function createAlertManager(dir: string): AlertManager {
  const loaded = loadAlertStateFromDisk(dir);
  return new AlertManager({
    initialStateJson: loaded.initialStateJson,
    persist: createAlertDiskPersister(dir),
  });
}

/**
 * Main-process coordinator: owns the pure alert engine, in-memory webhook
 * secrets (never persisted or logged) and signed webhook delivery.
 */
export class AlertManager {
  private engine: AlertEngine;
  private readonly secrets = new Map<string, string>();
  private readonly sender: WebhookSender;
  private readonly config: WebhookConfig;
  private readonly persist?: ((json: string) => void) | undefined;

  constructor(options: AlertManagerOptions = {}) {
    this.engine = options.initialStateJson ? AlertEngine.fromJSON(options.initialStateJson) : new AlertEngine();
    this.sender = options.sender ?? new WebhookSender();
    this.config = options.config ?? DEFAULT_WEBHOOK_CONFIG;
    this.persist = options.persist;
  }

  private save(): void {
    if (this.persist !== undefined) this.persist(this.engine.toJSON());
  }

  get stateJson(): string { return this.engine.toJSON(); }
  get log() { return this.engine.log; }

  /** Sets a webhook secret for one rule in memory only. */
  setSecret(ruleId: string, secret: string): void {
    if (!ruleId || ruleId.length > 64 || secret.length > 1024) throw new Error('Invalid secret configuration');
    this.secrets.set(ruleId, secret);
  }

  clearSecret(ruleId: string): void {
    this.secrets.delete(ruleId);
  }

  addRule(rule: AlertRule): void {
    this.engine.addRule(rule);
    this.save();
  }

  removeRule(ruleId: string): void {
    this.engine.removeRule(ruleId);
    this.clearSecret(ruleId);
    this.save();
  }

  setEnabled(ruleId: string, enabled: boolean): void {
    this.engine.setEnabled(ruleId, enabled);
    this.save();
  }

  rearmRule(ruleId: string): void {
    this.engine.rearmRule(ruleId);
    this.save();
  }

  /** Evaluates one closed bar for `series` and delivers signed webhooks for each trigger. */
  async evaluateClosed(
    bar: Bar,
    series: AlertSeriesKey,
    nowMs = Date.now(),
  ): Promise<readonly { event: AlertEvent; deliveries: readonly DeliveryAttempt[] }[]> {
    const events = this.engine.evaluateClosed(bar, series, nowMs);
    if (events.length > 0) this.save();
    const results: { event: AlertEvent; deliveries: readonly DeliveryAttempt[] }[] = [];
    for (const event of events) {
      const rule = this.engine.rules.find((r) => r.id === event.ruleId);
      if (rule === undefined) continue;
      const deliveries = await this.sender.deliver(event, rule, this.secrets.get(rule.id) ?? null, this.config);
      this.engine.recordDelivery(event, deliveries);
      results.push({ event, deliveries });
    }
    if (events.length > 0) this.save();
    return results;
  }
}