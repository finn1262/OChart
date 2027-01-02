import { assertReplaySpeed } from './types.js';
import type { ReplayCursor, ReplaySpeed } from './types.js';

/** Creates a paused cursor with 0 revealed bars. */
export function createReplayCursor(total: number, available = total): ReplayCursor {
  const safeTotal = Math.max(0, Math.floor(Number.isFinite(total) ? total : 0));
  return {
    revealed: 0,
    total: safeTotal,
    available: Math.max(0, Math.min(safeTotal, Math.floor(Number.isFinite(available) ? available : safeTotal))),
    playing: false,
    buffering: false,
    speed: 1,
  };
}

export function clampRevealed(cursor: ReplayCursor, revealed: number): number {
  if (!Number.isFinite(revealed)) return cursor.revealed;
  return Math.max(0, Math.min(Math.floor(revealed), cursor.available));
}

export function setAvailability(cursor: ReplayCursor, available: number): ReplayCursor {
  const next = Math.max(0, Math.min(cursor.total, Math.floor(Number.isFinite(available) ? available : cursor.total)));
  const revealed = Math.min(cursor.revealed, next);
  return { ...cursor, available: next, revealed, buffering: cursor.playing && revealed >= next && revealed < cursor.total };
}

export function setSpeed(cursor: ReplayCursor, speed: ReplaySpeed): ReplayCursor {
  return { ...cursor, speed: assertReplaySpeed(speed) };
}

export function seek(cursor: ReplayCursor, revealed: number): ReplayCursor {
  return { ...cursor, revealed: clampRevealed(cursor, revealed), buffering: false };
}

export function step(cursor: ReplayCursor, delta: number): ReplayCursor {
  const next = clampRevealed(cursor, cursor.revealed + Math.trunc(delta));
  return { ...cursor, revealed: next, playing: false, buffering: false };
}

export function jumpToRealtime(cursor: ReplayCursor): ReplayCursor {
  return { ...cursor, revealed: cursor.total, playing: false, buffering: false };
}