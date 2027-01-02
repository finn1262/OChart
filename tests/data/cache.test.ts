import { describe, expect, it } from 'vitest';
import type { Bar } from '../../src/shared/types.js';
import type { OChartBridge } from '../../src/shared/contracts.js';
import { BarCache, barCachePath, BAR_CACHE_VERSION, DEFAULT_CACHE_TTL_MS } from '../../src/data/cache.js';
import { createMockBridge } from './helpers.js';

const BASE = Date.UTC(2027, 0, 2);
const MIN = 60_000;
const KEY = { venue: 'binance', symbol: 'BTCUSDT', timeframe: '1m' } as const;

function bars(count: number, start = BASE, forming = false): Bar[] {
  const result: Bar[] = [];
  for (let i = 0; i < count; i++) {
    const close = 100 + i;
    result.push({
      time: start + i * MIN,
      open: close, high: close + 1, low: close - 1, close, volume: 2,
      ...(forming && i === count - 1 ? { forming: true as const } : {}),
    });
  }
  return result;
}

interface MemoryDisk {
  readonly bridge: OChartBridge;
  readonly files: Map<string, string>;
  readonly writes: string[];
  failWrites: boolean;
}

/** In-memory OChartBridge disk backed by readWorkspaceFile/writeWorkspaceFile. */
function createMemoryDisk(): MemoryDisk {
  const files = new Map<string, string>();
  const writes: string[] = [];
  const disk: MemoryDisk = {
    files,
    writes,
    failWrites: false,
    bridge: {
      ...createMockBridge().bridge,
      readWorkspaceFile: async (relativePath) => {
        const content = files.get(relativePath);
        if (content === undefined) throw new Error('ENOENT: ' + relativePath);
        return content;
      },
      writeWorkspaceFile: async (relativePath, content) => {
        if (disk.failWrites) throw new Error('disk full');
        files.set(relativePath, content);
        writes.push(relativePath);
      },
    },
  };
  return disk;
}

function recordBody(override: Record<string, unknown> = {}, savedAt = BASE): string {
  return JSON.stringify({
    version: BAR_CACHE_VERSION,
    symbol: KEY.symbol,
    venue: KEY.venue,
    timeframe: KEY.timeframe,
    savedAt,
    bars: bars(3),
    ...override,
  });
}

async function writeRecord(disk: MemoryDisk, path: string, body: string): Promise<void> {
  await disk.bridge.writeWorkspaceFile(path, body);
  disk.writes.length = 0;
}

describe('BarCache', () => {
  it('returns validated closed bars on a hit and null on a miss', async () => {
    const clock = BASE;
    const disk = createMemoryDisk();
    const cache = new BarCache({ bridge: disk.bridge, now: () => clock });
    expect(await cache.get(KEY)).toBeNull();

    const input = bars(3);
    cache.set(KEY, input);
    await cache.flush();
    expect(disk.files.has(barCachePath(KEY))).toBe(true);

    const fresh = new BarCache({ bridge: disk.bridge, now: () => clock });
    expect(await fresh.get(KEY)).toEqual(input);
    expect(await fresh.get({ ...KEY, symbol: 'ETHUSDT' })).toBeNull();
  });

  it('expires records after the 24 h TTL and discards them', async () => {
    let clock = BASE;
    const disk = createMemoryDisk();
    const cache = new BarCache({ bridge: disk.bridge, now: () => clock });
    cache.set(KEY, bars(3));
    await cache.flush();
    const path = barCachePath(KEY);

    clock += DEFAULT_CACHE_TTL_MS - 1;
    expect(await cache.get(KEY)).toHaveLength(3);
    clock += 2;
    expect(await cache.get(KEY)).toBeNull();
    expect(disk.files.get(path)).toBe('');
    await cache.flush();
    expect(JSON.parse(disk.files.get('cache/index.json') ?? '{}')).toMatchObject({ entries: [] });
  });

  it('enforces the file-count bound by evicting oldest entries', async () => {
    let clock = BASE;
    const disk = createMemoryDisk();
    const cache = new BarCache({ bridge: disk.bridge, now: () => clock, maxFiles: 3, maxBytes: 1024 * 1024 });
    for (let i = 0; i < 5; i++) {
      clock += MIN;
      cache.set({ ...KEY, symbol: 'SYM' + i }, bars(2));
      await cache.flush();
    }
    const records = [...disk.files.entries()]
      .filter(([p, c]) => p.startsWith('cache/binance/') && p.endsWith('.json') && c.length > 0);
    expect(records).toHaveLength(3);
    expect(disk.files.get(barCachePath({ ...KEY, symbol: 'SYM0' }))).toBe('');
    expect(disk.files.get(barCachePath({ ...KEY, symbol: 'SYM1' }))).toBe('');
    expect(await cache.get({ ...KEY, symbol: 'SYM4' })).toHaveLength(2);
  });

  it('enforces the total byte bound by evicting oldest entries', async () => {
    let clock = BASE;
    const disk = createMemoryDisk();
    const payload = bars(40);
    const oneSize = JSON.stringify({
      version: BAR_CACHE_VERSION, ...KEY, savedAt: clock, bars: payload, checksum: 'x'.repeat(16),
    }).length;
    const cache = new BarCache({ bridge: disk.bridge, now: () => clock, maxFiles: 48, maxBytes: oneSize * 2 + 200 });
    for (let i = 0; i < 4; i++) {
      clock += MIN;
      cache.set({ ...KEY, symbol: 'BIG' + i }, payload);
      await cache.flush();
    }
    const live = [...disk.files.entries()]
      .filter(([p, c]) => p.startsWith('cache/binance/') && p.endsWith('.json') && c.length > 0);
    expect(live.length).toBeLessThanOrEqual(2);
    expect(live.reduce((sum, [, c]) => sum + c.length, 0)).toBeLessThanOrEqual(oneSize * 2 + 200);
  });

  it.each([
    ['invalid JSON', '{not json'],
    ['wrong version', recordBody({ version: 99 })],
    ['bad checksum', recordBody({ checksum: 'deadbeefdeadbeef' })],
    ['duplicate times', JSON.stringify({
      version: BAR_CACHE_VERSION, ...KEY, savedAt: BASE,
      bars: [bars(1)[0], bars(1)[0]], checksum: 'placeholder',
    })],
    ['non-finite price', JSON.stringify({
      version: BAR_CACHE_VERSION, ...KEY, savedAt: BASE,
      bars: [{ ...bars(1)[0], close: null }], checksum: 'placeholder',
    })],
    ['forming bar', JSON.stringify({
      version: BAR_CACHE_VERSION, ...KEY, savedAt: BASE,
      bars: bars(2, BASE, true), checksum: 'placeholder',
    })],
    ['identity mismatch', recordBody({ symbol: 'ETHUSDT' })],
  ])('quarantines %s without throwing', async (_name, body) => {
    const disk = createMemoryDisk();
    const path = barCachePath(KEY);
    await writeRecord(disk, path, body);
    const cache = new BarCache({ bridge: disk.bridge, now: () => BASE });
    await expect(cache.get(KEY)).resolves.toBeNull();
    const quarantined = [...disk.files.keys()].filter((p) => p.startsWith('cache/quarantine/'));
    expect(quarantined).toHaveLength(1);
    expect(disk.files.get(quarantined[0] as string)).toContain(body.slice(0, 20));
  });

  it('treats legacy v1 cache records as misses after the v2 history-format bump', async () => {
    const disk = createMemoryDisk();
    await writeRecord(disk, barCachePath(KEY), recordBody({ version: 1 }));
    const cache = new BarCache({ bridge: disk.bridge, now: () => BASE });
    await expect(cache.get(KEY)).resolves.toBeNull();
    expect([...disk.files.keys()].some((p) => p.startsWith('cache/quarantine/'))).toBe(true);
  });

  it('never writes forming bars to disk', async () => {
    const disk = createMemoryDisk();
    const cache = new BarCache({ bridge: disk.bridge, now: () => BASE });
    const input = bars(3, BASE, true);
    cache.set(KEY, input);
    await cache.flush();
    const raw = disk.files.get(barCachePath(KEY)) ?? '';
    const parsed = JSON.parse(raw) as { bars: Bar[] };
    expect(parsed.bars).toHaveLength(2);
    expect(parsed.bars.every((b) => !b.forming)).toBe(true);
    expect(await cache.get(KEY)).toEqual(bars(2));
  });

  it('coalesces deferred writes and tolerates disk failures', async () => {
    const disk = createMemoryDisk();
    const cache = new BarCache({ bridge: disk.bridge, now: () => BASE });
    cache.set(KEY, bars(2));
    cache.set(KEY, bars(4));
    expect(disk.files.has(barCachePath(KEY))).toBe(false);
    await cache.flush();
    expect(await cache.get(KEY)).toEqual(bars(4));
    expect(disk.writes.filter((p) => p === barCachePath(KEY))).toHaveLength(1);

    disk.failWrites = true;
    cache.set({ ...KEY, symbol: 'FAIL' }, bars(3));
    await expect(cache.flush()).resolves.toBeUndefined();
    expect(await cache.get({ ...KEY, symbol: 'FAIL' })).toBeNull();
  });

  it('sanitizes venue, symbol and timeframe into safe relative paths', () => {
    const path = barCachePath({ venue: '../evil', symbol: 'XBT/USD:2027', timeframe: '1m' });
    expect(path).toMatch(/^cache\/[a-z0-9_~-]+\/[a-z0-9_~-]+\/1m\.json$/);
    expect(path).not.toContain('..');
    expect(path).not.toContain('\\');
  });

  it('does not collide between minute and month timeframes (1m/1M, 3m/3M)', async () => {
    const disk = createMemoryDisk();
    const cache = new BarCache({ bridge: disk.bridge, now: () => BASE });
    const pairs = [
      [{ ...KEY, timeframe: '1m' }, { ...KEY, timeframe: '1M' }, 0],
      [{ ...KEY, timeframe: '3m' }, { ...KEY, timeframe: '3M' }, 1],
    ] as const;
    for (const [minuteKey, monthKey, offset] of pairs) {
      const minuteBars = bars(2, BASE + offset * 60 * MIN);
      const monthBars = bars(3, BASE + (10 + offset) * 60 * MIN);
      expect(barCachePath(minuteKey)).not.toBe(barCachePath(monthKey));
      cache.set(minuteKey, minuteBars);
      cache.set(monthKey, monthBars);
      await cache.flush();
      expect(await cache.get(minuteKey)).toEqual(minuteBars);
      expect(await cache.get(monthKey)).toEqual(monthBars);
    }
  });

  it('rejects a cached record whose timeframe field differs in case from the key', async () => {
    const disk = createMemoryDisk();
    const monthKey = { ...KEY, timeframe: '1M' };
    const path = barCachePath(monthKey);
    await writeRecord(disk, path, JSON.stringify({
      version: BAR_CACHE_VERSION,
      symbol: KEY.symbol,
      venue: KEY.venue,
      timeframe: '1m',
      savedAt: BASE,
      bars: bars(2),
      checksum: 'placeholder',
    }));
    const cache = new BarCache({ bridge: disk.bridge, now: () => BASE });
    await expect(cache.get(monthKey)).resolves.toBeNull();
  });

  it('keeps quarantine bounded', async () => {
    let clock = BASE;
    const disk = createMemoryDisk();
    const cache = new BarCache({ bridge: disk.bridge, now: () => clock, maxBytes: 1024 * 1024 });
    for (let i = 0; i < 6; i++) {
      clock += MIN;
      await writeRecord(disk, barCachePath({ ...KEY, symbol: 'BAD' + i }), '{corrupt-' + i);
      expect(await cache.get({ ...KEY, symbol: 'BAD' + i })).toBeNull();
    }
    const quarantined = [...disk.files.entries()].filter(([p, c]) => p.startsWith('cache/quarantine/') && c.length > 0);
    expect(quarantined.length).toBeLessThanOrEqual(4);
  });
});
