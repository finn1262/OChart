import type { ChartType, LayoutKind, SymbolInfo, Timeframe, WorkspaceDocument } from '../shared/types.js';
import type { IconName } from './icon-names.js';
import { icon } from './icons.js';
import { clearChildren, el, makeButton } from './dom.js';
import { DEFAULT_CATALOG } from './workspace.js';
import { mergeCatalog, rankSymbols } from './symbol-search.js';
import { TIMEFRAME_PRESETS, parseTimeframe } from './timeframes.js';

/** Floating popovers: centered symbol search and anchored dropdown menus. */

export interface PopoverHandle {
  readonly element: HTMLElement;
  close(): void;
}

export class PopoverLayer {
  readonly element: HTMLElement;
  private readonly handles = new Set<PopoverHandle>();

  constructor(root: HTMLElement) {
    this.element = el('div', 'ochart-popover-layer');
    root.appendChild(this.element);
    this.element.addEventListener('pointerdown', (event) => {
      if (event.target === this.element) this.closeAll();
    });
  }

  get hasOpen(): boolean {
    return this.handles.size > 0;
  }

  open(content: HTMLElement, anchor: HTMLElement | null = null, centered = false): PopoverHandle {
    this.closeAll();
    const wrapper = el('div', centered ? 'ochart-popover ochart-popover-centered' : 'ochart-popover');
    wrapper.appendChild(content);
    this.element.appendChild(wrapper);
    if (!centered && anchor) {
      const rootRect = this.element.getBoundingClientRect();
      const anchorRect = anchor.getBoundingClientRect();
      const left = Math.max(8, Math.min(anchorRect.left - rootRect.left, rootRect.width - wrapper.offsetWidth - 8));
      const top = Math.min(anchorRect.bottom - rootRect.top + 4, Math.max(8, rootRect.height - wrapper.offsetHeight - 8));
      wrapper.style.left = `${left}px`;
      wrapper.style.top = `${Math.max(8, top)}px`;
    }
    const handle: PopoverHandle = {
      element: wrapper,
      close: () => {
        this.handles.delete(handle);
        wrapper.remove();
      },
    };
    this.handles.add(handle);
    return handle;
  }

  closeAll(): void {
    for (const handle of [...this.handles]) handle.close();
  }
}

export interface SymbolSearchOptions {
  readonly anchor: HTMLElement | null;
  readonly placeholder?: string;
  readonly catalog: readonly SymbolInfo[];
  readonly onFilter: (query: string) => Promise<readonly SymbolInfo[]>;
  readonly onSelect: (symbol: SymbolInfo) => void;
}

export function openSymbolSearch(layer: PopoverLayer, options: SymbolSearchOptions): PopoverHandle {
  const card = el('div', 'ochart-search-card');
  const inputRow = el('div', 'ochart-search-input-row');
  inputRow.innerHTML = icon('search');
  const input = el('input', 'ochart-search-input');
  input.type = 'search';
  input.placeholder = options.placeholder ?? 'Search symbols, venues or descriptions…';
  input.setAttribute('aria-label', 'Symbol search');
  inputRow.appendChild(input);
  card.appendChild(inputRow);
  const results = el('div', 'ochart-search-results');
  results.setAttribute('role', 'listbox');
  card.appendChild(results);
  const hint = el('div', 'ochart-search-hint', '↑ ↓ navigate · Enter select · Esc close');
  card.appendChild(hint);

  const handle = layer.open(card, options.anchor, true);
  const originalClose = handle.close;
  handle.close = () => {
    generation++;
    if (debounce !== undefined) window.clearTimeout(debounce);
    originalClose();
  };
  let catalog = options.catalog.length > 0 ? options.catalog : DEFAULT_CATALOG;
  let displayed: readonly SymbolInfo[] = [];
  let selected = 0;
  let generation = 0;
  let debounce: number | undefined;

  function render(): void {
    clearChildren(results);
    displayed = rankSymbols(catalog, input.value, 30);
    if (displayed.length === 0) {
      results.appendChild(el('div', 'ochart-empty', 'No matching symbols'));
      return;
    }
    selected = Math.min(selected, displayed.length - 1);
    displayed.forEach((item, index) => {
      const row = el('button', index === selected ? 'ochart-result-row is-active' : 'ochart-result-row');
      row.type = 'button';
      row.setAttribute('role', 'option');
      row.setAttribute('aria-selected', String(index === selected));
      const symbol = el('span', 'ochart-result-symbol', item.symbol);
      const description = el('span', 'ochart-result-desc', item.description);
      const venue = el('span', 'ochart-result-venue', item.venue);
      row.append(symbol, description, venue);
      row.addEventListener('click', () => {
        options.onSelect(item);
        handle.close();
      });
      results.appendChild(row);
    });
  }

  async function filter(query: string): Promise<void> {
    const current = ++generation;
    render();
    try {
      const remote = await options.onFilter(query);
      if (current !== generation) return;
      catalog = mergeCatalog(remote, DEFAULT_CATALOG);
      render();
    } catch {
      // Offline fallback catalog stays available.
    }
  }

  input.addEventListener('input', () => {
    selected = 0;
    if (debounce !== undefined) window.clearTimeout(debounce);
    debounce = window.setTimeout(() => void filter(input.value), 120);
  });
  input.addEventListener('keydown', (event) => {
    if (event.key === 'ArrowDown') {
      event.preventDefault();
      selected = Math.min(selected + 1, Math.max(0, displayed.length - 1));
      render();
    } else if (event.key === 'ArrowUp') {
      event.preventDefault();
      selected = Math.max(selected - 1, 0);
      render();
    } else if (event.key === 'Enter') {
      event.preventDefault();
      const chosen = displayed[selected];
      if (chosen) {
        options.onSelect(chosen);
        handle.close();
      }
    } else if (event.key === 'Escape') {
      event.preventDefault();
      event.stopPropagation();
      handle.close();
    }
  });
  render();
  input.focus();
  input.select();
  return handle;
}

export function openTimeframeMenu(
  layer: PopoverLayer,
  anchor: HTMLElement | null,
  current: Timeframe,
  onSelect: (timeframe: Timeframe) => void,
): PopoverHandle {
  const card = el('div', 'ochart-menu-card');
  const groups: readonly ['ticks' | 'seconds' | 'minutes' | 'hours' | 'higher', string][] = [
    ['minutes', 'Minutes'], ['hours', 'Hours'], ['higher', 'Higher timeframes'],
    ['seconds', 'Seconds'], ['ticks', 'Ticks'],
  ];
  for (const [key, label] of groups) {
    const section = el('div', 'ochart-menu-section');
    section.appendChild(el('div', 'ochart-menu-title', label));
    const row = el('div', 'ochart-menu-chips');
    for (const preset of TIMEFRAME_PRESETS[key]) {
      const active = preset.value === current.value && preset.unit === current.unit;
      const chip = makeButton({
        className: active ? 'ochart-chip is-active' : 'ochart-chip',
        label: preset.id,
        title: `Set interval ${preset.id}`,
        onClick: () => {
          onSelect(preset);
          handle.close();
        },
      });
      row.appendChild(chip);
    }
    section.appendChild(row);
    card.appendChild(section);
  }
  const custom = el('form', 'ochart-menu-custom');
  const input = el('input', 'ochart-input');
  input.placeholder = 'Custom (e.g. 15m, 4H, 100T)';
  input.setAttribute('aria-label', 'Custom interval');
  const apply = makeButton({ label: 'Apply', title: 'Apply custom interval', onClick: () => undefined });
  apply.type = 'submit';
  const error = el('div', 'ochart-form-error');
  custom.append(input, apply, error);
  custom.addEventListener('submit', (event) => {
    event.preventDefault();
    const parsed = parseTimeframe(input.value);
    if (!parsed) {
      error.textContent = 'Use a number followed by T, s, m, H, D, W or M.';
      return;
    }
    onSelect(parsed);
    handle.close();
  });
  card.appendChild(custom);
  const handle = layer.open(card, anchor);
  return handle;
}

const CHART_TYPES: readonly { id: ChartType; label: string; iconName: IconName }[] = [
  { id: 'candles', label: 'Candles', iconName: 'candles' },
  { id: 'bars', label: 'OHLC bars', iconName: 'bars' },
  { id: 'line', label: 'Line', iconName: 'line' },
  { id: 'area', label: 'Area', iconName: 'area' },
  { id: 'heikin-ashi', label: 'Heikin Ashi', iconName: 'heikin' },
];

export function openChartTypeMenu(
  layer: PopoverLayer,
  anchor: HTMLElement | null,
  current: ChartType,
  onSelect: (type: ChartType) => void,
): PopoverHandle {
  const card = el('div', 'ochart-menu-card');
  for (const option of CHART_TYPES) {
    const row = makeButton({
      className: option.id === current ? 'ochart-menu-row is-active' : 'ochart-menu-row',
      iconName: option.iconName,
      label: option.label,
      title: option.label,
      onClick: () => {
        onSelect(option.id);
        layer.closeAll();
      },
    });
    row.append(option.id === current ? el('span', 'ochart-menu-check', '✓') : el('span'));
    card.appendChild(row);
  }
  return layer.open(card, anchor);
}

const LAYOUT_OPTIONS: readonly { kind: LayoutKind; label: string; iconName: IconName }[] = [
  { kind: '1', label: 'Single chart', iconName: 'single' },
  { kind: '2-v', label: '2 charts · vertical', iconName: 'splitV' },
  { kind: '2-h', label: '2 charts · horizontal', iconName: 'splitH' },
  { kind: '2x2', label: '4 charts · grid', iconName: 'grid2x2' },
];

export function openLayoutMenu(
  layer: PopoverLayer,
  anchor: HTMLElement | null,
  doc: WorkspaceDocument,
  onSetKind: (kind: LayoutKind) => void,
  onActivateLayout: (layoutId: string) => void,
  onSaveAs: (name: string) => void,
): PopoverHandle {
  const card = el('div', 'ochart-menu-card ochart-layout-menu');
  const active = doc.layouts.find((item) => item.id === doc.activeLayoutId);
  card.appendChild(el('div', 'ochart-menu-title', 'Grid layout'));
  for (const option of LAYOUT_OPTIONS) {
    const row = makeButton({
      className: active?.kind === option.kind ? 'ochart-menu-row is-active' : 'ochart-menu-row',
      iconName: option.iconName,
      label: option.label,
      title: option.label,
      onClick: () => {
        onSetKind(option.kind);
        layer.closeAll();
      },
    });
    card.appendChild(row);
  }
  card.appendChild(el('div', 'ochart-menu-title', 'Saved layouts'));
  for (const layout of doc.layouts) {
    const row = makeButton({
      className: layout.id === doc.activeLayoutId ? 'ochart-menu-row is-active' : 'ochart-menu-row',
      iconName: 'check',
      label: layout.name,
      title: `Open layout ${layout.name}`,
      onClick: () => {
        onActivateLayout(layout.id);
        layer.closeAll();
      },
    });
    card.appendChild(row);
  }
  const form = el('form', 'ochart-menu-custom');
  const input = el('input', 'ochart-input');
  input.placeholder = 'New layout name';
  input.setAttribute('aria-label', 'New layout name');
  const save = makeButton({ label: 'Save as', title: 'Save a copy of this layout', onClick: () => undefined });
  save.type = 'submit';
  form.append(input, save);
  form.addEventListener('submit', (event) => {
    event.preventDefault();
    const name = input.value.trim().slice(0, 80);
    if (name.length > 0) {
      onSaveAs(name);
      layer.closeAll();
    }
  });
  card.appendChild(form);
  const handle = layer.open(card, anchor);
  input.addEventListener('keydown', (event) => {
    if (event.key === 'Escape') {
      event.stopPropagation();
      handle.close();
    }
  });
  return handle;
}

