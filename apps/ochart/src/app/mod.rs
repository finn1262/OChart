//! Application orchestrator: headless-testable state machine, workspace persistence on a
//! background worker, background data/study/export workers, command dispatch, chart input
//! routing and display-list assembly.

use std::fmt;
use std::sync::Arc;

use ochart_alerts::{AlertEvent, DeliveryAttempt, DeliveryOutcome};
use ochart_core::civil::TimeZone;
use ochart_core::{BarUpdate, ClosedBar, FormingBar, SeriesKey, Timeframe, Trade};
use ochart_engine::{
    Chart, ChartTheme, Drawing, DrawingId, DrawingTool, InputModifiers, SeriesData, SeriesKind,
    ThemeKind as ChartThemeKind, TimeScale,
};
use ochart_indicators::{BuiltinCatalog, CancelToken};
use ochart_platform::uia::{UiaAction, UiaActionRequest, UiaTree};
use ochart_platform::{Clipboard, InputEvent, Key, Modifiers};
use ochart_render::{Color, Point, Rect};
use ochart_storage::{
    DrawingAnchor, Layout, Pane as StoredPane, RecoveryReport, SCHEMA_VERSION, SeriesRef,
    StudyInstance as StoredStudy, Theme as StoredTheme, Watchlist as StoredWatchlist,
    WorkspaceDocument, WorkspaceStore,
};
use ochart_text::TextRasterizer;
use ochart_ui::{FrameInput, Id, Ui, UiOutput};

use crate::alerts_ui::{AlertManager, AlertNotifier, MAX_NOTIFICATIONS, SystemAlertNotifier};
use crate::commands::{
    self, CMD_ABOUT, CMD_ALERT_NEW, CMD_ALERTS, CMD_DIAGNOSTICS, CMD_DRAW_DELETE, CMD_DRAW_FRONT,
    CMD_EXPORT, CMD_IMPORT, CMD_IMPORT_OPEN, CMD_LAYOUT_GRID, CMD_LAYOUT_HORIZONTAL,
    CMD_LAYOUT_SINGLE, CMD_LAYOUT_VERTICAL, CMD_NOTIFICATIONS, CMD_PALETTE, CMD_REDO, CMD_REPLAY,
    CMD_REPLAY_EXIT, CMD_REPLAY_STEP, CMD_REPLAY_TOGGLE, CMD_RESET_VIEW, CMD_SAVE_SNAPSHOT,
    CMD_SETTINGS, CMD_STUDIES_PANEL, CMD_STUDY_TOGGLE_SWARM, CMD_SWARM_COMPARE, CMD_THEME_DARK,
    CMD_THEME_HIGH_CONTRAST, CMD_THEME_LIGHT, CMD_TOGGLE_THEME, CMD_TOGGLE_WATCHLIST, CMD_UNDO,
    CMD_ZOOM_IN, CMD_ZOOM_OUT, EditSnapshot, ViewSnapshot,
};
use crate::drawings_ui;
use crate::export::{ExportJobState, PendingWorkspaceImport, WorkspaceImportMode};
use crate::feed::{self, FeedManager, WorkerMessage};
use crate::ids;
use crate::live_feed::{
    AdapterProvider, LiveBatch, LiveFeedManager, LiveFeedOptions, LiveLatencySample, LiveMessage,
    LiveUpdateStats, Wave1AdapterProvider,
};
use crate::persist::{PersistManager, PersistMessage};
use crate::prefs::load_prefs;
use crate::probe::{NoopHook, WorkHook};
use crate::replay_ui::{ReplayController, ReplaySession, ReplayStartMode, resolve_revealed};
use crate::state::SwarmCompareState;
use crate::state::{
    APP_NAME, APP_VERSION, AppData, AppOptions, AppSettings, AppThemeKind, AutosaveState,
    BUILTIN_STUDIES, DEFAULT_BAR_WIDTH_DIP, DEFAULT_WATCHLIST, DEMO_SYMBOLS, DEMO_VENUE, Dialog,
    FeedState, ImportFormatChoice, ImportPhase, ImportPreviewState, ImportSummary, LayoutMode,
    MAX_PANES, MemoryClipboard, PANE_DEFAULT_SYMBOLS, PaneConfig, PaneFeedState, PaneLoadState,
    PaneRuntime, PlatformHooks, Quote, RecoveryNotice, Toast, VenueInfo, Viewport,
};
use crate::studies::{
    self, StudyBarsUpdate, StudyEditorState, StudyExecMode, StudyInstance, StudyManager,
    StudyMessage, StudyOutcome, StudyRequestMsg, StudySpec, snapshot_studies,
};
use crate::ui_shell;

#[path = "../app_actions/mod.rs"]
mod actions;
#[path = "../app_input.rs"]
mod input;
pub(crate) use input::has_popup_semantics;

mod alerts;
mod chart_build;
mod chart_ui;
mod document;
mod pane_data;
mod replay;
mod workers;

use chart_build::build_chart;
pub(crate) use chart_build::{chart_theme, chart_watermark, resolved_chart_theme};
pub(crate) use chart_ui::ChartToggle;
use document::{apply_loaded_prefs, build_recovery_notice, hydrate_document};

/// Autosave debounce after the last change, in milliseconds.
pub const AUTOSAVE_DEBOUNCE_MS: i64 = 250;
/// Periodic full snapshot interval during continuous editing, in milliseconds.
pub const AUTOSAVE_SNAPSHOT_INTERVAL_MS: i64 = 30_000;
/// Maximum visible/demo toasts kept in memory.
const MAX_TOASTS: usize = 8;
/// Maximum number of persisted history entries (undo capacity is at least 100).
pub const DEFAULT_HISTORY_CAPACITY: usize = 200;

/// Error returned when the application cannot be opened.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AppError {
    message: String,
}

impl AppError {
    fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
        }
    }

    /// Human-readable failure message.
    pub fn message(&self) -> &str {
        &self.message
    }
}

impl fmt::Display for AppError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.message)
    }
}

impl std::error::Error for AppError {}

/// Application-level drag tracking for multi-selected drawings.
pub(crate) struct DrawingDrag {
    pub(crate) pane: usize,
    pub(crate) before: Vec<Drawing>,
    pub(crate) dragged: DrawingId,
    pub(crate) multi: bool,
}

/// A Ctrl press on a drawing in Select mode that may still turn out to be a Ctrl+click
/// multi-selection toggle. When the pointer stays within the click threshold and releases, the
/// drawing is toggled in the multi-selection (the legacy Ctrl+click behaviour); once the pointer
/// moves past the threshold the pending click is dropped and the press acts as a snapped drag.
pub(crate) struct CtrlClickPending {
    pub(crate) pane: usize,
    pub(crate) id: DrawingId,
    pub(crate) press: Point,
    pub(crate) was_selected: bool,
    pub(crate) multi_before: Vec<DrawingId>,
}

/// Active drag of the floating favourites toolbar by its grip handle.
#[derive(Clone, Copy)]
pub(crate) struct DrawingToolbarDrag {
    pub(crate) press_logical: (f32, f32),
    pub(crate) start_offset: (f32, f32),
}

/// OChart application instance. Runs windowed (driven by `gfx_loop`) or headless (tests).
pub struct App {
    pub(crate) ui: Ui,
    pub(crate) clipboard: Box<dyn Clipboard>,
    pub(crate) data: AppData,
    pub(crate) feed: FeedManager,
    pub(crate) persist: PersistManager,
    pub(crate) study_mgr: StudyManager,
    pub(crate) export_mgr: crate::export::ExportManager,
    pub(crate) platform: Option<Box<dyn PlatformHooks>>,
    pub(crate) interaction_pane: Option<usize>,
    pub(crate) modifiers: Modifiers,
    pub(crate) drawing_drag: Option<DrawingDrag>,
    pub(crate) pending_ctrl_click: Option<CtrlClickPending>,
    pub(crate) drawing_toolbar_drag: Option<DrawingToolbarDrag>,
    /// Last left-button chart click `(app now_ms, x, y, pane)` for double-click axis detection.
    pub(crate) last_chart_click: Option<(i64, f32, f32, usize)>,
    pub(crate) study_tokens: [Option<CancelToken>; MAX_PANES],
    pub(crate) alerts: AlertManager,
    pub(crate) replay: ReplayController,
    pub(crate) live_feed: LiveFeedManager,
    /// Persistent + in-memory closed-history cache for live venue panes.
    pub(crate) history_cache: crate::history_cache::HistoryCache,
    /// Connection id whose history refresh has been applied per pane (early WebSocket
    /// updates/state messages are buffered until this matches; `None` while refreshing).
    pub(crate) live_history_conn: [Option<u64>; MAX_PANES],
    /// Live updates received for a pane whose history refresh is still in flight.
    pub(crate) live_early_updates: [Vec<BarUpdate>; MAX_PANES],
    /// Raw tick trades received for a pane whose tick history refresh is still in flight.
    pub(crate) live_early_trades: [Vec<Trade>; MAX_PANES],
    /// Pending tick gap refetch barrier per pane: `(conn_id, gap_id)` announced by the socket
    /// worker before post-reconnect trade frames. While set, live trades are buffered.
    pub(crate) tick_gap_pending: [Option<(u64, u64)>; MAX_PANES],
    /// Completed tick gap refetch waiting for the pane's tick builder / merge: `(conn_id,
    /// gap_id, trades)`.
    pub(crate) tick_gap_ready: [Option<(u64, u64, Vec<Trade>)>; MAX_PANES],
    /// Live trades received while a tick gap refetch barrier is pending; merged with the gap
    /// refetch trades in one chronologically sorted, deduplicated batch.
    pub(crate) tick_gap_buffer: [Vec<Trade>; MAX_PANES],
    /// Latest non-Connecting socket state received before the history refresh completed.
    pub(crate) live_pending_state: [Option<(u64, PaneFeedState)>; MAX_PANES],
    /// Cumulative live-update coalescing counters (diagnostics and tests).
    pub(crate) live_stats: LiveUpdateStats,
    /// Bounded ring of recent live-update receipt/apply timing samples (latency probes).
    pub(crate) live_latency_samples: Vec<LiveLatencySample>,
    pub(crate) symbol_catalog: crate::symbol_catalog::SymbolCatalogManager,
    pub(crate) source_clock: crate::source_clock::SourceClockManager,
    pub(crate) notifier: Box<dyn AlertNotifier>,
    pub(crate) adapter_provider: Arc<dyn AdapterProvider>,
    pub(crate) live_options: LiveFeedOptions,
    pub(crate) replay_base_interval_ms: u64,
    pub(crate) last_uia_tree: Option<UiaTree>,
    pub(crate) pushed_uia_tree: Option<UiaTree>,
    pub(crate) pending_uia_focus: Option<Id>,
    /// Ephemeral alert evaluation sandbox active only while replay is running.
    pub(crate) replay_alert_sandbox: Option<crate::alerts_ui::ReplayAlertSandbox>,
}

fn trimmed_name(value: &str) -> String {
    value.trim().to_owned()
}

fn engine_modifiers(modifiers: Modifiers) -> InputModifiers {
    InputModifiers::new(modifiers.shift, modifiers.ctrl, modifiers.alt)
}

impl App {
    /// Opens the workspace, restores the saved document and starts the background workers.
    pub fn open(options: AppOptions) -> Result<Self, AppError> {
        let catalog = BuiltinCatalog::new()
            .map_err(|error| AppError::new(format!("indicator catalog init failed: {error}")))?;
        let (store, report) = WorkspaceStore::open(&options.dirs.workspace_dir)
            .map_err(|error| AppError::new(format!("workspace open failed: {error}")))?;
        let base_document = store.document().clone();
        let hook: Arc<dyn WorkHook> = options.work_hook.unwrap_or_else(|| Arc::new(NoopHook));
        let feed = FeedManager::spawn(Arc::clone(&hook)).map_err(AppError::new)?;
        let persist = PersistManager::spawn(store, Arc::clone(&hook)).map_err(AppError::new)?;
        let study_mgr = StudyManager::spawn(Arc::clone(&hook)).map_err(AppError::new)?;
        let secrets_dir = options
            .dirs
            .workspace_dir
            .parent()
            .map(|root| root.join(crate::alerts_ui::SECRETS_DIR_NAME))
            .unwrap_or_else(|| {
                options
                    .dirs
                    .workspace_dir
                    .join(crate::alerts_ui::SECRETS_DIR_NAME)
            });
        let (alerts, alert_warning) = AlertManager::load(
            &options.dirs.workspace_dir,
            secrets_dir,
            Arc::clone(&hook),
            options.webhook,
            options.webhook_validator,
            options.alert_secret_store,
        )
        .map_err(AppError::new)?;
        let adapter_provider: Arc<dyn AdapterProvider> = options
            .adapter_provider
            .unwrap_or_else(|| Arc::new(Wave1AdapterProvider));
        let live_feed = LiveFeedManager::new(
            Arc::clone(&adapter_provider),
            Arc::clone(&hook),
            options.live_feed,
        );
        let symbol_catalog_mgr = crate::symbol_catalog::SymbolCatalogManager::new(
            Arc::clone(&adapter_provider),
            Arc::clone(&hook),
            options.dirs.workspace_dir.clone(),
        );
        let source_clock = crate::source_clock::SourceClockManager::new(
            Arc::clone(&adapter_provider),
            Arc::clone(&hook),
        );
        let export_mgr = crate::export::ExportManager::spawn(hook).map_err(AppError::new)?;
        let mut data = AppData::new(
            options.dirs.clone(),
            options.demo_bars.max(1),
            options.end_time_ms,
            catalog,
        );
        let mut warnings: Vec<String> = Vec::new();
        hydrate_document(&mut data, &base_document, &mut warnings);
        if let Some(warning) = alert_warning {
            warnings.push(warning);
        }
        data.symbol_catalog = crate::symbol_catalog::SymbolCatalogStore::from_provider(
            adapter_provider.as_ref(),
            &data.venue_catalog,
        );
        let cached = crate::symbol_catalog::load_cached_catalogs(
            &data.dirs.workspace_dir,
            adapter_provider.as_ref(),
            &data.venue_catalog,
        );
        for entry in cached.entries {
            data.symbol_catalog
                .apply_cache(&entry.venue, entry.symbols, entry.fetched_at_ms);
        }
        warnings.extend(cached.warnings);
        let (history_cache, cache_warnings) =
            crate::history_cache::HistoryCache::load(&data.dirs.workspace_dir);
        warnings.extend(cache_warnings);
        data.base_document = base_document;
        data.load_warnings = warnings.clone();
        // UI-only sidecar preferences (theme disambiguates high contrast; the workspace
        // `System` mapping is the lossless fallback when the sidecar is absent).
        let stored = load_prefs(&data.dirs.workspace_dir);
        apply_loaded_prefs(&mut data, &stored);
        data.recovery_notice = build_recovery_notice(&report, &warnings);
        let mut ui = Ui::with_theme(data.settings.theme.theme());
        ui.set_reduced_motion(data.settings.reduced_motion);
        for spec in commands::command_specs() {
            ui.register_command(spec);
        }
        let clipboard = options
            .clipboard
            .unwrap_or_else(|| Box::new(MemoryClipboard::new()));
        let notifier: Box<dyn AlertNotifier> = options
            .notifier
            .unwrap_or_else(|| Box::new(SystemAlertNotifier));
        let mut app = Self {
            ui,
            clipboard,
            data,
            feed,
            persist,
            study_mgr,
            export_mgr,
            platform: options.platform,
            interaction_pane: None,
            modifiers: Modifiers::NONE,
            drawing_drag: None,
            pending_ctrl_click: None,
            drawing_toolbar_drag: None,
            last_chart_click: None,
            study_tokens: std::array::from_fn(|_| None),
            alerts,
            replay: ReplayController::new(),
            live_feed,
            history_cache,
            live_history_conn: [None; MAX_PANES],
            live_early_updates: std::array::from_fn(|_| Vec::new()),
            live_early_trades: std::array::from_fn(|_| Vec::new()),
            tick_gap_pending: [None; MAX_PANES],
            tick_gap_ready: std::array::from_fn(|_| None),
            tick_gap_buffer: std::array::from_fn(|_| Vec::new()),
            live_pending_state: [const { None }; MAX_PANES],
            live_stats: LiveUpdateStats::default(),
            live_latency_samples: Vec::new(),
            symbol_catalog: symbol_catalog_mgr,
            source_clock,
            notifier,
            adapter_provider,
            live_options: options.live_feed,
            replay_base_interval_ms: options.replay_base_interval_ms.max(1),
            last_uia_tree: None,
            pushed_uia_tree: None,
            pending_uia_focus: None,
            replay_alert_sandbox: None,
        };
        app.interaction_pane = None;
        app.sync_visible_loads();
        app.request_quotes();
        app.data.pending_jobs = app.feed.pending_jobs() + app.live_feed.pending_jobs();
        Ok(app)
    }

    // ----- accessors ---------------------------------------------------------------------

    /// Current settings.
    pub fn settings(&self) -> &AppSettings {
        &self.data.settings
    }

    /// Current layout mode.
    pub fn layout_mode(&self) -> LayoutMode {
        self.data.layout_mode
    }

    /// Index of the active pane.
    pub fn active_pane_index(&self) -> usize {
        self.data.active_index()
    }

    /// Number of panes visible in the current layout.
    pub fn visible_pane_count(&self) -> usize {
        self.data.visible_panes()
    }

    /// Symbol configured for pane slot `index`.
    pub fn pane_symbol(&self, index: usize) -> Option<&str> {
        self.data
            .panes
            .get(index)
            .map(|pane| pane.config.symbol.as_str())
    }

    /// Dataset name configured for pane slot `index`, if it shows an imported dataset.
    pub fn pane_dataset(&self, index: usize) -> Option<&str> {
        self.data
            .panes
            .get(index)
            .and_then(|pane| pane.config.dataset.as_deref())
    }

    /// Timeframe configured for pane slot `index`.
    pub fn pane_timeframe(&self, index: usize) -> Option<Timeframe> {
        self.data.panes.get(index).map(|pane| pane.config.timeframe)
    }

    /// Venue configured for pane slot `index`.
    pub fn pane_venue(&self, index: usize) -> Option<&str> {
        self.data
            .panes
            .get(index)
            .map(|pane| pane.config.venue.as_str())
    }

    /// Load state of pane slot `index`.
    pub fn pane_load_state(&self, index: usize) -> Option<&PaneLoadState> {
        self.data.panes.get(index).map(|pane| &pane.load)
    }

    /// Number of loaded closed bars in pane slot `index`.
    pub fn pane_bar_count(&self, index: usize) -> usize {
        self.data.panes.get(index).map_or(0, |pane| pane.bars.len())
    }

    /// Engine chart of pane slot `index`.
    pub fn pane_chart(&self, index: usize) -> Option<&Chart> {
        self.data.panes.get(index).map(|pane| &pane.chart)
    }

    /// Last rendered physical rectangle of pane slot `index`.
    pub fn pane_chart_rect(&self, index: usize) -> Option<Rect> {
        self.data.panes.get(index).map(|pane| pane.chart_rect)
    }

    /// Studies configured on pane slot `index`.
    pub fn pane_studies(&self, index: usize) -> &[StudyInstance] {
        self.data
            .panes
            .get(index)
            .map(|pane| pane.studies.as_slice())
            .unwrap_or(&[])
    }

    /// Legend lines (crosshair-aware) shown for the studies of pane `index`.
    pub fn legend_lines(&self, index: usize) -> Vec<String> {
        let Some(pane) = self.data.panes.get(index) else {
            return Vec::new();
        };
        studies::legend_lines(pane, &self.data.catalog, pane.price_decimals())
    }

    /// Geometry-only legend lines without the pane header readout; same as [`Self::legend_lines`].
    pub fn study_plot_count(&self, index: usize) -> usize {
        self.data
            .panes
            .get(index)
            .and_then(|pane| pane.chart.panes.first())
            .map_or(0, |pane| pane.studies.len())
    }

    /// Last compute-swarm run information, when the swarm path ran on this worker.
    pub fn swarm_last(&self) -> Option<&crate::studies::SwarmRunInfo> {
        self.data.swarm_last.as_ref()
    }

    /// Swarm vs single comparison state.
    pub fn swarm_compare_state(&self) -> Option<&SwarmCompareState> {
        self.data.swarm_compare.as_ref()
    }

    /// Last completed swarm vs single comparison result.
    pub fn swarm_compare_result(&self) -> Option<&crate::studies::SwarmCompareResult> {
        self.data.swarm_compare_result.as_ref()
    }

    /// Latest validation error shown in the study settings editor, if any.
    pub fn study_editor_error(&self) -> Option<&str> {
        self.data
            .study_editor
            .as_ref()
            .and_then(|editor| editor.error.as_deref())
    }

    /// Draft summary of the open study settings editor: `(pane, instance_id, summary)`.
    pub fn study_editor_draft(&self) -> Option<(usize, String, String)> {
        self.data.study_editor.as_ref().map(|editor| {
            (
                editor.pane,
                editor.instance_id.clone(),
                crate::studies::summary_of_settings(&editor.draft_settings()),
            )
        })
    }

    /// Currently selected drawing ids on the active pane.
    pub fn selected_drawings(&self) -> &[DrawingId] {
        &self.data.selected_drawings
    }

    /// True when the background study worker has a pending compute or comparison.
    pub fn study_worker_busy(&self) -> bool {
        self.data.swarm_compare.is_some()
            || self.data.panes.iter().any(|pane| {
                pane.studies
                    .iter()
                    .any(|study| study.status == crate::studies::StudyStatus::Loading)
                    && pane.is_loaded()
            })
    }

    /// Whether the last completed study batch on pane `index` was incremental.
    pub fn last_study_incremental(&self, index: usize) -> Option<bool> {
        self.data
            .panes
            .get(index)
            .and_then(|pane| pane.last_study_incremental)
    }

    /// Whether the centred multi-source symbol search popup is open.
    pub fn symbol_search_open(&self) -> bool {
        self.data.symbol_search.open
    }

    /// Current query of the symbol search popup.
    pub fn symbol_search_query(&self) -> &str {
        &self.data.symbol_search.query
    }

    /// Current ranked rows of the symbol search popup (all sources combined).
    pub fn symbol_search_rows(&self) -> &[crate::symbol_search::SearchRow] {
        &self.data.symbol_search.rows
    }

    /// Selected row index of the symbol search popup.
    pub fn symbol_search_selected(&self) -> usize {
        self.data.symbol_search.selected
    }

    /// Active source filter of the symbol search popup (canonical venue code).
    pub fn symbol_search_source(&self) -> Option<&str> {
        self.data.symbol_search.filters.source.as_deref()
    }

    /// Active market-type filter of the symbol search popup.
    pub fn symbol_search_market(&self) -> Option<ochart_adapters::MarketType> {
        self.data.symbol_search.filters.market_type
    }

    /// Footer summary text of the symbol search popup (counts and refresh state).
    pub fn symbol_search_summary(&self) -> &str {
        &self.data.symbol_search.summary
    }

    /// Watchlist symbols in display order.
    pub fn watchlist(&self) -> &[String] {
        &self.data.watchlist
    }

    /// Current dialog, when one is open.
    pub fn dialog(&self) -> Option<Dialog> {
        self.data.dialog
    }

    /// Current import dialog phase.
    pub fn import_phase(&self) -> &ImportPhase {
        &self.data.import.phase
    }

    /// State of the Import dialog (path, column map, unit, preview, phase).
    pub fn import_dialog(&self) -> &crate::state::ImportDialogState {
        &self.data.import
    }

    /// Last finished import summary regardless of whether the dialog was open when it arrived.
    pub fn last_import_summary(&self) -> Option<&ImportSummary> {
        self.data.last_import.as_ref()
    }

    /// Export / workspace transfer dialog state.
    pub fn export_dialog(&self) -> &crate::export::ExportDialogState {
        &self.data.export
    }

    /// Parsed workspace import waiting for confirmation, if any.
    pub fn pending_workspace_import(&self) -> Option<&PendingWorkspaceImport> {
        self.data.export.pending_workspace.as_ref()
    }

    /// Feed state shown by the status chip and pane headers.
    pub fn feed_state(&self) -> FeedState {
        self.data.feed_state
    }

    /// Active recovery notice, when the workspace was repaired or records were skipped.
    pub fn recovery_notice(&self) -> Option<&RecoveryNotice> {
        self.data.recovery_notice.as_ref()
    }

    /// Load warnings collected while hydrating saved drawings/studies.
    pub fn load_warnings(&self) -> &[String] {
        &self.data.load_warnings
    }

    /// Autosave state.
    pub fn autosave_state(&self) -> &AutosaveState {
        &self.data.autosave
    }

    /// True while a persistence request is queued or in flight.
    pub fn persistence_pending(&self) -> bool {
        self.data.persist_in_flight
    }

    /// Number of undo steps available.
    pub fn undo_depth(&self) -> usize {
        self.data.history.undo_depth()
    }

    /// Number of redo steps available.
    pub fn redo_depth(&self) -> usize {
        self.data.history.redo_depth()
    }

    /// Undo stack capacity.
    pub fn undo_capacity(&self) -> usize {
        self.data.history.capacity()
    }

    /// Number of background data jobs still pending (demo worker + live history workers).
    pub fn pending_jobs(&self) -> usize {
        self.feed.pending_jobs() + self.live_feed.pending_jobs()
    }

    /// True when every visible pane has loaded bars and no worker jobs are pending.
    pub fn is_ready(&self) -> bool {
        self.pending_jobs() == 0
            && (0..self.data.visible_panes()).all(|index| {
                self.data
                    .panes
                    .get(index)
                    .is_some_and(PaneRuntime::is_loaded)
            })
    }

    /// Quote currently cached for a watchlist symbol.
    pub fn quote(&self, symbol: &str) -> Option<Quote> {
        self.data.quotes.get(symbol).copied()
    }

    /// Whether the watchlist column is currently shown.
    pub fn watchlist_visible(&self) -> bool {
        self.data.show_watchlist
    }

    /// Widget id holding keyboard focus, if any.
    pub fn focused_widget(&self) -> Option<Id> {
        self.ui.focused()
    }

    /// True when the focus ring is visible (focus arrived by keyboard).
    pub fn focus_visible(&self) -> bool {
        self.ui.focus_visible()
    }

    /// Name of the render backend shown in diagnostics.
    pub fn backend_name(&self) -> &str {
        &self.data.backend_name
    }

    /// Records the render backend name for About diagnostics.
    pub fn set_backend_name(&mut self, name: impl Into<String>) {
        self.data.backend_name = name.into();
    }

    /// Installs platform dialogs after window creation.
    pub fn set_platform(&mut self, platform: Box<dyn PlatformHooks>) {
        self.platform = Some(platform);
    }

    /// Updates the viewport size and DPI scale.
    pub fn set_viewport(&mut self, width_px: u32, height_px: u32, dpi_scale: f32) {
        self.data.viewport = Viewport {
            width_px: width_px.max(1),
            height_px: height_px.max(1),
            dpi_scale: if dpi_scale.is_finite() {
                dpi_scale.clamp(0.5, 4.0)
            } else {
                1.0
            },
        };
    }

    // ----- input & frame loop ------------------------------------------------------------

    /// Pumps worker results and schedules autosave. Called at the start of every frame.
    pub fn tick(&mut self, now_ms: i64) {
        self.data.now_ms = now_ms;
        // Deterministic demo clock: anchored at the configured data end time plus elapsed app
        // time, so demo panes tick their candle-close countdown without wall-clock reads.
        let started = *self.data.clock_started_ms.get_or_insert(now_ms);
        self.data.demo_now_ms = self
            .data
            .end_time_ms
            .saturating_add(now_ms.saturating_sub(started).max(0));
        self.live_feed.set_clock_ms(now_ms);
        self.pump_workers();
        self.sync_symbol_search();
        self.maybe_autosave(now_ms);
    }

    /// Builds one frame: pumps workers, runs the UI toolkit, applies actions, routes chart
    /// input and splices engine chart display lists (plus study legends) into the shell list.
    ///
    /// Also refreshes the projected UI Automation tree for the rendered frame and resolves a
    /// pending UI Automation focus request against that freshly laid-out tree.
    pub fn frame(
        &mut self,
        events: &[InputEvent],
        now_ms: i64,
        text: &mut dyn TextRasterizer,
    ) -> UiOutput {
        let output = self.frame_inner(events, now_ms, text);
        self.resolve_pending_uia_focus(output, now_ms, text)
    }

    fn frame_inner(
        &mut self,
        events: &[InputEvent],
        now_ms: i64,
        text: &mut dyn TextRasterizer,
    ) -> UiOutput {
        self.tick(now_ms);
        self.apply_viewport_events(events);
        self.sync_ui_config();
        self.ensure_text_buffers();
        let bounds = Rect::new(
            0.0,
            0.0,
            self.data.viewport.width_px as f32,
            self.data.viewport.height_px as f32,
        );
        let dpi = self.data.viewport.dpi_scale.max(0.5);
        let mut out = {
            let App {
                ui,
                clipboard,
                data,
                alerts,
                replay,
                ..
            } = self;
            ui.frame(
                FrameInput {
                    bounds,
                    events,
                    clipboard: clipboard.as_mut(),
                    time_ms: now_ms,
                    dpi_scale: dpi,
                    text,
                },
                |ui| ui_shell::build(ui, &*data, &alerts.engine, &*replay),
            )
        };
        let actions = out.actions.clone();
        // Snapshot before actions run: a toolkit-initiated close of the symbol search popup
        // (X, scrim, or Esc with focus on a dropdown/list) clears the open state inside
        // handle_actions, but the closing raw event must never reach the chart below.
        let symbol_search_was_open = self.data.symbol_search.open;
        let timeframe_menu_was_open = self.data.timeframe_menu.open;
        self.handle_actions(&actions, now_ms);
        self.handle_chart_input(
            events,
            &out,
            dpi,
            symbol_search_was_open,
            timeframe_menu_was_open,
        );
        self.attach_charts(&mut out, dpi);
        self.maybe_request_older_history();
        self.data.now_ms = now_ms;
        match crate::uia_app::project_output(&out) {
            Ok(tree) => self.last_uia_tree = tree,
            Err(_) => self.last_uia_tree = None,
        }
        out
    }

    /// Resolves a pending UI Automation focus request against the tree that was just laid out.
    ///
    /// The toolkit has no public focus setter, so keyboard focus is moved by cycling its focus
    /// order with synthetic Tab frames. The request is only honoured when the target is enabled
    /// and focusable in the active semantics tree (base layer, or the open modal); a request for
    /// a widget that vanished or was covered by a modal - for example UIA `SetFocus` on the
    /// toolbar Chart settings button followed by `Invoke` opening the Chart settings dialog -
    /// is dropped instead of cycling focus through the new modal. That keeps the modal's initial
    /// focus on its first non-input control so the first Escape closes it.
    fn resolve_pending_uia_focus(
        &mut self,
        mut output: UiOutput,
        now_ms: i64,
        text: &mut dyn TextRasterizer,
    ) -> UiOutput {
        let Some(target) = self.pending_uia_focus.take() else {
            return output;
        };
        if self.ui.focused() == Some(target) {
            return output;
        }
        let reachable = self.last_uia_tree.as_ref().is_some_and(|tree| {
            tree.node(target.raw())
                .is_some_and(|node| node.enabled && node.focusable)
        });
        if !reachable {
            return output;
        }
        let mut first_seen: Option<Id> = None;
        for step in 0..256 {
            let tab = [
                InputEvent::KeyDown {
                    key: Key::Tab,
                    modifiers: Modifiers::NONE,
                    repeat: false,
                },
                InputEvent::KeyUp {
                    key: Key::Tab,
                    modifiers: Modifiers::NONE,
                },
            ];
            output = self.frame_inner(&tab, now_ms, text);
            let focused = self.ui.focused();
            if focused == Some(target) {
                return output;
            }
            match first_seen {
                None => first_seen = focused,
                Some(first) if step > 0 && focused == Some(first) => return output,
                _ => {}
            }
        }
        output
    }

    fn apply_viewport_events(&mut self, events: &[InputEvent]) {
        for event in events {
            match event {
                InputEvent::Resize { width, height } => {
                    self.data.viewport.width_px = (*width).max(1);
                    self.data.viewport.height_px = (*height).max(1);
                }
                InputEvent::DpiChanged { scale } if scale.is_finite() => {
                    self.data.viewport.dpi_scale = scale.clamp(0.5, 4.0);
                }
                _ => {}
            }
        }
    }

    fn sync_ui_config(&mut self) {
        let theme = self.data.settings.theme.theme();
        if self.ui.theme() != &theme {
            self.ui.set_theme(theme);
        }
        if self.ui.reduced_motion() != self.data.settings.reduced_motion {
            self.ui
                .set_reduced_motion(self.data.settings.reduced_motion);
        }
    }

    fn ensure_text_buffers(&mut self) {
        if self.data.symbol_search.open {
            self.ui
                .set_text(ids::symbol_search_input(), &self.data.symbol_search.query);
        }
        if self.data.dialog == Some(Dialog::Import) {
            self.ui.set_text(ids::import_path(), &self.data.import.path);
            self.ui
                .set_text(ids::import_dataset(), &self.data.import.dataset_name);
            for index in 0..6 {
                self.ui.set_text(
                    ids::import_map_field(index),
                    &self.data.import.column_map[index],
                );
            }
        }
        if self.data.dialog == Some(Dialog::Export) {
            self.ui
                .set_text(ids::export_png_path(), &self.data.export.png_path);
            self.ui
                .set_text(ids::export_csv_path(), &self.data.export.csv_path);
            self.ui
                .set_text(ids::export_ws_path(), &self.data.export.workspace_path);
            self.ui
                .set_text(ids::export_import_path(), &self.data.export.import_path);
        }
        if self.data.dialog == Some(Dialog::DrawingText) {
            self.ui
                .set_text(ids::drawing_text_input(), &self.data.drawing_text_draft);
        }
        if self.data.dialog == Some(Dialog::DrawingProperties)
            && let Some(form) = &self.data.drawing_properties
        {
            self.ui.set_text(ids::drawing_prop_color(), &form.color);
            self.ui.set_text(ids::drawing_prop_opacity(), &form.opacity);
            self.ui.set_text(ids::drawing_prop_width(), &form.width);
            self.ui.set_text(ids::drawing_prop_text(), &form.text);
        }
        if self.data.timeframe_menu.open {
            self.ui
                .set_text(ids::tf_search_input(), &self.data.timeframe_menu.search);
        }
        if self.data.dialog == Some(Dialog::AlertEditor)
            && let Some(editor) = &self.data.alert_ui.editor
        {
            self.ui
                .set_text(ids::alert_editor_level(), &editor.level_text);
            self.ui
                .set_text(ids::alert_editor_webhook_url(), &editor.webhook_url);
            self.ui.set_text(
                ids::alert_editor_webhook_secret(),
                &crate::alerts_ui::masked_secret(&editor.webhook_secret),
            );
        }
        if self.data.dialog == Some(Dialog::ReplayStart) {
            self.ui
                .set_text(ids::replay_start_input(), &self.data.replay_ui.start_input);
        }
        if self.data.dialog == Some(Dialog::ChartSettings) {
            self.ui.set_text(
                ids::chart_settings_watermark_text(),
                self.data.chart_form.watermark_draft(),
            );
            if let Some(picker) = self
                .data
                .chart_dialog
                .as_ref()
                .and_then(|dialog| dialog.picker.as_ref())
            {
                self.ui
                    .set_text(ids::chart_picker_hex_input(), picker.hex_draft());
            }
        }
        if self.replay.is_active() {
            self.ui
                .set_text(ids::replay_jump_input(), &self.data.replay_ui.jump_input);
        }
    }

    // ----- persistence (background worker) ------------------------------------------------

    /// Flushes pending changes, writes a final snapshot and joins the persistence worker.
    /// Only called when the app exits (never from the frame loop).
    pub fn shutdown(&mut self) {
        self.pump_workers();
        let needs_final = self.data.dirty
            || self.data.persist_in_flight
            || self.data.persist_pending_snapshot
            || self.data.persist_unsnapshotted;
        if needs_final {
            let seq = self.data.persist_seq.wrapping_add(1);
            self.data.persist_seq = seq;
            let doc = self.build_document();
            let _ = self.persist.save(
                seq,
                doc,
                true,
                self.data.settings.clone(),
                self.data.show_watchlist,
                self.data.now_ms,
                self.alerts.state_json(),
            );
        }
        self.live_feed.shutdown_and_join();
        self.history_cache.flush_and_join();
        self.symbol_catalog.shutdown_and_join();
        self.source_clock.shutdown_and_join();
        self.alerts.shutdown_and_join();
        self.persist.shutdown_and_join();
        self.study_mgr.shutdown_and_join();
        self.export_mgr.shutdown_and_join();
    }

    // ----- worker pumps ------------------------------------------------------------------

    pub(crate) fn viewport_dpi(&self) -> f32 {
        self.data.viewport.dpi_scale.max(0.5)
    }

    // ----- history helpers ---------------------------------------------------------------

    // ----- edits, undo/redo ---------------------------------------------------------------

    // ----- toasts -------------------------------------------------------------------------

    pub(crate) fn push_toast(
        &mut self,
        kind: ochart_ui::StatusKind,
        title: impl Into<String>,
        message: impl Into<String>,
        action: Option<(Id, String)>,
    ) -> Id {
        let id = ids::toast(self.data.next_toast_id);
        self.data.next_toast_id = self.data.next_toast_id.wrapping_add(1);
        self.data.toasts.push(Toast {
            id,
            kind,
            title: title.into(),
            message: message.into(),
            action,
        });
        if self.data.toasts.len() > MAX_TOASTS {
            let overflow = self.data.toasts.len() - MAX_TOASTS;
            self.data.toasts.drain(0..overflow);
        }
        id
    }

    pub(crate) fn push_error_toast(
        &mut self,
        title: impl Into<String>,
        message: impl Into<String>,
    ) {
        let id = ids::toast(self.data.next_toast_id);
        self.data.next_toast_id = self.data.next_toast_id.wrapping_add(1);
        let action = Some((ids::toast_dismiss(id), String::from("Dismiss")));
        self.data.toasts.push(Toast {
            id,
            kind: ochart_ui::StatusKind::Error,
            title: title.into(),
            message: message.into(),
            action,
        });
        if self.data.toasts.len() > MAX_TOASTS {
            let overflow = self.data.toasts.len() - MAX_TOASTS;
            self.data.toasts.drain(0..overflow);
        }
    }

    // ----- commands -----------------------------------------------------------------------

    /// Executes a registered command id directly; returns true when the command was known.
    pub fn run_command(&mut self, command: &str) -> bool {
        let now = self.data.now_ms;
        self.execute_command(command, now)
    }

    // ----- dialogs ------------------------------------------------------------------------

    /// Opens a modal dialog. Opening Chart settings snapshots the committed chart settings and
    /// timezone as the preview baseline (Cancel/Esc reverts to it); switching away from Chart
    /// settings drops any unconfirmed preview.
    pub fn open_dialog(&mut self, dialog: Dialog) {
        self.data.context_menu = None;
        if self.data.dialog == Some(Dialog::ChartSettings) && dialog != Dialog::ChartSettings {
            self.data.chart_dialog = None;
            self.data.chart_form.sync_from(&self.data.settings.chart);
        }
        if dialog == Dialog::ChartSettings {
            self.begin_chart_settings_dialog();
        }
        self.data.dialog = Some(dialog);
    }

    /// Closes the open dialog, cancelling a running import job.
    pub fn close_dialog(&mut self) {
        if self.data.dialog == Some(Dialog::Import) {
            if let Some(token) = self.data.import_cancel.take() {
                token.cancel();
            }
            if !matches!(self.data.import.phase, ImportPhase::Configure) {
                self.data.import.phase = ImportPhase::Configure;
            }
        }
        if self.data.dialog == Some(Dialog::StudySettings) {
            self.data.study_editor = None;
        }
        if self.data.dialog == Some(Dialog::DrawingText) {
            self.data.drawing_text_target = None;
            self.data.drawing_text_draft.clear();
        }
        if self.data.dialog == Some(Dialog::DrawingProperties) {
            self.data.drawing_properties = None;
        }
        if self.data.dialog == Some(Dialog::WorkspaceImportConfirm) {
            self.data.export.pending_workspace = None;
        }
        if self.data.dialog == Some(Dialog::AlertEditor) {
            if let Some(editor) = self.data.alert_ui.editor.as_mut() {
                editor.webhook_secret.clear();
            }
            self.data.alert_ui.editor = None;
        }
        if self.data.dialog == Some(Dialog::ReplayStart) {
            self.data.replay_ui.start_error = None;
        }
        if self.data.dialog == Some(Dialog::ChartSettings) {
            // Cancel semantics: drop the preview and any open picker so the committed settings
            // render again; nothing was persisted while editing.
            self.data.chart_dialog = None;
            self.data.chart_form.sync_from(&self.data.settings.chart);
        }
        self.data.dialog = None;
    }

    /// Text currently held by the app clipboard.
    pub fn clipboard_text(&mut self) -> Option<String> {
        self.clipboard.get_text()
    }

    // ----- chart edits used by commands ---------------------------------------------------

    pub(crate) fn set_layout_mode_impl(&mut self, mode: LayoutMode) {
        // Switching layout explicitly leaves pane-maximize mode and restores pane order,
        // even when the requested layout is already `Single` (the maximized layout).
        if let Some(maximized) = self.data.maximized_pane.take()
            && maximized.source_index < self.data.panes.len()
        {
            self.data.panes.swap(0, maximized.source_index);
        }
        if self.data.layout_mode == mode {
            return;
        }
        let before = self.capture_edit();
        self.data.layout_mode = mode;
        let visible = mode.pane_count();
        if self.data.active_pane >= visible {
            self.data.active_pane = visible - 1;
        }
        // Inactive per-symbol drawings follow the active layout so switching layouts never
        // strands or duplicates another symbol's drawings.
        self.relabel_inactive_drawings_layout();
        self.sync_visible_loads();
        self.record_edit("Change layout", before);
    }

    /// Switches layout mode, recording an undo step and loading newly visible panes.
    pub fn set_layout_mode(&mut self, mode: LayoutMode) {
        self.set_layout_mode_impl(mode);
    }

    /// Selects pane slot `index` as the active pane (clamped to visible panes).
    pub fn set_active_pane(&mut self, index: usize) {
        let max_index = self.data.visible_panes().saturating_sub(1);
        let clamped = index.min(max_index);
        if self.data.active_pane != clamped {
            self.data.active_pane = clamped;
            self.data.selected_drawings.clear();
            self.drawing_drag = None;
            let primary = self.data.panes[self.data.active_index()].chart.selection;
            if let Some(id) = primary {
                self.data.selected_drawings.push(id);
            }
            self.refresh_status_feed_state();
            self.mark_dirty();
        }
    }

    /// Adds a demo symbol to the watchlist as an undoable edit.
    pub fn add_watchlist_symbol(&mut self, symbol: &str) -> bool {
        if !DEMO_SYMBOLS.contains(&symbol) || self.data.watchlist.iter().any(|item| item == symbol)
        {
            return false;
        }
        let before = self.capture_edit();
        self.data.watchlist.push(symbol.to_owned());
        let candidates = self.data.add_candidates().len();
        self.data.wl_candidate = self.data.wl_candidate.min(candidates.saturating_sub(1));
        self.record_edit("Add symbol", before);
        self.request_quotes();
        true
    }

    /// Removes a symbol from the watchlist as an undoable edit.
    pub fn remove_watchlist_symbol(&mut self, symbol: &str) -> bool {
        let Some(index) = self.data.watchlist.iter().position(|item| item == symbol) else {
            return false;
        };
        let before = self.capture_edit();
        self.data.watchlist.remove(index);
        let candidates = self.data.add_candidates().len();
        self.data.wl_candidate = self.data.wl_candidate.min(candidates.saturating_sub(1));
        self.record_edit("Remove symbol", before);
        self.push_toast(
            ochart_ui::StatusKind::Info,
            "Removed from watchlist",
            format!("{symbol} was removed from the watchlist."),
            Some((ids::toast_action_undo(), String::from("Undo"))),
        );
        true
    }

    /// Sets the app theme and persists it with the next autosave.
    pub fn set_theme(&mut self, kind: AppThemeKind) {
        if self.data.settings.theme != kind {
            self.data.settings.theme = kind;
            self.mark_dirty();
        }
    }

    /// Sets the display timezone if it is a bundled IANA zone.
    pub fn set_timezone(&mut self, name: &str) -> bool {
        if TimeZone::bundled(name).is_none() {
            return false;
        }
        if self.data.settings.timezone != name {
            self.data.settings.timezone = name.to_owned();
            for pane in &mut self.data.panes {
                let _ = pane.chart.set_timezone(name);
            }
            self.mark_dirty();
        }
        true
    }

    /// Enables or disables magnet OHLC snapping (strong sensitivity when enabled).
    pub fn set_magnet(&mut self, on: bool) {
        self.set_magnet_mode(if on {
            ochart_engine::MagnetMode::Strong
        } else {
            ochart_engine::MagnetMode::Off
        });
    }

    /// Sets the magnet sensitivity for crosshair and drawing snapping.
    ///
    /// Kept in sync with the persisted `magnet` bool so the toolbar toggle and settings dialog
    /// continue to work while finer magnet modes are available to the engine and later tools.
    pub fn set_magnet_mode(&mut self, mode: ochart_engine::MagnetMode) {
        let on = mode.is_enabled();
        if self.data.settings.magnet == on
            && self.data.settings.magnet_mode == mode
            && self
                .data
                .panes
                .iter()
                .all(|pane| pane.chart.magnet_mode() == mode)
        {
            return;
        }
        self.data.settings.magnet = on;
        self.data.settings.magnet_mode = mode;
        for pane in &mut self.data.panes {
            pane.chart.set_magnet_mode(mode);
        }
        self.mark_dirty();
    }

    /// Sets the left rail's vertical scroll offset in logical pixels.
    pub fn set_rail_scroll(&mut self, offset: f32) {
        self.ui
            .set_scroll_offset(ochart_ui::id("rail.scroll"), offset);
    }

    /// Closes any open toolkit popup (used by UI automation and tests).
    pub fn close_popup(&mut self) {
        self.ui.close_popup();
    }

    /// Arms or disarms Keep drawing (P2-24) and persists the preference.
    pub fn set_keep_drawing(&mut self, on: bool) {
        if self.data.settings.keep_drawing != on {
            self.data.settings.keep_drawing = on;
            self.mark_dirty();
        }
    }

    /// Current Keep drawing flag.
    pub fn keep_drawing(&self) -> bool {
        self.data.settings.keep_drawing
    }

    /// Current "Always remove locked drawings" option.
    pub fn always_remove_locked(&self) -> bool {
        self.data.settings.always_remove_locked
    }

    /// Current temporary Shift+click Measure readout, if any.
    pub fn temporary_measure(&self) -> Option<&crate::state::TemporaryMeasure> {
        self.data.temporary_measure.as_ref()
    }

    /// True when the right-side Object tree panel is visible.
    pub fn object_tree_visible(&self) -> bool {
        self.data.show_object_tree
    }

    /// Shows or hides the right-side Object tree / Data window panel.
    pub fn set_object_tree_visible(&mut self, visible: bool) {
        if self.data.show_object_tree != visible {
            self.data.show_object_tree = visible;
            self.mark_dirty();
        }
    }

    /// Current magnet sensitivity on the active pane.
    pub fn magnet_mode(&self) -> ochart_engine::MagnetMode {
        self.data
            .panes
            .get(self.data.active_index())
            .map(|pane| pane.chart.magnet_mode())
            .unwrap_or_default()
    }

    /// Sets the reduced-motion preference.
    pub fn set_reduced_motion(&mut self, on: bool) {
        if self.data.settings.reduced_motion != on {
            self.data.settings.reduced_motion = on;
            self.ui.set_reduced_motion(on);
            self.mark_dirty();
        }
    }

    /// Sets the compute-swarm worker count (1..=16) and work budget (100..=1_000_000 units).
    pub fn set_swarm_config(&mut self, workers: u32, budget_units: u64) {
        let workers = workers.clamp(1, 16);
        let budget_units = budget_units.clamp(100, 1_000_000);
        if self.data.settings.swarm_workers != workers
            || self.data.settings.swarm_budget_units != budget_units
        {
            self.data.settings.swarm_workers = workers;
            self.data.settings.swarm_budget_units = budget_units;
            self.mark_dirty();
        }
    }

    /// Sets whether studies execute through the compute swarm.
    ///
    /// Toggling the execution path immediately recomputes every study on loaded panes through the
    /// newly selected path (clearing values first) so the status strip never claims a mode that
    /// produced the currently displayed values.
    pub fn set_study_swarm_enabled(&mut self, on: bool) {
        if self.data.settings.study_swarm_enabled != on {
            self.data.settings.study_swarm_enabled = on;
            self.mark_dirty();
            for pane_index in 0..self.data.panes.len().min(MAX_PANES) {
                let pane = &self.data.panes[pane_index];
                if !pane.is_loaded() || pane.studies.is_empty() {
                    continue;
                }
                for study in &mut self.data.panes[pane_index].studies {
                    study.mark_calculating();
                }
                self.rebuild_pane_study_plots(pane_index);
                self.submit_studies(pane_index);
            }
        }
    }

    /// Sets default PNG export scale (true = 2x).
    pub fn set_export_scale_2x(&mut self, on: bool) {
        if self.data.settings.export_scale_2x != on {
            self.data.settings.export_scale_2x = on;
            self.mark_dirty();
        }
    }

    /// Sets whether PNG export includes drawings.
    pub fn set_export_include_drawings(&mut self, on: bool) {
        if self.data.settings.export_include_drawings != on {
            self.data.settings.export_include_drawings = on;
            self.mark_dirty();
        }
    }

    /// Overrides the feed state chip (used by feed layers and tests).
    pub fn set_feed_state(&mut self, state: FeedState) {
        self.data.feed_state = state;
    }

    /// Puts pane `index` into an explicit error state with `message`.
    pub fn set_pane_error(&mut self, index: usize, message: impl Into<String>) {
        if let Some(pane) = self.data.panes.get_mut(index) {
            pane.load = PaneLoadState::Error(message.into());
            pane.bars.clear();
            pane.forming = None;
            pane.invalidate_study_bars();
            pane.request_id = 0;
            for study in &mut pane.studies {
                study.mark_calculating();
            }
            let dpi = self.data.viewport.dpi_scale;
            let theme = self.data.settings.theme.chart_kind();
            let drawings = pane.chart.snapshot_drawings();
            pane.chart = Chart::empty(pane.chart_rect, chart_theme(theme, dpi, true));
            pane.chart.restore_drawings(drawings);
        }
        self.rebuild_pane_study_plots(index);
    }
}

impl App {
    // ----- alerts: evaluation, notifications and delivery ----------------------------------

    // ----- alerts, notifications, replay, live-feed and UIA accessors ---------------------

    // ----- live feed accessors --------------------------------------------------------------

    /// Explicit live-feed state of pane `index`.
    pub fn pane_feed_state(&self, index: usize) -> Option<&PaneFeedState> {
        self.data.panes.get(index).map(|pane| &pane.feed_state)
    }

    /// Number of malformed WebSocket messages ignored for pane `index`.
    pub fn pane_feed_malformed(&self, index: usize) -> u64 {
        self.data
            .panes
            .get(index)
            .map_or(0, |pane| pane.feed_malformed)
    }

    /// Last live-feed issue recorded for pane `index`.
    pub fn pane_feed_error(&self, index: usize) -> Option<&str> {
        self.data
            .panes
            .get(index)
            .and_then(|pane| pane.feed_error.as_deref())
    }

    /// Recent feed state transitions of pane `index` in arrival order (bounded log).
    pub fn pane_feed_transitions(&self, index: usize) -> Vec<&PaneFeedState> {
        self.data
            .feed_transitions
            .iter()
            .filter(|(pane, _)| *pane == index)
            .map(|(_, state)| state)
            .collect()
    }

    /// Forming bar currently attached to pane `index`.
    pub fn pane_forming(&self, index: usize) -> Option<&FormingBar> {
        self.data
            .panes
            .get(index)
            .and_then(|pane| pane.forming.as_ref())
    }

    /// Trades accumulated in the forming tick bar of pane `index` (0 when none is open).
    pub fn pane_tick_forming_trades(&self, index: usize) -> u32 {
        self.data
            .panes
            .get(index)
            .map_or(0, |pane| pane.tick_forming_trades)
    }

    /// UTC epoch milliseconds where the loaded tick history of pane `index` begins.
    pub fn pane_tick_history_start_ms(&self, index: usize) -> Option<i64> {
        self.data
            .panes
            .get(index)
            .and_then(|pane| pane.tick_history_start_ms)
    }

    /// Honest plain-language tick-history note of pane `index`.
    pub fn pane_tick_history_note(&self, index: usize) -> Option<&str> {
        self.data
            .panes
            .get(index)
            .and_then(|pane| pane.tick_history_note.as_deref())
    }

    /// True when tick pane `index` uses a live-stream-only venue trade feed.
    pub fn pane_tick_stream_only(&self, index: usize) -> bool {
        self.data
            .panes
            .get(index)
            .is_some_and(|pane| pane.tick_stream_only)
    }

    /// Trades loaded for tick pane `index` (backfill plus accepted live trades).
    pub fn pane_tick_history_trades(&self, index: usize) -> usize {
        self.data
            .panes
            .get(index)
            .map_or(0, |pane| pane.tick_history_trades)
    }

    /// History-start marker currently attached to pane `index`'s engine chart.
    pub fn pane_history_start(&self, index: usize) -> Option<&ochart_engine::HistoryStart> {
        self.data
            .panes
            .get(index)
            .and_then(|pane| pane.chart.history_start.as_ref())
    }

    /// True when older-history paging for pane `index` is exhausted (or unavailable).
    pub fn pane_history_exhausted(&self, index: usize) -> bool {
        self.data
            .panes
            .get(index)
            .is_some_and(|pane| pane.history_exhausted)
    }

    /// Whether the grouped timeframe dropdown is open.
    pub fn timeframe_menu_open(&self) -> bool {
        self.data.timeframe_menu.open
    }

    /// Starred interval favourites of the current app preferences.
    pub fn timeframe_favourites(&self) -> &[Timeframe] {
        &self.data.settings.timeframe_favourites
    }

    /// Search / custom interval draft shown in the timeframe menu.
    pub fn timeframe_search_draft(&self) -> &str {
        &self.data.timeframe_menu.search
    }

    /// Inline validation or capability error shown in the timeframe menu.
    pub fn timeframe_search_error(&self) -> Option<&str> {
        self.data.timeframe_menu.error.as_deref()
    }

    /// Cumulative coalescing counters for live WebSocket update batches.
    pub fn live_update_stats(&self) -> LiveUpdateStats {
        self.live_stats
    }

    /// Drains the recorded live-update latency samples (socket receipt instant to app apply
    /// instant), used by latency probes and diagnostics.
    pub fn take_live_latency_samples(&mut self) -> Vec<LiveLatencySample> {
        std::mem::take(&mut self.live_latency_samples)
    }

    /// Cumulative number of bar updates queued by WebSocket workers since the app opened (a
    /// test hook to wait until a venue burst is queued before pumping a single frame).
    pub fn queued_live_updates(&self) -> u64 {
        self.live_feed.queued_updates()
    }

    /// Venue metadata catalog shown by the picker and About dialog.
    pub fn venue_catalog(&self) -> &[VenueInfo] {
        &self.data.venue_catalog
    }

    /// Symbol catalog snapshot for a venue code (None for DEMO, datasets or unknown venues).
    pub fn symbol_catalog(&self, venue: &str) -> Option<&crate::symbol_catalog::VenueCatalog> {
        self.data.symbol_catalog.get(venue)
    }

    /// Ranked, capped canonical symbol names for a venue and search query.
    pub fn symbol_matches(&self, venue: &str, query: &str) -> Vec<String> {
        if venue.eq_ignore_ascii_case(DEMO_VENUE)
            || venue.eq_ignore_ascii_case(crate::state::DATASET_VENUE)
        {
            let needle = query.trim().to_ascii_lowercase();
            return crate::state::DEMO_SYMBOLS
                .iter()
                .copied()
                .filter(|symbol| needle.is_empty() || symbol.to_ascii_lowercase().contains(&needle))
                .map(str::to_owned)
                .collect();
        }
        self.data
            .symbol_catalog
            .matches(venue, query, crate::symbol_catalog::SYMBOL_RESULT_LIMIT)
            .symbols
            .into_iter()
            .map(|symbol| symbol.symbol().to_owned())
            .collect()
    }

    /// Requests a symbol-catalog refresh (or retry after a failure) for a live venue.
    ///
    /// Returns true when a refresh worker is in flight for the venue afterwards. Unknown,
    /// DEMO and dataset venues return false.
    pub fn refresh_symbol_catalog(&mut self, venue: &str) -> bool {
        let key = venue.trim().to_ascii_uppercase();
        if !self.data.symbol_catalog.contains_venue(&key) {
            return false;
        }
        self.ensure_symbol_catalog(&key, true, true);
        self.symbol_catalog.is_in_flight(&key)
    }

    // ----- UI Automation wiring -------------------------------------------------------------

    /// Last projected UI Automation tree (after the most recent rendered frame).
    pub fn uia_tree(&self) -> Option<&UiaTree> {
        self.last_uia_tree.as_ref()
    }

    /// Returns the current projected tree when it differs from the last one handed to the
    /// bridge. The window loop passes the result to `UiaBridge::update_tree`.
    pub fn take_uia_update(&mut self) -> Option<UiaTree> {
        let current = self.last_uia_tree.clone()?;
        if self.pushed_uia_tree.as_ref() == Some(&current) {
            return None;
        }
        self.pushed_uia_tree = Some(current.clone());
        Some(current)
    }

    /// Applies one UI Automation action request to the same handlers the pointer/keyboard paths
    /// use. Returns false for stale, unknown, disabled or unsupported requests.
    pub fn dispatch_uia_request(&mut self, request: UiaActionRequest) -> bool {
        let Some(tree) = self.last_uia_tree.clone() else {
            return false;
        };
        let Some(node) = tree.node(request.node_id).cloned() else {
            return false;
        };
        let widget = Id::from_raw(node.id);
        let now = self.data.now_ms;
        match request.action {
            UiaAction::Invoke => {
                if !node.enabled || !node.actions.contains(&UiaAction::Invoke) {
                    return false;
                }
                self.handle_actions(&[ochart_ui::UiAction::Clicked(widget)], now);
                true
            }
            UiaAction::Toggle => {
                if !node.enabled || !node.actions.contains(&UiaAction::Toggle) {
                    return false;
                }
                let next = node.checked != Some(true);
                self.handle_actions(
                    &[ochart_ui::UiAction::Toggled {
                        id: widget,
                        value: next,
                    }],
                    now,
                );
                true
            }
            UiaAction::SetValue => {
                if !node.enabled || node.value_is_read_only() {
                    return false;
                }
                let Some(value) = request.value else {
                    return false;
                };
                self.handle_actions(
                    &[ochart_ui::UiAction::TextChanged {
                        id: widget,
                        text: value,
                    }],
                    now,
                );
                true
            }
            UiaAction::Select => {
                if !node.enabled || !node.actions.contains(&UiaAction::Select) {
                    return false;
                }
                let Some(parent_id) = node.parent else {
                    return false;
                };
                let Some(parent) = tree.node(parent_id).cloned() else {
                    return false;
                };
                let parent_widget = Id::from_raw(parent.id);
                match parent.role {
                    ochart_platform::uia::UiaRole::TabList
                        if parent_widget == ids::alerts_tabs() =>
                    {
                        let Some(index) =
                            crate::uia_app::child_index(&tree, node.id).map(|(_, _, i)| i)
                        else {
                            return false;
                        };
                        self.handle_actions(
                            &[ochart_ui::UiAction::TabSelected {
                                id: parent_widget,
                                index,
                            }],
                            now,
                        );
                        true
                    }
                    ochart_platform::uia::UiaRole::List if parent_widget == ids::wl_list() => {
                        let index = crate::uia_app::realized_item_index(
                            parent_widget,
                            node.id,
                            self.data.watchlist.len(),
                        )
                        .or_else(|| crate::uia_app::child_index(&tree, node.id).map(|(_, _, i)| i));
                        let Some(index) = index else {
                            return false;
                        };
                        self.handle_actions(
                            &[ochart_ui::UiAction::ListSelected {
                                id: parent_widget,
                                index,
                            }],
                            now,
                        );
                        true
                    }
                    _ => false,
                }
            }
            UiaAction::Focus => {
                if !node.enabled || !node.focusable {
                    return false;
                }
                self.pending_uia_focus = Some(widget);
                true
            }
        }
    }
}
