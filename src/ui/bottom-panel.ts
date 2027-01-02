import type { FeedState } from '../shared/types.js';
import { clearChildren, el, makeButton } from './dom.js';

export type BottomPanelTab = 'summary' | 'activity';

export interface BottomPanelState {
  readonly symbol: string;
  readonly venue: string;
  readonly timeframe: string;
  readonly feed: FeedState;
  readonly ohlc: string;
  readonly volume?: string;
  readonly activity: readonly string[];
}

export interface BottomPanelCallbacks {
  readonly onCollapse: () => void;
  readonly onHeightChange: (height: number) => void;
}

export interface BottomPanelController {
  readonly element: HTMLElement;
  update(state: BottomPanelState): void;
  setHeight(height: number): void;
  setExpanded(expanded: boolean): void;
}

const MIN_HEIGHT = 100;
const MAX_HEIGHT = 360;

/** Collapsible, resizable activity strip: symbol summary and bounded activity log only. */
export function createBottomPanel(callbacks: BottomPanelCallbacks): BottomPanelController {
  const element = el('section', 'ochart-bottom-panel');
  element.setAttribute('aria-label', 'Bottom activity panel');
  const resizer = el('div', 'ochart-bottom-resizer');
  resizer.setAttribute('role', 'separator');
  resizer.setAttribute('aria-orientation', 'horizontal');
  resizer.setAttribute('aria-label', 'Resize bottom panel');
  resizer.tabIndex = 0;
  resizer.setAttribute('aria-valuemin', String(MIN_HEIGHT));
  resizer.setAttribute('aria-valuemax', String(MAX_HEIGHT));
  resizer.setAttribute('aria-valuenow', String(180));

  const header = el('div', 'ochart-bottom-header');
  const tabs = el('div', 'ochart-bottom-tabs');
  const summaryTab = makeButton({
    className: 'ochart-bottom-tab is-active',
    title: 'Symbol summary',
    label: 'Symbol summary',
    onClick: () => { tab = 'summary'; render(); },
  });
  const activityTab = makeButton({
    className: 'ochart-bottom-tab',
    title: 'Activity log',
    label: 'Activity log',
    onClick: () => { tab = 'activity'; render(); },
  });
  tabs.append(summaryTab, activityTab);
  const collapse = makeButton({
    className: 'ochart-icon-btn',
    iconName: 'chevronDown',
    title: 'Collapse bottom panel (Alt+2)',
    onClick: callbacks.onCollapse,
  });
  header.append(tabs, collapse);

  const content = el('div', 'ochart-bottom-content');
  element.append(resizer, header, content);

  let tab: BottomPanelTab = 'summary';
  let state: BottomPanelState = {
    symbol: '', venue: '', timeframe: '', feed: 'DEMO', ohlc: '', activity: [],
  };

  function render(): void {
    summaryTab.classList.toggle('is-active', tab === 'summary');
    activityTab.classList.toggle('is-active', tab === 'activity');
    clearChildren(content);
    if (tab === 'summary') {
      const grid = el('div', 'ochart-bottom-grid');
      const cells: readonly (readonly [string, string])[] = [
        ['Symbol', state.symbol],
        ['Venue', state.venue],
        ['Interval', state.timeframe],
        ['Feed', state.feed],
        ['OHLC', state.ohlc],
        ['Volume', state.volume ?? '—'],
      ];
      for (const [label, value] of cells) {
        const cell = el('div', 'ochart-bottom-cell');
        cell.append(el('span', 'ochart-muted', label), el('span', 'ochart-bottom-value', value));
        grid.appendChild(cell);
      }
      content.appendChild(grid);
    } else {
      const list = el('div', 'ochart-activity-list');
      if (state.activity.length === 0) {
        list.appendChild(el('div', 'ochart-muted', 'No activity yet.'));
      } else {
        for (const entry of state.activity.slice(-20).reverse()) {
          list.appendChild(el('div', 'ochart-activity-row', entry));
        }
      }
      content.appendChild(list);
    }
  }

  resizer.addEventListener('pointerdown', (event) => {
    event.preventDefault();
    const startY = event.clientY;
    const startHeight = element.getBoundingClientRect().height;
    const onMove = (move: PointerEvent): void => {
      const height = Math.max(MIN_HEIGHT, Math.min(MAX_HEIGHT, Math.round(startHeight + startY - move.clientY)));
      element.style.height = `${height}px`;
      resizer.setAttribute('aria-valuenow', String(height));
      callbacks.onHeightChange(height);
    };
    const onUp = (): void => {
      window.removeEventListener('pointermove', onMove);
      window.removeEventListener('pointerup', onUp);
    };
    window.addEventListener('pointermove', onMove);
    window.addEventListener('pointerup', onUp);
  });

  resizer.addEventListener('keydown', (event) => {
    if (event.key !== 'ArrowUp' && event.key !== 'ArrowDown') return;
    event.preventDefault();
    const delta = event.key === 'ArrowUp' ? 20 : -20;
    const next = Math.max(MIN_HEIGHT, Math.min(MAX_HEIGHT, Math.round(element.getBoundingClientRect().height) + delta));
    element.style.height = `${next}px`;
    resizer.setAttribute('aria-valuenow', String(next));
    callbacks.onHeightChange(next);
  });

  render();
  return {
    element,
    update(next) { state = next; render(); },
    setHeight(height) {
      const clamped = Math.max(MIN_HEIGHT, Math.min(MAX_HEIGHT, Math.round(height)));
      element.style.height = `${clamped}px`;
      resizer.setAttribute('aria-valuenow', String(clamped));
    },
    setExpanded(expanded) { element.hidden = !expanded; },
  };
}
