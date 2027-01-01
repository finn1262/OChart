import type { FeedState } from '../shared/types.js';
import { el } from './dom.js';
import { isFeedState } from './workspace.js';
import { isValidDisplayTimezone } from '../chart/viewport.js';

/** Bottom status strip: explicit feed state, OHLC, UTC clock and app version. */

export interface StatusBarState {
  readonly feed: FeedState;
  readonly ohlc: string;
  readonly clock: string;
  readonly platform: string;
  readonly version: string;
  /** View-only display time zone for axis labels; UTC by default. */
  readonly displayTimezone?: string;
}

export interface StatusBarController {
  readonly element: HTMLElement;
  update(state: StatusBarState): void;
}

export function createStatusBar(): StatusBarController {
  const element = el('footer', 'ochart-status');
  element.setAttribute('aria-label', 'Chart status');
  const chip = el('span', 'ochart-feed-chip');
  const ohlc = el('span', 'ochart-status-ohlc');
  const spacer = el('div', 'ochart-status-spacer');
  const clock = el('span', 'ochart-status-clock');
  const timezone = el('span', 'ochart-status-timezone');
  timezone.title = 'View-only display time zone for axis labels';
  const version = el('span', 'ochart-status-version');
  element.append(chip, ohlc, spacer, clock, timezone, version);
  return {
    element,
    update(state) {
      const feed = isFeedState(state.feed) ? state.feed : 'OFFLINE';
      chip.textContent = `FEED · ${feed}`;
      chip.dataset.feed = feed;
      ohlc.textContent = state.ohlc;
      clock.textContent = state.clock;
      timezone.hidden = state.displayTimezone === undefined;
      timezone.textContent = isValidDisplayTimezone(state.displayTimezone) ? state.displayTimezone : 'UTC';
      version.textContent = `${state.platform} · v${state.version}`;
    },
  };
}
