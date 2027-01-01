import { createHmac } from 'node:crypto';
import { constantTimeEquals } from './redact.js';

export const WEBHOOK_TIMESTAMP_HEADER = 'X-OChart-Timestamp';
export const WEBHOOK_SIGNATURE_HEADER = 'X-OChart-Signature';
const SIGNATURE_PREFIX = 'sha256=';

/**
 * HMAC-SHA256 over `timestampAscii || rawBodyBytes`, matching the webhook
 * signing contract: receivers verify against the exact raw body before parsing.
 */
export function signWebhookBody(secret: string, timestamp: number | string, body: string | Uint8Array): string {
  const mac = createHmac('sha256', secret)
    .update(String(timestamp), 'utf8')
    .update(body)
    .digest('hex');
  return `${SIGNATURE_PREFIX}${mac}`;
}

export function verifyWebhookSignature(
  secret: string,
  timestamp: string,
  signature: string,
  body: string | Uint8Array,
): boolean {
  if (!signature.startsWith(SIGNATURE_PREFIX)) return false;
  const provided = signature.slice(SIGNATURE_PREFIX.length).toLowerCase();
  if (!/^[0-9a-f]{64}$/.test(provided)) return false;
  const expected = signWebhookBody(secret, timestamp, body).slice(SIGNATURE_PREFIX.length);
  return constantTimeEquals(expected, provided);
}