import type { Drawing, StudyInstance, SymbolInfo, Watchlist } from '../shared/types.js';
import type { ZOrderDirection } from '../chart/drawings.js';
import { clearChildren, el, makeButton } from './dom.js';
import { DRAWING_GROUP_LABELS, drawingToolGroup, drawingToolIcon, drawingToolLabel, type DrawingToolDef } from './drawing-rail.js';
import { formatChange, formatPrice, symbolKey } from './workspace.js';
import type { PriceQuote } from './live-bars.js';

/** Right dock: watchlist and drawing/indicator object tree. */

export type RightPanelTab = 'watchlist' | 'objects';

export interface RightPanelState {
  readonly activeTab: RightPanelTab;
  readonly watchlist: Watchlist;
  readonly drawings: readonly Drawing[];
  readonly studies: readonly StudyInstance[];
  readonly selectedDrawingId: string | null;
  readonly prices: ReadonlyMap<string, { readonly lastPrice: number; readonly changePercent?: number }>;
}

export interface RightPanelCallbacks {
  readonly onTab: (tab: RightPanelTab) => void;
  readonly onSelectSymbol: (symbol: SymbolInfo) => void;
  readonly onAddWatchlist: () => void;
  readonly onRemoveWatchlist: (key: string) => void;
  readonly onSelectDrawing: (id: string) => void;
  readonly onPropertiesDrawing: (id: string) => void;
  readonly onDeleteDrawing: (id: string) => void;
  /** Optional per-object actions; integrator connects them to DrawingStore mutations. */
  readonly onToggleLockDrawing?: (id: string) => void;
  readonly onToggleHiddenDrawing?: (id: string) => void;
  readonly onCloneDrawing?: (id: string) => void;
  readonly onReorderDrawing?: (id: string, direction: ZOrderDirection) => void;
}

export interface RightPanelController {
  readonly element: HTMLElement;
  update(state: RightPanelState): void;
  updatePrices(prices: ReadonlyMap<string, PriceQuote>): void;
}

export function createRightPanel(callbacks: RightPanelCallbacks): RightPanelController {
  const element = el('aside', 'ochart-right-panel');
  element.setAttribute('aria-label', 'Watchlist and object tree');

  const tabs = el('div', 'ochart-panel-tabs');
  const tabButtons = new Map<RightPanelTab, HTMLButtonElement>();
  for (const [tab, label, iconName] of [
    ['watchlist', 'Watchlist', 'watchlist'], ['objects', 'Objects', 'tree'],
  ] as const) {
    const button = makeButton({
      className: 'ochart-panel-tab',
      iconName,
      label,
      title: label,
      onClick: () => callbacks.onTab(tab),
    });
    tabButtons.set(tab, button);
    tabs.appendChild(button);
  }
  const content = el('div', 'ochart-panel-content');
  element.append(tabs, content);
  let currentTab: RightPanelTab = 'watchlist';

  return {
    element,
    update(state) {
      currentTab = state.activeTab;
      for (const [tab, button] of tabButtons) button.classList.toggle('is-active', state.activeTab === tab);
      clearChildren(content);
      if (state.activeTab === 'watchlist') {
        const header = el('div', 'ochart-panel-header');
        header.appendChild(el('span', 'ochart-panel-title', state.watchlist.name));
        header.appendChild(makeButton({ className: 'ochart-icon-btn', iconName: 'plus', title: 'Add symbol to watchlist', onClick: callbacks.onAddWatchlist }));
        content.appendChild(header);
        if (state.watchlist.entries.length === 0) {
          content.appendChild(el('div', 'ochart-empty', 'Watchlist is empty. Use + to add a symbol.'));
          return;
        }
        const list = el('div', 'ochart-list');
        for (const entry of state.watchlist.entries) {
          const row = el('div', 'ochart-watch-row');
          row.dataset.symbolKey = symbolKey(entry.symbol);
          const select = makeButton({
            className: 'ochart-watch-main',
            label: entry.symbol.symbol,
            title: `${entry.symbol.description} · ${entry.symbol.venue}`,
            onClick: () => callbacks.onSelectSymbol(entry.symbol),
          });
          const quote = state.prices.get(symbolKey(entry.symbol)) ?? {
            lastPrice: entry.lastPrice,
            changePercent: entry.changePercent,
          };
          const priceBox = el('div', 'ochart-watch-quote');
          const last = el('span', 'ochart-watch-price', quote.lastPrice === undefined ? '—' : formatPrice(quote.lastPrice));
          const change = el('span', 'ochart-watch-change', formatChange(quote.changePercent));
          if (quote.changePercent !== undefined && Number.isFinite(quote.changePercent)) {
            change.classList.add(quote.changePercent >= 0 ? 'is-up' : 'is-down');
          }
          priceBox.append(last, change);
          row.append(select, priceBox, makeButton({
            className: 'ochart-icon-btn',
            iconName: 'close',
            title: `Remove ${entry.symbol.symbol} (${entry.symbol.venue})`,
            onClick: () => callbacks.onRemoveWatchlist(symbolKey(entry.symbol)),
          }));
          list.appendChild(row);
        }
        content.appendChild(list);
        return;
      }

      const header = el('div', 'ochart-panel-header');
      header.appendChild(el('span', 'ochart-panel-title', `Objects (${state.drawings.length + state.studies.length})`));
      content.appendChild(header);
      if (state.drawings.length === 0 && state.studies.length === 0) {
        content.appendChild(el('div', 'ochart-empty', 'No drawings or studies on this chart'));
        return;
      }
      const list = el('div', 'ochart-list');
      const byGroup = new Map<DrawingToolDef['group'] | 'other', Drawing[]>();
      for (const drawing of [...state.drawings].sort((a, b) => (b.zIndex ?? 0) - (a.zIndex ?? 0))) {
        const group = drawingToolGroup(drawing.tool) ?? 'other';
        const bucket = byGroup.get(group) ?? [];
        bucket.push(drawing);
        byGroup.set(group, bucket);
      }
      const groupOrder: readonly (DrawingToolDef['group'] | 'other')[] = ['cursor', 'trend', 'shapes', 'annotate', 'forecast', 'other'];
      for (const group of groupOrder) {
        const items = byGroup.get(group);
        if (!items || items.length === 0) continue;
        if (group !== 'other') {
          list.appendChild(el('div', 'ochart-object-group', DRAWING_GROUP_LABELS[group]));
        }
        for (const drawing of items) {
          const row = el('div', drawing.id === state.selectedDrawingId ? 'ochart-object-row is-selected' : 'ochart-object-row');
          row.dataset.drawingId = drawing.id;
          // Line 1: full-width selectable name; line 2: compact action strip so long
          // labels stay readable at the 268px panel width (#243).
          const mainLine = el('div', 'ochart-object-line');
          mainLine.appendChild(makeButton({
            className: 'ochart-object-main',
            iconName: drawingToolIcon(drawing.tool),
            label: drawingToolLabel(drawing.tool),
            title: drawing.style.text || drawingToolLabel(drawing.tool),
            onClick: () => callbacks.onSelectDrawing(drawing.id),
          }));
          if (drawing.locked) {
            const flag = el('span', 'ochart-object-flag', 'L');
            flag.title = 'Locked';
            flag.setAttribute('aria-label', 'Locked');
            mainLine.appendChild(flag);
          }
          if (drawing.hidden) {
            const flag = el('span', 'ochart-object-flag', 'H');
            flag.title = 'Hidden';
            flag.setAttribute('aria-label', 'Hidden');
            mainLine.appendChild(flag);
          }
          if (drawing.zIndex !== undefined) {
            const flag = el('span', 'ochart-object-flag', String(drawing.zIndex));
            flag.title = `Z-order ${drawing.zIndex}`;
            mainLine.appendChild(flag);
          }
          row.appendChild(mainLine);
          row.addEventListener('dblclick', () => callbacks.onPropertiesDrawing(drawing.id));

          const actions = el('div', 'ochart-object-actions');
          if (callbacks.onToggleLockDrawing) {
            actions.appendChild(makeButton({
              className: 'ochart-icon-btn',
              iconName: drawing.locked ? 'unlock' : 'lock',
              title: drawing.locked ? 'Unlock drawing' : 'Lock drawing',
              onClick: () => callbacks.onToggleLockDrawing?.(drawing.id),
            }));
          }
          if (callbacks.onToggleHiddenDrawing) {
            actions.appendChild(makeButton({
              className: 'ochart-icon-btn',
              iconName: drawing.hidden ? 'eyeOff' : 'eye',
              title: drawing.hidden ? 'Show drawing' : 'Hide drawing',
              onClick: () => callbacks.onToggleHiddenDrawing?.(drawing.id),
            }));
          }
          if (callbacks.onReorderDrawing) {
            actions.appendChild(makeButton({
              className: 'ochart-icon-btn',
              label: '↑',
              title: 'Bring drawing forward',
              onClick: () => callbacks.onReorderDrawing?.(drawing.id, 'forward'),
            }));
            actions.appendChild(makeButton({
              className: 'ochart-icon-btn',
              label: '↓',
              title: 'Send drawing backward',
              onClick: () => callbacks.onReorderDrawing?.(drawing.id, 'backward'),
            }));
          }
          if (callbacks.onCloneDrawing) {
            actions.appendChild(makeButton({
              className: 'ochart-icon-btn',
              iconName: 'plus',
              title: 'Duplicate drawing',
              onClick: () => callbacks.onCloneDrawing?.(drawing.id),
            }));
          }
          actions.appendChild(makeButton({
            className: 'ochart-icon-btn',
            iconName: 'sliders',
            title: 'Drawing properties',
            onClick: () => callbacks.onPropertiesDrawing(drawing.id),
          }));
          actions.appendChild(makeButton({
            className: 'ochart-icon-btn ochart-object-danger',
            iconName: 'trash',
            title: 'Delete drawing',
            onClick: () => callbacks.onDeleteDrawing(drawing.id),
          }));
          row.appendChild(actions);
          list.appendChild(row);
        }
      }
      for (const study of state.studies) {
        const row = el('div', 'ochart-object-row');
        row.appendChild(makeButton({
          className: 'ochart-object-main',
          iconName: 'indicator',
          label: study.pluginId,
          title: study.pluginId,
          onClick: () => callbacks.onTab('objects'),
        }));
        if (!study.visible) row.appendChild(el('span', 'ochart-object-flag', 'H'));
        list.appendChild(row);
      }
      content.appendChild(list);
    },
    updatePrices(prices) {
      if (currentTab !== 'watchlist') return;
      for (const row of content.querySelectorAll<HTMLElement>('.ochart-watch-row')) {
        const key = row.dataset.symbolKey;
        if (!key) continue;
        const quote = prices.get(key);
        const priceEl = row.querySelector<HTMLElement>('.ochart-watch-price');
        const changeEl = row.querySelector<HTMLElement>('.ochart-watch-change');
        if (priceEl) priceEl.textContent = quote ? formatPrice(quote.lastPrice) : '—';
        if (changeEl) {
          const percent = quote?.changePercent;
          const finitePercent = percent !== undefined && Number.isFinite(percent) ? percent : null;
          changeEl.textContent = formatChange(finitePercent ?? undefined);
          changeEl.classList.toggle('is-up', finitePercent !== null && finitePercent >= 0);
          changeEl.classList.toggle('is-down', finitePercent !== null && finitePercent < 0);
        }
      }
    },
  };
}
