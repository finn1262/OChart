/** Replay playback multipliers exposed by the controls. */
export type ReplaySpeed = 1 | 2 | 5 | 10;
export const REPLAY_SPEEDS: readonly ReplaySpeed[] = Object.freeze([1, 2, 5, 10]);
/** Wall-clock milliseconds between reveals at 1x (one bar per second). */
export const DEFAULT_BASE_INTERVAL_MS = 1000;

export interface ReplayCursor {
  readonly revealed: number;
  readonly total: number;
  readonly available: number;
  readonly playing: boolean;
  readonly buffering: boolean;
  readonly speed: ReplaySpeed;
}

export function cursorIndex(cursor: ReplayCursor): number | null {
  return cursor.revealed > 0 ? cursor.revealed - 1 : null;
}

export function cursorProgress(cursor: ReplayCursor): number {
  if (cursor.total === 0) return 0;
  return Math.max(0, Math.min(1, cursor.revealed / cursor.total));
}

export function assertReplaySpeed(speed: number): ReplaySpeed {
  if (!REPLAY_SPEEDS.includes(speed as ReplaySpeed)) throw new Error('Unsupported replay speed');
  return speed as ReplaySpeed;
}