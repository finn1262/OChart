import type { ChartType } from '../shared/types.js';
import { clearChildren, el, makeButton } from './dom.js';
import { icon } from './icons.js';
import { formatTimeframe } from './timeframes.js';

/** Top O-Chart toolbar: brand, symbol, interval, chart style, studies, layouts and settings. */

export interface ToolbarCallbacks {
  readonly onSymbolClick: () => void;
  readonly onTimeframeClick: () => void;
  readonly onChartTypeClick: () => void;
  readonly onToggleVolume: () => void;
  readonly onIndicatorsClick: () => void;
  readonly onLayoutClick: () => void;
  readonly onSaveLayout: () => void;
  readonly onSettingsClick: () => void;
  /** Phase 2D feature hooks; omitted until the shell mounts their dialogs. */
  readonly onImportExportClick?: () => void;
  readonly onAlertsClick?: () => void;
  readonly onReplayClick?: () => void;
  /** Favourite intervals and range-bar presets. */
  readonly onFavouritesClick?: () => void;
  readonly onRangeClick?: () => void;
}

export interface ToolbarState {
  readonly symbol: string;
  readonly venue: string;
  readonly timeframe: string;
  readonly chartType: ChartType;
  readonly volume: boolean;
  readonly layoutName: string;
  readonly replayActive?: boolean;
}

export interface ToolbarParts {
  readonly element: HTMLElement;
  readonly symbolButton: HTMLButtonElement;
  readonly timeframeButton: HTMLButtonElement;
  readonly chartTypeButton: HTMLButtonElement;
  readonly volumeButton: HTMLButtonElement;
  readonly indicatorsButton: HTMLButtonElement;
  readonly layoutButton: HTMLButtonElement;
  readonly importButton: HTMLButtonElement | null;
  readonly alertsButton: HTMLButtonElement | null;
  readonly replayButton: HTMLButtonElement | null;
  readonly favouritesButton: HTMLButtonElement | null;
  readonly rangeButton: HTMLButtonElement | null;
}

const TYPE_LABELS: Readonly<Record<ChartType, string>> = {
  candles: 'Candles', 'hollow-candles': 'Hollow candles', bars: 'Bars', line: 'Line', area: 'Area', 'heikin-ashi': 'Heikin Ashi',
};

export function createToolbar(callbacks: ToolbarCallbacks): ToolbarParts {
  const element = el('header', 'ochart-topbar');
  const brand = el('div', 'ochart-brand');
  brand.innerHTML = icon('brand', 22);
  brand.appendChild(el('span', 'ochart-brand-name', 'O-Chart'));
  element.appendChild(brand);

  const group = el('div', 'ochart-toolbar-group');
  const symbolButton = makeButton({
    className: 'ochart-tool-btn ochart-symbol-btn',
    title: 'Change symbol (Ctrl+K)',
    iconName: 'search',
    onClick: callbacks.onSymbolClick,
  });
  const timeframeButton = makeButton({
    className: 'ochart-tool-btn',
    title: 'Change interval',
    iconName: 'clock',
    onClick: callbacks.onTimeframeClick,
  });
  const chartTypeButton = makeButton({
    className: 'ochart-tool-btn',
    title: 'Chart style',
    iconName: 'candles',
    onClick: callbacks.onChartTypeClick,
  });
  const volumeButton = makeButton({
    className: 'ochart-tool-btn',
    title: 'Toggle volume',
    iconName: 'volume',
    onClick: callbacks.onToggleVolume,
  });
  const indicatorsButton = makeButton({
    className: 'ochart-tool-btn',
    title: 'Indicators and scripts (/)',
    iconName: 'indicator',
    label: 'Indicators',
    onClick: callbacks.onIndicatorsClick,
  });
  group.append(symbolButton, timeframeButton, chartTypeButton, volumeButton, indicatorsButton);
  let favouritesButton: HTMLButtonElement | null = null;
  let rangeButton: HTMLButtonElement | null = null;
  if (callbacks.onFavouritesClick !== undefined) {
    favouritesButton = makeButton({
      className: 'ochart-tool-btn',
      label: '★',
      title: 'Favourite intervals',
      onClick: callbacks.onFavouritesClick,
    });
    group.appendChild(favouritesButton);
  }
  if (callbacks.onRangeClick !== undefined) {
    rangeButton = makeButton({
      className: 'ochart-tool-btn',
      label: 'Range',
      title: 'Range bars (1R–1000R)',
      onClick: callbacks.onRangeClick,
    });
    group.appendChild(rangeButton);
  }
  let importButton: HTMLButtonElement | null = null;
  let alertsButton: HTMLButtonElement | null = null;
  let replayButton: HTMLButtonElement | null = null;
  if (callbacks.onImportExportClick !== undefined) {
    importButton = makeButton({
      className: 'ochart-tool-btn',
      title: 'Import / export CSV, JSON and workspace',
      iconName: 'save',
      onClick: callbacks.onImportExportClick,
    });
    group.appendChild(importButton);
  }
  if (callbacks.onAlertsClick !== undefined) {
    alertsButton = makeButton({
      className: 'ochart-tool-btn',
      title: 'Alerts',
      iconName: 'indicator',
      label: 'Alerts',
      onClick: callbacks.onAlertsClick,
    });
    group.appendChild(alertsButton);
  }
  if (callbacks.onReplayClick !== undefined) {
    replayButton = makeButton({
      className: 'ochart-tool-btn',
      title: 'Bar replay',
      iconName: 'clock',
      label: 'Replay',
      onClick: callbacks.onReplayClick,
    });
    group.appendChild(replayButton);
  }
  element.appendChild(group);

  const spacer = el('div', 'ochart-topbar-spacer');
  element.appendChild(spacer);

  const right = el('div', 'ochart-toolbar-group');
  const layoutButton = makeButton({
    className: 'ochart-tool-btn',
    title: 'Layouts',
    iconName: 'layout',
    label: 'Default',
    onClick: callbacks.onLayoutClick,
  });
  const saveButton = makeButton({
    className: 'ochart-tool-btn',
    title: 'Save layout (Ctrl+S)',
    iconName: 'save',
    onClick: callbacks.onSaveLayout,
  });
  const settingsButton = makeButton({
    className: 'ochart-tool-btn',
    title: 'Chart settings',
    iconName: 'settings',
    onClick: callbacks.onSettingsClick,
  });
  right.append(layoutButton, saveButton, settingsButton);
  element.appendChild(right);
  return { element, symbolButton, timeframeButton, chartTypeButton, volumeButton, indicatorsButton, layoutButton, importButton, alertsButton, replayButton, favouritesButton, rangeButton };
}

export function updateToolbar(parts: ToolbarParts, state: ToolbarState): void {
  const symbolLabel = el('span', 'ochart-symbol-name', state.symbol);
  const venueLabel = el('span', 'ochart-symbol-venue', state.venue);
  clearChildren(parts.symbolButton);
  parts.symbolButton.innerHTML = icon('search');
  parts.symbolButton.append(symbolLabel, venueLabel);

  clearChildren(parts.timeframeButton);
  parts.timeframeButton.innerHTML = icon('clock');
  parts.timeframeButton.appendChild(el('span', '', state.timeframe || formatTimeframe({ id: '', value: 1, unit: 'minutes' })));

  clearChildren(parts.chartTypeButton);
  parts.chartTypeButton.innerHTML = icon('candles');
  parts.chartTypeButton.appendChild(el('span', '', TYPE_LABELS[state.chartType]));

  parts.volumeButton.classList.toggle('is-active', state.volume);
  parts.volumeButton.setAttribute('aria-pressed', String(state.volume));

  const layoutLabel = parts.layoutButton.querySelector('.ochart-btn-label');
  if (layoutLabel) layoutLabel.textContent = state.layoutName;
  if (parts.replayButton !== null) {
    parts.replayButton.classList.toggle('is-active', state.replayActive === true);
    parts.replayButton.setAttribute('aria-pressed', String(state.replayActive === true));
  }
}
