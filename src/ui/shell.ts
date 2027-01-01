import type { ChartController, DataEngine, IndicatorService } from '../shared/controller.js';
import type { Unsubscribe } from '../shared/contracts.js';
import type {
  Bar, ChartType, FeedState, LayoutKind, Plot, PriceScale, ScriptLanguage,
  StudyInstance, SymbolInfo, Timeframe, WorkspaceDocument,
} from '../shared/types.js';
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
import { formatTimeframe } from './timeframes.js';
import {
  SHORTCUT_TO_TOOL, resolveAction, type ShortcutAction,
} from './shortcuts.js';
import {
  DEFAULT_CATALOG, DEFAULT_DRAWING_STYLE, DEFAULT_SYMBOL, activeLayout, createDefaultWorkspace,
  formatOhlc, removeWatchlistEntry, setLayoutKind, symbolKey, updatePane, validateWorkspaceDocument,
} from './workspace.js';
import { DEFAULT_APPEARANCE, appearanceToCssVars, validateAppearance, type ChartAppearance } from './settings.js';
import { createToolbar, updateToolbar, type ToolbarParts } from './toolbar.js';
import { createDrawingRail, type DrawingRailController } from './drawing-rail.js';
import { createRightPanel, type RightPanelController, type RightPanelTab } from './right-panel.js';
import { createStatusBar, type StatusBarController } from './status-bar.js';
import { DialogLayer, openDrawingPropertiesDialog, openIndicatorDialog, openSettingsDialog } from './dialogs.js';
import { PopoverLayer, openChartTypeMenu, openLayoutMenu, openSymbolSearch, openTimeframeMenu } from './popovers.js';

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
}

const DEFAULT_EMPTY_WATCHLIST = { id: 'watchlist-empty', name: 'Watchlist', entries: [] };

function utcClock(): string {
  return `${new Date().toISOString().slice(11, 19)} UTC`;
}

/** Epoch-aligned monotonic clock, comparable with main's `receivedAt` timestamp. */
function epochNow(): number {
  return performance.timeOrigin + performance.now();
}

function scriptExtension(language: ScriptLanguage): string {
  switch (language) {
    case 'javascript': return 'js';
    case 'typescript': return 'ts';
    case 'pine': return 'pine';
    case 'python': return 'py';
  }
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
  let magnet = false;
  let appearance: ChartAppearance = DEFAULT_APPEARANCE;
  let defaultDrawingStyle = DEFAULT_DRAWING_STYLE;
  let feed: FeedState = 'DEMO';
  let statusOhlc = 'O —  H —  L —  C —';
  let clockText = utcClock();
  let catalog: readonly SymbolInfo[] = DEFAULT_CATALOG;
  let saveTimer: number | undefined;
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
  });

  const rail: DrawingRailController = createDrawingRail({
    onTool: (tool) => setActiveTool(activeTool === tool ? null : tool),
    onMagnet: () => { magnet = !magnet; refreshUI(); toast(magnet ? 'Magnet enabled' : 'Magnet disabled'); },
    onLock: () => toggleDrawingsFlag('locked'),
    onHide: () => toggleDrawingsFlag('hidden'),
    onUndo: () => undo(),
    onRedo: () => redo(),
    onDelete: () => deleteSelectedDrawing(),
    onProperties: () => openDrawingProperties(),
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
  });
  body.appendChild(rightPanel.element);

  const statusBar: StatusBarController = createStatusBar();
  const toastEl = el('div', 'ochart-toast');
  toastEl.hidden = true;
  const popovers = new PopoverLayer(shell);
  const dialogs = new DialogLayer(shell);
  shell.append(toolbar.element, body, statusBar.element, popovers.element, dialogs.element, toastEl);

  function currentLayout() {
    return activeLayout(doc);
  }

  function paneState(index: number) {
    return currentLayout().panes[index];
  }

  function toast(message: string): void {
    toastEl.textContent = message;
    toastEl.hidden = false;
    if (toastTimer !== undefined) window.clearTimeout(toastTimer);
    toastTimer = window.setTimeout(() => { toastEl.hidden = true; }, 2600);
  }

  function refreshStatus(): void {
    statusBar.update({
      feed,
      ohlc: statusOhlc,
      clock: clockText,
      platform: window.ochart.platform,
      version: window.ochart.version,
    });
  }

  function refreshUI(): void {
    const layout = currentLayout();
    const state = paneState(activePane) ?? layout.panes[0];
    if (state) {
      updateToolbar(toolbar, {
        symbol: state.symbol.symbol,
        venue: state.symbol.venue,
        timeframe: formatTimeframe(state.timeframe),
        chartType: state.chartType,
        volume: state.volume,
        layoutName: layout.name,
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
    });
    rightPanel.update({
      activeTab: rightTab,
      watchlist: doc.watchlists[0] ?? DEFAULT_EMPTY_WATCHLIST,
      drawings,
      studies: state?.studies ?? [],
      selectedDrawingId,
      prices,
    });
    refreshStatus();
  }

  async function persist(): Promise<boolean> {
    if (saveTimer !== undefined) {
      window.clearTimeout(saveTimer);
      saveTimer = undefined;
    }
    try {
      await window.ochart.saveWorkspace(doc);
      return true;
    } catch {
      toast('Workspace save failed');
      return false;
    }
  }

  function scheduleSave(): void {
    if (saveTimer !== undefined) window.clearTimeout(saveTimer);
    saveTimer = window.setTimeout(() => void persist(), 300);
  }

  function updatePricesFromBars(index: number): void {
    const state = paneState(index);
    const runtime = panes[index];
    if (!state || !runtime) return;
    const quote = quoteFromBars(runtime.bars);
    if (!quote) return;
    prices.set(symbolKey(state.symbol), quote);
  }

  async function applyStudies(index: number, generation: number): Promise<void> {
    const runtime = panes[index];
    const state = paneState(index);
    if (!runtime || !state || !deps.indicators) return;
    const plots: Plot[] = [];
    for (const study of state.studies) {
      if (!study.visible) continue;
      try {
        const computed = await deps.indicators.compute(study.pluginId, runtime.bars, study.inputs);
        plots.push(...computed);
      } catch {
        // A failing study must not corrupt other plots or the main series.
      }
    }
    if (!destroyed && loadGeneration.get(index) === generation && panes[index] === runtime) {
      runtime.controller.setPlots(plots);
    }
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
    let bars: readonly Bar[] = [];
    try {
      bars = await deps.data.loadHistory(state.symbol, state.timeframe);
      if (destroyed || loadGeneration.get(index) !== generation || panes[index] !== runtime) return;
      runtime.bars = [...bars];
      runtime.controller.setBars(runtime.bars);
      updatePricesFromBars(index);
      if (index === activePane) statusOhlc = formatOhlc(runtime.bars[runtime.bars.length - 1]);
      refreshUI();
    } catch {
      if (index === activePane) statusOhlc = 'O —  H —  L —  C —';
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
        (nextFeed) => {
          if (destroyed) return;
          feed = nextFeed;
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
    if (full) runtime.controller.setBars(runtime.bars);
    else if (bar) runtime.controller.updateFormingBar(bar);
    else return;
    updatePricesFromBars(index);
    if (index === activePane) statusOhlc = formatOhlc(runtime.bars[runtime.bars.length - 1]);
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
    let candidate: Bar | undefined;
    for (let i = bars.length - 1; i >= 0; i--) {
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
      title.textContent = `${state.symbol.symbol} · ${formatTimeframe(state.timeframe)}`;
      title.addEventListener('click', () => {
        activePane = index;
        refreshUI();
      });
      const actions = el('div', 'ochart-pane-actions');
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
      controller.setDrawings(state.drawings);
      controller.setCrosshairSync((time, price) => {
        if (currentLayout().syncCrosshair) {
          for (const other of panes) {
            if (other.index !== index) other.controller.syncCrosshair(time, price);
          }
        }
        updateStatusFromCrosshair(index, time);
      });
      const runtime: PaneRuntime = {
        index, element, controller, bars: [],
        history: createDrawingHistory(state.drawings),
        historyAction: null,
        pendingCommit: null,
        stopLive: null,
        stopDrawings: null,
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
      if (title) title.textContent = `${state.symbol.symbol} · ${formatTimeframe(state.timeframe)}`;
      const maxButton = runtime.element.querySelector<HTMLButtonElement>('.ochart-icon-btn');
      if (maxButton) {
        maxButton.innerHTML = icon(maximized === index ? 'restore' : 'maximize');
        maxButton.title = maximized === index ? 'Restore pane' : 'Maximize pane';
      }
    });
  }

  function changeSymbol(index: number, symbol: SymbolInfo): void {
    doc = updatePane(doc, index, (pane) => ({ ...pane, symbol }));
    if (index === activePane) selectedDrawingId = null;
    rebuildPaneHeaders();
    refreshUI();
    scheduleSave();
    void loadPaneData(index);
  }

  function changeTimeframe(index: number, timeframe: Timeframe): void {
    doc = updatePane(doc, index, (pane) => ({ ...pane, timeframe }));
    rebuildPaneHeaders();
    refreshUI();
    scheduleSave();
    void loadPaneData(index);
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
    const next = state.drawings.map((item) =>
      key === 'locked' ? { ...item, locked: !allFlagged } : { ...item, hidden: !allFlagged });
    runtime.controller.setDrawings(next);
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

  function deleteSelectedDrawing(): void {
    const state = paneState(activePane);
    const runtime = panes[activePane];
    if (!state || !runtime || !selectedDrawingId) return;
    runtime.controller.setDrawings(state.drawings.filter((item) => item.id !== selectedDrawingId));
    selectedDrawingId = null;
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
        if (!drawing) return;
        runtime.controller.setDrawings(state.drawings.map((item) =>
          item.id === drawing.id ? { ...item, style } : item));
        refreshUI();
        scheduleSave();
      },
      () => deleteSelectedDrawing(),
    );
  }

  function applyAppearance(next: ChartAppearance): void {
    appearance = next;
    for (const [key, value] of Object.entries(appearanceToCssVars(next))) {
      shell.style.setProperty(key, value);
    }
    const state = paneState(activePane);
    if (state) {
      const scale: PriceScale = {
        mode: next.scaleMode,
        auto: next.autoScale,
        invert: next.invertScale,
      };
      doc = updatePane(doc, activePane, (pane) => ({ ...pane, priceScale: scale }));
      panes[activePane]?.controller.setPriceScale(scale);
      scheduleSave();
    }
    void window.ochart.writeWorkspaceFile('appearance.json', JSON.stringify(next)).catch(() => undefined);
  }

  function loadAppearance(): void {
    void window.ochart.readWorkspaceFile('appearance.json').then((text) => {
      if (destroyed) return;
      try {
        const parsed = validateAppearance(JSON.parse(text) as unknown);
        if (parsed) applyAppearance(parsed);
      } catch {
        // Corrupt appearance settings fall back to the built-in dark palette.
      }
    }).catch(() => undefined);
  }

  function openSettings(): void {
    openSettingsDialog(dialogs, appearance, applyAppearance);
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

  async function addStudy(
    pluginId: string,
    inputs: Record<string, number | boolean | string>,
    styles: Record<string, string>,
  ): Promise<string | null> {
    if (!deps.indicators) return 'Indicator service unavailable.';
    const runtime = panes[activePane];
    if (!runtime) return 'No active chart.';
    try {
      await deps.indicators.compute(pluginId, runtime.bars, inputs);
      const study: StudyInstance = {
        id: `study-${Date.now().toString(36)}-${Math.random().toString(36).slice(2, 7)}`,
        pluginId,
        pane: 'overlay',
        inputs,
        styles,
        visible: true,
      };
      doc = updatePane(doc, activePane, (pane) => ({ ...pane, studies: [...pane.studies, study] }));
      void applyStudies(activePane, loadGeneration.get(activePane) ?? 0);
      refreshUI();
      scheduleSave();
      return null;
    } catch (error) {
      return error instanceof Error ? error.message : 'Failed to compute indicator.';
    }
  }

  function openIndicators(): void {
    openIndicatorDialog(dialogs, {
      plugins: deps.indicators?.listPlugins() ?? [],
      activeStudies: paneState(activePane)?.studies ?? [],
      onAddStudy: (pluginId, inputs, styles) => addStudy(pluginId, inputs, styles),
      onToggleStudy: (studyId) => {
        doc = updatePane(doc, activePane, (pane) => ({
          ...pane,
          studies: pane.studies.map((study) =>
            study.id === studyId ? { ...study, visible: !study.visible } : study),
        }));
        void applyStudies(activePane, loadGeneration.get(activePane) ?? 0);
        refreshUI();
        scheduleSave();
      },
      onRemoveStudy: (studyId) => {
        doc = updatePane(doc, activePane, (pane) => ({
          ...pane,
          studies: pane.studies.filter((study) => study.id !== studyId),
        }));
        void applyStudies(activePane, loadGeneration.get(activePane) ?? 0);
        refreshUI();
        scheduleSave();
      },
      onRegisterScript: async (source, language, name) => {
        if (!deps.indicators) return 'Script runtime unavailable.';
        try {
          const result = await deps.indicators.registerScript(source, language, name);
          if (result.error) return result.error;
          if (!result.id) return 'Script compilation produced no module.';
          void window.ochart.writeWorkspaceFile(
            `scripts/${result.id}.${scriptExtension(language)}`, source,
          ).catch(() => undefined);
          return addStudy(result.id, {}, {});
        } catch (error) {
          return error instanceof Error ? error.message : 'Script compilation failed.';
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
      case 'magnet':
        magnet = !magnet;
        refreshUI();
        toast(magnet ? 'Magnet enabled' : 'Magnet disabled');
        return;
      case 'lock-drawings': toggleDrawingsFlag('locked'); return;
      case 'hide-drawings': toggleDrawingsFlag('hidden'); return;
    }
    const tool = SHORTCUT_TO_TOOL[action];
    if (tool) setActiveTool(tool);
  }

  function onKeyDown(event: KeyboardEvent): void {
    if (event.key === 'Escape' && (popovers.hasOpen || dialogs.hasOpen)) {
      event.preventDefault();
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

  function init(): void {
    void Promise.resolve()
      .then(() => window.ochart.loadWorkspace())
      .then((raw) => {
        if (destroyed) return;
        const valid = raw ? validateWorkspaceDocument(raw) : null;
        doc = valid ?? createDefaultWorkspace();
        rebuildPanes();
        refreshUI();
        loadAppearance();
      })
      .catch(() => {
        if (destroyed) return;
        doc = createDefaultWorkspace();
        rebuildPanes();
        refreshUI();
      });
    void deps.data.refreshCatalog().catch(() => undefined);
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
      if (saveTimer !== undefined) window.clearTimeout(saveTimer);
      if (toastTimer !== undefined) window.clearTimeout(toastTimer);
      window.clearInterval(clockTimer);
      stopSocketClock();
      document.removeEventListener('keydown', onKeyDown);
      window.removeEventListener('resize', applyGrid);
      observer?.disconnect();
      popovers.closeAll();
      dialogs.closeAll();
      destroyPanes();
      clearChildren(root);
    },
  };
}
