import type { Bar } from '../shared/types.js';
import { AlertEngine } from './engine.js';
import type { AlertEvent, AlertRule, DeliveryAttempt, WebhookConfig } from './types.js';
import { DEFAULT_WEBHOOK_CONFIG } from './types.js';
import { WebhookSender } from './webhook.js';

export interface AlertManagerOptions {
  readonly initialStateJson?: string | null;
  readonly persist?: (json: string) => void;
  readonly sender?: WebhookSender;
  readonly config?: WebhookConfig;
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

  /** Evaluates one closed bar and delivers signed webhooks for each trigger. */
  async evaluateClosed(bar: Bar, nowMs = Date.now()): Promise<readonly { event: AlertEvent; deliveries: readonly DeliveryAttempt[] }[]> {
    const events = this.engine.evaluateClosed(bar, nowMs);
    this.save();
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