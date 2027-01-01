import { describe, expect, it } from 'vitest';
import {
  createReplayCursor, cursorIndex, cursorProgress, ReplayScheduler, ReplayView, setAvailability,
  REPLAY_SPEEDS,
} from '../../src/replay/index.js';
import type { Bar } from '../../src/shared/types.js';

function bars(count: number): Bar[] {
  return Array.from({ length: count }, (_, i) => ({
    time: (i + 1) * 60_000,
    open: 100 + i,
    high: 101 + i,
    low: 99 + i,
    close: 100.5 + i,
    volume: 1 + i,
  }));
}

describe('ReplayView and cursor', () => {
  it('exposes only revealed closed bars with no lookahead', () => {
    const source = bars(10);
    const view = new ReplayView(source, 4);
    expect(view.len).toBe(4);
    expect(view.total).toBe(10);
    expect(view.remaining).toBe(6);
    expect(view.atEnd).toBe(false);
    expect(view.bars().map((b) => b.time)).toEqual(source.slice(0, 4).map((b) => b.time));
    expect(view.get(4)).toBeNull();
    expect(view.last()?.time).toBe(source[3]?.time);
    expect(view.cursorTime()).toBe(source[3]?.time);
    expect(new ReplayView(source, 99).atEnd).toBe(true);
    expect(new ReplayView(source, -1).len).toBe(0);
  });

  it('rejects forming bars and unsorted or non-finite timestamps', () => {
    const source = bars(3);
    expect(() => new ReplayView([...source, { ...source[0] as Bar, forming: true }], 2)).toThrow(/Forming bars/);
    expect(() => new ReplayView([source[0] as Bar, source[0] as Bar], 1)).toThrow(/ascending/);
    expect(() => new ReplayView([{ ...(source[0] as Bar), time: Number.NaN }], 1)).toThrow(/finite/);
  });

  it('computes cursor index and progress', () => {
    const cursor = { ...createReplayCursor(10), revealed: 5 };
    expect(cursorIndex(cursor)).toBe(4);
    expect(cursorProgress(cursor)).toBe(0.5);
    expect(cursorIndex(createReplayCursor(10))).toBeNull();
    expect(cursorProgress(createReplayCursor(0))).toBe(0);
    expect(REPLAY_SPEEDS).toEqual([1, 2, 5, 10]);
  });
});

describe('elapsed-time replay scheduler', () => {
  it('reveals bars deterministically from an injected clock and is idempotent per instant', () => {
    let now = 1000;
    const scheduler = new ReplayScheduler({ total: 10, baseIntervalMs: 200, clock: () => now });
    scheduler.play();
    expect(scheduler.advance()).toBe(0);
    now = 1100;
    expect(scheduler.advance()).toBe(0);
    now = 1200;
    expect(scheduler.advance()).toBe(1);
    expect(scheduler.advance()).toBe(0); // repeated call at the same instant
    now = 1600;
    expect(scheduler.advance()).toBe(2);
    expect(scheduler.cursorSnapshot.revealed).toBe(3);
    scheduler.pause();
    now = 5000;
    expect(scheduler.advance()).toBe(0);
    expect(scheduler.cursorSnapshot.revealed).toBe(3);
  });

  it('supports 1x/2x/5x/10x speeds with re-anchoring and auto-pause at end', () => {
    let now = 0;
    const scheduler = new ReplayScheduler({ total: 20, baseIntervalMs: 1000, clock: () => now });
    scheduler.play();
    scheduler.setSpeed(2);
    now = 2000;
    expect(scheduler.advance()).toBe(4);
    scheduler.setSpeed(10); // re-anchors at now=2000
    now = 3000;
    expect(scheduler.advance()).toBe(10);
    expect(scheduler.cursorSnapshot.revealed).toBe(14);
    now = 5000;
    expect(scheduler.advance()).toBe(6);
    expect(scheduler.cursorSnapshot.revealed).toBe(20);
    expect(scheduler.cursorSnapshot.playing).toBe(false);
    expect(scheduler.view(bars(20)).bars()).toHaveLength(20);
  });

  it('buffers when caught up with available data and resumes without bursting', () => {
    let now = 0;
    const scheduler = new ReplayScheduler({ total: 10, available: 3, baseIntervalMs: 1000, clock: () => now });
    scheduler.play();
    now = 5000;
    expect(scheduler.advance()).toBe(3);
    expect(scheduler.cursorSnapshot).toMatchObject({ revealed: 3, playing: true, buffering: true });
    expect(scheduler.advance()).toBe(0);
    scheduler.setAvailability(6); // re-anchors at now=5000
    expect(scheduler.cursorSnapshot.buffering).toBe(false);
    now = 6000;
    expect(scheduler.advance()).toBe(1);
    expect(scheduler.cursorSnapshot.revealed).toBe(4);
  });

  it('steps, seeks, jumps to realtime and rejects unknown speeds', () => {
    const now = 0;
    const scheduler = new ReplayScheduler({ total: 8, baseIntervalMs: 1000, clock: () => now });
    scheduler.step(3);
    expect(scheduler.cursorSnapshot.revealed).toBe(3);
    expect(scheduler.cursorSnapshot.playing).toBe(false);
    scheduler.step(-1);
    expect(scheduler.cursorSnapshot.revealed).toBe(2);
    scheduler.seek(100);
    expect(scheduler.cursorSnapshot.revealed).toBe(8);
    scheduler.seek(1);
    expect(scheduler.cursorSnapshot.revealed).toBe(1);
    scheduler.jumpToRealtime();
    expect(scheduler.cursorSnapshot).toMatchObject({ revealed: 8, playing: false, buffering: false });
    expect(() => scheduler.setSpeed(7 as never)).toThrow(/Unsupported replay speed/);
  });
});
describe('setAvailability buffering with clamped revealed', () => {
  it('keeps buffering consistent when availability drops below revealed', () => {
    const cursor = { ...createReplayCursor(10), revealed: 4, available: 10, playing: true, buffering: false };
    expect(setAvailability(cursor, 8).buffering).toBe(false); // bars ahead are loaded
    const reduced = setAvailability(cursor, 2);
    expect(reduced.revealed).toBe(2);
    expect(reduced.buffering).toBe(true); // caught up with available, more bars exist
    const truncated = setAvailability({ ...cursor, revealed: 7 }, 4);
    expect(truncated.revealed).toBe(4);
    expect(truncated.buffering).toBe(true);
    const completed = setAvailability({ ...cursor, total: 4, available: 4, revealed: 4 }, 4);
    expect(completed.buffering).toBe(false);
  });
});