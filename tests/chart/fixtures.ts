import type { Bar } from '../../src/shared/types.js';

/** Deterministic xorshift32 generator so fixtures are reproducible without external data. */
export function seededRandom(seed: number): () => number {
  let state = seed >>> 0 || 1;
  return () => {
    state ^= state << 13;
    state ^= state >>> 17;
    state ^= state << 5;
    return (state >>> 0) / 4294967296;
  };
}

/** Generates strictly ascending, unique, finite synthetic OHLCV bars in UTC ms. */
export function makeBars(count: number, options: {
  readonly startMs?: number;
  readonly stepMs?: number;
  readonly seed?: number;
  readonly basePrice?: number;
} = {}): Bar[] {
  const startMs = options.startMs ?? Date.UTC(2026, 0, 1, 0, 0, 0);
  const stepMs = options.stepMs ?? 60_000;
  const rand = seededRandom(options.seed ?? 151);
  let price = options.basePrice ?? 100;
  const bars: Bar[] = [];
  for (let i = 0; i < count; i++) {
    const open = price;
    const drift = (rand() - 0.5) * 2;
    const close = Math.max(0.01, open + drift * 0.8);
    const high = Math.max(open, close) + rand() * 0.7;
    const low = Math.max(0.005, Math.min(open, close) - rand() * 0.7);
    const volume = Math.round(100 + rand() * 9000);
    bars.push({ time: startMs + i * stepMs, open, high, low, close, volume });
    price = close;
  }
  return bars;
}