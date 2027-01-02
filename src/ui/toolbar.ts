import type { ChartType } from '../shared/types.js';
import { clearChildren, el, makeButton } from './dom.js';
import { icon } from './icons.js';
import { formatTimeframe } from './timeframes.js';

/** Top O-Chart toolbar: frequent chart actions visible, occasional tools grouped in More. */

export interface ToolbarCallbacks {
  readonly onSymbolClick: () => void;
  readonly onTimeframeClick: () => void;
  readonly onChartTypeClick: () => void;
  readonly onToggleVolume: () => void;
  readonly onIndicatorsClick: () => void;
  readonly onLayoutClick: () => void;
  readonly onSaveLayout: () => void;
  readonly onSettingsClick: () => void;
  readonly onMoreClick: () => void;
  readonly onToggleRightPanel: () => void;
  readonly onToggleBottomPanel: () => void;
}

export interface ToolbarState {
  readonly symbol: string;
  readonly venue: string;
  readonly timeframe: string;
  readonly chartType: ChartType;
  readonly volume: boolean;
  readonly layoutName: string;
  readonly showRightPanel: boolean;
  readonly showBottomPanel: boolean;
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
  readonly rightPanelButton: HTMLButtonElement;
  readonly bottomPanelButton: HTMLButtonElement;
  readonly moreButton: HTMLButtonElement;
}

const TYPE_LABELS: Readonly<Record<ChartType, string>> = {
  candles: 'Candles', 'hollow-candles': 'Hollow candles', bars: 'Bars', line: 'Line', area: 'Area', 'heikin-ashi': 'Heikin Ashi',
};

export function createToolbar(callbacks: ToolbarCallbacks): ToolbarParts {
  const element = el('header', 'ochart-topbar');
  element.setAttribute('aria-label', 'Main toolbar');
  const brand = el('div', 'ochart-brand');
  brand.innerHTML = icon('brand', 22);
  brand.appendChild(el('span', 'ochart-brand-name', 'O-Chart'));
  element.appendChild(brand);

  const primary = el('div', 'ochart-toolbar-group ochart-toolbar-primary');
  const symbolButton = makeButton({
    className: 'ochart-tool-btn ochart-symbol-btn',
    title: 'Change symbol (Ctrl+K)',
    iconName: 'search',
    onClick: callbacks.onSymbolClick,
  });
  const timeframeButton = makeButton({
    className: 'ochart-tool-btn ochart-timeframe-btn',
    title: 'Change interval',
    iconName: 'clock',
    onClick: callbacks.onTimeframeClick,
  });
  const chartTypeButton = makeButton({
    className: 'ochart-tool-btn ochart-charttype-btn',
    title: 'Chart style',
    iconName: 'candles',
    onClick: callbacks.onChartTypeClick,
  });
  const volumeButton = makeButton({
    className: 'ochart-tool-btn ochart-tool-icon ochart-volume-btn',
    title: 'Toggle volume',
    iconName: 'volume',
    pressed: false,
    onClick: callbacks.onToggleVolume,
  });
  const indicatorsButton = makeButton({
    className: 'ochart-tool-btn ochart-indicators-btn',
    title: 'Indicators and scripts (/)',
    iconName: 'indicator',
    label: 'Indicators',
    onClick: callbacks.onIndicatorsClick,
  });
  primary.append(symbolButton, timeframeButton, chartTypeButton, volumeButton, indicatorsButton);
  element.appendChild(primary);

  const spacer = el('div', 'ochart-topbar-spacer');
  element.appendChild(spacer);

  const secondary = el('div', 'ochart-toolbar-group ochart-toolbar-secondary');
  const layoutButton = makeButton({
    className: 'ochart-tool-btn ochart-layout-btn',
    title: 'Layouts',
    iconName: 'layout',
    label: 'Default',
    onClick: callbacks.onLayoutClick,
  });
  const saveButton = makeButton({
    className: 'ochart-tool-btn ochart-tool-icon',
    title: 'Save layout (Ctrl+S)',
    iconName: 'save',
    onClick: callbacks.onSaveLayout,
  });
  const rightPanelButton = makeButton({
    className: 'ochart-tool-btn ochart-tool-icon ochart-panel-toggle',
    iconName: 'watchlist',
    title: 'Toggle right panel (Alt+1)',
    pressed: true,
    onClick: callbacks.onToggleRightPanel,
  });
  const bottomPanelButton = makeButton({
    className: 'ochart-tool-btn ochart-tool-icon ochart-panel-toggle',
    iconName: 'sliders',
    title: 'Toggle bottom panel (Alt+2)',
    pressed: false,
    onClick: callbacks.onToggleBottomPanel,
  });
  const settingsButton = makeButton({
    className: 'ochart-tool-btn ochart-tool-icon',
    iconName: 'settings',
    title: 'Chart settings',
    onClick: callbacks.onSettingsClick,
  });
  const moreButton = makeButton({
    className: 'ochart-tool-btn ochart-more-btn',
    iconName: 'chevronDown',
    label: 'More',
    title: 'More tools',
    onClick: callbacks.onMoreClick,
  });
  secondary.append(
    layoutButton, saveButton, el('div', 'ochart-toolbar-sep'),
    rightPanelButton, bottomPanelButton, el('div', 'ochart-toolbar-sep'),
    settingsButton, moreButton,
  );
  element.appendChild(secondary);
  return {
    element, symbolButton, timeframeButton, chartTypeButton, volumeButton, indicatorsButton,
    layoutButton, rightPanelButton, bottomPanelButton, moreButton,
  };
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
  parts.rightPanelButton.classList.toggle('is-active', state.showRightPanel);
  parts.rightPanelButton.setAttribute('aria-pressed', String(state.showRightPanel));
  parts.bottomPanelButton.classList.toggle('is-active', state.showBottomPanel);
  parts.bottomPanelButton.setAttribute('aria-pressed', String(state.showBottomPanel));

  const layoutLabel = parts.layoutButton.querySelector('.ochart-btn-label');
  if (layoutLabel) layoutLabel.textContent = state.layoutName;
}
