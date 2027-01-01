import type { FeedState } from '../shared/types.js';
import { el } from './dom.js';
import { isFeedState } from './workspace.js';

/** Bottom status strip: explicit feed state, OHLC, UTC clock and app version. */

export interface StatusBarState {
  readonly feed: FeedState;
  readonly ohlc: string;
  readonly clock: string;
  readonly platform: string;
  readonly version: string;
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
  const version = el('span', 'ochart-status-version');
  element.append(chip, ohlc, spacer, clock, version);
  return {
    element,
    update(state) {
      const feed = isFeedState(state.feed) ? state.feed : 'OFFLINE';
      chip.textContent = `FEED · ${feed}`;
      chip.dataset.feed = feed;
      ohlc.textContent = state.ohlc;
      clock.textContent = state.clock;
      version.textContent = `${state.platform} · v${state.version}`;
    },
  };
}
