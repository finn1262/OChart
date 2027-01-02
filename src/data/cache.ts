import type { Bar } from '../shared/types.js';
import type { OChartBridge } from '../shared/contracts.js';
import { validateBar } from './aggregation.js';

/** Version of the on-disk bar cache record format. */
export const BAR_CACHE_VERSION = 2 as const;
export const DEFAULT_CACHE_TTL_MS = 24 * 60 * 60 * 1000;
export const DEFAULT_CACHE_MAX_FILES = 48;
export const DEFAULT_CACHE_MAX_BYTES = 12 * 1024 * 1024;
const MAX_QUARANTINE_FILES = 4;
const MAX_QUARANTINE_BYTES = 64 * 1024;
const MAX_BARS_PER_FILE = 50_000;
const INDEX_PATH = 'cache/index.json';
const QUARANTINE_DIR = 'cache/quarantine';

export interface CacheKey {
  readonly venue: string;
  readonly symbol: string;
  readonly timeframe: string;
}

export interface BarCacheOptions {
  /** Bridge providing readWorkspaceFile/writeWorkspaceFile; without it the cache is inert. */
  readonly bridge?: OChartBridge;
  /** Maximum age of a cached record in milliseconds (default 24 h). */
  readonly ttlMs?: number;
  /** Maximum number of cached history files (default 48). */
  readonly maxFiles?: number;
  /** Maximum total bytes of cached history files (default 12 MiB). */
  readonly maxBytes?: number;
  /** Injectable clock for deterministic TTL/quarantine tests. */
  readonly now?: () => number;
}

interface CacheRecord {
  readonly version: number;
  readonly symbol: string;
  readonly venue: string;
  readonly timeframe: string;
  readonly savedAt: number;
  readonly bars: Bar[];
  readonly requestedLimit?: number;
  readonly checksum: string;
}

export interface BarCacheEntry {
  readonly bars: readonly Bar[];
  readonly requestedLimit: number;
}

interface CacheIndexEntry {
  path: string;
  savedAt: number;
  bytes: number;
}

interface CacheIndex {
  version: number;
  entries: CacheIndexEntry[];
  quarantine: CacheIndexEntry[];
  checksum: string;
}

/** UTF-8 byte length without Node globals (the sandboxed renderer has no Buffer). */
function utf8Bytes(text: string): number {
  let bytes = 0;
  for (let i = 0; i < text.length; i++) {
    const code = text.charCodeAt(i);
    if (code < 0x80) bytes += 1;
    else if (code < 0x800) bytes += 2;
    else if (code >= 0xd800 && code <= 0xdbff && i + 1 < text.length) {
      const next = text.charCodeAt(i + 1);
      if (next >= 0xdc00 && next <= 0xdfff) { bytes += 4; i++; } else bytes += 3;
    } else bytes += 3;
  }
  return bytes;
}

/** Deterministic 64-bit checksum (FNV-1a pair) for corruption detection. */
function checksum(payload: string): string {
  let h1 = 0x811c9dc5;
  let h2 = 0x01000193;
  for (let i = 0; i < payload.length; i++) {
    const code = payload.charCodeAt(i);
    h1 = Math.imul(h1 ^ code, 0x01000193) >>> 0;
    h2 = Math.imul(h2 ^ (code + i), 0x85ebca6b) >>> 0;
  }
  return h1.toString(16).padStart(8, '0') + h2.toString(16).padStart(8, '0');
}

/**
 * Encodes one path segment so it cannot contain separators, dot segments or empty text.
 * Uppercase and any other non-allowed character is escaped as `~<hex>~`, making the
 * mapping case-safe when `caseSensitive` is true (e.g. `1m` vs `1M`, `3m` vs `3M`).
 */
function encodeSegment(raw: string, caseSensitive = false): string {
  const trimmed = caseSensitive ? raw.trim() : raw.trim().toLowerCase();
  let out = '';
  for (let i = 0; i < trimmed.length; i++) {
    const ch = trimmed[i] as string;
    if ((ch >= 'a' && ch <= 'z') || (ch >= '0' && ch <= '9') || ch === '-' || ch === '_') {
      out += ch;
    } else {
      out += '~' + (trimmed.charCodeAt(i) >>> 0).toString(16) + '~';
    }
  }
  if (out.length === 0) out = 'empty';
  if (out.length > 64) {
    out = out.slice(0, 48) + '-' + checksum(trimmed).slice(0, 12);
  }
  return out;
}

/** Returns the sanitized relative workspace file path for one venue/symbol/timeframe triple. */
export function barCachePath(key: CacheKey): string {
  return 'cache/' + encodeSegment(key.venue) + '/' + encodeSegment(key.symbol)
    + '/' + encodeSegment(key.timeframe, true) + '.json';
}

function canonicalPayload(data: Omit<CacheRecord, 'checksum'>): string {
  return JSON.stringify({
    version: data.version,
    symbol: data.symbol,
    venue: data.venue,
    timeframe: data.timeframe,
    savedAt: data.savedAt,
    bars: data.bars,
    ...(data.requestedLimit !== undefined ? { requestedLimit: data.requestedLimit } : {}),
  });
}

function normalizeClosedBars(bars: readonly Bar[]): Bar[] | null {
  if (bars.length > MAX_BARS_PER_FILE) return null;
  const normalized: Bar[] = [];
  for (let i = 0; i < bars.length; i++) {
    const bar = bars[i];
    if (bar === undefined || typeof bar !== 'object' || bar.forming) return null;
    try {
      validateBar(bar, i);
    } catch {
      return null;
    }
    if (i > 0 && bar.time <= (normalized[i - 1] as Bar).time) return null;
    normalized.push({
      time: bar.time,
      open: bar.open,
      high: bar.high,
      low: bar.low,
      close: bar.close,
      volume: bar.volume,
    });
  }
  return normalized;
}

function parseRecord(raw: string, key: CacheKey): CacheRecord | null {
  let parsed: unknown;
  try {
    parsed = JSON.parse(raw) as unknown;
  } catch {
    return null;
  }
  if (parsed === null || typeof parsed !== 'object' || Array.isArray(parsed)) return null;
  const record = parsed as Partial<CacheRecord>;
  if (record.version !== BAR_CACHE_VERSION) return null;
  if (typeof record.symbol !== 'string' || typeof record.venue !== 'string' || typeof record.timeframe !== 'string') return null;
  if (record.symbol.toLowerCase() !== key.symbol.toLowerCase()
    || record.venue.toLowerCase() !== key.venue.toLowerCase()
    || record.timeframe !== key.timeframe) return null;
  if (typeof record.savedAt !== 'number' || !Number.isFinite(record.savedAt) || record.savedAt < 0) return null;
  if (typeof record.checksum !== 'string' || !Array.isArray(record.bars)) return null;
  if (record.requestedLimit !== undefined
    && (typeof record.requestedLimit !== 'number' || !Number.isSafeInteger(record.requestedLimit) || record.requestedLimit < 0)) return null;
  const expected = checksum(canonicalPayload({
    version: record.version,
    symbol: record.symbol,
    venue: record.venue,
    timeframe: record.timeframe,
    savedAt: record.savedAt,
    bars: record.bars as Bar[],
    ...(record.requestedLimit !== undefined ? { requestedLimit: record.requestedLimit } : {}),
  }));
  if (record.checksum !== expected) return null;
  const bars = normalizeClosedBars(record.bars as Bar[]);
  if (bars === null) return null;
  return {
    version: BAR_CACHE_VERSION,
    symbol: record.symbol,
    venue: record.venue,
    timeframe: record.timeframe,
    savedAt: record.savedAt,
    bars,
    ...(record.requestedLimit !== undefined ? { requestedLimit: record.requestedLimit } : {}),
    checksum: record.checksum,
  };
}

function parseIndex(raw: string): CacheIndex {
  const empty: CacheIndex = { version: BAR_CACHE_VERSION, entries: [], quarantine: [], checksum: '' };
  let parsed: unknown;
  try {
    parsed = JSON.parse(raw) as unknown;
  } catch {
    return empty;
  }
  if (parsed === null || typeof parsed !== 'object' || Array.isArray(parsed)) return empty;
  const index = parsed as Partial<CacheIndex>;
  if (index.version !== BAR_CACHE_VERSION || typeof index.checksum !== 'string'
    || !Array.isArray(index.entries) || !Array.isArray(index.quarantine)) return empty;
  const expected = checksum(JSON.stringify({
    version: BAR_CACHE_VERSION,
    entries: index.entries,
    quarantine: index.quarantine,
  }));
  if (index.checksum !== expected) return empty;
  const valid = (item: unknown): item is CacheIndexEntry =>
    typeof item === 'object' && item !== null
    && typeof (item as CacheIndexEntry).path === 'string'
    && typeof (item as CacheIndexEntry).savedAt === 'number'
    && Number.isFinite((item as CacheIndexEntry).savedAt)
    && typeof (item as CacheIndexEntry).bytes === 'number'
    && Number.isFinite((item as CacheIndexEntry).bytes);
  return {
    version: BAR_CACHE_VERSION,
    entries: index.entries.filter(valid),
    quarantine: index.quarantine.filter(valid),
    checksum: index.checksum,
  };
}

function stringifyIndex(entries: readonly CacheIndexEntry[], quarantine: readonly CacheIndexEntry[]): string {
  return JSON.stringify({
    version: BAR_CACHE_VERSION,
    entries: [...entries],
    quarantine: [...quarantine],
    checksum: checksum(JSON.stringify({ version: BAR_CACHE_VERSION, entries: [...entries], quarantine: [...quarantine] })),
  });
}

/**
 * Bounded, versioned disk cache for closed bars written through OChartBridge.
 *
 * Reads happen on the startup fast path; writes are coalesced and deferred so they
 * never delay live bar updates. All disk errors, corrupt records and validation
 * failures are contained: the cache degrades to a miss instead of throwing.
 */
export class BarCache {
  private readonly bridge: OChartBridge | undefined;
  private readonly ttlMs: number;
  private readonly maxFiles: number;
  private readonly maxBytes: number;
  private readonly clock: () => number;
  private readonly pending = new Map<string, string>();
  private drainTimer: ReturnType<typeof setTimeout> | null = null;
  private drainQueue: Promise<void> = Promise.resolve();

  constructor(options: BarCacheOptions = {}) {
    this.bridge = options.bridge;
    this.ttlMs = options.ttlMs ?? DEFAULT_CACHE_TTL_MS;
    this.maxFiles = options.maxFiles ?? DEFAULT_CACHE_MAX_FILES;
    this.maxBytes = options.maxBytes ?? DEFAULT_CACHE_MAX_BYTES;
    this.clock = options.now ?? Date.now;
  }

  /** Returns validated closed bars on a fresh hit, or null on miss/expiry/corruption. */
  async get(key: CacheKey): Promise<readonly Bar[] | null> {
    return (await this.getEntry(key))?.bars ?? null;
  }

  /** Returns bars plus the limit used to fetch them so small fetches cannot starve larger ones. */
  async getEntry(key: CacheKey): Promise<BarCacheEntry | null> {
    if (this.bridge === undefined) return null;
    const path = barCachePath(key);
    if (this.pending.has(path)) await this.flush();
    let raw: string;
    try {
      raw = await this.bridge.readWorkspaceFile(path);
    } catch {
      return null;
    }
    if (typeof raw !== 'string' || raw.length === 0) return null;
    if (utf8Bytes(raw) > this.maxBytes) {
      void this.quarantine(raw);
      return null;
    }
    const record = parseRecord(raw, key);
    if (record === null) {
      void this.quarantine(raw);
      return null;
    }
    const age = this.clock() - record.savedAt;
    if (age > this.ttlMs || age < -60_000) {
      void this.expire(path);
      return null;
    }
    return { bars: record.bars, requestedLimit: record.requestedLimit ?? record.bars.length };
  }

  /** Coalesces and schedules a background write of closed bars only. Never throws. */
  set(key: CacheKey, bars: readonly Bar[], requestedLimit?: number): void {
    if (this.bridge === undefined) return;
    const closed = normalizeClosedBars(bars.filter((bar) => !bar.forming));
    if (closed === null || closed.length === 0) return;
    const path = barCachePath(key);
    const savedAt = this.clock();
    const payload = canonicalPayload({
      version: BAR_CACHE_VERSION,
      symbol: key.symbol,
      venue: key.venue,
      timeframe: key.timeframe,
      savedAt,
      bars: closed,
      ...(requestedLimit !== undefined ? { requestedLimit } : {}),
    });
    if (utf8Bytes(payload) > this.maxBytes) return;
    this.pending.set(path, JSON.stringify({
      version: BAR_CACHE_VERSION,
      symbol: key.symbol,
      venue: key.venue,
      timeframe: key.timeframe,
      savedAt,
      bars: closed,
      ...(requestedLimit !== undefined ? { requestedLimit } : {}),
      checksum: checksum(payload),
    }));
    if (this.drainTimer === null) {
      this.drainTimer = setTimeout(() => {
        this.drainTimer = null;
        void this.flush();
      }, 0);
    }
  }

  /** Waits for all queued writes to complete (used by shutdown and deterministic tests). */
  async flush(): Promise<void> {
    if (this.drainTimer !== null) {
      clearTimeout(this.drainTimer);
      this.drainTimer = null;
    }
    const batch = [...this.pending.entries()];
    this.pending.clear();
    if (batch.length === 0) return this.drainQueue;
    this.drainQueue = this.drainQueue.then(() => this.writeBatch(batch));
    return this.drainQueue;
  }

  private async writeBatch(batch: readonly (readonly [string, string])[]): Promise<void> {
    const bridge = this.bridge;
    if (bridge === undefined) return;
    try {
      const index = await this.readIndex();
      const now = this.clock();
      for (const [path, content] of batch) {
        index.entries = index.entries.filter((e) => e.path !== path);
        index.entries.push({ path, savedAt: now, bytes: utf8Bytes(content) });
      }
      await this.enforceBounds(index);
      for (const [path, content] of batch) {
        if (!index.entries.some((e) => e.path === path)) continue;
        try {
          await bridge.writeWorkspaceFile(path, content);
        } catch {
          index.entries = index.entries.filter((e) => e.path !== path);
        }
      }
      await bridge.writeWorkspaceFile(INDEX_PATH, stringifyIndex(index.entries, index.quarantine));
    } catch {
      // Cache writes are best-effort and must never affect chart or feed operation.
    }
  }

  private async readIndex(): Promise<CacheIndex> {
    if (this.bridge === undefined) return { version: BAR_CACHE_VERSION, entries: [], quarantine: [], checksum: '' };
    try {
      return parseIndex(await this.bridge.readWorkspaceFile(INDEX_PATH));
    } catch {
      return { version: BAR_CACHE_VERSION, entries: [], quarantine: [], checksum: '' };
    }
  }

  private totalBytes(index: CacheIndex): number {
    return index.entries.reduce((sum, e) => sum + e.bytes, 0)
      + index.quarantine.reduce((sum, e) => sum + e.bytes, 0);
  }

  private async enforceBounds(index: CacheIndex): Promise<void> {
    const bridge = this.bridge;
    if (bridge === undefined) return;
    const byAge = (a: CacheIndexEntry, b: CacheIndexEntry): number => a.savedAt - b.savedAt;
    index.entries.sort(byAge);
    index.quarantine.sort(byAge);
    while ((index.entries.length > this.maxFiles || this.totalBytes(index) > this.maxBytes) && index.entries.length > 0) {
      const oldest = index.entries.shift();
      if (oldest === undefined) break;
      await this.discard(oldest.path);
    }
    while ((index.quarantine.length > MAX_QUARANTINE_FILES || this.totalBytes(index) > this.maxBytes)
      && index.quarantine.length > 0) {
      const oldest = index.quarantine.shift();
      if (oldest === undefined) break;
      await this.discard(oldest.path);
    }
  }

  /** Clears an expired entry and drops its index record off the critical path. */
  private async expire(path: string): Promise<void> {
    const bridge = this.bridge;
    if (bridge === undefined) return;
    this.drainQueue = this.drainQueue.then(async () => {
      try {
        await this.discard(path);
        const index = await this.readIndex();
        const entries = index.entries.filter((e) => e.path !== path);
        if (entries.length !== index.entries.length) {
          await bridge.writeWorkspaceFile(INDEX_PATH, stringifyIndex(entries, index.quarantine));
        }
      } catch {
        // Best-effort cleanup of expired cache records.
      }
    });
    await this.drainQueue;
  }

  private async discard(path: string): Promise<void> {
    if (this.bridge === undefined) return;
    try {
      await this.bridge.writeWorkspaceFile(path, '');
    } catch {
      // Best-effort reclamation; a failed discard is indistinguishable from a miss.
    }
  }

  private async quarantine(raw: string): Promise<void> {
    const bridge = this.bridge;
    if (bridge === undefined || raw.length === 0) return;
    const clipped = raw.slice(0, MAX_QUARANTINE_BYTES);
    const target = QUARANTINE_DIR + '/' + this.clock() + '-' + checksum(raw).slice(0, 8) + '.json';
    this.drainQueue = this.drainQueue.then(async () => {
      try {
        const index = await this.readIndex();
        try {
          await bridge.writeWorkspaceFile(target, clipped);
        } catch {
          return;
        }
        index.quarantine.push({ path: target, savedAt: this.clock(), bytes: utf8Bytes(clipped) });
        await this.enforceBounds(index);
        await bridge.writeWorkspaceFile(INDEX_PATH, stringifyIndex(index.entries, index.quarantine));
      } catch {
        // Quarantine is diagnostic only; never throw on corrupt cache input.
      }
    });
    await this.drainQueue;
  }
}
