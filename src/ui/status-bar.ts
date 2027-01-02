import type { FeedState } from '../shared/types.js';
import { el } from './dom.js';
import { isFeedState } from './workspace.js';
import { isValidDisplayTimezone } from '../chart/viewport.js';

/** Bottom status strip: explicit feed state, OHLC, bar-close countdown, UTC clock and app version. */

export interface StatusBarState {
  readonly feed: FeedState;
  readonly ohlc: string;
  readonly clock: string;
  readonly platform: string;
  readonly version: string;
  /** View-only display time zone for axis labels; UTC by default. */
  readonly displayTimezone?: string;
  /** Bar-close countdown label for the active pane, or the inactive dash. */
  readonly countdown?: string;
  /** True when the countdown is ticking for a forming bar. */
  readonly countdownActive?: boolean;
  /** True when the active pane shows an imported snapshot with its live feed paused. */
  readonly imported?: boolean;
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
  const countdown = el('span', 'ochart-status-countdown');
  countdown.hidden = true;
  countdown.title = 'Time remaining in the current forming bar';
  const clock = el('span', 'ochart-status-clock');
  const timezone = el('span', 'ochart-status-timezone');
  timezone.title = 'View-only display time zone for axis labels';
  const version = el('span', 'ochart-status-version');
  element.append(chip, ohlc, spacer, countdown, clock, timezone, version);
  // Guarded DOM writes: refreshStatus runs on every live commit frame, so unchanged
  // text/data attributes must not dirty the status bar (#233 latency budget).
  const setText = (node: HTMLElement, text: string): void => {
    if (node.textContent !== text) node.textContent = text;
  };
  return {
    element,
    update(state) {
      const feed = state.imported === true ? 'IMPORTED' : isFeedState(state.feed) ? state.feed : 'OFFLINE';
      setText(chip, state.imported === true ? 'FEED · IMPORTED (snapshot)' : `FEED · ${feed}`);
      if (chip.dataset.feed !== feed) chip.dataset.feed = feed;
      setText(ohlc, state.ohlc);
      const showCountdown = typeof state.countdown === 'string' && state.countdown.length > 0;
      if (countdown.hidden !== !showCountdown) countdown.hidden = !showCountdown;
      setText(countdown, showCountdown ? `CLOSE ${state.countdown}` : '');
      const countdownState = state.countdownActive === true ? 'running' : 'inactive';
      if (countdown.dataset.state !== countdownState) countdown.dataset.state = countdownState;
      setText(clock, state.clock);
      const timezoneHidden = state.displayTimezone === undefined;
      if (timezone.hidden !== timezoneHidden) timezone.hidden = timezoneHidden;
      setText(timezone, isValidDisplayTimezone(state.displayTimezone) ? state.displayTimezone : 'UTC');
      setText(version, `${state.platform} · v${state.version}`);
    },
  };
}
