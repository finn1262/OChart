import { request as httpRequest } from 'node:http';
import { request as httpsRequest } from 'node:https';
import type { LookupFunction } from 'node:net';
import type { AlertEvent, AlertRule, DeliveryAttempt, DeliveryOutcome, WebhookConfig } from './types.js';
import { DEFAULT_WEBHOOK_CONFIG } from './types.js';
import { signWebhookBody, WEBHOOK_SIGNATURE_HEADER, WEBHOOK_TIMESTAMP_HEADER } from './signing.js';
import { sanitizeDetail } from './redact.js';
import { validateWebhookUrl } from './ssrf.js';
import type { AddressResolver } from './ssrf.js';

export interface PinnedRequestOptions {
  readonly method: 'POST';
  readonly headers: Record<string, string>;
  readonly body: string;
  /** Pre-validated IP address that the request's custom `lookup` must pin to. */
  readonly address: string | null;
  readonly timeoutMs: number;
  readonly maxResponseBytes: number;
}

export interface PinnedResponse {
  readonly status: number;
  readonly bodyBytes: number;
}

export type WebhookRequest = (url: URL, options: PinnedRequestOptions) => Promise<PinnedResponse>;

export interface WebhookSenderDeps {
  readonly request?: WebhookRequest;
  readonly sleep?: (ms: number) => Promise<void>;
  readonly now?: () => number;
  readonly resolver?: AddressResolver;
}

const MAX_BODY_BYTES = 64 * 1024;
const MAX_RESPONSE_LIMIT = 1024 * 1024;

/** Custom DNS lookup that never performs a second resolution; TLS/SNI still use the real hostname. */
function pinnedLookup(address: string): LookupFunction {
  const family = address.includes(':') ? 6 : 4;
  return ((_hostname: string, _options: unknown, callback: (error: NodeJS.ErrnoException | null, addr: string, fam: number) => void) => {
    callback(null, address, family);
  }) as LookupFunction;
}

/** Node built-in http/https request pinned to the validated IP, with streamed response size cap. */
export const pinnedWebhookRequest: WebhookRequest = (url, options) => new Promise((resolve, reject) => {
  const transport = url.protocol === 'https:' ? httpsRequest : httpRequest;
  const req = transport(url, {
    method: options.method,
    headers: { ...options.headers, Host: url.host },
    ...(options.address !== null ? { lookup: pinnedLookup(options.address), family: options.address.includes(':') ? 6 : 4 } : {}),
    // SNI + TLS certificate hostname verification bind to the original hostname (never to the raw IP).
    ...(url.protocol === 'https:' ? { servername: url.hostname } : {}),
  }, (res) => {
    const status = res.statusCode ?? 0;
    let bodyBytes = 0;
    res.on('data', (chunk: Buffer) => {
      bodyBytes += chunk.length;
      if (bodyBytes > options.maxResponseBytes) {
        res.destroy();
        reject(new Error('Webhook response exceeds size limit'));
      }
    });
    res.on('end', () => resolve({ status, bodyBytes }));
    res.on('error', reject);
  });
  req.setTimeout(options.timeoutMs, () => req.destroy(new Error('Webhook request timed out')));
  req.on('error', reject);
  req.end(options.body);
});

/**
 * Sends HMAC-SHA256 signed alert webhooks with SSRF re-validation and connection
 * pinning, redirects refused, short timeouts and bounded retries. All delivery
 * details are redacted before they can reach a log or persisted state.
 */
export class WebhookSender {
  private readonly requestImpl: WebhookRequest;
  private readonly sleepImpl: (ms: number) => Promise<void>;
  private readonly nowImpl: () => number;
  private readonly resolver?: AddressResolver | undefined;

  constructor(deps: WebhookSenderDeps = {}) {
    this.requestImpl = deps.request ?? pinnedWebhookRequest;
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
    if (Buffer.byteLength(body, 'utf8') > MAX_BODY_BYTES) {
      return [{ attempt: 1, outcome: { kind: 'blocked', detail: 'Webhook payload exceeds limit' } }];
    }
    const maxAttempts = Math.max(1, Math.min(3, Math.floor(config.maxAttempts)));
    const timeoutMs = Math.max(100, Math.min(60_000, Math.floor(config.timeoutMs)));
    const maxResponseBytes = Math.max(1, Math.min(MAX_RESPONSE_LIMIT, Math.floor(config.maxResponseBytes)));
    const attempts: DeliveryAttempt[] = [];

    for (let attempt = 1; attempt <= maxAttempts; attempt++) {
      let validated: Awaited<ReturnType<typeof validateWebhookUrl>>;
      try {
        // Re-validate immediately before every attempt and pin the connection to that IP.
        validated = await validateWebhookUrl(rule.webhookUrl ?? '', config.allowLocal, this.resolver);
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
        const response = await this.requestImpl(validated.url, {
          method: 'POST',
          headers: {
            'Content-Type': 'application/json',
            [WEBHOOK_TIMESTAMP_HEADER]: timestamp,
            [WEBHOOK_SIGNATURE_HEADER]: signature,
          },
          body,
          address: validated.address,
          timeoutMs,
          maxResponseBytes,
        });
        if (response.status >= 200 && response.status < 300) {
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