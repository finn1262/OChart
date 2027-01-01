import { describe, expect, it } from 'vitest';
import type { Bar } from '../../src/shared/types.js';
import {
  LIVE_TRIM_CHUNK, MAX_BARS, applyLiveBar, applyLiveBarIncremental, commitLiveBarIncremental,
  createFrameCoalescer, createIncrementalLiveCommitter, isFiniteBar, quoteFromBars,
} from '../../src/ui/live-bars.js';

function bar(time: number, close: number, forming = false): Bar {
  return { time, open: close, high: close, low: close, close, volume: 1, forming };
}

describe('live bar updates', () => {
  it('replaces the forming bar in place without copying the array', () => {
    const bars = [bar(1000, 10), bar(2000, 11, true)];
    const result = applyLiveBar(bars, bar(2000, 12, true));
    expect(result).toEqual({ changed: true, applied: 'replaced', trimmed: 0 });
    expect(bars).toHaveLength(2);
    expect(bars[1]?.close).toBe(12);
    expect(applyLiveBar(bars, bar(2000, 12, true))).toEqual({ changed: false, applied: 'ignored', trimmed: 0 });
  });

  it('appends strictly newer bars and rejects stale or non-finite bars', () => {
    const bars = [bar(1000, 10), bar(2000, 11)];
    expect(applyLiveBar(bars, bar(1500, 99))).toEqual({ changed: false, applied: 'ignored', trimmed: 0 });
    expect(isFiniteBar({ ...bar(3000, 12), close: Number.NaN })).toBe(false);
    expect(applyLiveBar(bars, { ...bar(3000, 12), close: Number.POSITIVE_INFINITY }).applied).toBe('ignored');
    expect(applyLiveBar(bars, bar(3000, 12))).toEqual({ changed: true, applied: 'appended', trimmed: 0 });
    expect(bars.map((item) => item.time)).toEqual([1000, 2000, 3000]);
  });

  it('trims old bars in chunks above the cap', () => {
    const bars = Array.from({ length: 100 }, (_, index) => bar(index * 1000, 10 + index));
    const maxBars = 100;
    const result = applyLiveBar(bars, bar(100000, 110), maxBars);
    expect(result.changed).toBe(true);
    expect(result.trimmed).toBe(0);
    for (let i = 0; i < LIVE_TRIM_CHUNK + 1; i++) {
      applyLiveBar(bars, bar((101 + i) * 1000, 111), maxBars);
    }
    expect(bars.length).toBeGreaterThan(maxBars);
    expect(bars.length).toBeLessThanOrEqual(maxBars + LIVE_TRIM_CHUNK);
    expect(bars[bars.length - 1]?.time).toBe(bar((101 + LIVE_TRIM_CHUNK) * 1000, 111).time);
  });

  it('finalizes the previous forming bar when a new bucket is appended', () => {
    const bars = [bar(1000, 10), bar(2000, 11, true)];
    expect(applyLiveBar(bars, bar(3000, 12, true)).applied).toBe('appended');
    expect(bars[1]?.forming).toBeUndefined();
    expect(bars[2]?.forming).toBe(true);
  });

  it('computes a price quote from the last two bars', () => {
    expect(quoteFromBars([])).toBeNull();
    expect(quoteFromBars([bar(1000, 100)])).toEqual({ lastPrice: 100 });
    expect(quoteFromBars([bar(1000, 100), bar(2000, 110)])).toEqual({ lastPrice: 110, changePercent: 10 });
    expect(quoteFromBars([bar(1000, 0), bar(2000, 10)])).toEqual({ lastPrice: 10 });
  });

  it('commits forming updates incrementally and falls back to setBars for structural changes', () => {
    const commits: Array<'incremental' | 'full'> = [];
    const target = {
      updateFormingBar: () => commits.push('incremental'),
      setBars: () => commits.push('full'),
    };
    const bars = [bar(1000, 10), bar(2000, 11, true)];
    expect(applyLiveBarIncremental(target, bars, bar(2000, 12, true))).toEqual({
      changed: true, applied: 'replaced', trimmed: 0,
    });
    expect(commits).toEqual(['incremental']);
    // Closed-bucket append is handled by tail invalidation in updateFormingBar.
    expect(applyLiveBarIncremental(target, bars, bar(3000, 13, true)).applied).toBe('appended');
    expect(commits).toEqual(['incremental', 'incremental']);
    // Explicit structural refit/layout change forces setBars.
    applyLiveBarIncremental(target, bars, bar(3000, 14, true), { structural: true });
    expect(commits).toEqual(['incremental', 'incremental', 'full']);
    // Trimming above maxBars + LIVE_TRIM_CHUNK also forces a full commit.
    const capped = Array.from({ length: 1027 }, (_, i) => bar((i + 1) * 1000, 10 + i));
    applyLiveBarIncremental(target, capped, bar(1028_000, 1100), { maxBars: 2 });
    expect(commits[commits.length - 1]).toBe('full');
  });

  it('coalesces 30 rapid updates into 1 commit per animation frame with no fixed timer', () => {
    const queue: Array<() => void> = [];
    let nextHandle = 1;
    let commits = 0;
    let pending: Bar | null = null;
    const bars = [bar(1000, 10), bar(2000, 11, true)];
    const target = {
      updateFormingBar: () => commits++,
      setBars: () => commits++,
    };
    const coalescer = createFrameCoalescer(
      () => {
        if (pending) {
          expect(commitLiveBarIncremental(target, pending)).toBe('incremental');
          pending = null;
        }
      },
      (callback) => { const id = nextHandle++; queue.push(callback); return id; },
      (handle) => { const index = queue.findIndex((_, i) => i + 1 === handle); if (index >= 0) queue.splice(index, 1); },
    );

    for (let i = 0; i < 30; i++) {
      pending = bar(2000, 12 + i, true);
      applyLiveBar(bars, pending);
      coalescer.schedule();
    }
    expect(queue.length).toBe(1);
    expect(commits).toBe(0);
    queue.shift()!();
    expect(commits).toBe(1);
    expect(coalescer.pending).toBe(false);
    expect(bars[bars.length - 1]?.close).toBe(41);
  });

  it('commits one forming tick per frame via the coalesced live committer', () => {
    const queue: Array<() => void> = [];
    let handle = 1;
    let incremental = 0;
    let full = 0;
    const bars = [bar(1000, 10), bar(2000, 11, true)];
    const target = {
      updateFormingBar: () => incremental++,
      setBars: () => full++,
    };
    const committer = createIncrementalLiveCommitter(
      target,
      (callback) => { const id = handle++; queue.push(callback); return id; },
      (id) => { const index = queue.findIndex((_, i) => i + 1 === id); if (index >= 0) queue.splice(index, 1); },
      MAX_BARS,
      bars,
    );
    for (let i = 0; i < 30; i++) {
      const next = bar(2000, 12 + i, true);
      committer.apply(next);
      expect(committer.bars[committer.bars.length - 1]).toEqual(next);
    }
    expect(queue.length).toBe(1);
    expect(incremental).toBe(0);
    queue.shift()!();
    expect(incremental).toBe(1);
    expect(full).toBe(0);
  });

  it('does not drop intermediate closed bars on a burst spanning multiple buckets', () => {
    const queue: Array<() => void> = [];
    let handle = 1;
    let incremental = 0;
    let committed: readonly Bar[] | null = null;
    const initial = [bar(1000, 10), bar(2000, 11, true)];
    const target = {
      updateFormingBar: () => incremental++,
      setBars: (next: readonly Bar[]) => { committed = next; },
    };
    const committer = createIncrementalLiveCommitter(
      target,
      (callback) => { const id = handle++; queue.push(callback); return id; },
      (id) => { const index = queue.findIndex((_, i) => i + 1 === id); if (index >= 0) queue.splice(index, 1); },
      MAX_BARS,
      initial,
    );
    // One frame receives two forming revisions plus three new bucket opens.
    committer.apply(bar(2000, 12, true));
    committer.apply(bar(3000, 13, true));
    committer.apply(bar(4000, 14, true));
    committer.apply(bar(5000, 15, true));
    expect(queue.length).toBe(1);
    queue.shift()!();
    expect(incremental).toBe(0);
    expect(committed).not.toBeNull();
    expect(committed!.map((b) => b.time)).toEqual([1000, 2000, 3000, 4000, 5000]);
    expect(committed!.slice(0, -1).every((b) => !b.forming)).toBe(true);
    expect(committed![committed!.length - 1]?.forming).toBe(true);
  });

  it('falls back to setBars when a coalesced burst trims old bars', () => {
    const queue: Array<() => void> = [];
    let handle = 1;
    let incremental = 0;
    let full = 0;
    const initial = Array.from({ length: 1026 }, (_, i) => bar((i + 1) * 1000, 10 + i));
    const target = {
      updateFormingBar: () => incremental++,
      setBars: () => full++,
    };
    const committer = createIncrementalLiveCommitter(
      target,
      (callback) => { const id = handle++; queue.push(callback); return id; },
      (id) => { const index = queue.findIndex((_, i) => i + 1 === id); if (index >= 0) queue.splice(index, 1); },
      2,
      initial,
    );
    const result = committer.apply(bar(1027_000, 1100));
    expect(result.trimmed).toBeGreaterThan(0);
    queue.shift()!();
    expect(full).toBe(1);
    expect(incremental).toBe(0);
    expect(committer.bars.length).toBeLessThanOrEqual(2 + LIVE_TRIM_CHUNK);
  });
});
