import type { AlertEvent, AlertRule, DeliveryAttempt, DeliveryOutcome, WebhookConfig } from './types.js';
import { DEFAULT_WEBHOOK_CONFIG } from './types.js';
import { signWebhookBody, WEBHOOK_SIGNATURE_HEADER, WEBHOOK_TIMESTAMP_HEADER } from './signing.js';
import { sanitizeDetail } from './redact.js';
import { validateWebhookUrl } from './ssrf.js';
import type { AddressResolver } from './ssrf.js';

export interface WebhookSenderDeps {
  readonly fetch?: typeof fetch;
  readonly sleep?: (ms: number) => Promise<void>;
  readonly now?: () => number;
  readonly resolver?: AddressResolver;
}

const MAX_BODY_BYTES = 64 * 1024;

/**
 * Sends HMAC-SHA256 signed alert webhooks with SSRF re-validation, redirects
 * refused, short timeouts and bounded retries. All delivery details are
 * redacted before they can reach a log or persisted state.
 */
export class WebhookSender {
  private readonly fetchImpl: typeof fetch;
  private readonly sleepImpl: (ms: number) => Promise<void>;
  private readonly nowImpl: () => number;
  private readonly resolver?: AddressResolver | undefined;

  constructor(deps: WebhookSenderDeps = {}) {
    this.fetchImpl = deps.fetch ?? fetch;
    this.sleepImpl = deps.sleep ?? ((ms: number) => new Promise((resolve) => setTimeout(resolve, ms)));
    this.nowImpl = deps.now ?? Date.now;
    this.resolver = deps.resolver;
  }

  async deliver(
    event: AlertEvent,
    rule: AlertRule,
    secret: string | null,
    config: WebhookConfig = DEFAULT_WEBHOOK_CONFIG,
  ): Promise<readonly DeliveryAttempt[]> {
    const body = JSON.stringify({
      schemaVersion: 1,
      event: 'alert_triggered',
      ruleId: event.ruleId,
      series: event.series,
      condition: event.condition,
      barTime: event.barTime,
      close: event.close,
      previousClose: event.previousClose,
      triggeredAt: event.triggeredAt,
    });
    if (body.length > MAX_BODY_BYTES) {
      return [{ attempt: 1, outcome: { kind: 'blocked', detail: 'Webhook payload exceeds limit' } }];
    }
    const maxAttempts = Math.max(1, Math.min(3, Math.floor(config.maxAttempts)));
    const timeoutMs = Math.max(100, Math.min(60_000, Math.floor(config.timeoutMs)));
    const attempts: DeliveryAttempt[] = [];

    for (let attempt = 1; attempt <= maxAttempts; attempt++) {
      let target: URL;
      try {
        target = await validateWebhookUrl(rule.webhookUrl ?? '', config.allowLocal, this.resolver);
      } catch (error) {
        attempts.push({ attempt, outcome: { kind: 'blocked', detail: sanitizeDetail(String(error), secret) } });
        return attempts; // SSRF policy is final, never retried
      }
      if (secret === null || secret.length === 0) {
        attempts.push({ attempt, outcome: { kind: 'blocked', detail: 'Webhook secret is not configured' } });
        return attempts;
      }

      const timestamp = String(this.nowImpl());
      const signature = signWebhookBody(secret, timestamp, body);
      let outcome: DeliveryOutcome;
      let retryable = false;
      try {
        const response = await this.fetchImpl(target.toString(), {
          method: 'POST',
          headers: {
            'Content-Type': 'application/json',
            [WEBHOOK_TIMESTAMP_HEADER]: timestamp,
            [WEBHOOK_SIGNATURE_HEADER]: signature,
          },
          body,
          redirect: 'manual',
          signal: AbortSignal.timeout(timeoutMs),
        });
        // Read and bound the response body so sockets close cleanly; never log response content.
        const responseBytes = await response.arrayBuffer();
        if (responseBytes.byteLength > config.maxResponseBytes) {
          outcome = { kind: 'blocked', detail: 'Webhook response exceeds size limit' };
        } else if (response.status >= 200 && response.status < 300) {
          outcome = { kind: 'success', status: response.status };
        } else if (response.status >= 300 && response.status < 400) {
          outcome = { kind: 'blocked', detail: 'Webhook redirects are refused' };
        } else {
          outcome = { kind: 'http_status', status: response.status };
          retryable = response.status >= 500;
        }
      } catch (error) {
        outcome = { kind: 'transport_error', detail: sanitizeDetail(String(error), secret) };
        retryable = true;
      }
      attempts.push({ attempt, outcome });
      if (outcome.kind === 'success' || !retryable || attempt === maxAttempts) return attempts;
      const delayMs = Math.min(config.maxBackoffMs, config.backoffBaseMs * 2 ** (attempt - 1));
      await this.sleepImpl(delayMs);
    }
    return attempts;
  }
}