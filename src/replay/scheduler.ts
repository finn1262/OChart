import type { Bar } from '../shared/types.js';
import { createReplayCursor, setAvailability as applyAvailability, setSpeed as applySpeed, seek as applySeek, step as applyStep, jumpToRealtime as applyRealtime } from './cursor.js';
import { DEFAULT_BASE_INTERVAL_MS } from './types.js';
import type { ReplayCursor, ReplaySpeed } from './types.js';
import { ReplayView } from './view.js';

export interface ReplaySchedulerOptions {
  readonly total?: number;
  readonly available?: number;
  readonly baseIntervalMs?: number;
  /** Injectable monotonic clock in epoch ms; defaults to Date.now. */
  readonly clock?: () => number;
}

/**
 * Pure elapsed-time replay scheduler; every mutating method takes no wall-clock
 * side effects beyond the injected clock. Repeated or delayed `advance(now)`
 * calls are idempotent for a given anchor, so timer jitter never skips a bar.
 *
 * `target = anchorRevealed + floor((now - anchorMs) * speed / baseIntervalMs)`.
 * When the target exceeds loaded bars, playback buffers (re-anchoring at the
 * stall instant) and auto-pauses when the cursor reaches the end of the series.
 */
export class ReplayScheduler {
  private cursor: ReplayCursor;
  private readonly baseIntervalMs: number;
  private readonly clock: () => number;
  private anchorMs = 0;
  private anchorRevealed = 0;

  constructor(options: ReplaySchedulerOptions = {}) {
    this.cursor = createReplayCursor(options.total ?? 0, options.available ?? options.total ?? 0);
    this.baseIntervalMs = Math.max(1, Math.floor(options.baseIntervalMs ?? DEFAULT_BASE_INTERVAL_MS));
    this.clock = options.clock ?? Date.now;
  }

  get cursorSnapshot(): ReplayCursor { return this.cursor; }
  get baseInterval(): number { return this.baseIntervalMs; }

  play(): void {
    if (this.cursor.revealed >= this.cursor.total) return; // auto-paused at end
    this.anchorMs = this.clock();
    this.anchorRevealed = this.cursor.revealed;
    this.cursor = {
      ...this.cursor,
      playing: true,
      buffering: this.cursor.revealed >= this.cursor.available,
    };
  }

  pause(): void {
    this.cursor = { ...this.cursor, playing: false, buffering: false };
  }

  toggle(): void {
    if (this.cursor.playing) this.pause();
    else this.play();
  }

  /** Reveals bars based on elapsed wall time; returns the number of newly revealed bars. */
  advance(now = this.clock()): number {
    if (!this.cursor.playing || now < this.anchorMs) return 0;
    const elapsed = now - this.anchorMs;
    const target = this.anchorRevealed + Math.floor((elapsed * this.cursor.speed) / this.baseIntervalMs);
    const capped = Math.min(target, this.cursor.available, this.cursor.total);
    const newly = Math.max(0, capped - this.cursor.revealed);
    const atEnd = capped >= this.cursor.total;
    const buffering = !atEnd && target > this.cursor.available;
    this.cursor = { ...this.cursor, revealed: capped, playing: !atEnd, buffering };
    if (buffering) {
      // Re-anchor on stall so arriving data resumes at normal speed instead of bursting.
      this.anchorMs = now;
      this.anchorRevealed = capped;
    }
    return newly;
  }

  step(delta: number): void {
    this.cursor = applyStep(this.cursor, delta);
    this.anchorMs = this.clock();
    this.anchorRevealed = this.cursor.revealed;
  }

  seek(revealed: number): void {
    this.cursor = applySeek(this.cursor, revealed);
    this.anchorMs = this.clock();
    this.anchorRevealed = this.cursor.revealed;
  }

  jumpToRealtime(): void {
    this.cursor = applyRealtime(this.cursor);
    this.anchorMs = this.clock();
    this.anchorRevealed = this.cursor.revealed;
  }

  setSpeed(speed: ReplaySpeed): void {
    this.cursor = applySpeed(this.cursor, speed);
    this.anchorMs = this.clock();
    this.anchorRevealed = this.cursor.revealed;
  }

  setAvailability(available: number): void {
    const wasBuffering = this.cursor.buffering;
    this.cursor = applyAvailability(this.cursor, available);
    if (wasBuffering) {
      this.anchorMs = this.clock();
      this.anchorRevealed = this.cursor.revealed;
    }
  }

  setTotal(total: number): void {
    const safe = Math.max(0, Math.floor(Number.isFinite(total) ? total : 0));
    this.cursor = { ...this.cursor, total: safe, available: Math.min(this.cursor.available, safe), revealed: Math.min(this.cursor.revealed, safe), playing: false, buffering: false };
  }

  /** Builds a no-lookahead view over the closed bars currently revealed by the cursor. */
  view(bars: readonly Bar[]): ReplayView {
    return new ReplayView(bars, this.cursor.revealed);
  }
}