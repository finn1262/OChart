import { MAX_DETAIL_LEN } from './types.js';

/** Strips secrets, URLs and control characters from a delivery/error detail before logging. */
export function sanitizeDetail(text: string, secret?: string | null): string {
  let cleaned = text;
  if (secret !== undefined && secret !== null && secret.length > 0) {
    cleaned = cleaned.split(secret).join('[redacted]');
  }
  // Never persist webhook URLs or credentials in the delivery log.
  cleaned = cleaned.replace(/[a-zA-Z][a-zA-Z0-9+.-]*:\/\/[^\s"']+/g, '[url]');
  cleaned = [...cleaned].map((ch) => (ch.charCodeAt(0) < 32 || ch.charCodeAt(0) === 127 ? ' ' : ch)).join('');
  return cleaned.length > MAX_DETAIL_LEN ? `${cleaned.slice(0, MAX_DETAIL_LEN - 3)}...` : cleaned;
}

/** Constant-time string comparison for signature verification. */
export function constantTimeEquals(a: string, b: string): boolean {
  if (a.length !== b.length) return false;
  let diff = 0;
  for (let i = 0; i < a.length; i++) diff |= a.charCodeAt(i) ^ b.charCodeAt(i);
  return diff === 0;
}