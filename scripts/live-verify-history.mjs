#!/usr/bin/env node
/**
 * Opt-in live history verification for O-Chart (#229).
 *
 * Compares the adapter fetchHistory output (dist/data) against the exchanges'
 * own public REST APIs for all 7 keyless venues and key timeframes, and checks
 * tick/seconds trade-derived candles against an independent aggregation of the
 * captured public trades. Never run in CI: it needs the network and real venue
 * responses are printed only as summary counts (nothing is written to disk).
 *
 * Usage (from app/ after `npm run build`):
 *   PowerShell: $env:OCHART_LIVE_VERIFY=1; node scripts/live-verify-history.mjs
 *   bash:       OCHART_LIVE_VERIFY=1 node scripts/live-verify-history.mjs
 * Optional: OCHART_LIVE_VERIFY_VENUES=binance,okx to limit the venue list.
 * Exit code 0 when every check passes, 1 otherwise, 2 when not enabled.
 */
import { performance } from 'node:perf_hooks';
import { setTimeout as sleep } from 'node:timers/promises';
import { createAdapter } from '../dist/data/adapters/index.js';
import { parseTimeframe } from '../dist/data/timeframes.js';

if (process.env.OCHART_LIVE_VERIFY !== '1') {
  console.error('Live verification is opt-in: set OCHART_LIVE_VERIFY=1 and run after "npm run build".');
  process.exit(2);
}

const LIMIT = 500;
const MIN = 60_000;
const HOUR = 3_600_000;
const DAY = 86_400_000;
const MONDAY = 4 * DAY;
const MAX_PAGES = 20;
const results = [];
let totalRequests = 0;

const SYMBOLS = {
  binance: 'BTCUSDT', bybit: 'BTCUSDT', okx: 'BTC-USDT', coinbase: 'BTC-USD',
  kraken: 'XBTUSD', hyperliquid: 'BTC', deribit: 'BTC-PERPETUAL',
};
const ALL_VENUES = ['binance', 'bybit', 'okx', 'coinbase', 'kraken', 'hyperliquid', 'deribit'];
const selected = (process.env.OCHART_LIVE_VERIFY_VENUES ?? '')
  .split(',').map((v) => v.trim().toLowerCase()).filter((v) => v.length > 0);
const VENUES = selected.length > 0 ? ALL_VENUES.filter((v) => selected.includes(v)) : ALL_VENUES;
const tfFilter = (process.env.OCHART_LIVE_VERIFY_TFS ?? '').split(',').map((t) => t.trim()).filter((t) => t.length > 0);
const INCLUDE_TICKS = (process.env.OCHART_LIVE_VERIFY_TICKS ?? '1') !== '0';

const BASE_TFS = ['1m', '3m', '5m', '15m', '45m', '1h', '4h', '1D', '1W', '1M'];
const TFS_BY_VENUE = Object.fromEntries(ALL_VENUES.map((v) => [v, [...BASE_TFS]]));
TFS_BY_VENUE.binance.push('1s', '5s');
TFS_BY_VENUE.okx.push('1s', '5s');

/* ---------- reference timeframe math (independent of src/data) ---------- */
function tfSpec(id) {
  const m = /^(\d+)([smhDWM])$/.exec(id);
  if (!m) throw new Error('bad tf ' + id);
  const value = Number(m[1]);
  const unit = { s: 'seconds', m: 'minutes', h: 'hours', D: 'days', W: 'weeks', M: 'months' }[m[2]];
  return { id, value, unit };
}
function tfMs(id) {
  const tf = tfSpec(id);
  switch (tf.unit) {
    case 'seconds': return tf.value * 1000;
    case 'minutes': return tf.value * MIN;
    case 'hours': return tf.value * HOUR;
    case 'days': return tf.value * DAY;
    case 'weeks': return tf.value * 7 * DAY;
    default: return null;
  }
}
function anchorFor(venue, tf) {
  if (tf.unit !== 'days' && tf.unit !== 'weeks' && tf.unit !== 'months') return { tz: 0, week: MONDAY };
  if (venue === 'okx') return { tz: 8 * HOUR, week: MONDAY };
  if (venue === 'deribit' && tf.unit === 'days') return { tz: -8 * HOUR, week: MONDAY };
  if (venue === 'kraken' && tf.unit === 'weeks') return { tz: 0, week: 0 };
  return { tz: 0, week: MONDAY };
}
function bucketOpen(time, tf, anchor) {
  if (tf.unit === 'months') {
    const d = new Date(time + anchor.tz);
    const idx = d.getUTCFullYear() * 12 + d.getUTCMonth();
    const aligned = Math.floor(idx / tf.value) * tf.value;
    return Date.UTC(Math.floor(aligned / 12), aligned % 12, 1) - anchor.tz;
  }
  const ms = tfMs(tf.id);
  const shifted = time + anchor.tz;
  if (tf.unit === 'weeks') return Math.floor((shifted - anchor.week) / ms) * ms + anchor.week - anchor.tz;
  return Math.floor(shifted / ms) * ms - anchor.tz;
}
function bucketEnd(open, tf, anchor) {
  if (tf.unit === 'months') {
    const d = new Date(open + anchor.tz);
    return Date.UTC(d.getUTCFullYear(), d.getUTCMonth() + tf.value, 1) - anchor.tz;
  }
  return open + tfMs(tf.id);
}

function sortBars(bars) {
  const sorted = [...bars].sort((a, b) => a.time - b.time);
  const out = [];
  for (const bar of sorted) if (out.length === 0 || out[out.length - 1].time !== bar.time) out.push(bar);
  return out;
}

/** Independent aggregation of exchange source bars into the target bucket (closed bars only). */
function aggregateReference(venue, sourceBars, sourceTfId, targetTfId, now) {
  const sourceMs = tfMs(sourceTfId);
  const sourceTf = tfSpec(sourceTfId);
  const targetTf = tfSpec(targetTfId);
  const anchor = anchorFor(venue, targetTf);
  const oldest = sourceBars[0].time;
  const firstOpen = bucketOpen(oldest, targetTf, anchor);
  const dropBefore = oldest === firstOpen ? Number.NEGATIVE_INFINITY : bucketEnd(firstOpen, targetTf, anchor);
  const buckets = new Map();
  for (const bar of sourceBars) {
    const open = bucketOpen(bar.time, targetTf, anchor);
    if (bucketOpen(bar.time + sourceMs - 1, targetTf, anchor) !== open) {
      throw new Error('reference source bar crosses target bucket: ' + new Date(bar.time).toISOString());
    }
    let cur = buckets.get(open);
    if (!cur) {
      cur = { time: open, open: bar.open, high: bar.high, low: bar.low, close: bar.close, volume: bar.volume };
      buckets.set(open, cur);
    } else {
      cur.high = Math.max(cur.high, bar.high);
      cur.low = Math.min(cur.low, bar.low);
      cur.close = bar.close;
      cur.volume += bar.volume;
    }
  }
  void sourceTf;
  const closed = [...buckets.values()].filter((b) => b.time >= dropBefore).sort((a, b) => a.time - b.time);
  if (closed.length > 0 && bucketEnd(closed[closed.length - 1].time, targetTf, anchor) > now) closed.pop();
  return closed;
}

function nativeClosed(venue, bars, tfId, now) {
  const tf = tfSpec(tfId);
  const anchor = anchorFor(venue, tf);
  const sorted = sortBars(bars);
  if (sorted.length === 0) return sorted;
  const last = sorted[sorted.length - 1];
  if (bucketEnd(bucketOpen(last.time, tf, anchor), tf, anchor) > now) sorted.pop();
  return sorted;
}

/* ---------- reference public REST fetchers (no src/data code) ---------- */
async function fetchText(url, init) {
  for (let attempt = 0; attempt < 3; attempt++) {
    const res = await fetch(url, { ...(init ?? {}), signal: AbortSignal.timeout(30000) });
    if (res.status === 429 || res.status >= 500) { await sleep(400 * (attempt + 1)); continue; }
    const text = await res.text();
    if (!res.ok) throw new Error('HTTP ' + res.status + ' ' + url + ' ' + text.slice(0, 120));
    return text;
  }
  throw new Error('Too many retries for ' + url);
}
const num = (v) => Number(v);
function isoOrSec(v) {
  if (typeof v === 'string' && /^\d+(\.\d+)?$/.test(v)) return Math.round(Number(v) * 1000);
  return Date.parse(String(v));
}

const REF_PLAN = {
  binance: { pageLimit: 1000, plan: {
    '1s': ['1s', '1s'], '5s': ['1s', '1s'], '1m': ['1m', '1m'], '3m': ['3m', '3m'], '5m': ['5m', '5m'], '15m': ['15m', '15m'],
    '45m': ['15m', '15m'], '1h': ['1h', '1h'], '2h': ['2h', '2h'], '4h': ['4h', '4h'], '1D': ['1d', '1D'], '1W': ['1w', '1W'], '1M': ['1M', '1M'],
  } },
  bybit: { pageLimit: 1000, plan: {
    '1m': ['1', '1m'], '3m': ['3', '3m'], '5m': ['5', '5m'], '15m': ['15', '15m'], '45m': ['15', '15m'], '1h': ['60', '1h'],
    '2h': ['120', '2h'], '4h': ['240', '4h'], '1D': ['D', '1D'], '1W': ['W', '1W'], '1M': ['M', '1M'],
  } },
  okx: { pageLimit: 300, plan: {
    '1s': ['1s', '1s'], '5s': ['1s', '1s'], '1m': ['1m', '1m'], '3m': ['3m', '3m'], '5m': ['5m', '5m'], '15m': ['15m', '15m'],
    '45m': ['15m', '15m'], '1h': ['1H', '1h'], '2h': ['2H', '2h'], '4h': ['4H', '4h'], '1D': ['1D', '1D'], '1W': ['1W', '1W'], '1M': ['1M', '1M'],
  } },
  coinbase: { pageLimit: 350, plan: {
    '1m': ['ONE_MINUTE', '1m'], '3m': ['ONE_MINUTE', '1m'], '5m': ['FIVE_MINUTE', '5m'], '15m': ['FIFTEEN_MINUTE', '15m'],
    '45m': ['FIFTEEN_MINUTE', '15m'], '1h': ['ONE_HOUR', '1h'], '2h': ['TWO_HOUR', '2h'], '4h': ['FOUR_HOUR', '4h'], '1D': ['ONE_DAY', '1D'],
    '1W': ['ONE_DAY', '1D'], '1M': ['ONE_DAY', '1D'],
  } },
  kraken: { pageLimit: 720, plan: {
    '1m': ['1', '1m'], '3m': ['1', '1m'], '5m': ['5', '5m'], '15m': ['15', '15m'], '45m': ['15', '15m'], '1h': ['60', '1h'],
    '2h': ['60', '1h'], '4h': ['240', '4h'], '1D': ['1440', '1D'], '1W': ['10080', '1W'], '1M': ['1440', '1D'],
  } },
  hyperliquid: { pageLimit: 5000, plan: {
    '1m': ['1m', '1m'], '3m': ['3m', '3m'], '5m': ['5m', '5m'], '15m': ['15m', '15m'], '45m': ['15m', '15m'], '1h': ['1h', '1h'],
    '2h': ['2h', '2h'], '4h': ['4h', '4h'], '1D': ['1d', '1D'], '1W': ['1d', '1D'], '1M': ['1d', '1D'],
  } },
  deribit: { pageLimit: 5000, plan: {
    '1m': ['1', '1m'], '3m': ['3', '3m'], '5m': ['5', '5m'], '15m': ['15', '15m'], '45m': ['15', '15m'], '1h': ['60', '1h'],
    '2h': ['120', '2h'], '4h': ['120', '2h'], '1D': ['1D', '1D'], '1W': ['120', '2h'], '1M': ['120', '2h'],
  } },
};

function wantedSourceCount(venue, targetTfId) {
  const [, sourceTfId] = REF_PLAN[venue].plan[targetTfId];
  if (sourceTfId === targetTfId) return LIMIT + 1;
  const sourceMs = tfMs(sourceTfId);
  const targetMs = tfMs(targetTfId);
  const targetTf = tfSpec(targetTfId);
  const ratio = targetMs !== null ? Math.ceil(targetMs / sourceMs) : Math.ceil((targetTf.value * 31 * DAY) / sourceMs);
  return (LIMIT + 1) * ratio;
}

async function fetchReferenceSource(venue, symbol, code, sourceTfId, wanted) {
  const collected = [];
  const seen = new Set();
  const { pageLimit } = REF_PLAN[venue];
  let cursorEnd;
  let before;
  let pages = 0;
  let previousOldest = Number.POSITIVE_INFINITY;
  const sourceMs = tfMs(sourceTfId) ?? DAY;
  const singlePage = venue === 'kraken';
  const add = (bars) => {
    let added = 0;
    let oldest = Number.POSITIVE_INFINITY;
    for (const bar of bars) {
      if (cursorEnd !== undefined && bar.time > cursorEnd) continue;
      if (bar.time < oldest) oldest = bar.time;
      if (!seen.has(bar.time)) { seen.add(bar.time); collected.push(bar); added++; }
    }
    collected.sort((a, b) => a.time - b.time);
    return { added, oldest };
  };
  while (pages < MAX_PAGES && collected.length < wanted) {
    pages++;
    const limit = Math.min(pageLimit, Math.max(1, wanted - collected.length));
    let bars = [];
    if (venue === 'binance') {
      let url = `https://data-api.binance.vision/api/v3/klines?symbol=${symbol}&interval=${code}&limit=${Math.min(limit, 1000)}`;
      if (cursorEnd !== undefined) url += '&endTime=' + cursorEnd;
      const rows = JSON.parse(await fetchText(url));
      bars = rows.map((r) => ({ time: num(r[0]), open: num(r[1]), high: num(r[2]), low: num(r[3]), close: num(r[4]), volume: num(r[5]) }));
    } else if (venue === 'bybit') {
      let url = `https://api.bybit.com/v5/market/kline?category=spot&symbol=${symbol}&interval=${code}&limit=${Math.min(limit, 1000)}`;
      if (cursorEnd !== undefined) url += '&end=' + cursorEnd;
      const j = JSON.parse(await fetchText(url));
      bars = (j.result?.list ?? []).map((r) => ({ time: num(r[0]), open: num(r[1]), high: num(r[2]), low: num(r[3]), close: num(r[4]), volume: num(r[5]) }));
    } else if (venue === 'okx') {
      const base = 'https://www.okx.com/api/v5/market/';
      let url;
      if (before !== undefined) url = `${base}history-candles?instId=${symbol}&bar=${code}&limit=${Math.min(limit, 300)}&after=${before}`;
      else if (cursorEnd !== undefined) url = `${base}history-candles?instId=${symbol}&bar=${code}&limit=${Math.min(limit, 300)}&after=${cursorEnd + 1}`;
      else url = `${base}candles?instId=${symbol}&bar=${code}&limit=${Math.min(limit, 300)}`;
      const j = JSON.parse(await fetchText(url));
      bars = (j.data ?? []).map((r) => ({ time: num(r[0]), open: num(r[1]), high: num(r[2]), low: num(r[3]), close: num(r[4]), volume: num(r[5]) }));
    } else if (venue === 'coinbase') {
      let url = `https://api.coinbase.com/api/v3/brokerage/market/products/${symbol}/candles?granularity=${code}&limit=${Math.min(limit, 350)}`;
      if (cursorEnd !== undefined) {
        const end = Math.floor(cursorEnd / sourceMs) * sourceMs;
        const start = end - (limit - 1) * sourceMs;
        url += '&start=' + Math.floor(start / 1000) + '&end=' + Math.floor(end / 1000);
      }
      const j = JSON.parse(await fetchText(url));
      bars = (j.candles ?? []).map((c) => ({ time: isoOrSec(c.start), open: num(c.open), high: num(c.high), low: num(c.low), close: num(c.close), volume: num(c.volume) }));
    } else if (venue === 'kraken') {
      const url = `https://api.kraken.com/0/public/OHLC?pair=${symbol}&interval=${code}`;
      const j = JSON.parse(await fetchText(url));
      const key = Object.keys(j.result ?? {}).find((k) => k !== 'last');
      bars = (key ? j.result[key] : []).map((r) => ({ time: num(r[0]) * 1000, open: num(r[1]), high: num(r[2]), low: num(r[3]), close: num(r[4]), volume: num(r[6]) }));
    } else if (venue === 'hyperliquid') {
      const rawEnd = cursorEnd ?? Date.now();
      const endTime = Math.floor(rawEnd / sourceMs) * sourceMs;
      const startTime = endTime - (Math.min(limit, 5000) - 1) * sourceMs;
      const text = await fetchText('https://api.hyperliquid.xyz/info', {
        method: 'POST', headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ type: 'candleSnapshot', req: { coin: symbol, interval: code, startTime, endTime } }),
      });
      bars = JSON.parse(text).map((r) => ({ time: num(r.t), open: num(r.o), high: num(r.h), low: num(r.l), close: num(r.c), volume: num(r.v) }));
    } else if (venue === 'deribit') {
      const offset = sourceTfId === '1D' ? 8 * HOUR : 0;
      const rawEnd = cursorEnd ?? Date.now();
      const end = Math.floor((rawEnd - offset) / sourceMs) * sourceMs + offset;
      const start = end - (Math.min(limit, 5000) - 1) * sourceMs;
      const url = `https://www.deribit.com/api/v2/public/get_tradingview_chart_data?instrument_name=${symbol}&resolution=${code}&start_timestamp=${start}&end_timestamp=${end}`;
      const j = JSON.parse(await fetchText(url));
      const r = j.result ?? {};
      const ticks = r.ticks ?? [];
      bars = ticks.map((t, i) => ({ time: t, open: num(r.open[i]), high: num(r.high[i]), low: num(r.low[i]), close: num(r.close[i]), volume: num(r.volume[i]) }));
    }
    if (bars.length === 0) break;
    const { added, oldest } = add(bars);
    if (collected.length >= wanted) break;
    if (added === 0 || oldest >= previousOldest) break;
    if (singlePage) break;
    previousOldest = oldest;
    cursorEnd = oldest - 1;
    before = oldest;
  }
  return collected;
}

async function referenceClosed(venue, symbol, targetTfId, now = Date.now()) {
  const [code, sourceTfId] = REF_PLAN[venue].plan[targetTfId];
  const wanted = wantedSourceCount(venue, targetTfId);
  const source = await fetchReferenceSource(venue, symbol, code, sourceTfId, wanted);
  if (sourceTfId === targetTfId) return nativeClosed(venue, source, targetTfId, now);
  return aggregateReference(venue, source, sourceTfId, targetTfId, now);
}

/* ---------- adapter bridge (live fetch + request recording) ---------- */
function makeLiveBridge() {
  const log = [];
  return {
    log,
    bridge: {
      platform: process.platform,
      version: 'verify',
      fetchJson: async (url, initJson) => {
        totalRequests++;
        const text = await fetchText(url, initJson ? JSON.parse(initJson) : undefined);
        log.push({ url, initJson, text });
        return text;
      },
      openSocket: async () => { throw new Error('sockets unused in history verification'); },
      sendSocket: async () => undefined,
      closeSocket: async () => undefined,
      onSocketMessage: () => () => undefined,
      onSocketStatus: () => () => undefined,
      loadWorkspace: async () => null,
      saveWorkspace: async () => undefined,
      appendJournal: async () => undefined,
      readWorkspaceFile: async () => '',
      writeWorkspaceFile: async () => undefined,
      showOpenDialog: async () => ({ canceled: true }),
      showSaveDialog: async () => ({ canceled: true }),
    },
  };
}

function compareBars(adapterClosed, refClosed) {
  const expected = refClosed.slice(-LIMIT);
  let refToCheck = expected;
  const lastRef = expected[expected.length - 1];
  const lastGot = adapterClosed[adapterClosed.length - 1];
  // One bucket may legitimately close on the exchange between the adapter and reference fetches.
  if (lastRef !== undefined && (lastGot === undefined || lastRef.time > lastGot.time)) {
    refToCheck = expected.slice(0, -1);
  }
  const byTime = new Map(adapterClosed.map((bar) => [bar.time, bar]));
  const mismatches = [];
  let matched = 0;
  let maxRel = 0;
  for (const ref of refToCheck) {
    const got = byTime.get(ref.time);
    if (got === undefined) { mismatches.push('missing ' + new Date(ref.time).toISOString()); continue; }
    let same = true;
    for (const key of ['open', 'high', 'low', 'close', 'volume']) {
      const scale = Math.max(1, Math.abs(ref[key]), Math.abs(got[key]));
      const rel = Math.abs(got[key] - ref[key]) / scale;
      if (rel > maxRel) maxRel = rel;
      if (rel > 1e-9) same = false;
    }
    if (same) matched++;
    else mismatches.push('OHLCV@' + new Date(ref.time).toISOString());
  }
  let ascending = true;
  for (let i = 1; i < adapterClosed.length; i++) {
    if (adapterClosed[i].time <= adapterClosed[i - 1].time) { ascending = false; break; }
  }
  const countOk = adapterClosed.length >= Math.min(LIMIT, refToCheck.length);
  const ok = ascending && countOk && mismatches.length === 0 && matched === refToCheck.length && refToCheck.length > 0;
  return { ok, matched, expected: refToCheck.length, adapterClosed: adapterClosed.length, refClosed: refClosed.length, maxRel, mismatches, ascending, countOk };
}

function record(label, ok, detail) {
  results.push({ label, ok, detail });
  console.log((ok ? 'PASS ' : 'FAIL ') + label + ' ' + detail);
}

/* ---------- 1. time-based timeframes vs public exchange APIs ---------- */
console.log('O-Chart live history verification | limit=' + LIMIT + ' closed candles | venues=' + VENUES.join(','));
async function checkTimeframe(venue, tfId, canonicalTfId, label, timeframeArg) {
  const attempt = async () => {
    const rec = makeLiveBridge();
    const live = createAdapter(venue, rec.bridge);
    const t0 = performance.now();
    const bars = await live.fetchHistory({ symbol: SYMBOLS[venue], timeframe: timeframeArg, limit: LIMIT });
    const ms = Math.round(performance.now() - t0);
    const closed = bars.filter((bar) => !bar.forming);
    const forming = bars.length > 0 && bars[bars.length - 1].forming === true;
    const refStart = performance.now();
    const ref = await referenceClosed(venue, SYMBOLS[venue], canonicalTfId, Date.now());
    const refMs = Math.round(performance.now() - refStart);
    const cmp = compareBars(closed, ref);
    const detail = `closed=${cmp.adapterClosed} ref=${cmp.refClosed} matched=${cmp.matched}/${cmp.expected} forming=${forming ? 'y' : 'n'} req=${rec.log.length} t=${ms}ms(ref ${refMs}ms) maxRel=${cmp.maxRel.toExponential(1)}`
      + (cmp.ok ? '' : ' issues=' + JSON.stringify({ ascending: cmp.ascending, countOk: cmp.countOk, mismatches: cmp.mismatches.slice(0, 3) }));
    return { ok: cmp.ok, detail };
  };
  try {
    let res = await attempt();
    if (!res.ok) {
      // Live 1s/seconds candles can race a just-closed bucket; retry once before failing.
      res = await attempt();
      if (res.ok) res = { ok: true, detail: res.detail + ' (retry passed)' };
    }
    record(label, res.ok, res.detail);
  } catch (error) {
    record(label, false, 'ERROR ' + String(error).slice(0, 200));
  }
}

for (const venue of VENUES) {
  for (const tfId of TFS_BY_VENUE[venue]) {
    if (tfFilter.length > 0 && !tfFilter.includes(tfId)) continue;
    await checkTimeframe(venue, tfId, tfId, venue.padEnd(11) + tfId.padEnd(4), parseTimeframe(tfId));
  }
}

// UI timeframes use uppercase 'H' ids (1H/2H/4H); adapters and cache must accept them (#257).
for (const venue of VENUES) {
  for (const [uiId, canonicalId] of [['1H', '1h'], ['2H', '2h'], ['4H', '4h']]) {
    if (tfFilter.length > 0 && !tfFilter.includes(canonicalId)) continue;
    const uiTf = { id: uiId, value: Number(uiId.slice(0, -1)), unit: 'hours' };
    await checkTimeframe(venue, canonicalId, canonicalId, venue.padEnd(11) + uiId.padEnd(4) + '(ui-id)', uiTf);
  }
}

/* ---------- 2. tick and seconds verification against raw public trades ---------- */
const TRADE_PARSERS = {
  binance: (j) => j.map((t) => ({ id: String(t.a), time: num(t.T), price: num(t.p), size: num(t.q) })),
  bybit: (j) => (j.result?.list ?? []).map((t) => ({
    id: t.execId ?? t.i, time: num(t.time ?? t.T), price: num(t.price ?? t.p), size: num(t.size ?? t.v),
  })),
  okx: (j) => (j.data ?? []).map((t) => ({ id: t.tradeId, time: num(t.ts), price: num(t.px), size: num(t.sz) })),
  kraken: (j) => {
    const key = Object.keys(j.result ?? {}).find((k) => k !== 'last');
    return (key ? j.result[key] : []).map((r) => ({ id: String(Math.trunc(num(r[6]))), time: Math.round(num(r[2]) * 1000), price: num(r[0]), size: num(r[1]) }));
  },
  deribit: (j) => (j.result?.trades ?? []).map((t) => ({ id: String(t.trade_seq), time: num(t.timestamp), price: num(t.price), size: num(t.amount) })),
};
const TRADE_URL = {
  binance: (u) => u.includes('/api/v3/aggTrades'),
  bybit: (u) => u.includes('/market/recent-trade'),
  okx: (u) => u.includes('/market/trades') || u.includes('/market/history-trades'),
  kraken: (u) => u.includes('/0/public/Trades'),
  deribit: (u) => u.includes('/get_last_trades_by_instrument'),
};

function referenceTickBars(trades, tickSize, limit) {
  const seen = new Set();
  const unique = [];
  for (const t of trades) {
    const key = t.id ?? `${t.time}|${t.price}|${t.size}`;
    if (seen.has(key)) continue;
    seen.add(key);
    unique.push(t);
  }
  unique.sort((a, b) => a.time - b.time || (Number(a.id) - Number(b.id)) || 0);
  const closed = [];
  let current = null;
  let count = 0;
  let lastClosedTime = -Infinity;
  const pushBar = (forming) => {
    const bar = {
      time: current.time, open: current.open, high: current.high, low: current.low, close: current.close, volume: current.volume,
      ...(forming ? { forming: true } : {}),
    };
    return bar;
  };
  for (const t of unique) {
    if (current === null) {
      const time = t.time <= lastClosedTime ? lastClosedTime + 1 : t.time;
      current = { time, open: t.price, high: t.price, low: t.price, close: t.price, volume: t.size };
      count = 1;
    } else {
      current.high = Math.max(current.high, t.price);
      current.low = Math.min(current.low, t.price);
      current.close = t.price;
      current.volume += t.size;
      count++;
    }
    if (count === tickSize) {
      closed.push(pushBar(false));
      lastClosedTime = current.time;
      current = null;
      count = 0;
    }
  }
  const tail = current === null ? [] : [pushBar(true)];
  return [...closed.slice(-limit), ...tail];
}

function compareTickBars(adapterBars, refBars) {
  if (adapterBars.length !== refBars.length) return { ok: false, reason: `count ${adapterBars.length} != ${refBars.length}` };
  for (let i = 0; i < refBars.length; i++) {
    const a = adapterBars[i];
    const r = refBars[i];
    if (a.time !== r.time || Boolean(a.forming) !== Boolean(r.forming)) return { ok: false, reason: `bar ${i} time/forming` };
    for (const key of ['open', 'high', 'low', 'close', 'volume']) {
      const scale = Math.max(1, Math.abs(a[key]), Math.abs(r[key]));
      if (Math.abs(a[key] - r[key]) / scale > 1e-9) return { ok: false, reason: `bar ${i} ${key}` };
    }
  }
  return { ok: true, reason: 'exact' };
}

const TICK_CHECKS = INCLUDE_TICKS ? [
  ['binance', '1T', 500], ['binance', '10T', 500], ['binance', '100T', 50],
  ['deribit', '10T', 500], ['deribit', '100T', 50],
  ['okx', '10T', 10], ['kraken', '10T', 10], ['bybit', '1T', 1],
] : [];
for (const [venue, tfId, minClosed] of TICK_CHECKS) {
  const label = (venue + ' ' + tfId).padEnd(16);
  try {
    const rec = makeLiveBridge();
    const live = createAdapter(venue, rec.bridge);
    const bars = await live.fetchHistory({ symbol: SYMBOLS[venue], timeframe: parseTimeframe(tfId), limit: LIMIT });
    const rawTrades = [];
    for (const entry of rec.log) {
      if (!TRADE_URL[venue](entry.url)) continue;
      rawTrades.push(...TRADE_PARSERS[venue](JSON.parse(entry.text)));
    }
    const refBars = referenceTickBars(rawTrades, Number(tfId.replace('T', '')), LIMIT);
    const cmp = compareTickBars(bars, refBars);
    const closed = bars.filter((b) => !b.forming).length;
    const budgetLimited = closed < LIMIT;
    const ok = cmp.ok && closed >= minClosed;
    record(label + 'tick', ok, `closed=${closed} rawTrades=${rawTrades.length} req=${rec.log.length} equality=${cmp.reason}${budgetLimited ? ' (bounded: <500 closed)' : ''}`);
  } catch (error) {
    record(label + 'tick', false, 'ERROR ' + String(error).slice(0, 180));
  }
}

// Raw trade 1s aggregation vs Binance exchange-native 1s klines (documented difference check).
if (INCLUDE_TICKS) try {
  const nowSec = Math.floor(Date.now() / 1000);
  const endTime = nowSec * 1000;
  const klines = JSON.parse(await fetchText(`https://data-api.binance.vision/api/v3/klines?symbol=BTCUSDT&interval=1s&limit=1000&endTime=${endTime}`));
  const agg = JSON.parse(await fetchText(`https://data-api.binance.vision/api/v3/aggTrades?symbol=BTCUSDT&limit=1000&endTime=${endTime}`));
  const trades = agg.map((t) => ({ time: Math.floor(num(t.T) / 1000) * 1000, price: num(t.p), size: num(t.q) })).sort((a, b) => a.time - b.time);
  const firstSec = trades[0]?.time;
  const lastSec = trades[trades.length - 1]?.time;
  const buckets = new Map();
  for (const t of trades) {
    let b = buckets.get(t.time);
    if (!b) { b = { time: t.time, open: t.price, high: t.price, low: t.price, close: t.price, volume: t.size }; buckets.set(t.time, b); }
    else { b.high = Math.max(b.high, t.price); b.low = Math.min(b.low, t.price); b.close = t.price; b.volume += t.size; }
  }
  const native = new Map(klines.map((r) => [num(r[0]), { open: num(r[1]), high: num(r[2]), low: num(r[3]), close: num(r[4]), volume: num(r[5]) }]));
  let compared = 0; let matched = 0; const diffs = [];
  for (const [time, ref] of buckets) {
    if (time <= firstSec || time >= lastSec) continue; // only fully covered seconds
    const k = native.get(time);
    if (!k) { diffs.push('missing kline ' + new Date(time).toISOString()); continue; }
    compared++;
    const same = ['open', 'high', 'low', 'close', 'volume'].every((key) => {
      const scale = Math.max(1, Math.abs(k[key]), Math.abs(ref[key]));
      return Math.abs(k[key] - ref[key]) / scale <= 1e-9;
    });
    if (same) matched++; else if (diffs.length < 3) diffs.push(new Date(time).toISOString() + ' vol ' + ref.volume + ' vs ' + k.volume);
  }
  record('binance rawTrades-1s vs native-1s', compared > 0 && matched === compared, `coveredSeconds=${compared} matched=${matched} diffs=${JSON.stringify(diffs)}`);
} catch (error) {
  record('binance rawTrades-1s vs native-1s', false, 'ERROR ' + String(error).slice(0, 160));
}

/* ---------- summary ---------- */
const passed = results.filter((r) => r.ok).length;
const failed = results.filter((r) => !r.ok);
console.log(`\nSUMMARY: ${passed}/${results.length} checks passed, ${failed.length} failed, ${totalRequests} adapter REST requests`);
if (failed.length > 0) {
  console.log('FAILED:');
  for (const f of failed) console.log(' - ' + f.label + ' ' + f.detail);
}
process.exit(failed.length === 0 ? 0 : 1);
