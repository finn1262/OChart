/**
 * Opt-in, read-only live WebSocket probe for the seven allowlisted venue endpoints.
 *
 * Measures client WebSocket open and first-message arrival using Node's global
 * WebSocket (no Electron app, no API keys, no credentials, no writes).
 * Run: npm run build && node bench/latency/live-probe.mjs
 * Env: OCHART_PROBE_TIMEOUT_MS (default 4500 ms per venue).
 *
 * LIMITATIONS: first message may be an ack/heartbeat rather than a candle event;
 * this excludes Electron main IPC, LiveFeed coalescing, rAF and compositor, so it
 * is NOT a message-received-to-screen measurement and NOT an exchange-event-to-screen
 * measurement. Network access is required; failures/timeouts are reported honestly.
 */
import { performance } from 'node:perf_hooks';
import { VENUE_SPECS } from '../../dist/data/adapters/index.js';

const VENUES = ['binance', 'bybit', 'okx', 'coinbase', 'kraken', 'hyperliquid', 'deribit'];
const TIMEOUT_MS = Math.max(250, Math.min(30_000, Number(process.env.OCHART_PROBE_TIMEOUT_MS ?? 4500) || 4500));
const ONE_MINUTE = { id: '1m', value: 1, unit: 'minutes' };

function round(ms) {
  return ms === null ? null : Math.round(ms * 100) / 100;
}

function probeVenue(id, spec) {
  const symbol = spec.defaultSymbols[0];
  if (!symbol) return Promise.resolve({ venue: id, url: '-', openMs: null, firstMessageMs: null, error: 'No default symbol' });
  const native = spec.nativeInterval(ONE_MINUTE);
  const url = spec.socketUrl(symbol.symbol, 'bars', native);
  const subscriptions = spec.subscription(symbol.symbol, 'bars', native).messages;
  return new Promise((resolve) => {
    const started = performance.now();
    let settled = false;
    let openMs = null;
    let ws;
    const finish = (error) => {
      if (settled) return;
      settled = true;
      clearTimeout(timer);
      try { ws?.close(); } catch { /* socket may already be closing */ }
      resolve({ venue: id, url, openMs: round(openMs), firstMessageMs: error === '-' ? round(performance.now() - started) : null, error });
    };
    const timer = setTimeout(() => finish(`timeout ${TIMEOUT_MS}ms waiting for first message`), TIMEOUT_MS);
    try {
      ws = new WebSocket(url);
    } catch (error) {
      finish(error instanceof Error ? error.message : String(error));
      return;
    }
    ws.addEventListener('open', () => {
      openMs = performance.now() - started;
      for (const payload of subscriptions) {
        try { ws.send(payload); } catch { /* best-effort subscription */ }
      }
    });
    ws.addEventListener('message', () => finish('-'));
    ws.addEventListener('error', () => finish('WebSocket error'));
    ws.addEventListener('close', () => finish('Closed before first message'));
  });
}

const rows = [];
for (const id of VENUES) {
  rows.push(await probeVenue(id, VENUE_SPECS[id]));
}

console.log(`Opt-in live WS first-message probe (timeout ${TIMEOUT_MS}ms per venue, 1m default symbol)`);
console.log('Venue | Open ms | First message ms | URL | Error');
for (const row of rows) {
  console.log([row.venue, row.openMs ?? '-', row.firstMessageMs ?? '-', row.url, row.error].join(' | '));
}
const ok = rows.filter((r) => r.firstMessageMs !== null);
console.log(`\nResult: ${ok.length}/${rows.length} venues received a first message.`);
console.log('Limitations: first message may be an ack/heartbeat, not a candle; no Electron IPC, coalescing, rAF or compositor; no exchange event timestamp.');
