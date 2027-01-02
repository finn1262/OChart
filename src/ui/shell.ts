import type { ChartController, DataEngine, IndicatorService } from '../shared/controller.js';
import type { AlertIpcChannel, Unsubscribe } from '../shared/contracts.js';
import type {
  AnyTimeframe, Bar, ChartLayout, ChartType, FeedState, IndicatorInputs, IndicatorPlugin, IndicatorStyles,
  LayoutKind, Plot, PriceScale, ScriptLanguage, StudyInstance, SymbolInfo,
  WorkspaceDocument, WorkspacePreferences,
} from '../shared/types.js';
import type { AlertRule, AlertSeriesKey } from '../alerts/types.js';
import type { IndicatorScriptApi } from '../indicators/index.js';
import { computeStudyPanes, type StudyPaneLayout } from '../indicators/panes.js';
import {
  normalizeIndicatorStyles, resolveIndicatorConfiguration, styleInputsFromStyles,
} from '../indicators/settings.js';
import { formatScriptError, toScriptError } from '../indicators/errors.js';
import { DEFAULT_BASE_INTERVAL_MS, ReplayScheduler } from '../replay/index.js';
import { clampBarSpacing, DEFAULT_BAR_SPACING } from '../chart/viewport.js';
import { chartThemeFromColors } from '../chart/theme.js';
import type { MagnetMode, ZOrderDirection } from '../chart/drawings.js';
import { clearChildren, el, isTypingTarget, makeButton } from './dom.js';
import { icon } from './icons.js';
import {
  DEFAULT_SPLIT, computePaneRects, splitFromPointer, splitterAxes, splitterRects,
  type Split, type SplitterAxis,
} from './layout.js';
import { mergeCatalog } from './symbol-search.js';
import { timeframeMs } from '../data/timeframes.js';
import {
  applyLiveBar, createFrameCoalescer, quoteFromBars, MAX_BARS, type FrameCoalescer,
} from './live-bars.js';
import {
  canRedo, canUndo, createDrawingHistory, recordDrawingChange, sameDrawings,
  stepRedo, stepUndo, type DrawingHistory,
} from './history.js';
import {
  SHORTCUT_TO_TOOL, resolveAction, type ShortcutAction,
} from './shortcuts.js';
import {
  DEFAULT_CATALOG, DEFAULT_DRAWING_STYLE, DEFAULT_SYMBOL, DEFAULT_TIMEFRAME, activeLayout, createDefaultWorkspace,
  formatOhlc, removeWatchlistEntry, setLayoutKind, symbolKey, updatePane, validateWorkspaceDocument,
} from './workspace.js';
import { DEFAULT_APPEARANCE, appearanceToCssVars, validateAppearance, type ChartAppearance } from './settings.js';
import { createToolbar, updateToolbar, type ToolbarParts } from './toolbar.js';
import { createDrawingRail, type DrawingRailController } from './drawing-rail.js';
import { createRightPanel, type RightPanelController, type RightPanelTab } from './right-panel.js';
import { createBottomPanel, type BottomPanelController } from './bottom-panel.js';
import { createStatusBar, type StatusBarController } from './status-bar.js';
import { countdownDisplay } from './countdown.js';
import {
  RAIL_MAX_FAVORITES, normalizeRailFavorites, recordRailUsage, toggleRailFavorite,
} from './rail-model.js';
import { DialogLayer, openDrawingPropertiesDialog, openIndicatorDialog, openSettingsDialog } from './dialogs.js';
import {
  PopoverLayer, createChartContextMenu, openChartTypeMenu, openLayoutMenu, openMoreMenu,
  openSymbolSearch, openTimeframeMenu, type ChartContextMenu,
  type ChartContextMenuCallbacks, type ChartContextMenuState,
} from './popovers.js';
import { openIndicatorSettingsDialog } from './indicator-dialog.js';
import {
  createAlertsDialog, createBridgeAlertCallbacks, createImportExportDialog, createReplayDialog,
  DEFAULT_LAYOUT_LINKS, applyLinkedSymbol, applyLinkedTimeframe, loadLayoutLinkSettings,
  loadWorkspaceWarnings, normalizeSplitRatios, saveLayoutLinkSettings, updateLayoutSplit,
  type FeatureDialogHandle, type LayoutLinkSettings,
} from './feature-dialogs.js';
import {
  RANGE_PRESETS, formatInterval, loadFavouriteTimeframes,
  parseInterval, sameTimeframe, saveFavouriteTimeframes, toggleFavouriteTimeframe,
} from './timeframes.js';

declare global {
  interface Window {
    /** Main-process close handshake: flushes a pending debounced workspace save. */
    __ochartFlushBeforeClose?: () => Promise<boolean>;
  }
}

/** Dependencies injected by the renderer composition root. */
export interface ShellDeps {
  readonly createChart: () => ChartController;
  readonly data: DataEngine;
  readonly indicators?: IndicatorService;
}

/** Public handle for the mounted O-Chart shell. */
export interface ShellController {
  getWorkspace(): WorkspaceDocument;
  save(): Promise<boolean>;
  setLayout(kind: LayoutKind): void;
  openSymbolSearch(): void;
  destroy(): void;
}

interface PaneRuntime {
  readonly index: number;
  readonly element: HTMLElement;
  readonly controller: ChartController;
  bars: Bar[];
  history: DrawingHistory;
  historyAction: 'undo' | 'redo' | null;
  pendingCommit: FrameCoalescer | null;
  stopLive: Unsubscribe | null;
  stopDrawings: Unsubscribe | null;
  stopToolComplete: Unsubscribe | null;
  contextMenu: ChartContextMenu;
  studyPanes: StudyPaneLayout | null;
  lastClosedBarTime: number;
  /** Symbol|timeframe key of the bars currently held, used to ignore stale countdowns. */
  barSeriesKey: string;
  /** Pane-header countdown label element. */
  countdownEl: HTMLElement | null;
  /** True while the pane shows an imported bar snapshot with no live subscription. */
  imported: boolean;
  /** Pane-header "IMPORTED" chip that resumes the live feed when clicked. */
  importedEl: HTMLElement | null;
}

/** Optional drawing-workflow methods implemented by the chart controller in #231. */
type ToolLifecycleController = ChartController & {
  setStayInDrawingMode?: (enabled: boolean) => void;
  onToolComplete?: (listener: () => void) => Unsubscribe;
};

function toolLifecycle(controller: ChartController): ToolLifecycleController {
  return controller as ToolLifecycleController;
}

const DEFAULT_EMPTY_WATCHLIST = { id: 'watchlist-empty', name: 'Watchlist', entries: [] };
const MAGNET_MODES: readonly MagnetMode[] = ['off', 'weak', 'strong'];

type FeatureMode = 'import-export' | 'alerts' | 'replay';

function utcClock(): string {
  return `${new Date().toISOString().slice(11, 19)} UTC`;
}

/** Epoch-aligned monotonic clock, comparable with main's `receivedAt` timestamp. */
function epochNow(): number {
  return performance.timeOrigin + performance.now();
}

/** Mount the dark-only O-Chart shell into root and wire contracts, persistence and shortcuts. */
export function mountShell(root: HTMLElement, deps: ShellDeps): ShellController {
  clearChildren(root);
  root.classList.add('ochart-root');

  const shell = el('div', 'ochart-shell');
  root.appendChild(shell);

  let doc: WorkspaceDocument = createDefaultWorkspace();
  let split: Split = { ...DEFAULT_SPLIT };
  let maximized: number | null = null;
  let activePane = 0;
  let activeTool: string | null = null;
  let selectedDrawingId: string | null = null;
  let rightTab: RightPanelTab = 'watchlist';
  let magnet: MagnetMode = 'off';
  let appearance: ChartAppearance = DEFAULT_APPEARANCE;
  let layoutLinks: LayoutLinkSettings = DEFAULT_LAYOUT_LINKS;
  let favouriteIds: readonly string[] = loadFavouriteTimeframes();
  let quarantineWarnings: readonly string[] = [];
  let activity: string[] = [];
  let showRightPanel = true;
  let showBottomPanel = false;
  let bottomPanelHeight = 180;
  let indicatorError = '';
  let featureMode: FeatureMode | null = null;
  let featurePanel: (FeatureDialogHandle & { refresh?(): void }) | null = null;
  let replayScheduler: ReplayScheduler | null = null;
  let replayTimer: number | undefined;
  let replayActive = false;
  let defaultDrawingStyle = DEFAULT_DRAWING_STYLE;
  let feed: FeedState = 'DEMO';
  let statusOhlc = 'O —  H —  L —  C —';
  let clockText = utcClock();
  let countdownText = '—';
  let countdownRunning = false;
  // Per-pane countdown cache keyed by series, forming-bar time and wall-clock second so
  // live commit frames do not repeat bucket math for an unchanged label.
  const countdownCache = new Map<number, { key: string; barTime: number; second: number; active: boolean; label: string }>();
  let catalog: readonly SymbolInfo[] = DEFAULT_CATALOG;
  let saveTimer: number | undefined;
  let saveInFlight: Promise<boolean> | null = null;
  let toastTimer: number | undefined;
  let destroyed = false;
  let splitterKind: LayoutKind | null = null;

  const panes: PaneRuntime[] = [];
  const loadGeneration = new Map<number, number>();
  const prices = new Map<string, { lastPrice: number; changePercent?: number }>();

  // Latest main-process WebSocket receipt timestamp and the one queued for the next live frame commit.
  let latestReceivedAt: number | null = null;
  let pendingReceivedAt: number | null = null;
  const stopSocketClock = window.ochart.onSocketMessage((_socketId, _data, receivedAt) => {
    if (typeof receivedAt === 'number' && Number.isFinite(receivedAt)) latestReceivedAt = receivedAt;
  });

  const toolbar: ToolbarParts = createToolbar({
    onSymbolClick: () => openSearch('pane'),
    onTimeframeClick: () => {
      const state = paneState(activePane);
      if (!state) return;
      openTimeframeMenu(popovers, toolbar.timeframeButton, state.timeframe, (tf) => changeTimeframe(activePane, tf));
    },
    onChartTypeClick: () => {
      const state = paneState(activePane);
      if (!state) return;
      openChartTypeMenu(popovers, toolbar.chartTypeButton, state.chartType, (type) => changeChartType(activePane, type));
    },
    onToggleVolume: () => toggleVolume(activePane),
    onIndicatorsClick: () => openIndicators(),
    onLayoutClick: () => {
      openLayoutMenu(popovers, toolbar.layoutButton, doc, changeLayout, activateLayout, saveAsLayout);
    },
    onSaveLayout: () => void persist().then((ok) => { if (ok) toast('Layout saved'); }),
    onSettingsClick: () => openSettings(),
    onMoreClick: () => openMore(),
    onToggleRightPanel: () => toggleRightPanel(),
    onToggleBottomPanel: () => toggleBottomPanel(),
  });

  const rail: DrawingRailController = createDrawingRail({
    onTool: (tool) => setActiveTool(activeTool === tool ? null : tool),
    onMagnet: (mode) => { setMagnet(mode); toast(`Magnet: ${mode}`); },
    onLock: () => toggleDrawingsFlag('locked'),
    onHide: () => toggleDrawingsFlag('hidden'),
    onUndo: () => undo(),
    onRedo: () => redo(),
    onDelete: () => deleteSelectedDrawing(),
    onProperties: () => openDrawingProperties(),
    onToggleFavorite: (id) => toggleRailFavoritePreference(id),
    onStayMode: () => toggleStayInDrawingMode(),
    onToolUsed: (toolId) => recordToolUsage(toolId),
  });

  const grid = el('div', 'ochart-grid');
  const workspaceEl = el('div', 'ochart-workspace');
  workspaceEl.appendChild(grid);
  const body = el('div', 'ochart-body');
  body.append(rail.element, workspaceEl);

  const rightPanel: RightPanelController = createRightPanel({
    onTab: (tab) => { rightTab = tab; refreshUI(); },
    onSelectSymbol: (symbol) => changeSymbol(activePane, symbol),
    onAddWatchlist: () => openSearch('watchlist'),
    onRemoveWatchlist: (key) => {
      doc = removeWatchlistEntry(doc, key);
      refreshUI();
      scheduleSave();
    },
    onSelectDrawing: (id) => { selectedDrawingId = id; refreshUI(); },
    onPropertiesDrawing: (id) => {
      selectedDrawingId = id;
      refreshUI();
      openDrawingProperties();
    },
    onDeleteDrawing: (id) => { selectedDrawingId = id; deleteSelectedDrawing(); },
    onToggleLockDrawing: (id) => { activeController()?.toggleDrawingLock(id); refreshUI(); scheduleSave(); },
    onToggleHiddenDrawing: (id) => { activeController()?.toggleDrawingHidden(id); refreshUI(); scheduleSave(); },
    onCloneDrawing: (id) => { activeController()?.cloneDrawing(id); refreshUI(); scheduleSave(); },
    onReorderDrawing: (id, direction: ZOrderDirection) => {
      activeController()?.reorderDrawing(id, direction);
      refreshUI();
      scheduleSave();
    },
  });
  body.appendChild(rightPanel.element);

  const statusBar: StatusBarController = createStatusBar();
  const bottomPanel: BottomPanelController = createBottomPanel({
    onCollapse: () => toggleBottomPanel(),
    onHeightChange: (height) => { bottomPanelHeight = height; updatePreferences({ bottomPanelHeight: height }); },
  });
  bottomPanel.setExpanded(showBottomPanel);
  bottomPanel.setHeight(bottomPanelHeight);
  const quarantineEl = el('div', 'ochart-quarantine-warning');
  quarantineEl.setAttribute('role', 'alert');
  quarantineEl.hidden = true;
  const quarantineText = el('span', 'ochart-quarantine-text');
  const quarantineDismiss = el('button', 'ochart-quarantine-dismiss', 'Dismiss');
  quarantineDismiss.type = 'button';
  quarantineDismiss.title = 'Dismiss workspace warnings';
  let quarantineDismissedCount = 0;
  quarantineDismiss.addEventListener('click', () => {
    quarantineDismissedCount = quarantineWarnings.length;
    quarantineEl.hidden = true;
  });
  quarantineEl.append(quarantineText, quarantineDismiss);
  const indicatorErrorEl = el('div', 'ochart-form-error');
  indicatorErrorEl.setAttribute('role', 'alert');
  indicatorErrorEl.hidden = true;
  const toastEl = el('div', 'ochart-toast');
  toastEl.hidden = true;
  const popovers = new PopoverLayer(shell);
  const dialogs = new DialogLayer(shell);
  shell.append(
    toolbar.element, body, bottomPanel.element, quarantineEl, statusBar.element, indicatorErrorEl,
    popovers.element, dialogs.element, toastEl,
  );

  function currentLayout() {
    return activeLayout(doc);
  }

  function paneState(index: number) {
    return currentLayout().panes[index];
  }

  function pushActivity(message: string): void {
    activity.push(`[${utcClock()}] ${message}`);
    if (activity.length > 40) activity = activity.slice(-40);
    updateBottomPanel();
  }

  function updateBottomPanel(): void {
    const state = paneState(activePane);
    bottomPanel.update({
      symbol: state?.symbol.symbol ?? '',
      venue: (state?.symbol.venue ?? 'DEMO').toUpperCase(),
      timeframe: state ? formatInterval(state.timeframe) : '',
      feed,
      ohlc: statusOhlc,
      activity,
    });
  }

  function applyPanelVisibility(): void {
    rightPanel.element.hidden = !showRightPanel;
    bottomPanel.setExpanded(showBottomPanel);
    bottomPanel.setHeight(bottomPanelHeight);
    applyGrid();
    refreshUI();
  }

  function updatePreferences(patch: Partial<WorkspacePreferences>): void {
    doc = { ...doc, preferences: { ...doc.preferences, ...patch } };
    scheduleSave();
  }

  function toggleRightPanel(): void {
    showRightPanel = !showRightPanel;
    updatePreferences({ showRightPanel });
    applyPanelVisibility();
  }

  function toggleBottomPanel(): void {
    showBottomPanel = !showBottomPanel;
    updatePreferences({ showBottomPanel });
    applyPanelVisibility();
  }

  function openMore(): void {
    openMoreMenu(popovers, toolbar.moreButton, {
      onFavourites: () => openFavouritesMenu(),
      onRange: () => openRangeMenu(),
      onImportExport: () => openFeaturePanel('import-export'),
      onAlerts: () => openFeaturePanel('alerts'),
      onReplay: () => openFeaturePanel('replay'),
      onToggleRightPanel: () => toggleRightPanel(),
      onToggleBottomPanel: () => toggleBottomPanel(),
      replayActive,
      showRightPanel,
      showBottomPanel,
      stayInDrawingMode: appearance.stayInDrawingMode === true,
      onToggleStayMode: () => toggleStayInDrawingMode(),
    });
  }

  function toast(message: string): void {
    toastEl.textContent = message;
    pushActivity(message);
    toastEl.hidden = false;
    if (toastTimer !== undefined) window.clearTimeout(toastTimer);
    toastTimer = window.setTimeout(() => { toastEl.hidden = true; }, 2600);
  }

  function activeController(): ChartController | undefined {
    return panes[activePane]?.controller;
  }

  function setIndicatorError(index: number, message: string): void {
    if (index !== activePane) return;
    indicatorError = message;
    indicatorErrorEl.textContent = message;
    indicatorErrorEl.hidden = message.length === 0;
  }

  function refreshWarnings(): void {
    const count = quarantineWarnings.length;
    // Dismissing hides the warnings seen so far; a fresh corruption event later in
    // the session raises the alert strip again instead of staying hidden.
    quarantineEl.hidden = count === 0 || count <= quarantineDismissedCount;
    if (quarantineEl.hidden) {
      if (count === 0) quarantineText.textContent = '';
      return;
    }
    // Bounded summary: the strip caps at two lines in CSS so it never covers
    // the status bar or spills outside the window at 1366x768.
    const first = quarantineWarnings[0] ?? '';
    quarantineText.textContent = count === 1
      ? first
      : `${count} workspace warnings — corrupt local files were quarantined; last valid state loaded. ${first}`;
  }

  function refreshStatus(): void {
    refreshCountdowns();
    statusBar.update({
      feed,
      ohlc: statusOhlc,
      clock: clockText,
      platform: window.ochart.platform,
      version: window.ochart.version,
      ...(appearance.displayTimezone === undefined ? {} : { displayTimezone: appearance.displayTimezone }),
      countdown: countdownText,
      countdownActive: countdownRunning,
      imported: panes[activePane]?.imported === true,
    });
    refreshWarnings();
    updateBottomPanel();
  }

  function refreshUI(): void {
    const layout = currentLayout();
    const state = paneState(activePane) ?? layout.panes[0];
    if (state) {
      updateToolbar(toolbar, {
        symbol: state.symbol.symbol,
        venue: state.symbol.venue,
        timeframe: formatInterval(state.timeframe),
        chartType: state.chartType,
        volume: state.volume,
        layoutName: layout.name,
        showRightPanel,
        showBottomPanel,
        replayActive,
      });
    }
    const drawings = state?.drawings ?? [];
    const runtime = panes[activePane];
    rail.update({
      activeTool,
      magnet,
      locked: drawings.length > 0 && drawings.every((item) => item.locked === true),
      hidden: drawings.length > 0 && drawings.every((item) => item.hidden === true),
      canUndo: runtime ? canUndo(runtime.history) : false,
      canRedo: runtime ? canRedo(runtime.history) : false,
      favorites: appearance.railFavorites ?? [],
      usage: appearance.railUsage ?? {},
      stayInDrawingMode: appearance.stayInDrawingMode === true,
    });
    rightPanel.update({
      activeTab: rightTab,
      watchlist: doc.watchlists[0] ?? DEFAULT_EMPTY_WATCHLIST,
      drawings,
      studies: state?.studies ?? [],
      selectedDrawingId,
      prices,
    });
    for (const paneRuntime of panes) {
      if (paneRuntime.importedEl) paneRuntime.importedEl.hidden = !paneRuntime.imported;
    }
    indicatorErrorEl.textContent = indicatorError;
    indicatorErrorEl.hidden = indicatorError.length === 0;
    refreshStatus();
  }

  async function persist(): Promise<boolean> {
    if (saveTimer !== undefined) {
      window.clearTimeout(saveTimer);
      saveTimer = undefined;
    }
    const run = (async () => {
      try {
        await window.ochart.saveWorkspace(doc);
        return true;
      } catch {
        toast('Workspace save failed');
        return false;
      }
    })();
    saveInFlight = run;
    void run.finally(() => {
      if (saveInFlight === run) saveInFlight = null;
    });
    return run;
  }

  /** Flushes a queued or in-flight debounced save before the page/window goes away. */
  function flushPendingSave(): Promise<boolean> {
    if (saveTimer !== undefined) return persist();
    if (saveInFlight !== null) return saveInFlight;
    return Promise.resolve(true);
  }

  function scheduleSave(): void {
    if (saveTimer !== undefined) window.clearTimeout(saveTimer);
    saveTimer = window.setTimeout(() => void persist(), 300);
  }

  const onPageHide = (): void => { void flushPendingSave(); };
  const onVisibilityChange = (): void => {
    if (document.visibilityState === 'hidden') void flushPendingSave();
  };
  const flushBeforeClose = (): Promise<boolean> => flushPendingSave();
  window.addEventListener('pagehide', onPageHide);
  document.addEventListener('visibilitychange', onVisibilityChange);
  window.__ochartFlushBeforeClose = flushBeforeClose;

  function updatePricesFromBars(index: number): void {
    const state = paneState(index);
    const runtime = panes[index];
    if (!state || !runtime) return;
    const quote = quoteFromBars(runtime.bars);
    if (!quote) return;
    prices.set(symbolKey(state.symbol), quote);
  }

  function indicatorApi(): (IndicatorService & Partial<IndicatorScriptApi>) | undefined {
    return deps.indicators as (IndicatorService & Partial<IndicatorScriptApi>) | undefined;
  }

  /** Computes every visible study with declared inputs/styles and routes `pane` studies to scaled lanes. */
  async function applyStudies(index: number, generation: number, barsOverride?: readonly Bar[]): Promise<void> {
    const runtime = panes[index];
    const state = paneState(index);
    const service = indicatorApi();
    if (!runtime || !state || !service) {
      if (runtime) {
        runtime.controller.setPlots([]);
        runtime.controller.setStudyPanes(null);
        runtime.studyPanes = null;
      }
      return;
    }
    const bars = barsOverride ?? runtime.bars;
    const plugins = service.listPlugins()
      .map((entry) => service.getPlugin?.(entry.id))
      .filter((plugin): plugin is IndicatorPlugin => plugin !== undefined);
    const byId = new Map<string, IndicatorPlugin | undefined>(
      state.studies.map((study) => [study.pluginId, service.getPlugin?.(study.pluginId)]),
    );
    const plotsByStudy = new Map<string, readonly Plot[]>();
    let firstError = '';
    for (const study of state.studies) {
      if (!study.visible) continue;
      const plugin = byId.get(study.pluginId);
      const config = plugin
        ? resolveIndicatorConfiguration(plugin, study.inputs, study.styles)
        : {
          inputs: study.inputs,
          styles: normalizeIndicatorStyles({ styles: [] }, study.styles),
          computeInputs: { ...study.inputs, ...styleInputsFromStyles(study.styles) },
        };
      try {
        const result = service.computeResult
          ? await service.computeResult(study.pluginId, bars, config.computeInputs)
          : { plots: await service.compute(study.pluginId, bars, config.computeInputs) };
        plotsByStudy.set(study.id, result.plots);
        if (result.error) {
          firstError ||= `${study.pluginId}: ${formatScriptError(toScriptError(result.error))}`;
        }
      } catch (error) {
        const detail = formatScriptError(toScriptError(error));
        firstError ||= `${study.pluginId}: ${detail}`;
      }
    }
    if (destroyed || loadGeneration.get(index) !== generation || panes[index] !== runtime) return;
    const layout = computeStudyPanes(state.studies, { plugins, plotsByStudy });
    runtime.studyPanes = layout.panes.length > 0 ? layout : null;
    runtime.controller.setPlots(layout.overlayPlots);
    runtime.controller.setStudyPanes(runtime.studyPanes);
    setIndicatorError(index, firstError);
  }

  /** Series key shared by the alerts dialog and closed-bar evaluation. */
  function activeSeries(index: number): AlertSeriesKey {
    const state = paneState(index);
    return {
      venue: (state?.symbol.venue ?? 'DEMO').toUpperCase(),
      symbol: (state?.symbol.symbol ?? 'BTCUSDT').toUpperCase(),
      timeframe: formatInterval(state?.timeframe ?? DEFAULT_TIMEFRAME),
    };
  }

  /** Evaluates only newly closed bars (forming bars are never passed to alert evaluation). */
  function evaluateClosedBars(index: number, bars: readonly Bar[]): void {
    const runtime = panes[index];
    if (!runtime) return;
    let cursor = runtime.lastClosedBarTime;
    // Binary-search the first bar after the cursor so hot live frames never iterate
    // the full closed-history array.
    let lo = 0;
    let hi = bars.length;
    while (lo < hi) {
      const mid = (lo + hi) >>> 1;
      if ((bars[mid] as Bar).time <= cursor) lo = mid + 1;
      else hi = mid;
    }
    const series = activeSeries(index);
    for (let i = lo; i < bars.length; i++) {
      const bar = bars[i] as Bar;
      if (bar.forming === true || bar.time <= cursor) continue;
      cursor = bar.time;
      void window.ochart.alertInvoke('alerts:evaluate', bar, series).catch(() => undefined);
    }
    runtime.lastClosedBarTime = cursor;
  }

  /** Replaces the active pane's bars with the revealed no-lookahead replay prefix. */
  function applyReplayView(): void {
    const index = activePane;
    const runtime = panes[index];
    if (!runtime || destroyed) return;
    if (replayScheduler === null) {
      runtime.controller.setBars(runtime.bars);
      if (index === activePane) statusOhlc = formatOhlc(runtime.bars[runtime.bars.length - 1]);
      void applyStudies(index, loadGeneration.get(index) ?? 0);
      return;
    }
    const view = replayScheduler.view(runtime.bars.filter((bar) => bar.forming !== true));
    const revealed = view.bars();
    runtime.controller.setBars(revealed);
    if (index === activePane) statusOhlc = formatOhlc(revealed[revealed.length - 1]);
    void applyStudies(index, loadGeneration.get(index) ?? 0, revealed);
    replayActive = true;
    refreshUI();
  }

  let tearingDownReplay = false;

  /** Tears down every replay resource and restores live bars/OHLC on any dismissal path. */
  function teardownReplay(): void {
    if (tearingDownReplay) return;
    tearingDownReplay = true;
    try {
      if (replayTimer !== undefined) {
        window.clearInterval(replayTimer);
        replayTimer = undefined;
      }
      replayScheduler = null;
      replayActive = false;
      featureMode = null;
      featurePanel = null;
      applyReplayView();
      refreshUI();
    } finally {
      tearingDownReplay = false;
    }
  }

  function stopReplay(): void {
    closeFeaturePanel();
  }

  /** Leaves imported-snapshot mode and reloads history plus the live subscription. */
  function resumeLivePane(index: number): void {
    const runtime = panes[index];
    if (!runtime || !runtime.imported) return;
    runtime.imported = false;
    if (runtime.importedEl) runtime.importedEl.hidden = true;
    void loadPaneData(index);
    toast('Live feed resumed');
  }

  async function loadPaneData(index: number): Promise<void> {
    const runtime = panes[index];
    const state = paneState(index);
    if (!runtime || !state) return;
    const generation = (loadGeneration.get(index) ?? 0) + 1;
    loadGeneration.set(index, generation);
    runtime.pendingCommit?.cancel();
    runtime.pendingCommit = null;
    latestReceivedAt = null;
    pendingReceivedAt = null;
    runtime.stopLive?.();
    runtime.stopLive = null;
    runtime.imported = false;
    if (runtime.importedEl) runtime.importedEl.hidden = true;
    // Drop the previous series immediately so the countdown and live commits never mix
    // bars from an old symbol/timeframe while the new history loads.
    runtime.bars = [];
    runtime.barSeriesKey = paneSeriesKey(index);
    let bars: readonly Bar[] = [];
    try {
      bars = await deps.data.loadHistory(state.symbol, state.timeframe);
      if (destroyed || loadGeneration.get(index) !== generation || panes[index] !== runtime) return;
      runtime.bars = [...bars];
      runtime.barSeriesKey = paneSeriesKey(index);
      runtime.controller.setBars(runtime.bars);
      const last = runtime.bars[runtime.bars.length - 1];
      runtime.lastClosedBarTime = last && last.forming !== true ? last.time : 0;
      updatePricesFromBars(index);
      if (replayScheduler === null && index === activePane) {
        statusOhlc = formatOhlc(runtime.bars[runtime.bars.length - 1]);
      }
      refreshUI();
    } catch {
      runtime.bars = [];
      runtime.barSeriesKey = paneSeriesKey(index);
      if (replayScheduler === null && index === activePane) statusOhlc = 'O —  H —  L —  C —';
      refreshUI();
    }
    if (destroyed || loadGeneration.get(index) !== generation) return;
    void applyStudies(index, generation);
    // Initial history emitted by startLive is REST data, not a socket message; drop any stale receipt.
    latestReceivedAt = null;
    pendingReceivedAt = null;
    const stepMs = timeframeMs(state.timeframe);
    const typicalStepMs = bars.length >= 2
      ? Math.max(1, (bars[bars.length - 1] as Bar).time - (bars[bars.length - 2] as Bar).time)
      : null;
    let structural = false;
    let appendedBuckets = 0;
    let latestBar: Bar | null = null;
    const coalescer = createFrameCoalescer(
      () => {
        const full = structural;
        const bar = latestBar;
        structural = false;
        appendedBuckets = 0;
        latestBar = null;
        commitLive(index, full, bar);
      },
      (callback) => window.requestAnimationFrame(callback),
      (handle) => window.cancelAnimationFrame(handle),
    );
    runtime.pendingCommit = coalescer;
    // Preloaded history is replayed synchronously by startLive; runtime.bars already
    // holds it and the controller was seeded above, so ignore that initial replay.
    let seeding = true;
    try {
      runtime.stopLive = deps.data.startLive(
        state.symbol,
        state.timeframe,
        (bar) => {
          if (destroyed || loadGeneration.get(index) !== generation || panes[index] !== runtime) return;
          if (seeding) return;
          const previousLast = runtime.bars[runtime.bars.length - 1];
          if (previousLast !== undefined && Number.isFinite(bar.time)) {
            const expectedStep = stepMs ?? (typicalStepMs !== null ? typicalStepMs * 1.5 : null);
            if (expectedStep !== null && bar.time > previousLast.time + expectedStep) structural = true;
          }
          const update = applyLiveBar(runtime.bars, bar, MAX_BARS);
          if (!update.changed) return;
          if (update.applied === 'appended') appendedBuckets++;
          if (update.trimmed > 0 || appendedBuckets > 1) structural = true;
          latestBar = bar;
          // Keep the freshest main-process receipt timestamp covered by this coalesced frame.
          if (latestReceivedAt !== null) {
            pendingReceivedAt = pendingReceivedAt === null
              ? latestReceivedAt
              : Math.max(pendingReceivedAt, latestReceivedAt);
          }
          coalescer.schedule();
        },
        (nextFeed, detail) => {
          if (destroyed) return;
          feed = nextFeed;
          if (detail !== undefined && detail.length > 0) pushActivity(`Feed ${nextFeed}: ${detail}`);
          refreshStatus();
        },
        bars,
      );
    } finally {
      seeding = false;
    }
  }

  /** Coalesced live commit: incremental tail update with full setBars fallback, plus one UI refresh per frame. */
  function commitLive(index: number, full: boolean, bar: Bar | null): void {
    const runtime = panes[index];
    if (!runtime || destroyed) return;
    if (replayScheduler === null) {
      if (full) runtime.controller.setBars(runtime.bars);
      else if (bar) runtime.controller.updateFormingBar(bar);
      else return;
      evaluateClosedBars(index, runtime.bars);
    }
    updatePricesFromBars(index);
    if (replayScheduler === null && index === activePane) {
      statusOhlc = formatOhlc(runtime.bars[runtime.bars.length - 1]);
    }
    rightPanel.updatePrices(prices);
    refreshStatus();
    const receivedAt = pendingReceivedAt;
    pendingReceivedAt = null;
    latestReceivedAt = null;
    if (receivedAt !== null) {
      const delta = epochNow() - receivedAt;
      if (delta >= 0 && delta < 60_000) window.ochartLatency.recordMessageToScreen(delta, runtime.bars.length);
    }
  }

  function updateStatusFromCrosshair(index: number, time: number | null): void {
    if (index !== activePane || time === null) return;
    const bars = panes[index]?.bars;
    if (!bars || bars.length === 0) return;
    // During replay, hover must never reveal bars beyond the replay cursor.
    const limit = replayScheduler === null
      ? bars.length
      : replayScheduler.view(bars.filter((bar) => bar.forming !== true)).len;
    let candidate: Bar | undefined;
    for (let i = limit - 1; i >= 0; i--) {
      const bar = bars[i];
      if (bar && bar.time <= time) {
        candidate = bar;
        break;
      }
    }
    statusOhlc = formatOhlc(candidate ?? bars[0]);
    refreshStatus();
  }

  function destroyPanes(): void {
    latestReceivedAt = null;
    pendingReceivedAt = null;
    for (const runtime of panes) {
      runtime.pendingCommit?.cancel();
      runtime.pendingCommit = null;
      runtime.stopLive?.();
      runtime.stopDrawings?.();
      runtime.stopToolComplete?.();
      runtime.contextMenu.destroy();
      runtime.controller.destroy();
      runtime.element.remove();
    }
    panes.length = 0;
  }

  function ensureSplitters(kind: LayoutKind): void {
    const axes = splitterAxes(kind);
    if (splitterKind === kind && grid.querySelectorAll('.ochart-splitter').length === axes.length) return;
    splitterKind = kind;
    for (const old of grid.querySelectorAll('.ochart-splitter')) old.remove();
    for (const axis of axes) {
      const element = el('div', `ochart-splitter ochart-splitter-${axis}`);
      element.setAttribute('role', 'separator');
      element.setAttribute('aria-orientation', axis === 'x' ? 'vertical' : 'horizontal');
      element.addEventListener('pointerdown', (event) => startSplitDrag(axis, event));
      grid.appendChild(element);
    }
  }

  function startSplitDrag(axis: SplitterAxis, event: PointerEvent): void {
    event.preventDefault();
    maximized = null;
    const gridRect = grid.getBoundingClientRect();
    const total = axis === 'x' ? gridRect.width : gridRect.height;
    const onMove = (move: PointerEvent): void => {
      const offset = axis === 'x' ? move.clientX - gridRect.left : move.clientY - gridRect.top;
      const ratio = splitFromPointer(offset, total);
      split = axis === 'x' ? { ...split, x: ratio } : { ...split, y: ratio };
      applyGrid();
    };
    const onUp = (): void => {
      window.removeEventListener('pointermove', onMove);
      window.removeEventListener('pointerup', onUp);
      layoutLinks = updateLayoutSplit(layoutLinks, currentLayout().id, axis, split[axis]);
      void saveLayoutLinkSettings(window.ochart, layoutLinks).catch(() => undefined);
    };
    window.addEventListener('pointermove', onMove);
    window.addEventListener('pointerup', onUp);
  }

  function applyGrid(): void {
    const layout = currentLayout();
    const width = grid.clientWidth;
    const height = grid.clientHeight;
    ensureSplitters(layout.kind);
    const rects = computePaneRects(width, height, layout.kind, split, maximized);
    for (const runtime of panes) {
      const rect = rects[runtime.index];
      if (!rect) continue;
      const visible = rect.width > 0 && rect.height > 0;
      runtime.element.style.display = visible ? '' : 'none';
      runtime.element.style.left = `${rect.x}px`;
      runtime.element.style.top = `${rect.y}px`;
      runtime.element.style.width = `${rect.width}px`;
      runtime.element.style.height = `${rect.height}px`;
      if (visible) runtime.controller.resize(rect.width, rect.height);
    }
    const splitEls = grid.querySelectorAll<HTMLElement>('.ochart-splitter');
    const splitterBoxes = maximized === null ? splitterRects(width, height, layout.kind, split) : [];
    splitEls.forEach((element, index) => {
      const box = splitterBoxes[index];
      if (!box) {
        element.hidden = true;
        return;
      }
      element.hidden = false;
      element.style.left = `${box.x}px`;
      element.style.top = `${box.y}px`;
      element.style.width = `${box.width}px`;
      element.style.height = `${box.height}px`;
    });
  }

  function rebuildPanes(): void {
    destroyPanes();
    const layout = currentLayout();
    if (activePane >= layout.panes.length) activePane = 0;
    if (maximized !== null && maximized >= layout.panes.length) maximized = null;
    layout.panes.forEach((state, index) => {
      const element = el('div', 'ochart-pane');
      element.dataset.paneIndex = String(index);
      const header = el('div', 'ochart-pane-header');
      const title = el('button', 'ochart-pane-title');
      title.type = 'button';
      title.textContent = `${state.symbol.symbol} · ${formatInterval(state.timeframe)}`;
      title.addEventListener('click', () => {
        activePane = index;
        refreshUI();
      });
      const countdownEl = el('span', 'ochart-pane-countdown', '—');
      countdownEl.title = 'Time to bar close';
      countdownEl.dataset.countdown = String(index);
      countdownEl.dataset.countdownActive = 'false';
      const importedEl = makeButton({
        className: 'ochart-pane-imported',
        label: 'IMPORTED',
        title: 'Imported snapshot — live feed paused. Click to resume live.',
        onClick: () => resumeLivePane(index),
      });
      importedEl.hidden = true;
      const actions = el('div', 'ochart-pane-actions');
      actions.append(importedEl, countdownEl);
      actions.appendChild(makeButton({
        className: 'ochart-icon-btn',
        iconName: maximized === index ? 'restore' : 'maximize',
        title: maximized === index ? 'Restore pane' : 'Maximize pane',
        onClick: () => {
          maximized = maximized === index ? null : index;
          rebuildPaneHeaders();
          applyGrid();
        },
      }));
      header.append(title, actions);
      const canvas = el('div', 'ochart-pane-canvas');
      element.append(header, canvas);
      grid.appendChild(element);

      const controller = deps.createChart();
      controller.attach(canvas);
      controller.setChartType(state.chartType);
      controller.setVolume(state.volume);
      controller.setPriceScale(state.priceScale);
      controller.setAppearance(appearance);
      controller.setMagnet(magnet);
      toolLifecycle(controller).setStayInDrawingMode?.(appearance.stayInDrawingMode === true);
      const stopToolComplete = toolLifecycle(controller).onToolComplete?.(() => {
        if (destroyed) return;
        if (appearance.stayInDrawingMode !== true) {
          activeTool = null;
          refreshUI();
        }
      }) ?? null;
      controller.setDrawings(state.drawings);
      controller.setCrosshairSync((time, price) => {
        if (currentLayout().syncCrosshair) {
          for (const other of panes) {
            if (other.index !== index) other.controller.syncCrosshair(time, price);
          }
        }
      });
      controller.setLocalHoverListener((time) => updateStatusFromCrosshair(index, time));
      const contextMenu = createChartContextMenu(popovers, canvas, contextMenuCallbacks(index));
      const runtime: PaneRuntime = {
        index, element, controller, bars: [],
        history: createDrawingHistory(state.drawings),
        historyAction: null,
        pendingCommit: null,
        stopLive: null,
        stopDrawings: null,
        stopToolComplete,
        contextMenu,
        studyPanes: null,
        lastClosedBarTime: 0,
        barSeriesKey: '',
        countdownEl,
        imported: false,
        importedEl,
      };
      const stopDrawings = controller.onDrawingsChanged((drawings) => {
        if (destroyed) return;
        doc = updatePane(doc, index, (pane) => ({ ...pane, drawings: [...drawings] }));
        if (runtime.historyAction === null) {
          runtime.history = recordDrawingChange(runtime.history, drawings);
        }
        if (index === activePane && selectedDrawingId && !drawings.some((item) => item.id === selectedDrawingId)) {
          selectedDrawingId = null;
        }
        refreshUI();
        scheduleSave();
      });
      runtime.stopDrawings = stopDrawings;
      canvas.addEventListener('pointerdown', () => {
        if (activePane !== index) {
          activePane = index;
          refreshUI();
        }
      });
      panes.push(runtime);
      void loadPaneData(index);
    });
    rebuildPaneHeaders();
    applyGrid();
  }

  function rebuildPaneHeaders(): void {
    const layout = currentLayout();
    panes.forEach((runtime, index) => {
      const state = layout.panes[index];
      if (!state) return;
      const title = runtime.element.querySelector('.ochart-pane-title');
      if (title) title.textContent = `${state.symbol.symbol} · ${formatInterval(state.timeframe)}`;
      const maxButton = runtime.element.querySelector<HTMLButtonElement>('.ochart-icon-btn');
      if (maxButton) {
        maxButton.innerHTML = icon(maximized === index ? 'restore' : 'maximize');
        maxButton.title = maximized === index ? 'Restore pane' : 'Maximize pane';
      }
    });
  }

  function updateLayoutOfActive(update: (layout: ChartLayout) => ChartLayout): void {
    doc = {
      ...doc,
      layouts: doc.layouts.map((layout) =>
        layout.id === doc.activeLayoutId ? update(layout) : layout),
    };
  }

  function changeSymbol(index: number, symbol: SymbolInfo): void {
    // Snapshot full venue+symbol identity before applying link policy; reload only panes
    // whose identity actually changed (never a same-symbol/different-venue collision).
    const before = currentLayout().panes.map((pane) => pane.symbol);
    const sourceId = paneState(index)?.id;
    if (sourceId !== undefined) {
      updateLayoutOfActive((layout) => applyLinkedSymbol(layout, sourceId, symbol, layoutLinks));
    } else {
      doc = updatePane(doc, index, (pane) => ({ ...pane, symbol }));
    }
    if (index === activePane) selectedDrawingId = null;
    rebuildPaneHeaders();
    refreshUI();
    scheduleSave();
    const nextPanes = currentLayout().panes;
    for (let paneIndex = 0; paneIndex < nextPanes.length; paneIndex++) {
      const previous = before[paneIndex];
      const current = nextPanes[paneIndex]?.symbol;
      const wasImported = panes[paneIndex]?.imported === true;
      if (!previous || !current || (symbolKey(previous) === symbolKey(current) && !wasImported)) continue;
      void loadPaneData(paneIndex);
    }
  }

  function changeTimeframe(index: number, timeframe: AnyTimeframe): void {
    const before = currentLayout().panes.map((pane) => pane.timeframe);
    const sourceId = paneState(index)?.id;
    if (sourceId !== undefined) {
      updateLayoutOfActive((layout) => applyLinkedTimeframe(layout, sourceId, timeframe, layoutLinks));
    } else {
      doc = updatePane(doc, index, (pane) => ({ ...pane, timeframe }));
    }
    rebuildPaneHeaders();
    refreshUI();
    scheduleSave();
    const nextPanes = currentLayout().panes;
    for (let paneIndex = 0; paneIndex < nextPanes.length; paneIndex++) {
      const previous = before[paneIndex];
      const current = nextPanes[paneIndex]?.timeframe;
      const wasImported = panes[paneIndex]?.imported === true;
      if (!previous || !current || (sameTimeframe(previous, current) && !wasImported)) continue;
      void loadPaneData(paneIndex);
    }
  }

  function changeChartType(index: number, chartType: ChartType): void {
    doc = updatePane(doc, index, (pane) => ({ ...pane, chartType }));
    panes[index]?.controller.setChartType(chartType);
    refreshUI();
    scheduleSave();
  }

  function toggleVolume(index: number): void {
    const state = paneState(index);
    if (!state) return;
    const volume = !state.volume;
    doc = updatePane(doc, index, (pane) => ({ ...pane, volume }));
    panes[index]?.controller.setVolume(volume);
    refreshUI();
    scheduleSave();
  }

  function changeLayout(kind: LayoutKind): void {
    doc = setLayoutKind(doc, kind);
    maximized = null;
    selectedDrawingId = null;
    rebuildPanes();
    refreshUI();
    scheduleSave();
  }

  function activateLayout(layoutId: string): void {
    if (!doc.layouts.some((layout) => layout.id === layoutId)) return;
    doc = { ...doc, activeLayoutId: layoutId };
    maximized = null;
    selectedDrawingId = null;
    rebuildPanes();
    refreshUI();
    scheduleSave();
  }

  function saveAsLayout(name: string): void {
    const active = currentLayout();
    const id = `layout-${Date.now().toString(36)}`;
    const copy = { ...active, id, name, panes: active.panes.map((pane) => ({ ...pane })) };
    doc = { ...doc, activeLayoutId: id, layouts: [...doc.layouts, copy] };
    refreshUI();
    scheduleSave();
    toast(`Saved layout “${name}”`);
  }

  function setActiveTool(tool: string | null): void {
    activeTool = tool;
    panes[activePane]?.controller.setActiveTool(tool);
    refreshUI();
  }

  function toggleDrawingsFlag(key: 'locked' | 'hidden'): void {
    const state = paneState(activePane);
    const runtime = panes[activePane];
    if (!state || !runtime || state.drawings.length === 0) return;
    const allFlagged = state.drawings.every((item) => item[key] === true);
    const nextValue = !allFlagged;
    for (const item of state.drawings) {
      if ((item[key] === true) === nextValue) continue;
      runtime.controller.mutateDrawing(item.id,
        key === 'locked' ? { locked: nextValue } : { hidden: nextValue });
    }
    refreshUI();
    scheduleSave();
  }

  function undo(): void {
    const runtime = panes[activePane];
    if (!runtime || !canUndo(runtime.history)) return;
    const before = [...runtime.controller.getDrawings()];
    runtime.historyAction = 'undo';
    try {
      runtime.controller.undo();
    } finally {
      runtime.historyAction = null;
    }
    const after = [...runtime.controller.getDrawings()];
    if (!sameDrawings(before, after)) {
      const stepped = stepUndo(runtime.history);
      runtime.history = sameDrawings(stepped.present, after)
        ? stepped
        : createDrawingHistory(after);
      refreshUI();
      scheduleSave();
    }
  }

  function redo(): void {
    const runtime = panes[activePane];
    if (!runtime || !canRedo(runtime.history)) return;
    const before = [...runtime.controller.getDrawings()];
    runtime.historyAction = 'redo';
    try {
      runtime.controller.redo();
    } finally {
      runtime.historyAction = null;
    }
    const after = [...runtime.controller.getDrawings()];
    if (!sameDrawings(before, after)) {
      const stepped = stepRedo(runtime.history);
      runtime.history = sameDrawings(stepped.present, after)
        ? stepped
        : createDrawingHistory(after);
      refreshUI();
      scheduleSave();
    }
  }

  function deleteSelectedDrawing(id?: string): void {
    const runtime = panes[activePane];
    const target = id ?? selectedDrawingId;
    if (!runtime || !target) return;
    if (!runtime.controller.removeDrawing(target)) {
      toast('Drawing is locked');
      return;
    }
    if (selectedDrawingId === target) selectedDrawingId = null;
    refreshUI();
    scheduleSave();
  }

  function openDrawingProperties(): void {
    const state = paneState(activePane);
    const runtime = panes[activePane];
    if (!state || !runtime) return;
    const drawing = state.drawings.find((item) => item.id === selectedDrawingId);
    openDrawingPropertiesDialog(
      dialogs,
      drawing?.tool ?? 'drawing',
      drawing?.style ?? defaultDrawingStyle,
      (style) => {
        defaultDrawingStyle = style;
        if (drawing) runtime.controller.mutateDrawing(drawing.id, { style });
        refreshUI();
        scheduleSave();
      },
      () => deleteSelectedDrawing(),
      drawing === undefined ? undefined : {
        anchors: drawing.anchors,
        ...(drawing.locked === undefined ? {} : { locked: drawing.locked }),
        ...(drawing.hidden === undefined ? {} : { hidden: drawing.hidden }),
        ...(drawing.zIndex === undefined ? {} : { zIndex: drawing.zIndex }),
        onApplyPatch: (patch) => {
          runtime.controller.mutateDrawing(drawing.id, patch);
          refreshUI();
          scheduleSave();
        },
        onToggleLock: () => {
          runtime.controller.toggleDrawingLock(drawing.id);
          refreshUI();
          scheduleSave();
        },
        onToggleHidden: () => {
          runtime.controller.toggleDrawingHidden(drawing.id);
          refreshUI();
          scheduleSave();
        },
        onClone: () => {
          runtime.controller.cloneDrawing(drawing.id);
          refreshUI();
          scheduleSave();
        },
        onReorder: (direction) => {
          runtime.controller.reorderDrawing(drawing.id, direction);
          refreshUI();
          scheduleSave();
        },
      },
    );
  }

  function paneSeriesKey(index: number): string {
    const state = paneState(index);
    if (!state) return '';
    return `${symbolKey(state.symbol)}|${formatInterval(state.timeframe)}`;
  }

  function persistAppearanceFile(): void {
    void window.ochart.writeWorkspaceFile('appearance.json', JSON.stringify(appearance)).catch(() => undefined);
  }

  /** Records one tool activation so flyouts surface most-used tools first. */
  function recordToolUsage(toolId: string): void {
    appearance = { ...appearance, railUsage: recordRailUsage(appearance.railUsage ?? {}, toolId) };
    persistAppearanceFile();
    refreshUI();
  }

  function toggleRailFavoritePreference(id: string): void {
    const current = normalizeRailFavorites(appearance.railFavorites ?? []);
    const next = toggleRailFavorite(current, id);
    if (next.length === current.length && !current.includes(id)) {
      toast(`Favourites are full (${RAIL_MAX_FAVORITES} pinned max) — unpin one first`);
      return;
    }
    appearance = { ...appearance, railFavorites: next };
    persistAppearanceFile();
    refreshUI();
    toast(next.includes(id) ? 'Pinned to rail favourites' : 'Unpinned from rail favourites');
  }

  function toggleStayInDrawingMode(): void {
    const enabled = !(appearance.stayInDrawingMode === true);
    applyAppearance({ ...appearance, stayInDrawingMode: enabled });
    toast(enabled ? 'Stay in drawing mode on' : 'Stay in drawing mode off');
  }

  /**
   * Recomputes the forming-bar countdown for every pane header and the active pane's
   * status-bar chip. Inactive (dash) for closed bars, count-based timeframes, replay
   * mode and while a symbol/timeframe switch is still loading.
   */
  function refreshCountdowns(): void {
    let activeLabel = '—';
    let activeRunning = false;
    const now = Date.now();
    const second = Math.floor(now / 1000);
    for (const runtime of panes) {
      const state = paneState(runtime.index);
      const seriesKey = state ? paneSeriesKey(runtime.index) : '';
      let active = false;
      let label = '—';
      if (state && replayScheduler === null && !runtime.imported && runtime.barSeriesKey === seriesKey) {
        const last = runtime.bars[runtime.bars.length - 1];
        const barTime = last?.time ?? -1;
        let cached = countdownCache.get(runtime.index);
        if (!cached || cached.key !== seriesKey || cached.barTime !== barTime || cached.second !== second) {
          const display = countdownDisplay(last, state.timeframe, now);
          cached = { key: seriesKey, barTime, second, active: display.active, label: display.label };
          countdownCache.set(runtime.index, cached);
        }
        active = cached.active;
        label = cached.label;
      } else {
        countdownCache.delete(runtime.index);
      }
      const labelEl = runtime.countdownEl;
      if (labelEl) {
        if (labelEl.textContent !== label) labelEl.textContent = label;
        const activeText = String(active);
        if (labelEl.dataset.countdownActive !== activeText) labelEl.dataset.countdownActive = activeText;
        if (labelEl.classList.contains('is-active') !== active) labelEl.classList.toggle('is-active', active);
        const title = active
          ? `Time to bar close: ${label}`
          : 'Bar countdown inactive (no forming bar or count-based timeframe)';
        if (labelEl.title !== title) labelEl.title = title;
      }
      if (runtime.index === activePane) {
        activeLabel = label;
        activeRunning = active;
      }
    }
    countdownText = activeLabel;
    countdownRunning = activeRunning;
  }

  function applyAppearance(next: ChartAppearance): void {
    appearance = next;
    for (const [key, value] of Object.entries(appearanceToCssVars(next))) {
      shell.style.setProperty(key, value);
    }
    const scale: PriceScale = {
      mode: next.scaleMode,
      auto: next.autoScale,
      invert: next.invertScale,
    };
    if (paneState(activePane)) {
      doc = updatePane(doc, activePane, (pane) => ({ ...pane, priceScale: scale }));
    }
    if (next.magnetMode !== undefined) magnet = next.magnetMode;
    const theme = chartThemeFromColors(next);
    for (const runtime of panes) {
      runtime.controller.setTheme(theme);
      runtime.controller.setAppearance(next);
      runtime.controller.setPriceScale(scale);
      runtime.controller.setMagnet(magnet);
      toolLifecycle(runtime.controller).setStayInDrawingMode?.(next.stayInDrawingMode === true);
    }
    // The active layout's syncCrosshair is the source of truth; appearance only overrides
    // it when explicitly supplied (Settings dialog), and setSyncCrosshair keeps both in sync.
    setSyncCrosshair(next.syncCrosshair ?? currentLayout().syncCrosshair, false);
    refreshUI();
    scheduleSave();
    persistAppearanceFile();
  }

  function setSyncCrosshair(enabled: boolean, persist = true): void {
    doc = {
      ...doc,
      layouts: doc.layouts.map((layout) =>
        layout.id === doc.activeLayoutId ? { ...layout, syncCrosshair: enabled } : layout),
    };
    appearance = { ...appearance, syncCrosshair: enabled };
    for (const runtime of panes) runtime.controller.setSyncCrosshair(enabled);
    shell.style.setProperty('--sync-crosshair', enabled ? '1' : '0');
    refreshUI();
    if (persist) {
      scheduleSave();
      void window.ochart.writeWorkspaceFile('appearance.json', JSON.stringify(appearance)).catch(() => undefined);
    }
  }

  function setMagnet(mode: MagnetMode): void {
    magnet = mode;
    appearance = {
      ...appearance,
      magnetMode: mode,
      magnetStrength: mode === 'off' ? 'weak' : mode,
    };
    for (const [key, value] of Object.entries(appearanceToCssVars(appearance))) {
      shell.style.setProperty(key, value);
    }
    for (const runtime of panes) {
      runtime.controller.setAppearance(appearance);
      runtime.controller.setMagnet(mode);
    }
    refreshUI();
    persistAppearanceFile();
  }

  function contextMenuCallbacks(index: number): ChartContextMenuCallbacks {
    // Resolve the pane lazily: this callback object is built before panes[index] is pushed.
    const controller = (): ChartController | undefined => panes[index]?.controller;
    const state = paneState(index);
    return {
      hitTest: (x, y) => panes[index]?.controller.hitTestAt(x, y) ?? null,
      getState: (): ChartContextMenuState => ({
        chartType: state?.chartType ?? 'candles',
        showGrid: appearance.showGrid,
        crosshairMode: appearance.crosshairMode,
        syncCrosshair: currentLayout().syncCrosshair,
        displayTimezone: appearance.displayTimezone ?? 'UTC',
        barSpacing: controller()?.getBarSpacing() ?? appearance.barSpacing ?? DEFAULT_BAR_SPACING,
        // Context menu has Weak/Strong checkboxes only: read the live magnet state,
        // treating 'off' as the unchecked weak group instead of a stale appearance value.
        magnetStrength: magnet === 'off' ? 'weak' : magnet,
        ...(state === undefined ? {} : { volume: state.volume }),
        drawingId: selectedDrawingId,
      }),
      onChartType: (type) => changeChartType(index, type as ChartType),
      onToggleGrid: () => applyAppearance({ ...appearance, showGrid: !appearance.showGrid }),
      onToggleCrosshairMagnet: () => applyAppearance({
        ...appearance,
        crosshairMode: appearance.crosshairMode === 'magnet' ? 'normal' : 'magnet',
      }),
      onMagnetStrength: (mode) => setMagnet(mode),
      onToggleSyncCrosshair: () => setSyncCrosshair(!currentLayout().syncCrosshair),
      onToggleVolume: () => toggleVolume(index),
      onDisplayTimezone: (zone) => applyAppearance({ ...appearance, displayTimezone: zone }),
      onBarSpacing: (spacing) => {
        const next = clampBarSpacing(spacing);
        applyAppearance({ ...appearance, barSpacing: next });
        for (const paneRuntime of panes) paneRuntime.controller.setBarSpacing(next);
      },
      onAutoScale: () => {
        const current = paneState(index);
        if (!current) return;
        const scale: PriceScale = { ...current.priceScale, auto: true };
        doc = updatePane(doc, index, (pane) => ({ ...pane, priceScale: scale }));
        controller()?.setPriceScale(scale);
        scheduleSave();
      },
      onResetPriceScale: () => controller()?.resetPriceScale(),
      onResetTimeScale: () => controller()?.resetTimeScale(),
      onAddDrawing: () => {
        rightTab = 'objects';
        refreshUI();
        toast('Select a drawing tool in the left rail');
      },
      onDrawingProperties: (id) => {
        activePane = index;
        selectedDrawingId = id;
        rightTab = 'objects';
        refreshUI();
        openDrawingProperties();
      },
      onDuplicateDrawing: (id) => {
        controller()?.cloneDrawing(id);
        refreshUI();
        scheduleSave();
      },
      onToggleDrawingLock: (id) => {
        controller()?.toggleDrawingLock(id);
        refreshUI();
        scheduleSave();
      },
      onToggleDrawingHidden: (id) => {
        controller()?.toggleDrawingHidden(id);
        refreshUI();
        scheduleSave();
      },
      onDeleteDrawing: (id) => {
        activePane = index;
        deleteSelectedDrawing(id);
      },
      onAddStudy: () => {
        activePane = index;
        openIndicators();
      },
      onEditStudy: (id) => {
        activePane = index;
        editStudy(index, id);
      },
      onToggleStudy: (id) => toggleStudy(index, id),
      onRemoveStudy: (id) => removeStudy(index, id),
    };
  }

  function loadAppearance(): void {
    void window.ochart.readWorkspaceFile('appearance.json').then((text) => {
      if (destroyed) return;
      try {
        const parsed = validateAppearance(JSON.parse(text) as unknown);
        if (parsed) {
          // Layout syncCrosshair wins on startup; magnetMode (including 'off') is restored.
          applyAppearance({ ...parsed, syncCrosshair: currentLayout().syncCrosshair });
          // magnetMode is explicit; legacy magnetStrength alone must not enable snapping.
          setMagnet(parsed.magnetMode ?? 'off');
        }
      } catch {
        // Corrupt appearance settings fall back to the built-in dark palette.
      }
    }).catch(() => undefined);
  }

  /** Restores layout, chart style and panel visibility to workspace defaults (watchlists kept). */
  function resetPersonalization(): void {
    const base = createDefaultWorkspace();
    doc = { ...base, watchlists: doc.watchlists };
    split = { ...DEFAULT_SPLIT };
    maximized = null;
    activePane = 0;
    activeTool = null;
    selectedDrawingId = null;
    showRightPanel = base.preferences.showRightPanel ?? true;
    showBottomPanel = base.preferences.showBottomPanel ?? false;
    bottomPanelHeight = base.preferences.bottomPanelHeight ?? 180;
    defaultDrawingStyle = DEFAULT_DRAWING_STYLE;
    rebuildPanes();
    applyPanelVisibility();
    void persist();
    toast('Workspace reset to defaults');
  }

  function openSettings(): void {
    openSettingsDialog(dialogs, appearance, applyAppearance, resetPersonalization);
  }

  function addToWatchlist(symbol: SymbolInfo): void {
    const key = symbolKey(symbol);
    const existing = doc.watchlists[0];
    if (existing?.entries.some((entry) => symbolKey(entry.symbol) === key)) {
      toast(`${symbol.symbol} is already in the watchlist`);
      return;
    }
    const entry = { symbol };
    doc = existing
      ? {
          ...doc,
          watchlists: doc.watchlists.map((list, index) =>
            index === 0 ? { ...list, entries: [...list.entries, entry] } : list),
        }
      : { ...doc, watchlists: [{ id: 'watchlist-default', name: 'Watchlist', entries: [entry] }] };
    rightTab = 'watchlist';
    refreshUI();
    scheduleSave();
  }

  function openSearch(mode: 'pane' | 'watchlist'): void {
    openSymbolSearch(popovers, {
      anchor: mode === 'pane' ? toolbar.symbolButton : null,
      catalog,
      onFilter: async (query) => {
        const found = await deps.data.searchSymbols(query, 40);
        if (!destroyed) catalog = mergeCatalog(found, DEFAULT_CATALOG);
        return catalog;
      },
      onSelect: (symbol) => {
        if (mode === 'pane') changeSymbol(activePane, symbol);
        else addToWatchlist(symbol);
      },
    });
  }

  function toggleStudy(index: number, studyId: string): void {
    doc = updatePane(doc, index, (pane) => ({
      ...pane,
      studies: pane.studies.map((study) =>
        study.id === studyId ? { ...study, visible: !study.visible } : study),
    }));
    void applyStudies(index, loadGeneration.get(index) ?? 0);
    refreshUI();
    scheduleSave();
  }

  function removeStudy(index: number, studyId: string): void {
    doc = updatePane(doc, index, (pane) => ({
      ...pane,
      studies: pane.studies.filter((study) => study.id !== studyId),
    }));
    void applyStudies(index, loadGeneration.get(index) ?? 0);
    refreshUI();
    scheduleSave();
  }

  function editStudy(index: number, studyId: string): void {
    const service = indicatorApi();
    const study = paneState(index)?.studies.find((item) => item.id === studyId);
    const plugin = study === undefined ? undefined : service?.getPlugin?.(study.pluginId);
    if (!study || !plugin) {
      toast('Indicator metadata unavailable for editing');
      return;
    }
    openIndicatorSettingsDialog(
      dialogs,
      plugin,
      { ...study.inputs, ...styleInputsFromStyles(study.styles) },
      (inputs: IndicatorInputs, styles: IndicatorStyles) => {
        const resolved = resolveIndicatorConfiguration(plugin, inputs, styles);
        doc = updatePane(doc, index, (pane) => ({
          ...pane,
          studies: pane.studies.map((item) => item.id === studyId
            ? { ...item, inputs: resolved.inputs, styles: resolved.styles } : item),
        }));
        void applyStudies(index, loadGeneration.get(index) ?? 0);
        refreshUI();
        scheduleSave();
      },
    );
  }

  function scriptLanguageFromId(id: string): ScriptLanguage {
    if (id.startsWith('script-typescript-')) return 'typescript';
    if (id.startsWith('pine-')) return 'pine';
    if (id.startsWith('python-')) return 'python';
    return 'javascript';
  }

  async function addStudy(
    pluginId: string,
    inputs: IndicatorInputs,
    styles: IndicatorStyles,
  ): Promise<string | null> {
    const service = indicatorApi();
    if (!service) return 'Indicator service unavailable.';
    const runtime = panes[activePane];
    if (!runtime) return 'No active chart.';
    const plugin = service.getPlugin?.(pluginId);
    const resolved = plugin
      ? resolveIndicatorConfiguration(plugin, inputs, styles)
      : {
        inputs,
        styles: normalizeIndicatorStyles({ styles: [] }, styles),
        computeInputs: { ...inputs, ...styleInputsFromStyles(styles) },
      };
    try {
      const result = service.computeResult
        ? await service.computeResult(pluginId, runtime.bars, resolved.computeInputs)
        : { plots: await service.compute(pluginId, runtime.bars, resolved.computeInputs) };
      if (result.error) return formatScriptError(toScriptError(result.error));
      const study: StudyInstance = {
        id: `study-${Date.now().toString(36)}-${Math.random().toString(36).slice(2, 7)}`,
        pluginId,
        pane: plugin?.pane === 'pane' ? 1 : 'overlay',
        inputs: resolved.inputs,
        styles: resolved.styles,
        visible: true,
      };
      doc = updatePane(doc, activePane, (pane) => ({ ...pane, studies: [...pane.studies, study] }));
      void applyStudies(activePane, loadGeneration.get(activePane) ?? 0);
      refreshUI();
      scheduleSave();
      return null;
    } catch (error) {
      return formatScriptError(toScriptError(error));
    }
  }

  /** Recomputes plots in every active-layout pane that uses `pluginId`. */
  function recomputeScriptPanes(pluginId: string): void {
    const layout = currentLayout();
    for (let index = 0; index < layout.panes.length; index++) {
      if (layout.panes[index]?.studies.some((study) => study.pluginId === pluginId)) {
        void applyStudies(index, loadGeneration.get(index) ?? 0);
      }
    }
  }

  /** Rewrites all study references to a script across every layout, avoiding dangling IDs. */
  function rewriteScriptStudies(oldId: string, newId: string): void {
    doc = {
      ...doc,
      layouts: doc.layouts.map((layout) => ({
        ...layout,
        panes: layout.panes.map((pane) => ({
          ...pane,
          studies: pane.studies.some((study) => study.pluginId === oldId)
            ? pane.studies.map((study) => study.pluginId === oldId ? { ...study, pluginId: newId } : study)
            : pane.studies,
        })),
      })),
    };
    recomputeScriptPanes(newId);
  }
  function openScriptSourceDialog(study: StudyInstance): void {
    const service = indicatorApi();
    const source = service?.getScriptSource?.(study.pluginId);
    if (!service || source === undefined) {
      toast('Script source is not available for this study');
      return;
    }
    const body = el('div', 'ochart-dialog-body');
    const area = el('textarea', 'ochart-code-area');
    area.rows = 12;
    area.spellcheck = false;
    area.value = source;
    area.setAttribute('aria-label', 'Script source');
    const error = el('div', 'ochart-form-error');
    error.setAttribute('role', 'alert');
    const save = makeButton({
      className: 'ochart-btn ochart-btn-primary',
      label: 'Save & recompile',
      title: 'Save and recompile source',
      onClick: () => {
        const next = area.value.trim();
        if (next.length === 0) {
          error.textContent = 'Enter script source first.';
          return;
        }
        void (async () => {
          try {
            const result = await service.registerScript(next, scriptLanguageFromId(study.pluginId));
            if (result.error) {
              error.textContent = result.error;
              return;
            }
            if (!result.id) {
              error.textContent = 'Script compilation produced no module.';
              return;
            }
            const nextId = result.id;
            const previousId = study.pluginId;
            // Replace references in every pane/layout atomically so no dangling old ID remains.
            rewriteScriptStudies(previousId, nextId);
            await service.persistScript?.(nextId, window.ochart);
            // Editing source changes the deterministic ID; drop the superseded record so the
            // manifest and picker do not keep an orphaned copy of the old script.
            if (nextId !== previousId) await service.deleteScript?.(previousId, window.ochart);
            refreshUI();
            scheduleSave();
            handle.close();
          } catch (failure) {
            error.textContent = formatScriptError(toScriptError(failure));
          }
        })();
      },
    });
    const footer = el('div', 'ochart-dialog-footer');
    footer.appendChild(save);
    body.append(area, error, footer);
    const handle = dialogs.open('Edit script source', body, true);
  }

  async function deleteScriptForStudy(study: StudyInstance): Promise<void> {
    const service = indicatorApi();
    if (!service?.deleteScript) {
      toast('Script deletion unavailable');
      return;
    }
    const oldId = study.pluginId;
    const result = await service.deleteScript(oldId, window.ochart);
    if (!result.ok) {
      toast(result.error ?? 'Script deletion failed');
      return;
    }
    const affected = new Set<number>();
    currentLayout().panes.forEach((pane, index) => {
      if (pane.studies.some((item) => item.pluginId === oldId)) affected.add(index);
    });
    doc = {
      ...doc,
      layouts: doc.layouts.map((layout) => ({
        ...layout,
        panes: layout.panes.map((pane) => ({
          ...pane,
          studies: pane.studies.filter((item) => item.pluginId !== oldId),
        })),
      })),
    };
    for (const index of affected) void applyStudies(index, loadGeneration.get(index) ?? 0);
    refreshUI();
    scheduleSave();
    toast('Script deleted');
  }

  async function recompileScript(study: StudyInstance): Promise<void> {
    const service = indicatorApi();
    const source = service?.getScriptSource?.(study.pluginId);
    if (!service || source === undefined || !service.registerScript) {
      toast('Script recompilation unavailable');
      return;
    }
    const result = await service.registerScript(source, scriptLanguageFromId(study.pluginId));
    if (result.error) {
      toast(result.error);
      setIndicatorError(activePane, result.error);
      return;
    }
    const previousId = study.pluginId;
    if (result.id && result.id !== previousId) rewriteScriptStudies(previousId, result.id);
    await service.persistScript?.(result.id ?? previousId, window.ochart);
    if (result.id && result.id !== previousId) {
      await service.deleteScript?.(previousId, window.ochart);
    } else {
      recomputeScriptPanes(previousId);
    }
    toast('Script recompiled');
  }

  function openIndicators(): void {
    const service = indicatorApi();
    openIndicatorDialog(dialogs, {
      plugins: service?.listPlugins() ?? [],
      activeStudies: paneState(activePane)?.studies ?? [],
      getActiveStudies: () => paneState(activePane)?.studies ?? [],
      getPlugin: (id) => service?.getPlugin?.(id),
      onAddStudy: (pluginId, inputs, styles) => addStudy(pluginId, inputs, styles),
      onToggleStudy: (studyId) => toggleStudy(activePane, studyId),
      onRemoveStudy: (studyId) => removeStudy(activePane, studyId),
      onEditStudy: (studyId) => editStudy(activePane, studyId),
      onEditScriptSource: (study) => openScriptSourceDialog(study),
      onDeleteScript: (study) => deleteScriptForStudy(study),
      onRecompileScript: (study) => recompileScript(study),
      onRegisterScript: async (source, language, name) => {
        if (!service) return 'Script runtime unavailable.';
        try {
          const result = await service.registerScript(source, language, name);
          if (result.error) return result.error;
          if (!result.id) return 'Script compilation produced no module.';
          await service.persistScript?.(result.id, window.ochart);
          return addStudy(result.id, {}, {});
        } catch (error) {
          return formatScriptError(toScriptError(error));
        }
      },
    });
  }

  function handleAction(action: ShortcutAction): void {
    switch (action) {
      case 'escape':
        if (popovers.hasOpen || dialogs.hasOpen) {
          popovers.closeAll();
          dialogs.closeAll();
        } else {
          setActiveTool(null);
        }
        return;
      case 'symbol-search': openSearch('pane'); return;
      case 'save-layout':
        void persist().then((ok) => { if (ok) toast('Layout saved'); });
        return;
      case 'undo': undo(); return;
      case 'redo': redo(); return;
      case 'delete': deleteSelectedDrawing(); return;
      case 'indicators': openIndicators(); return;
      case 'settings': openSettings(); return;
      case 'add-watchlist': addToWatchlist(paneState(activePane)?.symbol ?? DEFAULT_SYMBOL); return;
      case 'magnet': {
        const next = MAGNET_MODES[(MAGNET_MODES.indexOf(magnet) + 1) % MAGNET_MODES.length] ?? 'off';
        setMagnet(next);
        toast(`Magnet: ${next}`);
        return;
      }
      case 'lock-drawings': toggleDrawingsFlag('locked'); return;
      case 'hide-drawings': toggleDrawingsFlag('hidden'); return;
      case 'reset-scales':
        for (const runtime of panes) runtime.controller.resetScales();
        toast('Scales reset');
        return;
      case 'toggle-grid':
        applyAppearance({ ...appearance, showGrid: !appearance.showGrid });
        return;
      case 'toggle-sync':
        setSyncCrosshair(!currentLayout().syncCrosshair);
        toast(currentLayout().syncCrosshair ? 'Crosshair sync on' : 'Crosshair sync off');
        return;
      case 'crosshair-magnet':
        applyAppearance({
          ...appearance,
          crosshairMode: appearance.crosshairMode === 'magnet' ? 'normal' : 'magnet',
        });
        toast(appearance.crosshairMode === 'magnet' ? 'Magnet crosshair on' : 'Magnet crosshair off');
        return;
      case 'toggle-right-panel': toggleRightPanel(); return;
      case 'toggle-bottom-panel': toggleBottomPanel(); return;
    }
    const tool = SHORTCUT_TO_TOOL[action];
    if (tool) setActiveTool(tool);
  }

  function onKeyDown(event: KeyboardEvent): void {
    if (event.key === 'Escape' && (popovers.hasOpen || dialogs.hasOpen)) {
      event.preventDefault();
      if (featureMode === 'replay' || replayScheduler !== null) stopReplay();
      popovers.closeAll();
      dialogs.closeAll();
      return;
    }
    if (isTypingTarget(event.target) || dialogs.hasOpen || popovers.hasOpen) return;
    const action = resolveAction(event);
    if (!action) return;
    event.preventDefault();
    handleAction(action);
  }

  document.addEventListener('keydown', onKeyDown);
  window.addEventListener('resize', applyGrid);
  type ResizeObserverCtor = new (callback: () => void) => { observe(target: HTMLElement): void; disconnect(): void };
  const observerCtor = (window as unknown as { ResizeObserver?: ResizeObserverCtor }).ResizeObserver;
  const observer = observerCtor ? new observerCtor(() => applyGrid()) : null;
  observer?.observe(grid);
  const clockTimer = window.setInterval(() => {
    clockText = utcClock();
    refreshStatus();
  }, 1000);

  function closeFeaturePanel(): void {
    const panel = featurePanel;
    const wasReplay = featureMode === 'replay' || replayScheduler !== null || replayTimer !== undefined;
    featurePanel = null;
    featureMode = null;
    panel?.close();
    if (wasReplay) teardownReplay();
    else refreshUI();
  }

  /** Called by DialogLayer on every close path (×, backdrop, closeAll, Escape). */
  function onDialogClosed(): void {
    if (featureMode === 'replay' || replayScheduler !== null || replayTimer !== undefined) {
      teardownReplay();
    } else {
      featureMode = null;
      featurePanel = null;
    }
  }

  /** Mounts the Phase 2D import/export, alerts or bar-replay panel inside the dialog layer. */
  function openFeaturePanel(mode: FeatureMode): void {
    if (featureMode === mode && featurePanel !== null) {
      closeFeaturePanel();
      return;
    }
    closeFeaturePanel();
    let handle: FeatureDialogHandle & { refresh?(): void };
    let title: string;
    if (mode === 'import-export') {
      title = 'Import / export';
      handle = createImportExportDialog(window.ochart, {
        getBars: () => (panes[activePane]?.bars ?? []).filter((bar) => bar.forming !== true),
        getWorkspace: () => doc,
        onBarsImported: (result) => {
          const runtime = panes[activePane];
          if (!runtime) return;
          // Imported bars are a static snapshot: detach the live subscription and any
          // queued frame commit before swapping the series so venue messages can never
          // be appended to imported data (#248).
          loadGeneration.set(activePane, (loadGeneration.get(activePane) ?? 0) + 1);
          runtime.stopLive?.();
          runtime.stopLive = null;
          runtime.pendingCommit?.cancel();
          runtime.pendingCommit = null;
          latestReceivedAt = null;
          pendingReceivedAt = null;
          runtime.bars = [...result.bars];
          runtime.imported = true;
          runtime.barSeriesKey = paneSeriesKey(activePane);
          const last = runtime.bars[runtime.bars.length - 1];
          runtime.lastClosedBarTime = last && last.forming !== true ? last.time : 0;
          runtime.controller.setBars(runtime.bars);
          if (replayScheduler === null) statusOhlc = formatOhlc(last);
          updatePricesFromBars(activePane);
          feed = 'OFFLINE';
          refreshUI();
          if (paneState(activePane)) {
            void applyStudies(activePane, loadGeneration.get(activePane) ?? 0);
          }
          scheduleSave();
          toast(`Imported ${result.bars.length} bars — live feed paused`);
        },
        onWorkspaceImported: (result) => {
          if (result.document === null) {
            toast(`Workspace quarantined: ${result.warnings.join('; ')}`);
            return;
          }
          doc = result.document;
          maximized = null;
          selectedDrawingId = null;
          // The imported document owns panel visibility/height preferences; sync the
          // separate local UI state before rebuilding panes so the layout matches.
          showRightPanel = doc.preferences.showRightPanel ?? true;
          showBottomPanel = doc.preferences.showBottomPanel ?? false;
          bottomPanelHeight = doc.preferences.bottomPanelHeight ?? 180;
          rebuildPanes();
          applyPanelVisibility();
          refreshUI();
          scheduleSave();
          toast(result.warnings.length > 0
            ? `Workspace imported with warnings: ${result.warnings.join('; ').slice(0, 160)}`
            : 'Workspace imported');
        },
      });
    } else if (mode === 'alerts') {
      title = 'Alerts';
      const baseCallbacks = createBridgeAlertCallbacks({
        ...window.ochart,
        alertInvoke: (channel: string, ...args: unknown[]): Promise<unknown> =>
          window.ochart.alertInvoke(channel as AlertIpcChannel, ...args),
      });
      handle = createAlertsDialog({
        ...baseCallbacks,
        addRule: (rule: AlertRule): Promise<void> => {
          const active = activeSeries(activePane);
          const series: AlertSeriesKey = {
            venue: rule.series.venue === 'ACTIVE' ? active.venue : rule.series.venue,
            symbol: rule.series.symbol === 'ACTIVE' ? active.symbol : rule.series.symbol,
            timeframe: rule.series.timeframe === '1m' ? active.timeframe : rule.series.timeframe,
          };
          return baseCallbacks.addRule({ ...rule, series });
        },
      });
    } else {
      title = 'Bar replay';
      const runtime = panes[activePane];
      const closed = () => (runtime?.bars ?? []).filter((bar) => bar.forming !== true);
      const scheduler = new ReplayScheduler({ total: closed().length, baseIntervalMs: DEFAULT_BASE_INTERVAL_MS });
      // Start at the latest closed bar with full history visible (#239); the user steps
      // back or seeks to an earlier bar before playing, instead of blanking the chart.
      scheduler.seek(closed().length);
      replayScheduler = scheduler;
      handle = createReplayDialog({
        getCursor: () => scheduler.cursorSnapshot,
        onToggle: () => {
          scheduler.toggle();
          applyReplayView();
          handle.refresh?.();
        },
        onStep: (delta) => {
          scheduler.step(delta);
          applyReplayView();
          handle.refresh?.();
        },
        onSpeed: (speed) => {
          scheduler.setSpeed(speed);
          handle.refresh?.();
        },
        onJumpToRealtime: () => stopReplay(),
      });
      if (replayTimer !== undefined) window.clearInterval(replayTimer);
      replayTimer = window.setInterval(() => {
        if (destroyed || replayScheduler !== scheduler) {
          if (replayTimer !== undefined) window.clearInterval(replayTimer);
          replayTimer = undefined;
          return;
        }
        const newly = scheduler.advance();
        if (newly > 0) applyReplayView();
        handle.refresh?.();
      }, 100);
    }
    if (mode === 'replay') applyReplayView();
    const dialogHandle = dialogs.open(title, handle.element, false, onDialogClosed);
    featureMode = mode;
    featurePanel = {
      element: handle.element,
      ...(handle.refresh === undefined ? {} : { refresh: handle.refresh }),
      close: () => {
        handle.close();
        dialogHandle.close();
      },
    };
  }

  /** Favourite interval menu with per-interval star toggling and custom interval parsing. */
  function openFavouritesMenu(): void {
    const card = el('div', 'ochart-menu-card');
    card.appendChild(el('div', 'ochart-menu-title', 'Favourite intervals'));
    const chips = el('div', 'ochart-menu-chips');
    const render = (): void => {
      clearChildren(chips);
      for (const id of favouriteIds) {
        chips.appendChild(makeButton({
          className: 'ochart-chip',
          label: id,
          title: `Set interval ${id}`,
          onClick: () => {
            const parsed = parseInterval(id);
            if (parsed) changeTimeframe(activePane, parsed);
            popovers.closeAll();
          },
        }));
      }
    };
    render();
    const custom = el('form', 'ochart-menu-custom');
    const input = el('input', 'ochart-input');
    input.placeholder = 'Add interval (e.g. 15m, 2H, 10R)';
    input.setAttribute('aria-label', 'Favourite interval');
    const apply = makeButton({ label: 'Star', title: 'Toggle favourite interval', onClick: () => undefined });
    apply.type = 'submit';
    const error = el('div', 'ochart-form-error');
    custom.append(input, apply, error);
    custom.addEventListener('submit', (event) => {
      event.preventDefault();
      const parsed = parseInterval(input.value);
      if (parsed === null) {
        error.textContent = 'Use a valid interval such as 15m, 4H, 100T or 10R.';
        return;
      }
      favouriteIds = saveFavouriteTimeframes(toggleFavouriteTimeframe(favouriteIds, formatInterval(parsed)));
      render();
      input.value = '';
      error.textContent = '';
    });
    const current = el('div', 'ochart-menu-section');
    current.appendChild(makeButton({
      label: favouriteIds.includes(formatInterval(paneState(activePane)?.timeframe ?? DEFAULT_TIMEFRAME))
        ? 'Unstar current interval'
        : 'Star current interval',
      title: 'Toggle current interval in favourites',
      onClick: () => {
        favouriteIds = saveFavouriteTimeframes(toggleFavouriteTimeframe(
          favouriteIds, formatInterval(paneState(activePane)?.timeframe ?? DEFAULT_TIMEFRAME),
        ));
        popovers.closeAll();
      },
    }));
    card.append(chips, custom, current, error);
    popovers.open(card, toolbar.moreButton);
  }

  /** Range-bar preset menu backed by live trade-derived range aggregation. */
  function openRangeMenu(): void {
    const card = el('div', 'ochart-menu-card');
    card.appendChild(el('div', 'ochart-menu-title', 'Range bars (1R–1000R)'));
    const chips = el('div', 'ochart-menu-chips');
    for (const preset of RANGE_PRESETS) {
      chips.appendChild(makeButton({
        className: 'ochart-chip',
        label: preset.id,
        title: `Range ${preset.id}`,
        onClick: () => {
          changeTimeframe(activePane, preset);
          popovers.closeAll();
        },
      }));
    }
    card.appendChild(chips);
    popovers.open(card, toolbar.moreButton);
  }
  function init(): void {
    void Promise.resolve()
      .then(async () => {
        // Load first: corrupt workspace quarantine is recorded by workspace:load,
        // so workspace:status must be queried afterwards to surface the warning.
        const raw = await window.ochart.loadWorkspace();
        const [links, warnings] = await Promise.all([
          loadLayoutLinkSettings(window.ochart),
          loadWorkspaceWarnings(window.ochart),
        ]);
        return { raw, links, warnings };
      })
      .then(({ raw, links, warnings }) => {
        if (destroyed) return;
        layoutLinks = links;
        quarantineWarnings = warnings;
        favouriteIds = loadFavouriteTimeframes();
        const valid = raw ? validateWorkspaceDocument(raw) : null;
        doc = valid ?? createDefaultWorkspace();
        showRightPanel = doc.preferences.showRightPanel ?? true;
        showBottomPanel = doc.preferences.showBottomPanel ?? false;
        bottomPanelHeight = doc.preferences.bottomPanelHeight ?? 180;
        for (const warning of quarantineWarnings.slice(-20)) pushActivity(warning);
        split = { ...DEFAULT_SPLIT, ...(normalizeSplitRatios(layoutLinks.splits)[activeLayout(doc).id] ?? {}) };
        rebuildPanes();
        applyPanelVisibility();
        loadAppearance();
      })
      .catch(() => {
        if (destroyed) return;
        doc = createDefaultWorkspace();
        rebuildPanes();
        refreshUI();
      });
    void deps.data.searchSymbols('', 100).then((found) => {
      if (!destroyed && found.length > 0) catalog = mergeCatalog(found, DEFAULT_CATALOG);
    }).catch(() => undefined);
  }
  refreshUI();
  applyGrid();
  init();

  return {
    getWorkspace: () => doc,
    save: () => persist(),
    setLayout: (kind) => changeLayout(kind),
    openSymbolSearch: () => openSearch('pane'),
    destroy() {
      destroyed = true;
      closeFeaturePanel();
      if (replayTimer !== undefined) window.clearInterval(replayTimer);
      replayTimer = undefined;
      replayScheduler = null;
      replayActive = false;
      featureMode = null;
      featurePanel = null;
      void flushPendingSave();
      if (toastTimer !== undefined) window.clearTimeout(toastTimer);
      window.clearInterval(clockTimer);
      stopSocketClock();
      document.removeEventListener('keydown', onKeyDown);
      window.removeEventListener('resize', applyGrid);
      window.removeEventListener('pagehide', onPageHide);
      document.removeEventListener('visibilitychange', onVisibilityChange);
      if (window.__ochartFlushBeforeClose === flushBeforeClose) delete window.__ochartFlushBeforeClose;
      observer?.disconnect();
      popovers.closeAll();
      dialogs.closeAll();
      destroyPanes();
      clearChildren(root);
    },
  };
}
