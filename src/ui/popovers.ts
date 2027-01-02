import type { AnyTimeframe, LayoutKind, SymbolInfo, WorkspaceDocument } from '../shared/types.js';
import {
  clampBarSpacing, DISPLAY_TIMEZONES, isValidDisplayTimezone, RIGHT_AXIS_WIDTH, TIME_AXIS_HEIGHT,
  type ExtendedChartType,
} from '../chart/viewport.js';
import type { IconName } from './icon-names.js';
import { icon } from './icons.js';
import { clearChildren, el, makeButton } from './dom.js';
import { DEFAULT_CATALOG } from './workspace.js';
import { mergeCatalog, rankSymbols } from './symbol-search.js';
import { TIMEFRAME_PRESETS, parseInterval } from './timeframes.js';

/** Floating popovers: centered symbol search and anchored dropdown menus. */

export interface PopoverHandle {
  readonly element: HTMLElement;
  close(): void;
}

/** Layer-relative coordinates for positioning a popover after a parent menu detaches. */
export interface PopoverOrigin {
  readonly x: number;
  readonly y: number;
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

  /** Opens at explicit layer-relative coordinates; safe when the parent menu has already detached. */
  openAt(content: HTMLElement, x: number, y: number): PopoverHandle {
    const handle = this.open(content);
    const rootRect = this.element.getBoundingClientRect();
    const width = handle.element.offsetWidth || 250;
    const height = handle.element.offsetHeight || 300;
    const left = rootRect.width > 0 ? Math.min(x, Math.max(8, rootRect.width - width - 8)) : x;
    const top = rootRect.height > 0 ? Math.min(y, Math.max(8, rootRect.height - height - 8)) : y;
    handle.element.style.left = `${Math.max(8, left)}px`;
    handle.element.style.top = `${Math.max(8, top)}px`;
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
  current: AnyTimeframe,
  onSelect: (timeframe: AnyTimeframe) => void,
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
  input.placeholder = 'Custom (e.g. 15m, 4H, 100T, 10R)';
  input.setAttribute('aria-label', 'Custom interval');
  const apply = makeButton({ label: 'Apply', title: 'Apply custom interval', onClick: () => undefined });
  apply.type = 'submit';
  const error = el('div', 'ochart-form-error');
  custom.append(input, apply, error);
  custom.addEventListener('submit', (event) => {
    event.preventDefault();
    const parsed = parseInterval(input.value);
    if (!parsed) {
      error.textContent = 'Use a number followed by T, s, m, H, D, W, M or R (range bars).';
      return;
    }
    onSelect(parsed);
    handle.close();
  });
  card.appendChild(custom);
  const handle = layer.open(card, anchor);
  return handle;
}

const CHART_TYPES: readonly { id: ExtendedChartType; label: string; iconName: IconName }[] = [
  { id: 'candles', label: 'Candles', iconName: 'candles' },
  { id: 'hollow-candles', label: 'Hollow candles', iconName: 'candles' },
  { id: 'bars', label: 'OHLC bars', iconName: 'bars' },
  { id: 'line', label: 'Line', iconName: 'line' },
  { id: 'area', label: 'Area', iconName: 'area' },
  { id: 'heikin-ashi', label: 'Heikin Ashi', iconName: 'heikin' },
];

export function openChartTypeMenu<T extends ExtendedChartType>(
  layer: PopoverLayer,
  anchor: HTMLElement | null,
  current: T,
  onSelect: (type: T) => void,
): PopoverHandle {
  const card = el('div', 'ochart-menu-card');
  for (const option of CHART_TYPES) {
    const row = makeButton({
      className: option.id === current ? 'ochart-menu-row is-active' : 'ochart-menu-row',
      iconName: option.iconName,
      label: option.label,
      title: option.label,
      onClick: () => {
        onSelect(option.id as T);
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

export interface MoreMenuCallbacks {
  readonly onFavourites: () => void;
  readonly onRange: () => void;
  readonly onImportExport: () => void;
  readonly onAlerts: () => void;
  readonly onReplay: () => void;
  readonly onToggleRightPanel: () => void;
  readonly onToggleBottomPanel: () => void;
  readonly replayActive: boolean;
  readonly showRightPanel: boolean;
  readonly showBottomPanel: boolean;
  /** Current "stay in drawing mode" preference; omit to hide the row. */
  readonly stayInDrawingMode?: boolean;
  readonly onToggleStayMode?: () => void;
}

/** Grouped overflow menu for occasional tools and panel toggles. */
export function openMoreMenu(
  layer: PopoverLayer,
  anchor: HTMLElement,
  callbacks: MoreMenuCallbacks,
): PopoverHandle {
  const card = el('div', 'ochart-menu-card ochart-more-menu');
  card.setAttribute('role', 'menu');
  card.setAttribute('aria-label', 'More tools');
  const sections: readonly (readonly [string, readonly (readonly [string, string, (() => void) | undefined, (boolean | undefined)?])[]])[] = [
    ['Intervals', [
      ['Favourite intervals', 'Favourite intervals', callbacks.onFavourites],
      ['Range bars (1R–1000R)', 'Range bars (1R–1000R)', callbacks.onRange],
    ]],
    ['Tools', [
      ['Import / export CSV, JSON and workspace', 'Import / export CSV, JSON and workspace', callbacks.onImportExport],
      ['Alerts', 'Alerts', callbacks.onAlerts],
      ['Bar replay', 'Bar replay', callbacks.onReplay, callbacks.replayActive],
    ]],
    ['Drawing', [
      ['Stay in drawing mode', 'Stay in drawing mode', callbacks.onToggleStayMode, callbacks.stayInDrawingMode],
    ]],
    ['Panels', [
      ['Toggle right panel (Alt+1)', 'Toggle right panel', callbacks.onToggleRightPanel, callbacks.showRightPanel],
      ['Toggle bottom panel (Alt+2)', 'Toggle bottom panel', callbacks.onToggleBottomPanel, callbacks.showBottomPanel],
    ]],
  ];
  const rows: HTMLButtonElement[] = [];
  for (const [title, items] of sections) {
    const visible = items.filter(([, , action]) => action !== undefined);
    if (visible.length === 0) continue;
    card.appendChild(el('div', 'ochart-menu-title', title));
    for (const [label, menuTitle, action, checked] of items) {
      if (action === undefined) continue;
      const row = makeButton({
        className: checked ? 'ochart-menu-row is-active' : 'ochart-menu-row',
        label,
        title: menuTitle,
        onClick: () => {
          layer.closeAll();
          anchor.focus();
          action();
        },
      });
      row.setAttribute('role', checked === undefined ? 'menuitem' : 'menuitemcheckbox');
      if (checked !== undefined) row.setAttribute('aria-checked', String(checked));
      card.appendChild(row);
      rows.push(row);
    }
  }
  const handle = layer.open(card, anchor);
  const focusAt = (index: number): void => {
    if (rows.length === 0) return;
    const clamped = (index + rows.length) % rows.length;
    rows[clamped]?.focus();
  };
  card.addEventListener('keydown', (event) => {
    if (event.key === 'Escape') {
      event.preventDefault();
      event.stopPropagation();
      handle.close();
      anchor.focus();
    } else if (event.key === 'ArrowDown' || event.key === 'ArrowUp' || event.key === 'Home' || event.key === 'End') {
      event.preventDefault();
      const current = rows.indexOf(document.activeElement as HTMLButtonElement);
      const next = event.key === 'Home' ? 0 : event.key === 'End' ? rows.length - 1
        : current + (event.key === 'ArrowDown' ? 1 : -1);
      focusAt(next < 0 ? rows.length - 1 : next);
    }
  });
  focusAt(0);
  return handle;
}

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



/** View-only display time zone menu; UTC bar timestamps are never modified. */
export function openDisplayTimezoneMenu(
  layer: PopoverLayer,
  anchor: HTMLElement | null,
  current: string,
  onSelect: (zone: string) => void,
  origin?: PopoverOrigin,
): PopoverHandle {
  const card = el('div', 'ochart-menu-card');
  card.appendChild(el('div', 'ochart-menu-title', 'Display time zone (view only)'));
  const validCurrent = isValidDisplayTimezone(current) ? current : 'UTC';
  for (const zone of DISPLAY_TIMEZONES) {
    const active = zone.id === validCurrent;
    const row = makeButton({
      className: active ? 'ochart-menu-row is-active' : 'ochart-menu-row',
      label: zone.label,
      title: `Display axis labels in ${zone.label}`,
      onClick: () => {
        onSelect(zone.id);
        layer.closeAll();
      },
    });
    row.append(active ? el('span', 'ochart-menu-check', '✓') : el('span'));
    card.appendChild(row);
  }
  return origin ? layer.openAt(card, origin.x, origin.y) : layer.open(card, anchor);
}

/** Bar spacing menu with presets and a fine-grained pixel slider. */
export function openBarSpacingMenu(
  layer: PopoverLayer,
  anchor: HTMLElement | null,
  current: number,
  onSelect: (spacing: number) => void,
  origin?: PopoverOrigin,
): PopoverHandle {
  const card = el('div', 'ochart-menu-card');
  card.appendChild(el('div', 'ochart-menu-title', 'Bar spacing'));
  const chips = el('div', 'ochart-menu-chips');
  const spacing = clampBarSpacing(current);
  for (const preset of [2, 4, 6, 8, 10, 14, 20, 30]) {
    const active = Math.abs(spacing - preset) < 0.01;
    chips.appendChild(makeButton({
      className: active ? 'ochart-chip is-active' : 'ochart-chip',
      label: `${preset}px`,
      title: `Set bar spacing to ${preset}px`,
      onClick: () => {
        onSelect(preset);
        layer.closeAll();
      },
    }));
  }
  card.appendChild(chips);
  const row = el('label', 'ochart-field');
  row.appendChild(el('span', 'ochart-field-label', 'Custom'));
  const slider = el('input');
  slider.type = 'range';
  slider.min = '1';
  slider.max = '40';
  slider.step = '1';
  slider.value = String(Math.max(1, Math.min(40, Math.round(spacing))));
  slider.setAttribute('aria-label', 'Bar spacing in pixels');
  const readout = el('span', 'ochart-menu-check', `${slider.value}px`);
  slider.addEventListener('input', () => {
    readout.textContent = `${slider.value}px`;
    onSelect(Number(slider.value));
  });
  row.append(slider, readout);
  card.appendChild(row);
  return origin ? layer.openAt(card, origin.x, origin.y) : layer.open(card, anchor);
}

export type ContextMenuTarget = 'chart' | 'price-axis' | 'time-axis' | 'drawing' | 'study';

export type ContextMenuAction =
  | 'candles' | 'hollow-candles' | 'bars' | 'line' | 'area' | 'heikin-ashi'
  | 'toggle-grid' | 'toggle-crosshair-magnet' | 'magnet-weak' | 'magnet-strong'
  | 'toggle-sync-crosshair' | 'toggle-volume'
  | 'auto-scale' | 'reset-price-scale' | 'reset-time-scale'
  | 'bar-spacing' | 'display-timezone'
  | 'add-drawing' | 'drawing-properties' | 'duplicate-drawing'
  | 'toggle-drawing-lock' | 'toggle-drawing-hidden' | 'delete-drawing'
  | 'add-study' | 'edit-study' | 'toggle-study' | 'remove-study';

export interface ContextMenuItem {
  readonly id: string;
  readonly label: string;
  readonly action: ContextMenuAction;
  readonly section?: string;
  readonly checked?: boolean;
  readonly targetId?: string;
  readonly value?: number | string;
}

export interface ChartContextMenuState {
  readonly chartType: ExtendedChartType;
  readonly showGrid: boolean;
  readonly crosshairMode: 'normal' | 'magnet';
  readonly syncCrosshair: boolean;
  readonly displayTimezone: string;
  readonly barSpacing: number;
  readonly magnetStrength?: 'weak' | 'strong';
  readonly volume?: boolean;
  readonly drawingId?: string | null;
  readonly drawingLocked?: boolean;
  readonly drawingHidden?: boolean;
  readonly studyId?: string | null;
  readonly studyVisible?: boolean;
}

/** Canvas hit result supplied to context menus; optional flags refine item state. */
export interface ContextMenuHit {
  readonly kind: 'drawing' | 'study';
  readonly id: string;
  readonly locked?: boolean;
}

export interface ChartContextMenuCallbacks {
  readonly getState: () => ChartContextMenuState;
  readonly hitTest?: (x: number, y: number) => ContextMenuHit | null;
  readonly onChartType: (type: ExtendedChartType) => void;
  readonly onToggleGrid: () => void;
  readonly onToggleCrosshairMagnet: () => void;
  readonly onMagnetStrength?: (mode: 'weak' | 'strong') => void;
  readonly onToggleSyncCrosshair: () => void;
  readonly onToggleVolume?: () => void;
  readonly onDisplayTimezone: (zone: string) => void;
  readonly onBarSpacing: (spacing: number) => void;
  readonly onAutoScale: () => void;
  readonly onResetPriceScale: () => void;
  readonly onResetTimeScale: () => void;
  readonly onAddDrawing?: () => void;
  readonly onDrawingProperties?: (id: string) => void;
  readonly onDuplicateDrawing?: (id: string) => void;
  readonly onToggleDrawingLock?: (id: string) => void;
  readonly onToggleDrawingHidden?: (id: string) => void;
  readonly onDeleteDrawing?: (id: string) => void;
  readonly onAddStudy?: () => void;
  readonly onEditStudy?: (id: string) => void;
  readonly onToggleStudy?: (id: string) => void;
  readonly onRemoveStudy?: (id: string) => void;
}

export interface ContextMenuEventLike {
  readonly clientX: number;
  readonly clientY: number;
  preventDefault?(): void;
  stopPropagation?(): void;
}

export interface ChartContextMenu {
  open(event: ContextMenuEventLike): boolean;
  close(): void;
  destroy(): void;
}

/** Maps a canvas-local point to a chart/axis/drawing/study context menu target. */
export function contextMenuTargetAt(
  x: number,
  y: number,
  width: number,
  height: number,
  hitTest?: (x: number, y: number) => ContextMenuHit | null,
): { readonly target: ContextMenuTarget; readonly id: string | null } {
  const plotWidth = Math.max(1, width - RIGHT_AXIS_WIDTH);
  const plotHeight = Math.max(1, height - TIME_AXIS_HEIGHT);
  if (x >= plotWidth && y < plotHeight) return { target: 'price-axis', id: null };
  if (y >= plotHeight) return { target: 'time-axis', id: null };
  const hit = hitTest?.(x, y);
  if (hit) return { target: hit.kind, id: hit.id };
  return { target: 'chart', id: null };
}

/** Pure menu contents for a given target; shared by the DOM helper and tests. */
export function buildContextMenu(
  state: ChartContextMenuState,
  target: ContextMenuTarget,
  targetId?: string | null,
): readonly ContextMenuItem[] {
  const items: ContextMenuItem[] = [];
  const add = (
    id: string, label: string, action: ContextMenuAction,
    section?: string, checked = false, value?: number | string, itemTargetId?: string,
  ): void => {
    items.push({
      id, label, action,
      ...(section ? { section } : {}),
      ...(checked ? { checked: true } : {}),
      ...(value !== undefined ? { value } : {}),
      ...(itemTargetId !== undefined ? { targetId: itemTargetId } : {}),
    });
  };

  if (target === 'drawing') {
    const itemId = targetId ?? state.drawingId ?? '';
    add('drawing-properties', 'Properties…', 'drawing-properties', 'Drawing', false, undefined, itemId);
    add('duplicate-drawing', 'Duplicate', 'duplicate-drawing', undefined, false, undefined, itemId);
    add('toggle-drawing-lock', state.drawingLocked ? 'Unlock' : 'Lock', 'toggle-drawing-lock', undefined, state.drawingLocked === true, undefined, itemId);
    add('toggle-drawing-hidden', state.drawingHidden ? 'Show' : 'Hide', 'toggle-drawing-hidden', undefined, state.drawingHidden === true, undefined, itemId);
    add('delete-drawing', 'Delete', 'delete-drawing', undefined, false, undefined, itemId);
    return items;
  }

  if (target === 'study') {
    const itemId = targetId ?? state.studyId ?? '';
    add('edit-study', 'Edit indicator…', 'edit-study', 'Indicator', false, undefined, itemId);
    add('toggle-study', state.studyVisible === false ? 'Show indicator' : 'Hide indicator', 'toggle-study', undefined, state.studyVisible === false, undefined, itemId);
    add('remove-study', 'Remove indicator', 'remove-study', undefined, false, undefined, itemId);
    add('add-study', 'Add indicator…', 'add-study', undefined);
    return items;
  }

  if (target === 'price-axis') {
    add('auto-scale', 'Auto scale', 'auto-scale', 'Price scale');
    add('reset-price-scale', 'Reset price scale', 'reset-price-scale');
    add('toggle-grid', 'Show grid', 'toggle-grid', 'Appearance', state.showGrid);
    add('magnet-weak', 'Weak magnet', 'magnet-weak', 'Magnet strength', state.magnetStrength !== 'strong');
    add('magnet-strong', 'Strong magnet', 'magnet-strong', undefined, state.magnetStrength === 'strong');
    return items;
  }

  if (target === 'time-axis') {
    add('reset-time-scale', 'Reset time scale', 'reset-time-scale', 'Time scale');
    add('toggle-sync-crosshair', 'Sync crosshair', 'toggle-sync-crosshair', 'Appearance', state.syncCrosshair);
    add('toggle-grid', 'Show grid', 'toggle-grid', undefined, state.showGrid);
    for (const preset of [4, 8, 12, 20]) {
      add(`spacing-${preset}`, `${preset}px bars`, 'bar-spacing', 'Bar spacing', Math.abs(state.barSpacing - preset) < 0.01, preset);
    }
    add('display-timezone', `Time zone: ${isValidDisplayTimezone(state.displayTimezone) ? state.displayTimezone : 'UTC'}`, 'display-timezone', 'Display time zone');
    for (const zone of DISPLAY_TIMEZONES.slice(0, 4)) {
      add(`tz-${zone.id}`, zone.label, 'display-timezone', undefined, zone.id === state.displayTimezone, zone.id);
    }
    return items;
  }

  for (const option of CHART_TYPES) {
    add(option.id, option.label, option.id as ContextMenuAction, 'Chart style', option.id === state.chartType);
  }
  add('toggle-grid', 'Show grid', 'toggle-grid', 'Appearance', state.showGrid);
  add('toggle-crosshair-magnet', 'Magnet crosshair', 'toggle-crosshair-magnet', undefined, state.crosshairMode === 'magnet');
  add('toggle-sync-crosshair', 'Sync crosshair', 'toggle-sync-crosshair', undefined, state.syncCrosshair);
  if (state.volume !== undefined) add('toggle-volume', 'Volume', 'toggle-volume', undefined, state.volume);
  add('add-drawing', 'Add drawing', 'add-drawing', 'Tools');
  add('add-study', 'Add indicator…', 'add-study');
  add('auto-scale', 'Auto scale', 'auto-scale', 'Scales');
  add('reset-time-scale', 'Reset bar spacing', 'reset-time-scale');
  add('display-timezone', `Time zone: ${isValidDisplayTimezone(state.displayTimezone) ? state.displayTimezone : 'UTC'}`, 'display-timezone', 'Display time zone');
  return items;
}

/** Dispatches a menu item to its callback; returns true when an action was handled. */
export function dispatchContextMenuAction(
  item: ContextMenuItem,
  callbacks: ChartContextMenuCallbacks,
  state: ChartContextMenuState,
  anchor: HTMLElement | null = null,
  layer?: PopoverLayer,
  origin?: PopoverOrigin,
): boolean {
  const targetId = item.targetId ?? '';
  switch (item.action) {
    case 'candles': case 'hollow-candles': case 'bars': case 'line': case 'area': case 'heikin-ashi':
      callbacks.onChartType(item.action); return true;
    case 'toggle-grid': callbacks.onToggleGrid(); return true;
    case 'toggle-crosshair-magnet': callbacks.onToggleCrosshairMagnet(); return true;
    case 'magnet-weak': callbacks.onMagnetStrength?.('weak'); return callbacks.onMagnetStrength !== undefined;
    case 'magnet-strong': callbacks.onMagnetStrength?.('strong'); return callbacks.onMagnetStrength !== undefined;
    case 'toggle-sync-crosshair': callbacks.onToggleSyncCrosshair(); return true;
    case 'toggle-volume': callbacks.onToggleVolume?.(); return callbacks.onToggleVolume !== undefined;
    case 'auto-scale': callbacks.onAutoScale(); return true;
    case 'reset-price-scale': callbacks.onResetPriceScale(); return true;
    case 'reset-time-scale': callbacks.onResetTimeScale(); return true;
    case 'bar-spacing':
      if (typeof item.value === 'number') callbacks.onBarSpacing(item.value);
      else if (layer) openBarSpacingMenu(layer, anchor, state.barSpacing, callbacks.onBarSpacing, origin);
      else callbacks.onBarSpacing(state.barSpacing);
      return true;
    case 'display-timezone':
      if (typeof item.value === 'string') callbacks.onDisplayTimezone(item.value);
      else if (layer) openDisplayTimezoneMenu(layer, anchor, state.displayTimezone, callbacks.onDisplayTimezone, origin);
      else callbacks.onDisplayTimezone(state.displayTimezone);
      return true;
    case 'add-drawing': callbacks.onAddDrawing?.(); return callbacks.onAddDrawing !== undefined;
    case 'drawing-properties': callbacks.onDrawingProperties?.(targetId); return callbacks.onDrawingProperties !== undefined;
    case 'duplicate-drawing': callbacks.onDuplicateDrawing?.(targetId); return callbacks.onDuplicateDrawing !== undefined;
    case 'toggle-drawing-lock': callbacks.onToggleDrawingLock?.(targetId); return callbacks.onToggleDrawingLock !== undefined;
    case 'toggle-drawing-hidden': callbacks.onToggleDrawingHidden?.(targetId); return callbacks.onToggleDrawingHidden !== undefined;
    case 'delete-drawing': callbacks.onDeleteDrawing?.(targetId); return callbacks.onDeleteDrawing !== undefined;
    case 'add-study': callbacks.onAddStudy?.(); return callbacks.onAddStudy !== undefined;
    case 'edit-study': callbacks.onEditStudy?.(targetId); return callbacks.onEditStudy !== undefined;
    case 'toggle-study': callbacks.onToggleStudy?.(targetId); return callbacks.onToggleStudy !== undefined;
    case 'remove-study': callbacks.onRemoveStudy?.(targetId); return callbacks.onRemoveStudy !== undefined;
  }
}

function isSubmenuAction(item: ContextMenuItem): boolean {
  return (item.action === 'bar-spacing' && typeof item.value !== 'number') ||
    (item.action === 'display-timezone' && typeof item.value !== 'string');
}

/**
 * Reusable right-click context menu for a chart canvas. The shell mounts this once per
 * pane and supplies state/actions through callbacks. Supports mouse and keyboard navigation.
 */
export function createChartContextMenu(
  layer: PopoverLayer,
  target: HTMLElement,
  callbacks: ChartContextMenuCallbacks,
): ChartContextMenu {
  let rows: HTMLButtonElement[] = [];
  let activeIndex = -1;

  function close(): void {
    layer.closeAll();
    rows = [];
    activeIndex = -1;
  }

  function open(event: ContextMenuEventLike): boolean {
    event.preventDefault?.();
    event.stopPropagation?.();
    const rect = typeof target.getBoundingClientRect === 'function' ? target.getBoundingClientRect() : null;
    const x = event.clientX - (rect?.left ?? 0);
    const y = event.clientY - (rect?.top ?? 0);
    const width = rect && rect.width > 0 ? rect.width : target.clientWidth || 800;
    const height = rect && rect.height > 0 ? rect.height : target.clientHeight || 600;
    const layerRect = typeof layer.element.getBoundingClientRect === 'function'
      ? layer.element.getBoundingClientRect()
      : null;
    // Capture the right-click origin before any closeAll() detaches a parent menu.
    const origin: PopoverOrigin = {
      x: event.clientX - (layerRect?.left ?? 0),
      y: event.clientY - (layerRect?.top ?? 0),
    };
    const baseState = callbacks.getState();
    const canvasHit = callbacks.hitTest?.(x, y) ?? null;
    const hit = contextMenuTargetAt(x, y, width, height, () => canvasHit);
    // A locked drawing is still selectable from the canvas; reflect its lock flag in the menu.
    const state: ChartContextMenuState = {
      ...baseState,
      ...(hit.target === 'drawing' && hit.id !== null ? {
        drawingId: hit.id,
        ...(canvasHit?.locked !== undefined ? { drawingLocked: canvasHit.locked } : {}),
      } : {}),
      ...(hit.target === 'study' && hit.id !== null ? { studyId: hit.id } : {}),
    };
    const items = buildContextMenu(state, hit.target, hit.id);
    const card = el('div', 'ochart-menu-card ochart-context-menu');
    card.setAttribute('role', 'menu');
    card.setAttribute('aria-label', `${hit.target} context menu`);

    rows = [];
    let lastSection = '';
    for (const item of items) {
      if (item.section && item.section !== lastSection) {
        card.appendChild(el('div', 'ochart-menu-title', item.section));
        lastSection = item.section;
      }
      const row = makeButton({
        className: item.checked ? 'ochart-menu-row is-active' : 'ochart-menu-row',
        label: item.label,
        title: item.label,
        onClick: () => runItem(item, origin),
      });
      row.setAttribute('role', 'menuitem');
      if (item.checked !== undefined) row.setAttribute('aria-checked', String(item.checked));
      if (item.id) row.dataset.action = item.id;
      card.appendChild(row);
      rows.push(row);
    }

    layer.openAt(card, origin.x, origin.y);
    const runItem = (item: ContextMenuItem, at: PopoverOrigin): void => {
      if (isSubmenuAction(item)) {
        // layer.openAt replaces the parent menu with the submenu; closing afterwards would hide it.
        dispatchContextMenuAction(item, callbacks, state, card, layer, at);
        rows = [];
        activeIndex = -1;
        return;
      }
      close();
      dispatchContextMenuAction(item, callbacks, state, card, layer, at);
    };

    const onKeyDown = (keyEvent: KeyboardEvent): void => {
      if (keyEvent.key === 'Escape') {
        keyEvent.preventDefault?.();
        keyEvent.stopPropagation?.();
        close();
        return;
      }
      if (keyEvent.key === 'ArrowDown' || keyEvent.key === 'ArrowUp' || keyEvent.key === 'Home' || keyEvent.key === 'End') {
        keyEvent.preventDefault?.();
        if (rows.length === 0) return;
        const cursor = Math.max(0, activeIndex);
        activeIndex = keyEvent.key === 'Home' ? 0
          : keyEvent.key === 'End' ? rows.length - 1
          : keyEvent.key === 'ArrowDown' ? (cursor + 1) % rows.length
          : (cursor - 1 + rows.length) % rows.length;
        rows[activeIndex]?.focus?.();
      } else if (keyEvent.key === 'Enter' && activeIndex >= 0) {
        const item = items[activeIndex];
        if (item) {
          keyEvent.preventDefault?.();
          runItem(item, origin);
        }
      }
    };
    card.addEventListener('keydown', onKeyDown);
    activeIndex = 0;
    rows[0]?.focus?.();
    return true;
  }

  const onContextMenu = (event: Event): void => { open(event as MouseEvent); };
  target.addEventListener('contextmenu', onContextMenu);
  return {
    open,
    close,
    destroy() {
      target.removeEventListener('contextmenu', onContextMenu);
      close();
    },
  };
}
