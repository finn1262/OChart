import type { Bar } from '../shared/types.js';

/**
 * Read-only view of closed bars restricted to the replay cursor.
 * Bars after `revealed` are unreachable, enforcing no lookahead; forming bars
 * are rejected at construction so replay never exposes provisional history.
 */
export class ReplayView {
  private readonly source: readonly Bar[];
  private readonly revealed: number;

  constructor(bars: readonly Bar[], revealed: number) {
    for (let i = 0; i < bars.length; i++) {
      const bar = bars[i] as Bar;
      if (bar.forming === true) throw new Error('Forming bars cannot be replayed');
      if (!Number.isFinite(bar.time) || (i > 0 && bar.time <= (bars[i - 1] as Bar).time)) {
        throw new Error('Replay bars must have strictly ascending finite times');
      }
    }
    this.source = bars;
    this.revealed = Number.isFinite(revealed) ? Math.max(0, Math.min(Math.floor(revealed), bars.length)) : 0;
  }

  get len(): number { return this.revealed; }
  get total(): number { return this.source.length; }
  get remaining(): number { return this.source.length - this.revealed; }
  get atEnd(): boolean { return this.revealed >= this.source.length; }

  bars(): readonly Bar[] { return this.source.slice(0, this.revealed); }
  get(index: number): Bar | null { return index >= 0 && index < this.revealed ? (this.source[index] as Bar) : null; }
  first(): Bar | null { return this.revealed > 0 ? (this.source[0] as Bar) : null; }
  last(): Bar | null { return this.revealed > 0 ? (this.source[this.revealed - 1] as Bar) : null; }
  cursorTime(): number | null { return this.last()?.time ?? null; }
}