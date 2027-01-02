import { createServer } from 'node:http';
import type { AddressInfo } from 'node:net';
import { afterEach, describe, expect, it } from 'vitest';
import { AlertManager } from '../../src/alerts/manager.js';
import { signWebhookBody, verifyWebhookSignature, WEBHOOK_SIGNATURE_HEADER, WEBHOOK_TIMESTAMP_HEADER } from '../../src/alerts/signing.js';
import { isBlockedIp, validateWebhookUrl } from '../../src/alerts/ssrf.js';
import { sanitizeDetail } from '../../src/alerts/redact.js';
import { DEFAULT_WEBHOOK_CONFIG } from '../../src/alerts/types.js';
import { WebhookSender } from '../../src/alerts/webhook.js';
import type { AlertRule, Bar } from '../../src/alerts/types.js';

const SECRET = 'fixture-secret-1';
const RESOLVER = async (host: string): Promise<readonly string[]> =>
  host === 'public.example' ? ['93.184.216.34'] : ['127.0.0.1'];

const RULE: AlertRule = {
  id: 'r1', series: { venue: 'BINANCE', symbol: 'BTCUSDT', timeframe: '1m' },
  level: 100, condition: 'crossing_up', frequency: 'every_crossing', enabled: true,
  webhookUrl: 'http://127.0.0.1:1/hook',
};

const BAR1: Bar = { time: 1000, open: 99, high: 99, low: 99, close: 99, volume: 1 };
const BAR2: Bar = { time: 60_000, open: 101, high: 101, low: 101, close: 101, volume: 1 };

describe('SSRF, signing and redaction', () => {
  it('blocks private, loopback, link-local and IPv6 tunnel/embedded addresses', () => {
    for (const ip of ['127.0.0.1', '10.1.2.3', '192.168.1.1', '172.16.0.1', '169.254.169.254',
      '100.64.0.1', '0.0.0.0', '224.0.0.1', '::1', '::', '::127.0.0.1', 'fc00::1', 'fd12::1',
      'fe80::1', 'ff02::1', 'fec0::1', '64:ff9b:1::a00:1', '2001:2::1', '2001:10::1', '2001:20::1', '2001::1',
      '::ffff:127.0.0.1', '::ffff:10.0.0.1', '64:ff9b::127.0.0.1',
      '64:ff9b::a00:1', '::ffff:0:127.0.0.1', '2002:7f00:0001::1', '2002:0a00:0001::1']) {
      expect(isBlockedIp(ip), ip).toBe(true);
    }
    expect(isBlockedIp('93.184.216.34')).toBe(false);
    expect(isBlockedIp('2606:2800:220:1:248:1893:25c8:1946')).toBe(false);
    expect(isBlockedIp('2002:5db8:d822::1')).toBe(false);
  });

  it('validates URL scheme, credentials, resolved addresses and returns a pinned address', async () => {
    const valid = await validateWebhookUrl('http://public.example/hook', false, RESOLVER);
    expect(valid.url).toBeInstanceOf(URL);
    expect(valid.address).toBe('93.184.216.34');
    await expect(validateWebhookUrl('http://private.example/hook', false, RESOLVER)).rejects.toThrow(/blocked/);
    await expect(validateWebhookUrl('http://127.0.0.1/hook', false, RESOLVER)).rejects.toThrow(/blocked/);
    const local = await validateWebhookUrl('http://private.example/hook', true, RESOLVER);
    expect(local.address).toBeNull();
    const localLiteral = await validateWebhookUrl('http://127.0.0.1/hook', true, RESOLVER);
    expect(localLiteral.address).toBe('127.0.0.1');
    await expect(validateWebhookUrl('ftp://public.example/hook', false, RESOLVER)).rejects.toThrow(/http/);
    await expect(validateWebhookUrl('https://user:pass@public.example/hook', false, RESOLVER)).rejects.toThrow(/Credentials/);
    await expect(validateWebhookUrl(`https://public.example/${'a'.repeat(2100)}`, false, RESOLVER)).rejects.toThrow(/length/);
  });

  it('verifies HMAC-SHA256 signatures and redacts secrets and URLs', () => {
    const body = '{"event":"alert_triggered"}';
    const sig = signWebhookBody(SECRET, 1700000000000, body);
    expect(sig.startsWith('sha256=')).toBe(true);
    expect(verifyWebhookSignature(SECRET, '1700000000000', sig, body)).toBe(true);
    expect(verifyWebhookSignature(SECRET, '1700000000001', sig, body)).toBe(false);
    expect(verifyWebhookSignature('wrong', '1700000000000', sig, body)).toBe(false);
    expect(sanitizeDetail(`Failed POST http://127.0.0.1:9999/hook with ${SECRET}\nnext`, SECRET)).toBe('Failed POST [url] with [redacted] next');
  });
});

describe('signed webhook delivery against a local mock HTTP server', () => {
  const servers: ReturnType<typeof createServer>[] = [];
  afterEach(async () => {
    for (const server of servers.splice(0)) await new Promise<void>((resolve) => server.close(() => resolve()));
  });

  async function startServer(statusSequence: readonly number[]): Promise<{ url: string; requests: { headers: Record<string, string | string[] | undefined>; body: string }[]; hits: () => number }> {
    const requests: { headers: Record<string, string | string[] | undefined>; body: string }[] = [];
    let count = 0;
    const server = createServer((req, res) => {
      const chunks: Buffer[] = [];
      req.on('data', (chunk: Buffer) => chunks.push(chunk));
      req.on('end', () => {
        requests.push({ headers: req.headers, body: Buffer.concat(chunks).toString('utf8') });
        const status = statusSequence[Math.min(count++, statusSequence.length - 1)] ?? 200;
        res.writeHead(status, { 'Content-Type': 'application/json' });
        res.end('{"ok":true}');
      });
    });
    servers.push(server);
    await new Promise<void>((resolve) => server.listen(0, '127.0.0.1', resolve));
    const port = (server.address() as AddressInfo).port;
    return { url: `http://127.0.0.1:${port}/hook`, requests, hits: () => count };
  }

  it('delivers a signed webhook and records no secret or URL in the delivery log', async () => {
    const server = await startServer([200]);
    const saved: string[] = [];
    const manager = new AlertManager({
      persist: (json) => saved.push(json),
      config: { ...DEFAULT_WEBHOOK_CONFIG, allowLocal: true },
      sender: new WebhookSender({ sleep: async () => undefined }),
    });
    manager.addRule({ ...RULE, webhookUrl: server.url });
    manager.setSecret('r1', SECRET);
    const results = await manager.evaluateClosed(BAR1, RULE.series);
    expect(results).toEqual([]);
    const delivered = await manager.evaluateClosed(BAR2, RULE.series);
    expect(delivered).toHaveLength(1);
    expect(delivered[0]?.deliveries).toEqual([{ attempt: 1, outcome: { kind: 'success', status: 200 } }]);
    expect(server.hits()).toBe(1);
    const request = server.requests[0] as { headers: Record<string, string | string[] | undefined>; body: string };
    const timestamp = String(request.headers[WEBHOOK_TIMESTAMP_HEADER.toLowerCase()]);
    const signature = String(request.headers[WEBHOOK_SIGNATURE_HEADER.toLowerCase()]);
    expect(verifyWebhookSignature(SECRET, timestamp, signature, request.body)).toBe(true);
    expect(request.body).toContain('"event":"alert_triggered"');
    const serialized = manager.stateJson;
    expect(serialized).not.toContain(SECRET);
    const logText = JSON.stringify(JSON.parse(serialized).log);
    expect(logText).not.toContain(SECRET);
    expect(logText).not.toContain(server.url);
    expect(saved.length).toBeGreaterThan(0);
  });

  it('retries 5xx with bounded backoff, refuses redirects, and never retries 4xx or blocked URLs', async () => {
    const server = await startServer([503, 200]);
    const sleeps: number[] = [];
    const sender = new WebhookSender({ sleep: async (ms) => { sleeps.push(ms); } });
    const manager = new AlertManager({
      persist: () => undefined,
      config: { ...DEFAULT_WEBHOOK_CONFIG, allowLocal: true },
      sender,
    });
    manager.addRule({ ...RULE, webhookUrl: server.url });
    manager.setSecret('r1', SECRET);
    await manager.evaluateClosed(BAR1, RULE.series);
    const delivered = await manager.evaluateClosed(BAR2, RULE.series);
    expect(delivered[0]?.deliveries).toEqual([
      { attempt: 1, outcome: { kind: 'http_status', status: 503 } },
      { attempt: 2, outcome: { kind: 'success', status: 200 } },
    ]);
    expect(sleeps).toEqual([500]);

    const redirect = await startServer([302]);
    const blocked = await sender.deliver(delivered[0]?.event as never, { ...RULE, id: 'r2', webhookUrl: redirect.url }, SECRET,
      { ...DEFAULT_WEBHOOK_CONFIG, allowLocal: true });
    expect(blocked).toEqual([{ attempt: 1, outcome: { kind: 'blocked', detail: 'Webhook redirects are refused' } }]);
    expect(redirect.hits()).toBe(1);

    const ssrfBlocked = await sender.deliver(delivered[0]?.event as never, { ...RULE, webhookUrl: 'http://127.0.0.1/hook' }, SECRET,
      DEFAULT_WEBHOOK_CONFIG);
    expect(ssrfBlocked[0]?.outcome.kind).toBe('blocked');
    expect(ssrfBlocked[0]?.outcome.kind === 'blocked' && ssrfBlocked[0].outcome.detail).not.toContain(SECRET);
  });

  it('pins the connection to the validated IP so a second DNS lookup cannot rebind to loopback', async () => {
    const server = await startServer([200]);
    const port = new URL(server.url).port;
    // First lookup (validation) reports a public address; a hostile resolver could
    // return 127.0.0.1 on the second lookup performed by http.request. The pinned
    // lookup must prevent the connection from ever reaching the loopback listener.
    const publicFirstLookup = async (): Promise<readonly string[]> => ['93.184.216.34'];
    const sender = new WebhookSender({ resolver: publicFirstLookup });
    const deliveries = await sender.deliver({
      ruleId: 'r1', series: RULE.series, condition: 'crossing_up', barTime: 60_000,
      close: 101, previousClose: 99, triggeredAt: 1000,
    }, { ...RULE, webhookUrl: `http://localhost:${port}/hook` }, SECRET,
    { ...DEFAULT_WEBHOOK_CONFIG, timeoutMs: 500, maxAttempts: 1 });
    expect(server.hits()).toBe(0);
    expect(deliveries.some((d) => d.outcome.kind === 'success')).toBe(false);
  });
});
