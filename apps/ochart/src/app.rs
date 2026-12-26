//! Application orchestrator: headless-testable state machine, workspace persistence on a
//! background worker, background data/study/export workers, command dispatch, chart input
//! routing and display-list assembly.

use std::fmt;
use std::sync::Arc;

use ochart_alerts::{AlertEvent, DeliveryAttempt, DeliveryOutcome};
use ochart_core::civil::TimeZone;
use ochart_core::{BarUpdate, ClosedBar, FormingBar, SeriesKey, Timeframe};
use ochart_engine::{
    Chart, ChartTheme, Drawing, DrawingId, DrawingTool, InputModifiers, SeriesData, SeriesKind,
    ThemeKind as ChartThemeKind, TimeScale,
};
use ochart_indicators::{BuiltinCatalog, CancelToken};
use ochart_platform::uia::{UiaAction, UiaActionRequest, UiaTree};
use ochart_platform::{Clipboard, InputEvent, Key, Modifiers};
use ochart_render::{Color, Rect};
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
    AdapterProvider, LiveApply, LiveFeedManager, LiveFeedOptions, LiveMessage, Wave1AdapterProvider,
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
    self, StudyEditorState, StudyExecMode, StudyInstance, StudyManager, StudyMessage, StudyOutcome,
    StudyRequestMsg, StudySpec, snapshot_studies,
};
use crate::ui_shell;

#[path = "app_actions.rs"]
mod actions;
#[path = "app_input.rs"]
mod input;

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
    pub(crate) study_tokens: [Option<CancelToken>; MAX_PANES],
    pub(crate) alerts: AlertManager,
    pub(crate) replay: ReplayController,
    pub(crate) live_feed: LiveFeedManager,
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

pub(crate) fn chart_theme(kind: ChartThemeKind, dpi: f32, active: bool) -> ChartTheme {
    let mut theme = ChartTheme::from_kind(kind);
    let scale = dpi.clamp(0.5, 4.0);
    theme.axis_font_px *= scale;
    theme.label_font_px *= scale;
    theme.axis_width *= scale;
    theme.time_axis_height *= scale;
    theme.pane_gap *= scale;
    theme.stroke_width = (theme.stroke_width * scale).max(1.0);
    theme.candle_stroke_width = (theme.candle_stroke_width * scale).max(1.0);
    theme.grid_width = (theme.grid_width * scale).max(1.0);
    theme.crosshair_width = (theme.crosshair_width * scale).max(1.0);
    if !active {
        theme.selection = Color::TRANSPARENT;
    }
    theme
}

fn build_chart(
    settings: &AppSettings,
    config: &PaneConfig,
    bars: &[ClosedBar],
    forming: Option<FormingBar>,
    area: Rect,
    dpi: f32,
) -> Chart {
    let key = config.display_key();
    let series = SeriesData::new(key, SeriesKind::Candles, bars.to_vec())
        .with_volume(true)
        .with_forming(forming);
    let mut chart = Chart::new(area, series);
    chart.set_theme(chart_theme(settings.theme.chart_kind(), dpi, true));
    let _ = chart.set_timezone(&settings.timezone);
    chart.magnet = settings.magnet;
    for pane in &mut chart.panes {
        let mut scale = TimeScale::with_bar_width(DEFAULT_BAR_WIDTH_DIP * dpi.clamp(0.5, 4.0));
        scale.right_offset = 5.0;
        pane.time_scale = scale;
    }
    chart.refresh_scales();
    chart
}

fn engine_modifiers(modifiers: Modifiers) -> InputModifiers {
    InputModifiers::new(modifiers.shift, modifiers.ctrl, modifiers.alt)
}

fn quote_from_bars(bars: &[ClosedBar]) -> Option<Quote> {
    let last = bars.last()?;
    let previous = if bars.len() >= 2 {
        bars[bars.len() - 2].close()
    } else {
        last.open()
    };
    Some(feed::quote_from_closes(previous, last.close()))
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
        data.base_document = base_document;
        data.load_warnings = warnings.clone();
        // UI-only sidecar preferences (theme disambiguates high contrast; the workspace
        // `System` mapping is the lossless fallback when the sidecar is absent).
        let stored = load_prefs(&data.dirs.workspace_dir);
        if let Some(theme) = stored.theme {
            data.settings.theme = theme;
        }
        data.settings.reduced_motion = stored.reduced_motion;
        data.settings.sound = stored.sound;
        data.settings.local_webhook_opt_in = stored.local_webhook;
        data.settings.swarm_workers = stored.swarm_workers;
        data.settings.swarm_budget_units = stored.swarm_budget;
        data.show_watchlist = stored.show_watchlist;
        data.settings.study_swarm_enabled = stored.study_swarm;
        data.settings.export_scale_2x = stored.export_scale_2x;
        data.settings.export_include_drawings = stored.export_include_drawings;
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
            study_tokens: std::array::from_fn(|_| None),
            alerts,
            replay: ReplayController::new(),
            live_feed,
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
        studies::legend_lines(pane, &self.data.catalog, pane_legend_decimals(pane))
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

    /// Current symbol filter text in the top bar search box.
    pub fn search_text(&self) -> &str {
        &self.data.search_text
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
        self.live_feed.set_clock_ms(now_ms);
        self.pump_workers();
        self.maybe_autosave(now_ms);
    }

    /// Builds one frame: pumps workers, runs the UI toolkit, applies actions, routes chart
    /// input and splices engine chart display lists (plus study legends) into the shell list.
    ///
    /// Also refreshes the projected UI Automation tree for the rendered frame.
    pub fn frame(
        &mut self,
        events: &[InputEvent],
        now_ms: i64,
        text: &mut dyn TextRasterizer,
    ) -> UiOutput {
        self.run_pending_uia_focus(now_ms, text);
        self.frame_inner(events, now_ms, text)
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
        self.handle_actions(&actions, now_ms);
        self.handle_chart_input(events, &out, dpi);
        self.attach_charts(&mut out, dpi);
        self.maybe_request_older_history();
        self.data.now_ms = now_ms;
        match crate::uia_app::project_output(&out) {
            Ok(tree) => self.last_uia_tree = tree,
            Err(_) => self.last_uia_tree = None,
        }
        out
    }

    /// Moves keyboard focus to `pending_uia_focus` by cycling the toolkit's focus order with
    /// synthetic Tab keys (the toolkit has no public focus setter).
    fn run_pending_uia_focus(&mut self, now_ms: i64, text: &mut dyn TextRasterizer) {
        let Some(target) = self.pending_uia_focus.take() else {
            return;
        };
        if self.ui.focused() == Some(target) {
            return;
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
            let _ = self.frame_inner(&tab, now_ms, text);
            let focused = self.ui.focused();
            if focused == Some(target) {
                return;
            }
            match first_seen {
                None => first_seen = focused,
                Some(first) if step > 0 && focused == Some(first) => return,
                _ => {}
            }
        }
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
        self.ui.set_text(ids::top_search(), &self.data.search_text);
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
        if self.replay.is_active() {
            self.ui
                .set_text(ids::replay_jump_input(), &self.data.replay_ui.jump_input);
        }
    }

    // ----- persistence (background worker) ------------------------------------------------

    pub(crate) fn capture_view(&self) -> ViewSnapshot {
        ViewSnapshot {
            watchlist: self.data.watchlist.clone(),
            layout_mode: self.data.layout_mode,
            panes: self
                .data
                .panes
                .iter()
                .map(|pane| pane.config.clone())
                .collect(),
            active_pane: self.data.active_pane,
        }
    }

    pub(crate) fn build_document(&self) -> WorkspaceDocument {
        let mut doc = self.data.base_document.clone();
        doc.schema_version = SCHEMA_VERSION;
        doc.preferences.theme = match self.data.settings.theme {
            AppThemeKind::Dark => StoredTheme::Dark,
            AppThemeKind::Light => StoredTheme::Light,
            AppThemeKind::HighContrast => StoredTheme::System,
        };
        doc.preferences.timezone = self.data.settings.timezone.clone();
        doc.preferences.snap_to_ohlc = self.data.settings.magnet;
        doc.preferences.show_grid = true;
        doc.preferences.show_crosshair = true;
        doc.preferences.default_timeframe = self.data.panes[self.data.active_index()]
            .config
            .timeframe
            .code()
            .to_owned();
        doc.watchlists = vec![StoredWatchlist {
            id: String::from("default"),
            name: String::from("Watchlist"),
            entries: self
                .data
                .watchlist
                .iter()
                .map(|symbol| SeriesRef {
                    symbol: symbol.clone(),
                    venue: Some(String::from(DEMO_VENUE)),
                    timeframe: String::from("1m"),
                    dataset_id: None,
                })
                .collect(),
        }];
        let layout_id = self.data.layout_mode.layout_id().to_owned();
        let panes: Vec<StoredPane> = self
            .data
            .panes
            .iter()
            .enumerate()
            .take(MAX_PANES)
            .map(|(index, pane)| {
                let config = &pane.config;
                let series = match &config.dataset {
                    Some(dataset) => SeriesRef {
                        symbol: dataset.clone(),
                        venue: Some(String::from(crate::state::DATASET_VENUE)),
                        timeframe: config.timeframe.code().to_owned(),
                        dataset_id: Some(dataset.clone()),
                    },
                    None => SeriesRef {
                        symbol: config.symbol.clone(),
                        venue: Some(config.venue.clone()),
                        timeframe: config.timeframe.code().to_owned(),
                        dataset_id: None,
                    },
                };
                StoredPane {
                    id: format!("pane{index}"),
                    title: None,
                    series: Some(series),
                }
            })
            .collect();
        let layout = Layout {
            id: layout_id.clone(),
            name: String::from("Main"),
            active_pane: self.data.active_index().min(panes.len().saturating_sub(1)),
            panes,
        };
        doc.active_layout = Some(layout.id.clone());
        doc.layouts = vec![layout];
        // Studies of every pane slot (including hidden panes) bound to pane ids.
        let mut stored_studies = Vec::new();
        for (index, pane) in self.data.panes.iter().enumerate().take(MAX_PANES) {
            for study in &pane.studies {
                stored_studies.push(StoredStudy {
                    id: format!("p{index}-{}", study.id),
                    indicator_id: study.indicator_id.clone(),
                    layout_id: Some(layout_id.clone()),
                    pane_id: Some(format!("pane{index}")),
                    label: None,
                    visible: study.visible,
                    settings: studies::settings_to_storage(&study.settings),
                });
            }
        }
        doc.studies = stored_studies;
        // Drawings of every pane slot in data space.
        let mut stored_drawings = Vec::new();
        for (index, pane) in self.data.panes.iter().enumerate().take(MAX_PANES) {
            for drawing in pane.chart.snapshot_drawings() {
                if let Some(stored) = drawings_ui::drawing_to_storage(index, &layout_id, &drawing) {
                    stored_drawings.push(stored);
                }
            }
        }
        doc.drawings = stored_drawings;
        // Lossy workspace mirror of the alert rules; the authoritative rule definitions and all
        // runtime state live in the `alert-state.json` sidecar written by the persistence worker.
        doc.alerts = self
            .alerts
            .engine
            .rules()
            .iter()
            .map(crate::alerts_ui::rule_to_record)
            .collect();
        doc
    }

    pub(crate) fn enqueue_persist(&mut self, snapshot: bool) {
        if self.data.persist_in_flight {
            self.data.persist_pending_snapshot |= snapshot;
            self.data.autosave = AutosaveState::Pending;
            return;
        }
        let seq = self.data.persist_seq.wrapping_add(1).max(1);
        self.data.persist_seq = seq;
        let doc = self.build_document();
        let sent = self.persist.save(
            seq,
            doc,
            snapshot,
            self.data.settings.clone(),
            self.data.show_watchlist,
            self.data.now_ms,
            self.alerts.state_json(),
        );
        if sent {
            self.data.persist_in_flight = true;
            self.data.persist_sent_seq = seq;
            self.data.dirty = false;
            self.data.autosave = AutosaveState::Pending;
        } else {
            self.data.autosave =
                AutosaveState::Failed(String::from("persistence worker is not running"));
            self.push_error_toast(
                "Save failed",
                "The background persistence worker is not running.",
            );
        }
    }

    pub(crate) fn mark_dirty(&mut self) {
        self.data.dirty = true;
        self.data.autosave = AutosaveState::Pending;
        self.data.last_change_ms = self.data.now_ms;
    }

    fn maybe_autosave(&mut self, now_ms: i64) {
        if self.data.persist_in_flight {
            return;
        }
        if self.data.dirty {
            if now_ms.saturating_sub(self.data.last_change_ms) < AUTOSAVE_DEBOUNCE_MS {
                return;
            }
            let snapshot =
                now_ms.saturating_sub(self.data.last_snapshot_ms) >= AUTOSAVE_SNAPSHOT_INTERVAL_MS;
            self.enqueue_persist(snapshot);
        }
    }

    /// Enqueues a workspace snapshot on the persistence worker (never blocks the UI thread).
    pub fn save_snapshot(&mut self) -> Result<(), String> {
        self.data.persist_notify_save = true;
        if self.data.persist_in_flight {
            self.data.persist_pending_snapshot = true;
            self.data.autosave = AutosaveState::Pending;
            return Ok(());
        }
        self.enqueue_persist(true);
        if self.data.persist_in_flight {
            Ok(())
        } else {
            Err(String::from("persistence worker is not running"))
        }
    }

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
        self.alerts.shutdown_and_join();
        self.persist.shutdown_and_join();
        self.study_mgr.shutdown_and_join();
        self.export_mgr.shutdown_and_join();
    }

    // ----- worker pumps ------------------------------------------------------------------

    pub(crate) fn viewport_dpi(&self) -> f32 {
        self.data.viewport.dpi_scale.max(0.5)
    }

    fn pump_workers(&mut self) {
        self.pump_feed();
        self.pump_live_feed();
        self.pump_alerts();
        self.pump_persist();
        self.pump_studies();
        self.pump_exports();
        self.update_live_stale();
        self.advance_replay();
        self.data.pending_jobs = self.feed.pending_jobs() + self.live_feed.pending_jobs();
    }

    /// Recomputes the status-strip feed chip from replay/live state of the active pane.
    pub(crate) fn refresh_status_feed_state(&mut self) {
        if self.replay.is_active() {
            self.data.feed_state = FeedState::Replay;
            return;
        }
        let index = self.data.active_index();
        let state = self.data.panes[index].feed_state.clone();
        self.data.feed_state = match state {
            PaneFeedState::Demo => FeedState::Live,
            other => other.to_feed_state(),
        };
    }

    fn refresh_status_if_pane(&mut self, pane: usize) {
        if pane == self.data.active_index() {
            self.refresh_status_feed_state();
        }
    }

    fn pump_alerts(&mut self) {
        if self.alerts.apply_finished_deliveries() {
            self.mark_dirty();
        }
        let saves = self.alerts.poll_webhook_saves();
        for result in saves {
            // Apply a worker result only when it belongs to the rule's latest save generation,
            // the rule still exists, and its webhook is still pending. Results from an earlier
            // save/edit, a re-save without a webhook, or a deleted rule are dropped silently
            // (no state overwrite, toast, notification or error log).
            let current_generation = self
                .data
                .alert_ui
                .webhook_generations
                .get(&result.rule_id)
                .copied();
            let pending = matches!(
                self.data.alert_ui.webhook_validation.get(&result.rule_id),
                Some(crate::alerts_ui::WebhookValidationState::Pending)
            );
            if current_generation != Some(result.generation)
                || !pending
                || self.alerts.engine.rule(&result.rule_id).is_none()
            {
                continue;
            }
            match result.outcome {
                Ok(()) => {
                    self.data.alert_ui.webhook_validation.insert(
                        result.rule_id,
                        crate::alerts_ui::WebhookValidationState::Valid,
                    );
                }
                Err(reason) => {
                    let rule_id = result.rule_id;
                    self.data.alert_ui.webhook_validation.insert(
                        rule_id.clone(),
                        crate::alerts_ui::WebhookValidationState::Invalid(reason.clone()),
                    );
                    let title = format!("Webhook disabled for {rule_id}");
                    let message = format!(
                        "{reason}. The rule stays active for chart alerts; webhook delivery is disabled until the URL is saved again."
                    );
                    let id = self.data.next_notification_id;
                    self.data.next_notification_id = id.wrapping_add(1).max(1);
                    self.data
                        .notifications
                        .push(crate::alerts_ui::NotificationEntry {
                            id,
                            rule_id: rule_id.clone(),
                            title: title.clone(),
                            message: message.clone(),
                            timestamp_ms: self.data.now_ms,
                            read: false,
                        });
                    if self.data.notifications.len() > MAX_NOTIFICATIONS {
                        let overflow = self.data.notifications.len() - MAX_NOTIFICATIONS;
                        self.data.notifications.drain(0..overflow);
                    }
                    let _ = self.push_toast(
                        ochart_ui::StatusKind::Warning,
                        title.clone(),
                        message.clone(),
                        Some((ids::toast_action_notifications(), String::from("View"))),
                    );
                    crate::crashlog::record_error_default(
                        "alerts",
                        &format!("webhook validation failed for {rule_id}: {reason}"),
                    );
                    self.mark_dirty();
                }
            }
        }
    }

    fn pump_live_feed(&mut self) {
        let messages = self.live_feed.poll();
        for message in messages {
            match message {
                LiveMessage::History {
                    conn_id,
                    pane,
                    job_id,
                    series,
                    venue,
                    result,
                    elapsed_ms: _,
                } => {
                    if self.live_feed.active_conn(pane) != Some(conn_id) {
                        continue;
                    }
                    let matches = self.data.panes.get(pane).is_some_and(|pane_rt| {
                        pane_rt.request_id == job_id
                            && pane_rt.config.series_key().as_ref() == Some(&series)
                    });
                    if !matches {
                        continue;
                    }
                    match result {
                        Ok(updates) => {
                            match self.live_feed.insert_history(pane, series.clone(), updates) {
                                Ok(history) => {
                                    self.apply_live_history_to_pane(
                                        pane, conn_id, &series, &venue, history,
                                    );
                                }
                                Err(error) => self.fail_live_history(pane, &venue, &series, &error),
                            }
                        }
                        Err(error) => self.fail_live_history(pane, &venue, &series, &error),
                    }
                }
                LiveMessage::State {
                    conn_id,
                    pane,
                    state,
                } => {
                    if self.live_feed.active_conn(pane) == Some(conn_id) {
                        self.record_feed_transition(pane, state.clone());
                        if let Some(pane_rt) = self.data.panes.get_mut(pane) {
                            pane_rt.feed_state = state;
                            self.refresh_status_if_pane(pane);
                        }
                    }
                }
                LiveMessage::Updates {
                    conn_id,
                    pane,
                    updates,
                } => {
                    if self.live_feed.active_conn(pane) == Some(conn_id) {
                        self.on_live_updates(pane, updates);
                    }
                }
                LiveMessage::ProtocolIssue {
                    conn_id,
                    pane,
                    detail,
                } => {
                    if self.live_feed.active_conn(pane) == Some(conn_id)
                        && let Some(pane_rt) = self.data.panes.get_mut(pane)
                    {
                        pane_rt.feed_malformed = pane_rt.feed_malformed.saturating_add(1);
                        pane_rt.feed_error = Some(detail);
                    }
                }
                LiveMessage::Fatal {
                    conn_id,
                    pane,
                    detail,
                } => {
                    if self.live_feed.active_conn(pane) == Some(conn_id) {
                        self.record_feed_transition(pane, PaneFeedState::Offline(detail.clone()));
                        if let Some(pane_rt) = self.data.panes.get_mut(pane) {
                            pane_rt.feed_state = PaneFeedState::Offline(detail.clone());
                            pane_rt.feed_error = Some(detail);
                        }
                        self.refresh_status_if_pane(pane);
                    }
                }
                LiveMessage::GapHistory {
                    conn_id,
                    pane,
                    updates,
                    error,
                    elapsed_ms: _,
                } => {
                    if self.live_feed.active_conn(pane) == Some(conn_id) {
                        if let Some(detail) = error
                            && let Some(pane_rt) = self.data.panes.get_mut(pane)
                        {
                            pane_rt.feed_error =
                                Some(format!("history refetch after reconnect failed: {detail}"));
                        }
                        if !updates.is_empty() {
                            self.on_gap_history(pane, updates);
                        }
                    }
                }
                LiveMessage::OlderHistory {
                    conn_id,
                    pane,
                    job_id,
                    series,
                    before_time,
                    result,
                    elapsed_ms: _,
                } => {
                    if self.live_feed.active_conn(pane) == Some(conn_id) {
                        self.on_older_history(pane, job_id, &series, before_time, result);
                    }
                }
            }
        }
    }

    fn fail_live_history(&mut self, pane: usize, venue: &str, series: &SeriesKey, error: &str) {
        if self.replay_locked_pane_index(pane) {
            return;
        }
        if let Some(pane_rt) = self.data.panes.get_mut(pane) {
            pane_rt.load = PaneLoadState::Error(format!("{venue} {}: {error}", series.symbol()));
            pane_rt.feed_state = PaneFeedState::Offline(error.to_owned());
            pane_rt.feed_error = Some(error.to_owned());
            pane_rt.bars.clear();
            pane_rt.forming = None;
            pane_rt.older_loading = false;
            pane_rt.older_requested = 0;
            pane_rt.older_retries = 0;
            pane_rt.older_retry_after_ms = 0;
            pane_rt.series_revision = pane_rt.series_revision.saturating_add(1);
            pane_rt.study_job_id = 0;
            for study in &mut pane_rt.studies {
                study.mark_calculating();
            }
        }
        self.rebuild_pane_study_plots(pane);
        self.refresh_status_if_pane(pane);
    }

    fn apply_live_history_to_pane(
        &mut self,
        pane_index: usize,
        conn_id: u64,
        series: &SeriesKey,
        venue: &str,
        history: crate::live_feed::LiveHistory,
    ) {
        // Defense in depth: live history never overwrites a pane that is replaying.
        if self.replay_locked_pane_index(pane_index) {
            return;
        }
        let dpi = self.data.viewport.dpi_scale;
        let settings = self.data.settings.clone();
        let now = self.data.now_ms;
        let forming = history.forming;
        let last_closed = history.bars.last().copied();
        let Some(pane) = self.data.panes.get_mut(pane_index) else {
            return;
        };
        let mut chart = build_chart(
            &settings,
            &pane.config,
            &history.bars,
            forming,
            pane.chart_rect,
            dpi,
        );
        let drawings = pane.chart.snapshot_drawings();
        let selection = pane.chart.selection;
        chart.restore_drawings(drawings);
        if let Some(id) = selection {
            let _ = chart.select_drawing(Some(id));
        }
        pane.bars = history.bars;
        pane.forming = forming;
        pane.load = PaneLoadState::Loaded;
        pane.chart = chart;
        pane.series_revision = pane.series_revision.saturating_add(1);
        pane.study_job_id = 0;
        pane.feed_error = None;
        pane.feed_last_message_ms = Some(now);
        pane.older_loading = false;
        pane.older_requested = 0;
        pane.history_exhausted = false;
        pane.older_retries = 0;
        pane.older_retry_after_ms = 0;
        let latest_time = pane
            .forming
            .as_ref()
            .map(FormingBar::time)
            .or_else(|| pane.bars.last().map(ClosedBar::time));
        for study in &mut pane.studies {
            study.mark_calculating();
        }
        if let Some(quote) = quote_from_bars(&pane.bars) {
            self.data.quotes.insert(series.symbol().to_owned(), quote);
        }
        self.rebuild_pane_study_plots(pane_index);
        self.prune_selection();
        self.submit_studies(pane_index);
        let started = self
            .live_feed
            .start_live(pane_index, conn_id, series.clone(), venue);
        let _ = (latest_time, now);
        let next_state = match &started {
            // History is loaded; the socket thread reports CONNECTING then LIVE once the
            // WebSocket handshake and subscription succeed.
            Ok(()) => PaneFeedState::Connecting,
            Err(error) => PaneFeedState::Error(error.clone()),
        };
        if let Some(pane) = self.data.panes.get_mut(pane_index) {
            pane.feed_state = next_state;
            if let Err(error) = started {
                pane.feed_error = Some(error);
            }
        }
        if let Some(last) = &last_closed {
            self.reconcile_alert_baselines(series, last);
        }
        self.refresh_status_if_pane(pane_index);
    }

    fn on_live_updates(&mut self, pane: usize, updates: Vec<BarUpdate>) {
        let now = self.data.now_ms;
        if self.replay.is_active() && self.replay.pane() == pane {
            let mut latest: Option<i64> = None;
            for update in updates {
                let time = match &update {
                    BarUpdate::Forming(_, bar) => bar.time(),
                    BarUpdate::Closed(_, bar) => bar.time(),
                };
                latest = Some(latest.map_or(time, |current| current.max(time)));
                self.replay.buffer_update(update);
            }
            if let Some(pane_rt) = self.data.panes.get_mut(pane) {
                pane_rt.feed_last_message_ms = Some(now);
                if matches!(
                    pane_rt.feed_state,
                    PaneFeedState::Live | PaneFeedState::Delayed | PaneFeedState::Stale
                ) {
                    pane_rt.feed_state = live_state_for_bar(
                        &self.live_options,
                        pane_rt.config.timeframe,
                        latest,
                        now,
                    );
                }
            }
            self.refresh_status_if_pane(pane);
            return;
        }
        let mut any_data = false;
        let mut latest_time: Option<i64> = None;
        for update in updates {
            let is_closed = matches!(update, BarUpdate::Closed(..));
            let series_key = self
                .data
                .panes
                .get(pane)
                .and_then(|p| p.config.series_key());
            let timeframe = self
                .data
                .panes
                .get(pane)
                .map(|p| p.config.timeframe)
                .unwrap_or(Timeframe::M1);
            match self.live_feed.apply_update(pane, &update) {
                LiveApply::Forming(bar) => {
                    any_data = true;
                    latest_time =
                        Some(latest_time.map_or(bar.time(), |current| current.max(bar.time())));
                    if let Some(pane_rt) = self.data.panes.get_mut(pane) {
                        pane_rt.forming = Some(bar);
                        pane_rt.feed_last_message_ms = Some(now);
                        pane_rt.feed_state =
                            live_state_for_bar(&self.live_options, timeframe, latest_time, now);
                        // Forming updates render immediately on the chart (provisional bar).
                        let key = pane_rt.config.display_key();
                        let series =
                            SeriesData::new(key, SeriesKind::Candles, pane_rt.bars.clone())
                                .with_volume(true)
                                .with_forming(pane_rt.forming);
                        if let Some(model) = pane_rt.chart.panes.first_mut() {
                            model.series = series;
                        }
                        pane_rt.chart.refresh_scales();
                    }
                }
                LiveApply::Closed {
                    bars,
                    forming,
                    newly_closed,
                } => {
                    any_data = true;
                    if let Some(last) = newly_closed.last() {
                        latest_time = Some(
                            latest_time.map_or(last.time(), |current| current.max(last.time())),
                        );
                    }
                    self.apply_closed_to_pane(
                        pane,
                        bars,
                        forming,
                        &newly_closed,
                        now,
                        timeframe,
                        Some(latest_time),
                    );
                    if is_closed && let Some(key) = &series_key {
                        for bar in &newly_closed {
                            self.evaluate_alerts_closed(key, bar);
                        }
                    }
                    self.mark_dirty();
                }
                LiveApply::Duplicate => {}
                LiveApply::Rejected(reason) => {
                    if let Some(pane_rt) = self.data.panes.get_mut(pane) {
                        pane_rt.feed_error = Some(format!("ignored update: {reason}"));
                    }
                }
                LiveApply::NoSeries => {}
            }
        }
        if any_data {
            self.refresh_status_if_pane(pane);
        }
    }

    /// Applies a replaced closed-history snapshot (from a closed live update or a gap-heal
    /// merge) to a pane: series, forming bar, viewport-preserving chart refresh, studies and
    /// quote. `live_latest_time` is `Some` when the snapshot came from a live WebSocket update
    /// (refreshes the feed freshness clock/state); gap-heal merges pass `None`.
    #[allow(clippy::too_many_arguments)]
    fn apply_closed_to_pane(
        &mut self,
        pane: usize,
        bars: Vec<ClosedBar>,
        forming: Option<FormingBar>,
        newly_closed: &[ClosedBar],
        now: i64,
        timeframe: Timeframe,
        live_latest_time: Option<Option<i64>>,
    ) {
        let mut quote_update: Option<(String, Quote)> = None;
        let mut latest_time: Option<i64> = live_latest_time.flatten();
        if let Some(last) = newly_closed.last() {
            latest_time = Some(latest_time.map_or(last.time(), |current| current.max(last.time())));
        }
        if let Some(pane_rt) = self.data.panes.get_mut(pane) {
            pane_rt.bars = bars;
            pane_rt.forming = forming;
            if live_latest_time.is_some() {
                pane_rt.feed_last_message_ms = Some(now);
                pane_rt.feed_state =
                    live_state_for_bar(&self.live_options, timeframe, latest_time, now);
            }
            let key = pane_rt.config.display_key();
            let series = SeriesData::new(key, SeriesKind::Candles, pane_rt.bars.clone())
                .with_volume(true)
                .with_forming(pane_rt.forming);
            if let Some(model) = pane_rt.chart.panes.first_mut() {
                model.series = series;
            }
            pane_rt.chart.refresh_scales();
            pane_rt.series_revision = pane_rt.series_revision.saturating_add(1);
            pane_rt.study_job_id = 0;
            for study in &mut pane_rt.studies {
                study.mark_calculating();
            }
            if let Some(quote) = quote_from_bars(&pane_rt.bars) {
                quote_update = Some((pane_rt.config.symbol.clone(), quote));
            }
        }
        if let Some((symbol, quote)) = quote_update {
            self.data.quotes.insert(symbol, quote);
        }
        self.rebuild_pane_study_plots(pane);
        self.submit_studies(pane);
    }

    /// Merges a gap-heal REST refetch into the pane's live series on the UI thread (closed
    /// bars closed while the socket was down are inserted, existing bars are kept).
    fn on_gap_history(&mut self, pane: usize, updates: Vec<BarUpdate>) {
        if self.replay_locked_pane_index(pane) {
            return;
        }
        let Some(timeframe) = self.data.panes.get(pane).map(|p| p.config.timeframe) else {
            return;
        };
        let series_key = self
            .data
            .panes
            .get(pane)
            .and_then(|pane_rt| pane_rt.config.series_key());
        let heal = self.live_feed.apply_gap_history(pane, updates);
        if heal.conflicts > 0
            && let Some(pane_rt) = self.data.panes.get_mut(pane)
        {
            pane_rt.feed_error = Some(format!(
                "history refetch conflicted with {} existing closed bar(s); kept existing bars",
                heal.conflicts
            ));
        }
        if let LiveApply::Closed {
            bars,
            forming,
            newly_closed,
        } = heal.apply
        {
            let now = self.data.now_ms;
            self.apply_closed_to_pane(pane, bars, forming, &newly_closed, now, timeframe, None);
            if let Some(key) = &series_key {
                for bar in &newly_closed {
                    self.evaluate_alerts_closed(key, bar);
                }
            }
            self.mark_dirty();
        }
    }

    /// Handles a scroll-left older-history page result for a live pane.
    fn on_older_history(
        &mut self,
        pane: usize,
        job_id: u64,
        series: &SeriesKey,
        before_time: i64,
        result: Result<Vec<BarUpdate>, String>,
    ) {
        let Some(pane_rt) = self.data.panes.get(pane) else {
            return;
        };
        if pane_rt.request_id != job_id
            || !pane_rt.is_loaded()
            || pane_rt.config.series_key().as_ref() != Some(series)
        {
            return;
        }
        if pane_rt.bars.first().map(|bar| bar.time()) != Some(before_time) {
            // The oldest bar changed while the page was in flight; drop the stale page.
            return;
        }
        let requested = pane_rt.older_requested.max(1);
        if let Some(pane_rt) = self.data.panes.get_mut(pane) {
            pane_rt.older_loading = false;
            pane_rt.older_requested = 0;
        }
        if self.replay_locked_pane_index(pane) {
            return;
        }
        let updates = match result {
            Ok(updates) => updates,
            Err(error) => {
                self.note_older_history_failure(
                    pane,
                    &format!("older history fetch failed: {error}"),
                );
                return;
            }
        };
        let older_closed: Vec<ClosedBar> = updates
            .into_iter()
            .filter_map(|update| match update {
                BarUpdate::Closed(key, bar) if &key == series && bar.time() < before_time => {
                    Some(bar)
                }
                _ => None,
            })
            .collect();
        if older_closed.is_empty() {
            if let Some(pane_rt) = self.data.panes.get_mut(pane) {
                pane_rt.history_exhausted = true;
                pane_rt.older_retries = 0;
                pane_rt.older_retry_after_ms = 0;
            }
            return;
        }
        let heal = match self.live_feed.apply_older_history(pane, older_closed) {
            Ok(heal) => heal,
            Err(error) => {
                self.note_older_history_failure(
                    pane,
                    &format!("older history merge failed: {error}"),
                );
                return;
            }
        };
        if heal.added == 0 {
            if let Some(pane_rt) = self.data.panes.get_mut(pane) {
                pane_rt.history_exhausted = true;
                pane_rt.older_retries = 0;
                pane_rt.older_retry_after_ms = 0;
            }
            return;
        }
        let dpi = self.data.viewport.dpi_scale;
        let settings = self.data.settings.clone();
        let Some(pane_rt) = self.data.panes.get_mut(pane) else {
            return;
        };
        let old_scale = pane_rt.chart.panes.first().map(|model| model.time_scale);
        let old_forming = pane_rt.forming;
        let mut chart = build_chart(
            &settings,
            &pane_rt.config,
            &heal.bars,
            old_forming,
            pane_rt.chart_rect,
            dpi,
        );
        let drawings = pane_rt.chart.snapshot_drawings();
        let selection = pane_rt.chart.selection;
        chart.restore_drawings(drawings);
        if let Some(id) = selection {
            let _ = chart.select_drawing(Some(id));
        }
        // Prepending older bars shifts every existing bar index by `heal.added` while the newest
        // index grows by the same amount, so copying bar_width and right_offset preserves the
        // visible bar window and right edge exactly.
        if let (Some(scale), Some(model)) = (old_scale, chart.panes.first_mut()) {
            model.time_scale = scale;
        }
        chart.refresh_scales();
        pane_rt.chart = chart;
        pane_rt.bars = heal.bars;
        pane_rt.series_revision = pane_rt.series_revision.saturating_add(1);
        pane_rt.study_job_id = 0;
        for study in &mut pane_rt.studies {
            study.mark_calculating();
        }
        if heal.added < requested {
            pane_rt.history_exhausted = true;
        }
        pane_rt.older_retries = 0;
        pane_rt.older_retry_after_ms = 0;
        if pane_rt
            .feed_error
            .as_deref()
            .is_some_and(|error| error.starts_with("older history fetch failed"))
        {
            pane_rt.feed_error = None;
        }
        if heal.conflicts > 0 {
            pane_rt.feed_error = Some(format!(
                "older history conflicted with {} existing bar(s); kept existing bars",
                heal.conflicts
            ));
        }
        self.rebuild_pane_study_plots(pane);
        self.submit_studies(pane);
    }

    /// Records a failed older-history fetch and starts (or grows) the per-pane retry cooldown so
    /// a persistent failure does not spawn a new worker request on every frame while the chart
    /// stays at its left edge.
    fn note_older_history_failure(&mut self, pane: usize, message: &str) {
        let now = self.data.now_ms;
        if let Some(pane_rt) = self.data.panes.get_mut(pane) {
            pane_rt.older_retries = pane_rt.older_retries.saturating_add(1);
            let exponent = pane_rt.older_retries.saturating_sub(1).min(4);
            let delay = crate::live_feed::OLDER_HISTORY_RETRY_BASE_MS
                .saturating_mul(1i64 << exponent)
                .min(crate::live_feed::OLDER_HISTORY_RETRY_MAX_MS);
            pane_rt.older_retry_after_ms = now.saturating_add(delay);
            pane_rt.feed_error = Some(message.to_owned());
        }
    }

    /// Requests an older-history page when a live pane is panned or zoomed so its leftmost
    /// visible bar reaches the oldest loaded bar. Stops once the venue returns a short/empty
    /// page or no new bars.
    pub(crate) fn maybe_request_older_history(&mut self) {
        let visible = self.data.visible_panes();
        let mut plans = Vec::new();
        for pane in 0..visible {
            let Some(pane_rt) = self.data.panes.get(pane) else {
                continue;
            };
            if !pane_rt.is_loaded()
                || pane_rt.older_loading
                || pane_rt.history_exhausted
                || pane_rt.config.is_dataset()
                || pane_rt.config.venue.eq_ignore_ascii_case(DEMO_VENUE)
            {
                continue;
            }
            // Failed older-history pages back off exponentially instead of retrying every frame.
            if pane_rt.older_retries > 0 && self.data.now_ms < pane_rt.older_retry_after_ms {
                continue;
            }
            if !matches!(
                pane_rt.feed_state,
                PaneFeedState::Connecting
                    | PaneFeedState::Live
                    | PaneFeedState::Delayed
                    | PaneFeedState::Stale
                    | PaneFeedState::Reconnecting { .. }
            ) {
                continue;
            }
            if self.live_feed.active_conn(pane).is_none() {
                continue;
            }
            let Some(oldest) = pane_rt.bars.first().map(|bar| bar.time()) else {
                continue;
            };
            let Some(plot_width) = pane_rt.chart.plot_rect(0).map(|rect| rect.w) else {
                continue;
            };
            let Some(model) = pane_rt.chart.panes.first() else {
                continue;
            };
            let Some((first_visible, _)) = model
                .time_scale
                .data_range(plot_width, model.series.total_slots())
            else {
                continue;
            };
            if first_visible > 1 {
                continue;
            }
            let Some(series) = pane_rt.config.series_key() else {
                continue;
            };
            let venue = pane_rt.config.venue.clone();
            let job_id = pane_rt.request_id;
            plans.push((pane, series, venue, oldest, job_id));
        }
        for (pane, series, venue, oldest, job_id) in plans {
            let Some(adapter) = self.live_feed.provider().adapter(&venue) else {
                continue;
            };
            let cap = adapter.max_history_bars(series.timeframe()).max(1);
            let limit = crate::live_feed::LIVE_OLDER_HISTORY_BARS.min(cap).max(1);
            if self
                .live_feed
                .request_older_history(pane, job_id, &series, &venue, oldest, limit)
                .is_ok()
                && let Some(pane_rt) = self.data.panes.get_mut(pane)
            {
                pane_rt.older_loading = true;
                pane_rt.older_requested = limit;
            }
        }
    }

    fn update_live_stale(&mut self) {
        let now = self.data.now_ms;
        let stale_after = self.live_options.stale_after_ms;
        let mut changed: Vec<usize> = Vec::new();
        for (index, pane) in self.data.panes.iter_mut().enumerate() {
            if matches!(
                pane.feed_state,
                PaneFeedState::Live | PaneFeedState::Delayed
            ) && let Some(last) = pane.feed_last_message_ms
                && now.saturating_sub(last) > stale_after
            {
                pane.feed_state = PaneFeedState::Stale;
                changed.push(index);
            }
        }
        for index in changed {
            self.record_feed_transition(index, PaneFeedState::Stale);
            self.refresh_status_if_pane(index);
        }
    }

    /// Records a bounded per-pane feed state transition for diagnostics and tests.
    fn record_feed_transition(&mut self, pane: usize, state: PaneFeedState) {
        self.data.feed_transitions.push((pane, state));
        if self.data.feed_transitions.len() > 256 {
            let overflow = self.data.feed_transitions.len() - 256;
            self.data.feed_transitions.drain(0..overflow);
        }
    }

    fn pump_feed(&mut self) {
        let messages = self.feed.poll();
        for message in messages {
            match message {
                WorkerMessage::HistoryDone {
                    job_id,
                    pane,
                    series,
                    bars,
                    forming,
                    ..
                } => self.on_history_done(job_id, pane, series, bars, forming),
                WorkerMessage::QuotesDone { quotes } => {
                    for (symbol, quote) in quotes {
                        self.data.quotes.insert(symbol, quote);
                    }
                }
                WorkerMessage::ImportDone { job_id, summary } => {
                    self.on_import_done(job_id, summary);
                }
                WorkerMessage::ImportPreviewDone { job_id, result } => {
                    if self.data.import.preview == (ImportPreviewState::Running { job_id }) {
                        self.data.import.preview = match result {
                            Ok(preview) => ImportPreviewState::Done(preview),
                            Err(error) => ImportPreviewState::Failed(error),
                        };
                    }
                }
                WorkerMessage::DatasetLoaded {
                    job_id,
                    pane,
                    dataset,
                    result,
                } => self.on_dataset_loaded(job_id, pane, dataset, result),
            }
        }
        self.data.pending_jobs = self.feed.pending_jobs();
    }

    fn pump_persist(&mut self) {
        let messages = self.persist.poll();
        for message in messages {
            match message {
                PersistMessage::Saved {
                    seq,
                    snapshot,
                    now_ms,
                } => {
                    if seq == self.data.persist_sent_seq {
                        self.data.persist_in_flight = false;
                    }
                    if snapshot {
                        self.data.last_snapshot_ms = now_ms.max(self.data.now_ms);
                        self.data.persist_unsnapshotted = false;
                    } else {
                        self.data.persist_unsnapshotted = true;
                    }
                    if self.data.dirty {
                        self.data.autosave = AutosaveState::Pending;
                    } else {
                        self.data.autosave = AutosaveState::Saved;
                    }
                    let notify = self.data.persist_notify_save;
                    let pending_snapshot = self.data.persist_pending_snapshot;
                    if snapshot && notify && !pending_snapshot {
                        self.data.persist_notify_save = false;
                        self.push_toast(
                            ochart_ui::StatusKind::Success,
                            "Workspace saved",
                            "Snapshot written to the local workspace by the background worker.",
                            None,
                        );
                    }
                    if pending_snapshot && !self.data.persist_in_flight {
                        self.data.persist_pending_snapshot = false;
                        self.enqueue_persist(true);
                    }
                }
                PersistMessage::SaveFailed {
                    seq,
                    snapshot,
                    error,
                } => {
                    if seq == self.data.persist_sent_seq {
                        self.data.persist_in_flight = false;
                    }
                    self.data.autosave = AutosaveState::Failed(error.clone());
                    self.data.persist_pending_snapshot = false;
                    self.data.persist_notify_save = false;
                    let _ = snapshot;
                    self.push_error_toast("Autosave failed", error);
                }
                PersistMessage::Exported {
                    request_id,
                    path,
                    result,
                } => self.on_workspace_exported(request_id, path, result),
                PersistMessage::Imported {
                    request_id,
                    path,
                    result,
                } => self.on_workspace_imported(request_id, path, result.map(|doc| *doc)),
            }
        }
    }

    fn pump_studies(&mut self) {
        let messages = self.study_mgr.poll();
        for message in messages {
            match message {
                StudyMessage::Done {
                    job_id,
                    pane,
                    revision,
                    results,
                    swarm,
                    elapsed_ms,
                    cancelled,
                } => {
                    if let Some(info) = swarm {
                        self.data.swarm_last = Some(info);
                    }
                    let Some(pane_runtime) = self.data.panes.get(pane) else {
                        continue;
                    };
                    if pane_runtime.study_job_id != job_id
                        || pane_runtime.series_revision != revision
                    {
                        continue;
                    }
                    if cancelled {
                        // A superseded job never publishes values; its replacement job owns the
                        // Loading state and will fill values when it finishes.
                        continue;
                    }
                    let mut any_recomputed = false;
                    let mut any_result = false;
                    for item in results {
                        any_result = true;
                        any_recomputed |= item.recomputed;
                        if let Some(instance) = self.data.panes[pane]
                            .studies
                            .iter_mut()
                            .find(|study| study.id == item.instance_id)
                        {
                            match item.outcome {
                                StudyOutcome::Ok(plots) => {
                                    instance.plots = plots;
                                    instance.status = studies::StudyStatus::Ready;
                                    instance.revision = revision;
                                }
                                StudyOutcome::Err(message) => {
                                    instance.plots.clear();
                                    instance.status = studies::StudyStatus::Error(message);
                                    instance.revision = 0;
                                }
                            }
                        }
                    }
                    if any_result {
                        self.data.panes[pane].last_study_incremental = Some(!any_recomputed);
                        self.data.panes[pane].last_study_elapsed_ms = Some(elapsed_ms);
                    }
                    self.rebuild_pane_study_plots(pane);
                    // A study added while the job was running may have no result: resubmit.
                    let missing = self.data.panes[pane]
                        .studies
                        .iter()
                        .any(|study| study.status == studies::StudyStatus::Loading);
                    if missing && self.data.panes[pane].is_loaded() {
                        self.submit_studies(pane);
                    }
                }
                StudyMessage::Compared { request_id, result } => {
                    if self.data.swarm_compare == Some(SwarmCompareState::Running { request_id }) {
                        self.data.swarm_compare_result = Some(result);
                        self.data.swarm_compare = None;
                    }
                }
                StudyMessage::CompareFailed { request_id, error } => {
                    if self.data.swarm_compare == Some(SwarmCompareState::Running { request_id }) {
                        self.data.swarm_compare = None;
                        self.data.swarm_compare_result = None;
                        self.data.swarm_compare_error = Some(error);
                    }
                }
            }
        }
    }

    fn pump_exports(&mut self) {
        let messages = self.export_mgr.poll();
        for message in messages {
            match message {
                crate::export::ExportMessage::Done { job_id, result } => {
                    self.on_export_done(job_id, result);
                }
            }
        }
    }

    // ----- history helpers ---------------------------------------------------------------

    fn rebuild_pane_study_plots(&mut self, pane: usize) {
        let catalog = &self.data.catalog;
        if let Some(pane_runtime) = self.data.panes.get_mut(pane) {
            studies::rebuild_chart_study_plots(
                &mut pane_runtime.chart,
                &pane_runtime.studies,
                catalog,
            );
        }
    }

    fn prune_selection(&mut self) {
        let active = self.data.active_index();
        let Some(pane) = self.data.panes.get(active) else {
            self.data.selected_drawings.clear();
            return;
        };
        let existing: Vec<DrawingId> = pane.chart.drawings.iter().map(|d| d.id).collect();
        let current_selection = pane.chart.selection;
        self.data
            .selected_drawings
            .retain(|id| existing.contains(id));
        if let Some(primary) = current_selection
            && !existing.contains(&primary)
        {
            let next = self.data.selected_drawings.last().copied();
            let chart = &mut self.data.panes[active].chart;
            let _ = chart.select_drawing(next);
        }
        let selection = self.data.panes[active].chart.selection;
        if self.data.selected_drawings.is_empty()
            && let Some(primary) = selection
        {
            self.data.selected_drawings.push(primary);
        }
    }

    /// Appends one newly closed bar to pane `index` (live/replay style update), bumps the series
    /// revision by one so studies update incrementally, and never keeps stale study values.
    pub fn append_closed_bar(&mut self, index: usize, bar: ClosedBar) -> bool {
        let Some(pane) = self.data.panes.get(index) else {
            return false;
        };
        if let Some(last) = pane.bars.last()
            && bar.time() <= last.time()
        {
            return false;
        }
        if pane.bars.is_empty() || !pane.is_loaded() {
            return false;
        }
        if self.replay.is_active() && self.replay.pane() == index {
            // Live updates during replay never enter the revealed view: buffer for exit.
            if let Some(key) = pane.config.series_key() {
                self.replay.buffer_update(BarUpdate::Closed(key, bar));
                return true;
            }
            return false;
        }
        let series_key = pane.config.series_key();
        let Some(pane) = self.data.panes.get_mut(index) else {
            return false;
        };
        pane.bars.push(bar);
        // A closed bar finalizes (replaces) a forming bar with the same or older open time.
        if pane
            .forming
            .is_some_and(|forming| forming.time() <= bar.time())
        {
            pane.forming = None;
        }
        pane.series_revision = pane.series_revision.saturating_add(1);
        let key = pane.config.display_key();
        let series = SeriesData::new(key, SeriesKind::Candles, pane.bars.clone())
            .with_volume(true)
            .with_forming(pane.forming);
        if let Some(model) = pane.chart.panes.first_mut() {
            model.series = series;
        }
        pane.chart.refresh_scales();
        for study in &mut pane.studies {
            study.mark_calculating();
        }
        self.rebuild_pane_study_plots(index);
        self.submit_studies(index);
        if let Some(key) = &series_key {
            self.evaluate_alerts_closed(key, &bar);
        }
        self.mark_dirty();
        true
    }

    /// Injects a provisional forming bar into pane `index` (for tests and injected feeds).
    ///
    /// The forming bar is provisional: it never enters closed history, is never written to the
    /// workspace and never triggers alerts. Returns false when the pane is not loaded, the bar
    /// is not newer than the last closed bar, or the pane is replaying (replay buffers live
    /// updates separately and applies them on exit).
    pub fn apply_forming_bar(&mut self, index: usize, bar: FormingBar) -> bool {
        let Some(pane) = self.data.panes.get(index) else {
            return false;
        };
        if !pane.is_loaded() {
            return false;
        }
        if pane
            .bars
            .last()
            .is_some_and(|last| bar.time() <= last.time())
        {
            return false;
        }
        if self.replay.is_active() && self.replay.pane() == index {
            if let Some(key) = pane.config.series_key() {
                self.replay.buffer_update(BarUpdate::Forming(key, bar));
                return true;
            }
            return false;
        }
        let display_key = pane.config.display_key();
        let forming = Some(bar);
        let Some(pane) = self.data.panes.get_mut(index) else {
            return false;
        };
        pane.forming = forming;
        let series = SeriesData::new(display_key, SeriesKind::Candles, pane.bars.clone())
            .with_volume(true)
            .with_forming(forming);
        if let Some(model) = pane.chart.panes.first_mut() {
            model.series = series;
        }
        pane.chart.refresh_scales();
        pane.series_revision = pane.series_revision.saturating_add(1);
        for study in &mut pane.studies {
            study.mark_calculating();
        }
        self.rebuild_pane_study_plots(index);
        self.submit_studies(index);
        true
    }

    pub(crate) fn submit_studies(&mut self, pane_index: usize) {
        if let Some(token) = self.study_tokens[pane_index].take() {
            token.cancel();
        }
        // While replay is active on this pane, studies only ever receive the revealed slice
        // (cursor bar closed, no forming bar, nothing to the right of the cursor).
        let replay_revealed = if self.replay.is_active() && self.replay.pane() == pane_index {
            Some(self.replay.revealed())
        } else {
            None
        };
        let prepared = {
            let Some(pane) = self.data.panes.get(pane_index) else {
                return;
            };
            if pane.studies.is_empty() || !pane.is_loaded() || pane.bars.is_empty() {
                return;
            }
            pane.config.series_key().map(|series| {
                let specs: Vec<StudySpec> = pane
                    .studies
                    .iter()
                    .map(|study| StudySpec {
                        instance_id: study.id.clone(),
                        indicator_id: study.indicator_id.clone(),
                        settings: study.settings.clone(),
                    })
                    .collect();
                let (bars, forming) = match replay_revealed {
                    Some(revealed) => (
                        Arc::new(pane.bars[..revealed.min(pane.bars.len())].to_vec()),
                        None,
                    ),
                    None => (Arc::new(pane.bars.clone()), pane.forming),
                };
                (series, pane.series_revision, bars, forming, specs)
            })
        };
        let Some((series, revision, bars, forming, specs)) = prepared else {
            return;
        };
        let job_id = self.data.study_job_counter;
        self.data.study_job_counter = self.data.study_job_counter.wrapping_add(1).max(1);
        self.study_mgr.set_latest(pane_index, job_id);
        self.data.panes[pane_index].study_job_id = job_id;
        let mode = if self.data.settings.study_swarm_enabled {
            StudyExecMode::Swarm {
                workers: self.data.settings.swarm_workers as usize,
                budget_units: self.data.settings.swarm_budget_units,
            }
        } else {
            StudyExecMode::Runtime
        };
        let cancel = CancelToken::new();
        let request = StudyRequestMsg::Compute {
            job_id,
            pane: pane_index,
            series,
            revision,
            bars,
            forming,
            mode,
            specs,
            cancel: cancel.clone(),
        };
        self.study_tokens[pane_index] = Some(cancel);
        if !self.study_mgr.request_compute(request) {
            for study in &mut self.data.panes[pane_index].studies {
                study.status =
                    studies::StudyStatus::Error(String::from("study worker is not running"));
                study.plots.clear();
            }
        }
    }

    pub(crate) fn reset_pane_runtime(&mut self, index: usize) {
        // Callers must refuse or end replay for `index` before resetting it; the replayed pane's
        // full series lives in `pane.bars` and must stay intact until `exit_replay` restores it.
        debug_assert!(
            !self.replay_locked_pane_index(index),
            "reset_pane_runtime called on the pane being replayed"
        );
        let dpi = self.viewport_dpi();
        let theme_kind = self.data.settings.theme.chart_kind();
        let Some(pane) = self.data.panes.get_mut(index) else {
            return;
        };
        let drawings = pane.chart.snapshot_drawings();
        let selection = pane.chart.selection;
        pane.request_id = 0;
        pane.load = PaneLoadState::Loading;
        pane.bars.clear();
        pane.forming = None;
        pane.series_revision = pane.series_revision.saturating_add(1);
        pane.study_job_id = 0;
        for study in &mut pane.studies {
            study.mark_calculating();
        }
        pane.chart = Chart::empty(pane.chart_rect, chart_theme(theme_kind, dpi, true));
        pane.chart.restore_drawings(drawings);
        if let Some(id) = selection {
            let _ = pane.chart.select_drawing(Some(id));
        }
        pane.feed_state =
            if pane.config.is_dataset() || pane.config.venue.eq_ignore_ascii_case(DEMO_VENUE) {
                PaneFeedState::Demo
            } else {
                PaneFeedState::Connecting
            };
        pane.feed_last_message_ms = None;
        pane.feed_error = None;
        pane.older_loading = false;
        pane.older_requested = 0;
        pane.history_exhausted = false;
        pane.older_retries = 0;
        pane.older_retry_after_ms = 0;
    }

    fn on_history_done(
        &mut self,
        job_id: u64,
        pane_index: usize,
        series: SeriesKey,
        bars: Vec<ClosedBar>,
        forming: Option<FormingBar>,
    ) {
        // Defense in depth: a late history result must never replace a replaying pane's chart.
        if self.replay_locked_pane_index(pane_index) {
            return;
        }
        let dpi = self.data.viewport.dpi_scale;
        let matches = self.data.panes.get(pane_index).is_some_and(|pane| {
            pane.request_id == job_id && pane.config.series_key().as_ref() == Some(&series)
        });
        if !matches {
            return;
        }
        if bars.is_empty() {
            if let Some(pane) = self.data.panes.get_mut(pane_index) {
                pane.bars.clear();
                pane.forming = None;
                pane.load = PaneLoadState::Empty(format!(
                    "No demo bars were generated for {} {}.",
                    pane.config.symbol,
                    pane.config.timeframe.code()
                ));
                for study in &mut pane.studies {
                    study.mark_calculating();
                }
                self.rebuild_pane_study_plots(pane_index);
            }
            return;
        }
        if let Some(quote) = quote_from_bars(&bars) {
            // Dataset panes do not overwrite demo watchlist quotes.
            if self.data.panes[pane_index].config.dataset.is_none() {
                self.data.quotes.insert(series.symbol().to_owned(), quote);
            }
        }
        let last_closed = bars.last().copied();
        let settings = self.data.settings.clone();
        let Some(pane) = self.data.panes.get_mut(pane_index) else {
            return;
        };
        let mut chart = build_chart(
            &settings,
            &pane.config,
            &bars,
            forming,
            pane.chart_rect,
            dpi,
        );
        let drawings = pane.chart.snapshot_drawings();
        let selection = pane.chart.selection;
        chart.restore_drawings(drawings);
        if let Some(id) = selection {
            let _ = chart.select_drawing(Some(id));
        }
        pane.bars = bars;
        pane.forming = forming;
        pane.load = PaneLoadState::Loaded;
        pane.chart = chart;
        pane.series_revision = pane.series_revision.saturating_add(1);
        pane.study_job_id = 0;
        pane.feed_state = PaneFeedState::Demo;
        pane.feed_error = None;
        pane.feed_last_message_ms = None;
        for study in &mut pane.studies {
            study.mark_calculating();
        }
        self.rebuild_pane_study_plots(pane_index);
        self.prune_selection();
        self.submit_studies(pane_index);
        if let Some(last) = &last_closed {
            self.reconcile_alert_baselines(&series, last);
        }
        self.refresh_status_if_pane(pane_index);
    }

    fn on_dataset_loaded(
        &mut self,
        job_id: u64,
        pane_index: usize,
        dataset: String,
        result: Result<Vec<ClosedBar>, String>,
    ) {
        if self.replay_locked_pane_index(pane_index) {
            return;
        }
        let matches = self.data.panes.get(pane_index).is_some_and(|pane| {
            pane.request_id == job_id && pane.config.dataset.as_deref() == Some(dataset.as_str())
        });
        if !matches {
            return;
        }
        match result {
            Ok(bars) if !bars.is_empty() => {
                let dpi = self.data.viewport.dpi_scale;
                let settings = self.data.settings.clone();
                let Some(pane) = self.data.panes.get_mut(pane_index) else {
                    return;
                };
                let mut chart =
                    build_chart(&settings, &pane.config, &bars, None, pane.chart_rect, dpi);
                let drawings = pane.chart.snapshot_drawings();
                let selection = pane.chart.selection;
                chart.restore_drawings(drawings);
                if let Some(id) = selection {
                    let _ = chart.select_drawing(Some(id));
                }
                pane.bars = bars;
                pane.forming = None;
                pane.load = PaneLoadState::Loaded;
                pane.chart = chart;
                pane.series_revision = pane.series_revision.saturating_add(1);
                pane.study_job_id = 0;
                for study in &mut pane.studies {
                    study.mark_calculating();
                }
                pane.feed_state =
                    PaneFeedState::Offline(String::from("Local dataset (cached, not live)"));
                pane.feed_error = None;
                pane.feed_last_message_ms = None;
                self.rebuild_pane_study_plots(pane_index);
                // A local dataset is cached data, never live: show OFFLINE explicitly.
                self.data.feed_state = FeedState::Offline;
                self.prune_selection();
                self.submit_studies(pane_index);
            }
            Ok(_) => {
                if let Some(pane) = self.data.panes.get_mut(pane_index) {
                    pane.load = PaneLoadState::Empty(format!(
                        "Dataset '{dataset}' contains no closed bars."
                    ));
                }
            }
            Err(error) => {
                if let Some(pane) = self.data.panes.get_mut(pane_index) {
                    pane.load = PaneLoadState::Error(format!("Dataset load failed: {error}"));
                }
            }
        }
    }

    fn on_import_done(&mut self, job_id: u64, summary: ImportSummary) {
        // Always keep the latest report, even when the dialog was closed or the import was
        // cancelled while the worker was finishing (the dataset may already be on disk).
        self.data.last_import = Some(summary.clone());
        let success_toast = summary.ok;
        if self.data.dialog == Some(Dialog::Import) {
            let phase = self.data.import.phase.clone();
            if phase == (ImportPhase::Running { job_id }) || phase == ImportPhase::Configure {
                self.data.import.phase = ImportPhase::Done(summary.clone());
                self.data.import_cancel = None;
                if success_toast {
                    self.push_toast(
                        ochart_ui::StatusKind::Success,
                        "Import complete",
                        format!("{} bars saved to dataset {}", summary.bars, summary.dataset),
                        None,
                    );
                } else {
                    let message = summary
                        .error
                        .clone()
                        .unwrap_or_else(|| String::from("Import failed"));
                    self.push_error_toast("Import failed", message);
                }
                return;
            }
        }
        if success_toast {
            self.push_toast(
                ochart_ui::StatusKind::Success,
                "Import complete",
                format!(
                    "{} bars saved to dataset {} (report kept in the last import summary).",
                    summary.bars, summary.dataset
                ),
                None,
            );
        } else if let Some(message) = summary.error.clone() {
            self.push_error_toast("Import failed", message);
        }
    }

    fn request_pane_history(&mut self, index: usize) {
        if self.block_replay_pane_reset(index, "Reloading the pane") {
            return;
        }
        let dpi = self.data.viewport.dpi_scale;
        let job_id = self.data.request_counter;
        self.data.request_counter = self.data.request_counter.wrapping_add(1);
        let demo_bars_count = self.data.demo_bars;
        let end_time_ms = self.data.end_time_ms;
        let theme = self.data.settings.theme.chart_kind();
        let Some(pane) = self.data.panes.get_mut(index) else {
            return;
        };
        let drawings = pane.chart.snapshot_drawings();
        let selection = pane.chart.selection;
        pane.request_id = job_id;
        pane.bars.clear();
        pane.forming = None;
        pane.load = PaneLoadState::Loading;
        pane.series_revision = pane.series_revision.saturating_add(1);
        pane.study_job_id = 0;
        for study in &mut pane.studies {
            study.mark_calculating();
        }
        pane.chart = Chart::empty(pane.chart_rect, chart_theme(theme, dpi, true));
        pane.chart.restore_drawings(drawings);
        if let Some(id) = selection {
            let _ = pane.chart.select_drawing(Some(id));
        }
        let Some(series) = pane.config.series_key() else {
            pane.load = PaneLoadState::Error(String::from("Invalid series identifier"));
            return;
        };
        let dataset = pane.config.dataset.clone();
        let venue = pane.config.venue.clone();
        pane.feed_state = if dataset.is_some() || venue.eq_ignore_ascii_case(DEMO_VENUE) {
            PaneFeedState::Demo
        } else {
            PaneFeedState::Connecting
        };
        pane.feed_error = None;
        pane.feed_last_message_ms = None;
        pane.older_loading = false;
        pane.older_requested = 0;
        pane.history_exhausted = false;
        pane.older_retries = 0;
        pane.older_retry_after_ms = 0;
        let mut live_error: Option<String> = None;
        let sent = if let Some(dataset) = dataset.clone() {
            self.feed
                .request_dataset(job_id, index, dataset, self.data.dirs.datasets_dir.clone())
        } else if venue.eq_ignore_ascii_case(DEMO_VENUE) {
            self.feed
                .request_history(job_id, index, series, demo_bars_count, end_time_ms)
        } else {
            // Live panes request only a small first batch so the first candles paint quickly;
            // older bars page in on demand when the chart is panned/zoomed to its left edge.
            match self.live_feed.request_history(
                index,
                job_id,
                series,
                &venue,
                crate::live_feed::LIVE_INITIAL_HISTORY_BARS,
            ) {
                Ok(_) => true,
                Err(error) => {
                    live_error = Some(error);
                    false
                }
            }
        };
        if let Some(error) = live_error {
            if let Some(pane) = self.data.panes.get_mut(index) {
                pane.load = PaneLoadState::Error(error.clone());
                pane.feed_state = PaneFeedState::Error(error.clone());
                pane.feed_error = Some(error);
                pane.request_id = job_id;
            }
        } else if !sent && let Some(pane) = self.data.panes.get_mut(index) {
            pane.load = PaneLoadState::Error(String::from("Data worker is not running"));
            pane.feed_state = PaneFeedState::Error(String::from("Data worker is not running"));
        }
        self.rebuild_pane_study_plots(index);
        self.refresh_status_if_pane(index);
        self.data.pending_jobs = self.feed.pending_jobs() + self.live_feed.pending_jobs();
    }

    pub(crate) fn sync_visible_loads(&mut self) {
        let visible = self.data.visible_panes();
        for index in 0..visible {
            if self
                .data
                .panes
                .get(index)
                .is_some_and(|pane| pane.request_id == 0)
            {
                self.request_pane_history(index);
            }
        }
    }

    pub(crate) fn request_quotes(&mut self) {
        let symbols = self.data.watchlist.clone();
        let end_time_ms = self.data.end_time_ms;
        let bars = self.data.demo_bars;
        if self.feed.request_quotes(symbols, bars, end_time_ms) {
            self.data.pending_jobs = self.feed.pending_jobs();
        }
    }

    // ----- edits, undo/redo ---------------------------------------------------------------

    pub(crate) fn capture_edit(&self) -> EditSnapshot {
        EditSnapshot {
            view: self.capture_view(),
            drawings: self
                .data
                .panes
                .iter()
                .map(|pane| pane.chart.snapshot_drawings())
                .collect(),
            studies: self
                .data
                .panes
                .iter()
                .map(|pane| snapshot_studies(&pane.studies))
                .collect(),
        }
    }

    pub(crate) fn record_edit(&mut self, label: &str, before: EditSnapshot) {
        let after = self.capture_edit();
        if after != before {
            self.data.history.record(label, before);
            self.mark_dirty();
        }
    }

    fn apply_view_snapshot(&mut self, view: ViewSnapshot) -> Vec<usize> {
        // A snapshot can replace any pane's source; end replay cleanly before touching panes.
        let _ = self.end_replay_for_reset("Restoring the view");
        let view = view.sanitized();
        let old_watchlist = self.data.watchlist.clone();
        self.data.watchlist = view.watchlist;
        self.data.layout_mode = view.layout_mode;
        self.data.active_pane = view
            .active_pane
            .min(view.layout_mode.pane_count().max(1) - 1);
        let mut reloaded = Vec::new();
        for (index, config) in view.panes.into_iter().enumerate() {
            let changed = self
                .data
                .panes
                .get(index)
                .is_some_and(|pane| pane.config != config);
            if changed {
                self.data.panes[index].config = config;
                self.reset_pane_runtime(index);
                reloaded.push(index);
            }
        }
        if self.data.watchlist != old_watchlist {
            self.request_quotes();
        }
        reloaded
    }

    fn restore_edit(&mut self, target: EditSnapshot) {
        let _reloaded = self.apply_view_snapshot(target.view);
        for index in 0..self.data.panes.len().min(MAX_PANES) {
            let target_drawings = target.drawings.get(index).cloned().unwrap_or_default();
            let current_drawings = self.data.panes[index].chart.snapshot_drawings();
            if current_drawings != target_drawings {
                self.data.panes[index]
                    .chart
                    .restore_drawings(target_drawings);
            }
            let target_studies = target.studies.get(index).cloned().unwrap_or_default();
            let current_studies = snapshot_studies(&self.data.panes[index].studies);
            if current_studies != target_studies {
                self.data.panes[index].studies = studies::restore_studies(&target_studies);
                self.rebuild_pane_study_plots(index);
                self.submit_studies(index);
            }
        }
        self.data.selected_drawings.clear();
        if let Some(primary) = self.data.panes[self.data.active_index()].chart.selection {
            self.data.selected_drawings.push(primary);
        }
        self.sync_visible_loads();
        self.mark_dirty();
    }

    /// Undoes the most recent undoable edit (view, drawings or studies). While replay is active
    /// the live view is restored first (ending replay cleanly) so the undo never mutates a
    /// replaying pane in place.
    pub fn undo(&mut self) -> bool {
        self.end_replay_for_reset("Undo");
        let current = self.capture_edit();
        let Some((_label, target)) = self.data.history.undo(&current) else {
            return false;
        };
        self.restore_edit(target);
        true
    }

    /// Redoes the most recently undone edit. While replay is active the live view is restored
    /// first (ending replay cleanly).
    pub fn redo(&mut self) -> bool {
        self.end_replay_for_reset("Redo");
        let current = self.capture_edit();
        let Some((_label, target)) = self.data.history.redo(&current) else {
            return false;
        };
        self.restore_edit(target);
        true
    }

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

    /// Opens a modal dialog.
    pub fn open_dialog(&mut self, dialog: Dialog) {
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
        self.data.dialog = None;
    }

    /// Text currently held by the app clipboard.
    pub fn clipboard_text(&mut self) -> Option<String> {
        self.clipboard.get_text()
    }

    // ----- chart edits used by commands ---------------------------------------------------

    pub(crate) fn set_pane_symbol_impl(&mut self, index: usize, symbol: &str, label: &str) {
        if self.block_replay_pane_reset(index, &format!("Changing the symbol ({label})")) {
            return;
        }
        let Some(pane) = self.data.panes.get(index) else {
            return;
        };
        let was_dataset = pane.config.dataset.is_some();
        let venue = pane.config.venue.clone();
        let live_venue = !was_dataset
            && !venue.eq_ignore_ascii_case(DEMO_VENUE)
            && !venue.eq_ignore_ascii_case(crate::state::DATASET_VENUE);
        if pane.config.symbol == symbol && !was_dataset {
            if live_venue {
                // Re-selecting the same symbol on an offline/error live pane retries the feed.
                let _ = self.retry_pane_feed(index);
            }
            return;
        }
        if live_venue {
            let canonical_ok = self
                .adapter_provider
                .adapter(&venue)
                .and_then(|adapter| adapter.canonical_symbol(symbol))
                .is_some_and(|canonical| canonical.symbol() == symbol);
            if !canonical_ok {
                return;
            }
        } else if !DEMO_SYMBOLS.contains(&symbol) {
            return;
        }
        let before = self.capture_edit();
        self.live_feed.cancel_pane(index);
        let Some(pane) = self.data.panes.get_mut(index) else {
            return;
        };
        pane.config.symbol = symbol.to_owned();
        pane.config.dataset = None;
        if pane.config.venue == crate::state::DATASET_VENUE {
            pane.config.venue = String::from(DEMO_VENUE);
        }
        self.reset_pane_runtime(index);
        if index < self.data.visible_panes() {
            self.request_pane_history(index);
        } else {
            self.refresh_status_if_pane(index);
        }
        self.record_edit(label, before);
    }

    pub(crate) fn set_pane_timeframe_impl(
        &mut self,
        index: usize,
        timeframe: Timeframe,
        label: &str,
    ) {
        if self.block_replay_pane_reset(index, &format!("Changing the timeframe ({label})")) {
            return;
        }
        let Some(pane) = self.data.panes.get(index) else {
            return;
        };
        let venue = pane.config.venue.clone();
        let live_venue = !pane.config.is_dataset() && !venue.eq_ignore_ascii_case(DEMO_VENUE);
        if pane.config.timeframe == timeframe {
            if live_venue {
                // Re-selecting the same timeframe on an offline/error live pane retries the feed.
                let _ = self.retry_pane_feed(index);
            }
            return;
        }
        if live_venue {
            // Live venues only support the intervals declared by their adapter descriptor.
            let supported = pane.config.series_key().map(|current| {
                let key = SeriesKey::new(current.venue(), current.symbol(), timeframe);
                key.ok().is_some_and(|key| {
                    self.adapter_provider
                        .adapter(&venue)
                        .is_some_and(|adapter| adapter.validate_series(&key).is_ok())
                })
            });
            if supported == Some(false) {
                let _ = self.push_toast(
                    ochart_ui::StatusKind::Warning,
                    "Timeframe not supported",
                    format!(
                        "{venue} {} does not offer {} live data.",
                        pane.config.symbol,
                        timeframe.code()
                    ),
                    None,
                );
                return;
            }
        }
        let before = self.capture_edit();
        self.live_feed.cancel_pane(index);
        let Some(pane) = self.data.panes.get_mut(index) else {
            return;
        };
        pane.config.timeframe = timeframe;
        self.reset_pane_runtime(index);
        if index < self.data.visible_panes() {
            self.request_pane_history(index);
        } else {
            self.refresh_status_if_pane(index);
        }
        self.record_edit(label, before);
    }

    pub(crate) fn set_layout_mode_impl(&mut self, mode: LayoutMode) {
        if self.data.layout_mode == mode {
            return;
        }
        let before = self.capture_edit();
        self.data.layout_mode = mode;
        let visible = mode.pane_count();
        if self.data.active_pane >= visible {
            self.data.active_pane = visible - 1;
        }
        self.sync_visible_loads();
        self.record_edit("Change layout", before);
    }

    /// Sets the symbol of the active pane and starts loading its demo history.
    pub fn set_active_pane_symbol(&mut self, symbol: &str) -> bool {
        if !DEMO_SYMBOLS.contains(&symbol) {
            return false;
        }
        let index = self.data.active_index();
        if self.block_replay_pane_reset(index, "Changing the symbol") {
            return false;
        }
        let venue = self.data.panes[index].config.venue.clone();
        if self.data.panes[index].config.dataset.is_some()
            || !venue.eq_ignore_ascii_case(DEMO_VENUE)
        {
            // Picking a demo symbol switches the pane back to the demo feed.
            let before = self.capture_edit();
            self.live_feed.cancel_pane(index);
            if let Some(pane) = self.data.panes.get_mut(index) {
                pane.config.venue = String::from(DEMO_VENUE);
                pane.config.dataset = None;
                pane.config.symbol = symbol.to_owned();
            }
            self.reset_pane_runtime(index);
            if index < self.data.visible_panes() {
                self.request_pane_history(index);
            }
            self.refresh_status_if_pane(index);
            self.record_edit("Change symbol", before);
            return true;
        }
        self.set_pane_symbol_impl(index, symbol, "Change symbol");
        true
    }

    /// Sets the timeframe of the active pane and starts loading its demo history.
    pub fn set_active_pane_timeframe(&mut self, timeframe: Timeframe) -> bool {
        let index = self.data.active_index();
        if self.block_replay_pane_reset(index, "Changing the timeframe") {
            return false;
        }
        self.set_pane_timeframe_impl(index, timeframe, "Change timeframe");
        true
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

    /// Enables or disables magnet OHLC snapping.
    pub fn set_magnet(&mut self, on: bool) {
        if self.data.settings.magnet != on {
            self.data.settings.magnet = on;
            for pane in &mut self.data.panes {
                pane.chart.magnet = on;
            }
            self.mark_dirty();
        }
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

    /// Reconciles rule baselines after a pane's history loads: when every rule bound to
    /// `series` has no baseline yet, the last closed bar is evaluated once to warm the
    /// baseline. The first closed bar only bootstraps and never triggers, so old bars can never
    /// fire alerts on startup. When any rule already has a persisted baseline the history is
    /// not evaluated at all (new rules bootstrap on their first live closed bar).
    fn reconcile_alert_baselines(&mut self, series: &SeriesKey, last_bar: &ClosedBar) {
        let matching: Vec<String> = self
            .alerts
            .engine
            .rules()
            .iter()
            .filter(|rule| rule.series.matches_series(series))
            .map(|rule| rule.id.clone())
            .collect();
        if matching.is_empty() {
            return;
        }
        let any_baseline = matching.iter().any(|id| {
            self.alerts
                .engine
                .status(id)
                .and_then(|status| status.last_bar_time)
                .is_some()
        });
        if any_baseline {
            return;
        }
        let now = self.data.now_ms;
        let events = self.alerts.engine.evaluate_closed(series, last_bar, now);
        self.mark_dirty();
        if !events.is_empty() {
            self.handle_alert_events(events);
        }
    }

    /// Evaluates all alert rules bound to `series` for one newly closed bar and raises
    /// notifications, beeps and webhook deliveries for every triggered event.
    pub(crate) fn evaluate_alerts_closed(&mut self, series: &SeriesKey, bar: &ClosedBar) {
        let has_rule = self
            .alerts
            .engine
            .rules()
            .iter()
            .any(|rule| rule.series.matches_series(series));
        if !has_rule {
            return;
        }
        let now = self.data.now_ms;
        let events = self.alerts.engine.evaluate_closed(series, bar, now);
        self.mark_dirty();
        if !events.is_empty() {
            self.handle_alert_events(events);
        }
    }

    fn handle_alert_events(&mut self, events: Vec<AlertEvent>) {
        for event in events {
            let summary = self
                .alerts
                .engine
                .rule(&event.rule_id)
                .map(crate::alerts_ui::rule_summary);
            let title = match summary {
                Some(summary) => {
                    format!("{}: {summary}", crate::alerts_ui::ALERT_NOTIFICATION_PREFIX)
                }
                None => format!(
                    "{}: {}",
                    crate::alerts_ui::ALERT_NOTIFICATION_PREFIX,
                    event.rule_id
                ),
            };
            let message = event.message();
            let id = self.data.next_notification_id;
            self.data.next_notification_id = id.wrapping_add(1).max(1);
            self.data
                .notifications
                .push(crate::alerts_ui::NotificationEntry {
                    id,
                    rule_id: event.rule_id.clone(),
                    title: title.clone(),
                    message: message.clone(),
                    timestamp_ms: event.triggered_at_ms,
                    read: false,
                });
            if self.data.notifications.len() > MAX_NOTIFICATIONS {
                let overflow = self.data.notifications.len() - MAX_NOTIFICATIONS;
                self.data.notifications.drain(0..overflow);
            }
            self.push_toast(
                ochart_ui::StatusKind::Warning,
                title.clone(),
                message.clone(),
                Some((ids::toast_action_notifications(), String::from("View"))),
            );
            self.notifier.notify(&title, &message);
            if event.sound && self.data.settings.sound {
                self.notifier.beep();
            }
            if event.webhook_url.is_some() {
                let allow_local = self.data.settings.local_webhook_opt_in;
                // A saved webhook stays disabled while its background validation is pending or
                // after validation failed; the blocked attempt is recorded in the alert log.
                let blocked_reason = match self.data.alert_ui.webhook_validation.get(&event.rule_id)
                {
                    Some(crate::alerts_ui::WebhookValidationState::Pending) => {
                        Some(String::from("webhook validation is pending"))
                    }
                    Some(crate::alerts_ui::WebhookValidationState::Invalid(_)) => {
                        Some(String::from("webhook disabled after URL validation failed"))
                    }
                    _ => None,
                };
                if let Some(reason) = blocked_reason {
                    let attempts = vec![DeliveryAttempt::new(
                        1,
                        event.triggered_at_ms,
                        DeliveryOutcome::Blocked(reason),
                    )];
                    self.alerts.engine.apply_delivery(&event, attempts);
                } else {
                    let submitted = self.alerts.submit_delivery(event.clone(), allow_local);
                    if !submitted {
                        let attempts = vec![DeliveryAttempt::new(
                            1,
                            event.triggered_at_ms,
                            DeliveryOutcome::Blocked(String::from(
                                "delivery worker is not running",
                            )),
                        )];
                        self.alerts.engine.apply_delivery(&event, attempts);
                    }
                }
            }
        }
        self.mark_dirty();
    }

    // ----- alerts, notifications, replay, live-feed and UIA accessors ---------------------

    /// Configured alert rules in engine order.
    pub fn alert_rules(&self) -> &[ochart_alerts::AlertRule] {
        self.alerts.engine.rules()
    }

    /// One alert rule by id.
    pub fn alert_rule(&self, id: &str) -> Option<&ochart_alerts::AlertRule> {
        self.alerts.engine.rule(id)
    }

    /// Persisted runtime status (baseline, once flag, trigger count) of a rule.
    pub fn alert_status(&self, id: &str) -> Option<&ochart_alerts::RuleStatus> {
        self.alerts.engine.status(id)
    }

    /// Alert history log in chronological order (newest last).
    pub fn alert_log(&self) -> &[ochart_alerts::AlertLogEntry] {
        self.alerts.engine.log()
    }

    /// In-app notification center entries, oldest first.
    pub fn alert_notifications(&self) -> &[crate::alerts_ui::NotificationEntry] {
        &self.data.notifications
    }

    /// Number of unread notification center entries.
    pub fn unread_notifications(&self) -> usize {
        self.data
            .notifications
            .iter()
            .filter(|entry| !entry.read)
            .count()
    }

    /// UI-side webhook validation status of a saved rule, when the rule was saved with a
    /// webhook in this session (rules loaded from disk have no entry and stay enabled).
    pub fn alert_webhook_state(
        &self,
        rule_id: &str,
    ) -> Option<&crate::alerts_ui::WebhookValidationState> {
        self.data.alert_ui.webhook_validation.get(rule_id)
    }

    /// Open alert rule editor draft, when the editor modal is open.
    pub fn alert_editor(&self) -> Option<&crate::alerts_ui::AlertEditorState> {
        self.data.alert_ui.editor.as_ref()
    }

    /// Selected tab of the Alerts dialog (0 rules, 1 history, 2 notifications).
    pub fn alert_tab(&self) -> usize {
        self.data.alert_ui.tab
    }

    /// All notifications, oldest first (alias of `alert_notifications`).
    pub fn notifications(&self) -> &[crate::alerts_ui::NotificationEntry] {
        &self.data.notifications
    }

    /// True while a replay session is active.
    pub fn replay_active(&self) -> bool {
        self.replay.is_active()
    }

    /// Replay cursor snapshot (revealed/total/playing/speed/buffering).
    pub fn replay_cursor(&self) -> ochart_replay::ReplayCursor {
        self.replay.cursor()
    }

    /// Pane slot being replayed.
    pub fn replay_pane(&self) -> usize {
        self.replay.pane()
    }

    /// True while replay playback is running (including buffering).
    pub fn replay_playing(&self) -> bool {
        self.replay.playing()
    }

    /// True while replay is waiting for more bars to become available.
    pub fn replay_buffering(&self) -> bool {
        self.replay.buffering()
    }

    /// Current replay speed preset.
    pub fn replay_speed(&self) -> ochart_replay::Speed {
        self.replay.speed()
    }

    /// Number of live updates buffered while replay is active.
    pub fn replay_buffered_updates(&self) -> usize {
        self.replay.buffered().len()
    }

    /// Validation error currently shown in the replay start dialog.
    pub fn replay_start_error(&self) -> Option<&str> {
        self.data.replay_ui.start_error.as_deref()
    }

    /// Sandbox alert events produced by the current replay session (never delivered).
    pub fn replay_alert_preview_events(&self) -> &[ochart_alerts::AlertEvent] {
        self.replay_alert_sandbox
            .as_ref()
            .map_or(&[], crate::alerts_ui::ReplayAlertSandbox::events)
    }

    /// Sandbox preview baseline bar time for `rule_id` during replay (not persisted).
    pub fn replay_alert_preview_last_bar_time(&self, rule_id: &str) -> Option<i64> {
        self.replay_alert_sandbox
            .as_ref()
            .and_then(|sandbox| sandbox.last_bar_time(rule_id))
    }

    /// Sandbox preview trigger count for `rule_id` during replay (not persisted).
    pub fn replay_alert_preview_trigger_count(&self, rule_id: &str) -> u64 {
        self.replay_alert_sandbox
            .as_ref()
            .map_or(0, |sandbox| sandbox.trigger_count(rule_id))
    }

    /// True when `index` is the pane currently locked by an active replay session.
    pub fn replay_locked_pane_index(&self, index: usize) -> bool {
        self.replay.is_active() && self.replay.pane() == index
    }

    /// Refuses an operation that would reset the replayed pane while replay is active,
    /// raising a visible notice. Returns true when the operation was blocked.
    fn block_replay_pane_reset(&mut self, index: usize, action: &str) -> bool {
        if !self.replay_locked_pane_index(index) {
            return false;
        }
        let _ = self.push_toast(
            ochart_ui::StatusKind::Warning,
            "Exit replay first",
            format!(
                "{action} is unavailable while this pane is replaying; exit replay to change its source."
            ),
            None,
        );
        true
    }

    /// Ends replay cleanly before an operation that restores a snapshot (undo/redo, workspace
    /// import): the live series is restored and buffered live updates are applied first.
    pub(crate) fn end_replay_for_reset(&mut self, reason: &str) -> bool {
        if !self.replay.is_active() {
            return false;
        }
        let ended = self.exit_replay();
        if ended {
            let _ = self.push_toast(
                ochart_ui::StatusKind::Info,
                "Replay ended",
                format!("{reason} restored the live view for the replayed pane."),
                None,
            );
        }
        ended
    }

    /// Retries a live venue pane whose feed failed or exhausted its reconnect attempts.
    ///
    /// Cancels any prior feed work, resets the pane runtime, starts a fresh history fetch and
    /// moves the pane to `CONNECTING` until the new WebSocket handshake succeeds. Returns false
    /// for demo/dataset panes, panes that are not `OFFLINE`/`ERROR`, or while the pane is
    /// replaying.
    pub fn retry_pane_feed(&mut self, index: usize) -> bool {
        if self.block_replay_pane_reset(index, "Retrying the feed") {
            return false;
        }
        let Some(pane) = self.data.panes.get(index) else {
            return false;
        };
        if pane.config.is_dataset() || pane.config.venue.eq_ignore_ascii_case(DEMO_VENUE) {
            return false;
        }
        if !matches!(
            pane.feed_state,
            PaneFeedState::Offline(_) | PaneFeedState::Error(_)
        ) {
            return false;
        }
        self.live_feed.cancel_pane(index);
        self.reset_pane_runtime(index);
        self.request_pane_history(index);
        true
    }

    /// Switches the active pane to `venue` (`DEMO` or a wave-1 venue code). Refused with a
    /// notice while the active pane is replaying. Returns true when the pane shows `venue`
    /// afterwards.
    pub fn set_pane_venue(&mut self, venue: &str) -> bool {
        let index = self.data.active_index();
        if self.block_replay_pane_reset(index, "Changing the venue") {
            return false;
        }
        self.set_pane_venue_impl(index, venue, "Change venue");
        self.data.panes[index]
            .config
            .venue
            .eq_ignore_ascii_case(venue.trim())
    }

    /// Switches the active pane to `symbol` on its current venue. Refused with a notice while
    /// the active pane is replaying. Returns true when the pane shows `symbol` afterwards.
    pub fn set_pane_symbol(&mut self, symbol: &str) -> bool {
        let index = self.data.active_index();
        if self.block_replay_pane_reset(index, "Changing the symbol") {
            return false;
        }
        self.set_pane_symbol_impl(index, symbol, "Change symbol");
        self.data.panes[index].config.symbol == symbol
    }

    /// Open the replay start dialog, or toggle play/pause when replay is already active.
    pub fn open_replay_start(&mut self) {
        if self.replay.is_active() {
            self.replay_toggle();
            return;
        }
        self.data.replay_ui.start_error = None;
        self.open_dialog(Dialog::ReplayStart);
    }

    /// Starts a replay session on the active pane. `input` is only used for
    /// `ReplayStartMode::DateOrBar` (YYYY-MM-DD, Unix ms or bar number, clamped).
    pub fn start_replay(&mut self, mode: ReplayStartMode, input: &str) -> Result<(), String> {
        if self.replay.is_active() {
            return Err(String::from("Replay is already active."));
        }
        let pane_index = self.data.active_index();
        let pane = &self.data.panes[pane_index];
        if !pane.is_loaded() || pane.bars.is_empty() {
            return Err(String::from(
                "Load a pane with bars before starting replay.",
            ));
        }
        let Some(series) = pane.config.series_key() else {
            return Err(String::from("Invalid series identifier."));
        };
        let start = match mode {
            ReplayStartMode::FirstBar => 1,
            ReplayStartMode::LastBar => pane.bars.len(),
            ReplayStartMode::DateOrBar => resolve_revealed(input, &pane.bars)?,
        };
        let session = ReplaySession {
            pane: pane_index,
            series,
            previous_feed_state: self.data.feed_state,
            total_bars: pane.bars.len(),
        };
        self.replay.start(
            &session,
            start,
            self.replay_base_interval_ms,
            self.data.now_ms,
        );
        self.data.feed_state = FeedState::Replay;
        self.data.replay_ui.jump_input.clear();
        self.data.replay_ui.start_error = None;
        // Alerts during replay are evaluated only in an ephemeral sandbox: no persisted
        // baselines/log/dedupe, no notifications, no beeps and no webhook deliveries.
        self.replay_alert_sandbox = Some(crate::alerts_ui::ReplayAlertSandbox::new(
            self.alerts.engine.rules(),
        ));
        let revealed = self.replay.revealed();
        self.apply_replay_reveal(pane_index, revealed, revealed);
        Ok(())
    }

    /// Applies the revealed-slice series to the replayed pane's chart/studies and evaluates
    /// alerts only for bars revealed by a forward move since the last application.
    fn apply_replay_reveal(&mut self, pane_index: usize, old_revealed: usize, new_revealed: usize) {
        let Some(pane) = self.data.panes.get(pane_index) else {
            return;
        };
        let Some(key) = pane.config.series_key() else {
            return;
        };
        let total = pane.bars.len();
        let new_count = new_revealed.min(total);
        let old_count = old_revealed.min(total);
        let display_key = pane.config.display_key();
        let slice: Vec<ClosedBar> = pane.bars[..new_count].to_vec();
        let series = SeriesData::new(display_key, SeriesKind::Candles, slice).with_volume(true);
        let Some(pane) = self.data.panes.get_mut(pane_index) else {
            return;
        };
        if let Some(model) = pane.chart.panes.first_mut() {
            model.series = series;
        }
        pane.chart.refresh_scales();
        pane.series_revision = pane.series_revision.saturating_add(1);
        pane.study_job_id = 0;
        for study in &mut pane.studies {
            study.mark_calculating();
        }
        self.rebuild_pane_study_plots(pane_index);
        self.submit_studies(pane_index);
        if new_count > old_count
            && let Some(sandbox) = self.replay_alert_sandbox.as_mut()
        {
            // Replay reveals never touch the production alert engine, notifications,
            // persistence or webhook delivery: only the sandbox preview sees them.
            let now = self.data.now_ms;
            let bars: Vec<ClosedBar> =
                self.data.panes[pane_index].bars[old_count..new_count].to_vec();
            for bar in &bars {
                sandbox.evaluate(&key, bar, now);
            }
        }
    }

    fn advance_replay(&mut self) {
        if !self.replay.is_active() {
            return;
        }
        let pane = self.replay.pane();
        let old = self.replay.revealed();
        let _ = self.replay.advance(self.data.now_ms);
        let new = self.replay.revealed();
        if new != old {
            self.apply_replay_reveal(pane, old, new);
        }
    }

    /// Starts or resumes replay playback.
    pub fn replay_play(&mut self) {
        if self.replay.is_active() {
            self.replay.play(self.data.now_ms);
        }
    }

    /// Pauses replay playback immediately.
    pub fn replay_pause(&mut self) {
        self.replay.pause();
    }

    /// Toggles replay play/pause.
    pub fn replay_toggle(&mut self) {
        if self.replay.is_active() {
            self.replay.toggle(self.data.now_ms);
        }
    }

    /// Reveals exactly one more bar (no-op at end or while buffering at the loaded edge).
    pub fn replay_step_forward(&mut self) -> bool {
        if !self.replay.is_active() {
            return false;
        }
        let pane = self.replay.pane();
        let old = self.replay.revealed();
        let moved = self.replay.step(self.data.now_ms);
        if moved {
            let new = self.replay.revealed();
            self.apply_replay_reveal(pane, old, new);
        }
        moved
    }

    /// Hides the cursor bar (steps back one revealed bar). Does not move below the first bar.
    pub fn replay_step_back(&mut self) -> bool {
        if !self.replay.is_active() {
            return false;
        }
        let pane = self.replay.pane();
        let old = self.replay.revealed();
        if self.replay.step_back(self.data.now_ms) {
            let new = self.replay.revealed();
            self.apply_replay_reveal(pane, new.min(old), new);
            true
        } else {
            false
        }
    }

    /// Changes the replay speed preset without skipping or duplicating bars.
    pub fn replay_set_speed(&mut self, speed: ochart_replay::Speed) {
        if self.replay.is_active() {
            self.replay.set_speed(speed, self.data.now_ms);
        }
    }

    /// Seeks the replay cursor to `revealed` bars (clamped to the loaded series, min 1).
    pub fn replay_seek_revealed(&mut self, revealed: usize) {
        if !self.replay.is_active() {
            return;
        }
        let pane = self.replay.pane();
        let total = self.data.panes.get(pane).map_or(0, |pane| pane.bars.len());
        if total == 0 {
            return;
        }
        let target = revealed.clamp(1, total);
        let old = self.replay.revealed();
        self.replay.seek(target, self.data.now_ms);
        let new = self.replay.revealed();
        if new != old {
            self.apply_replay_reveal(pane, old.min(new), new);
        }
    }

    /// Resolves a YYYY-MM-DD / Unix-ms / bar-number input and seeks the replay cursor.
    pub fn replay_jump(&mut self, input: &str) -> Result<usize, String> {
        if !self.replay.is_active() {
            return Err(String::from("Replay is not active."));
        }
        let pane = self.replay.pane();
        let bars = self
            .data
            .panes
            .get(pane)
            .map(|pane| pane.bars.as_slice())
            .unwrap_or(&[]);
        let revealed = resolve_revealed(input, bars)?;
        self.replay_seek_revealed(revealed);
        Ok(self.replay.revealed())
    }

    /// Updates how many bars are currently available to reveal (simulates partial history
    /// availability; the cursor is clamped and `buffering` reflects the stall).
    pub fn replay_set_available(&mut self, available: usize) {
        if !self.replay.is_active() {
            return;
        }
        let pane = self.replay.pane();
        let total = self.data.panes.get(pane).map_or(0, |pane| pane.bars.len());
        let old = self.replay.revealed();
        self.replay
            .set_available(available.min(total), self.data.now_ms);
        let new = self.replay.revealed();
        if new != old {
            self.apply_replay_reveal(pane, old.min(new), new);
        }
    }

    /// Exits replay, applying buffered live updates to the pane and restoring the full series.
    pub fn exit_replay(&mut self) -> bool {
        if !self.replay.is_active() {
            return false;
        }
        let exit = self.replay.exit();
        self.replay_alert_sandbox = None;
        let pane_index = exit.pane;
        let Some(pane) = self.data.panes.get(pane_index) else {
            return false;
        };
        // Use the series captured when replay started and only touch live series state when
        // the pane still shows that series (source changes are refused while replaying).
        let key = exit.series.clone().or_else(|| pane.config.series_key());
        let series_matches = key
            .as_ref()
            .is_some_and(|series| pane.config.series_key().as_ref() == Some(series));
        let previous_last = pane.bars.last().map(|bar| bar.time());
        let previous_forming_time = pane.forming.as_ref().map(FormingBar::time);
        let mut buffered = exit.buffered.closed;
        buffered.sort_by_key(ClosedBar::time);
        let mut accepted: Vec<ClosedBar> = Vec::new();
        let mut last_seen = previous_last;
        for bar in buffered {
            if last_seen.is_none_or(|last| bar.time() > last) {
                last_seen = Some(bar.time());
                accepted.push(bar);
            }
        }
        let forming = exit
            .buffered
            .forming
            .filter(|bar| last_seen.is_none_or(|last| bar.time() > last))
            .filter(|bar| previous_forming_time.is_none_or(|last| bar.time() >= last));
        let has_buffer = !accepted.is_empty() || forming.is_some();
        if let Some(pane) = self.data.panes.get_mut(pane_index) {
            pane.bars.extend(accepted.iter().cloned());
            if let Some(forming) = forming {
                pane.forming = Some(forming);
            }
        }
        if series_matches
            && let (Some(series), Some(pane)) = (&key, self.data.panes.get(pane_index))
            && self.live_feed.active_conn(pane_index).is_some()
        {
            self.live_feed
                .resync_series(pane_index, series.clone(), &pane.bars, pane.forming);
        }
        let (display_key, bars, forming_now) = {
            let pane = &self.data.panes[pane_index];
            (pane.config.display_key(), pane.bars.clone(), pane.forming)
        };
        let series = SeriesData::new(display_key, SeriesKind::Candles, bars)
            .with_volume(true)
            .with_forming(forming_now);
        if let Some(pane) = self.data.panes.get_mut(pane_index) {
            if let Some(model) = pane.chart.panes.first_mut() {
                model.series = series;
            }
            pane.chart.refresh_scales();
            pane.series_revision = pane.series_revision.saturating_add(1);
            pane.study_job_id = 0;
            for study in &mut pane.studies {
                study.mark_calculating();
            }
        }
        self.rebuild_pane_study_plots(pane_index);
        self.submit_studies(pane_index);
        if series_matches && let Some(series) = &key {
            for bar in &accepted {
                self.evaluate_alerts_closed(series, bar);
            }
        }
        if has_buffer {
            self.mark_dirty();
        }
        self.data.feed_state = exit.previous_feed_state;
        self.refresh_status_feed_state();
        true
    }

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

    /// Venue metadata catalog shown by the picker and About dialog.
    pub fn venue_catalog(&self) -> &[VenueInfo] {
        &self.data.venue_catalog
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

fn live_state_for_bar(
    options: &LiveFeedOptions,
    timeframe: Timeframe,
    bar_time: Option<i64>,
    now_ms: i64,
) -> PaneFeedState {
    match bar_time {
        Some(time) => {
            let lag = now_ms.saturating_sub(time.saturating_add(timeframe.duration_ms()));
            if lag > options.delayed_after_ms {
                PaneFeedState::Delayed
            } else {
                PaneFeedState::Live
            }
        }
        None => PaneFeedState::Live,
    }
}

fn pane_legend_decimals(pane: &PaneRuntime) -> u32 {
    let start = pane.bars.len().saturating_sub(120);
    let mut low = f64::INFINITY;
    let mut high = f64::NEG_INFINITY;
    for bar in &pane.bars[start..] {
        low = low.min(bar.low());
        high = high.max(bar.high());
    }
    if low.is_finite() && high.is_finite() {
        ochart_core::format::decimals_for_range(low, high).clamp(2, 4)
    } else {
        2
    }
}

fn hydrate_document(data: &mut AppData, document: &WorkspaceDocument, warnings: &mut Vec<String>) {
    data.settings.magnet = document.preferences.snap_to_ohlc;
    if TimeZone::bundled(&document.preferences.timezone).is_some() {
        data.settings.timezone = document.preferences.timezone.clone();
    } else {
        data.settings.timezone = String::from("UTC");
    }
    data.settings.theme = match document.preferences.theme {
        StoredTheme::Dark => AppThemeKind::Dark,
        StoredTheme::Light => AppThemeKind::Light,
        StoredTheme::System => AppThemeKind::HighContrast,
    };
    if let Some(list) = document
        .watchlists
        .iter()
        .find(|list| list.id == "default")
        .or_else(|| document.watchlists.first())
    {
        let mut symbols: Vec<String> = Vec::new();
        for entry in &list.entries {
            let symbol = entry.symbol.trim();
            if !symbol.is_empty() && !symbols.iter().any(|item| item == symbol) {
                symbols.push(symbol.to_owned());
            }
        }
        data.watchlist = symbols;
    } else {
        data.watchlist = DEFAULT_WATCHLIST
            .iter()
            .map(|symbol| (*symbol).to_owned())
            .collect();
    }
    let layout = document
        .active_layout
        .as_deref()
        .and_then(|id| document.layouts.iter().find(|layout| layout.id == id))
        .or_else(|| {
            document
                .layouts
                .iter()
                .find(|layout| layout.id.starts_with("main."))
        });
    let mut doc_layout_id: Option<String> = None;
    if let Some(layout) = layout {
        doc_layout_id = Some(layout.id.clone());
        data.layout_mode =
            LayoutMode::from_layout_id(&layout.id).unwrap_or(match layout.panes.len() {
                1 => LayoutMode::Single,
                2 => LayoutMode::TwoVertical,
                4 => LayoutMode::FourGrid,
                _ => LayoutMode::Single,
            });
        // Reset pane configs to defaults for all four slots, then apply persisted panes.
        for (index, symbol) in PANE_DEFAULT_SYMBOLS.iter().enumerate() {
            data.panes[index].config = PaneConfig::demo(*symbol, Timeframe::M1);
        }
        for (index, pane) in layout.panes.iter().take(MAX_PANES).enumerate() {
            if let Some(series) = &pane.series {
                let timeframe = series
                    .timeframe
                    .parse::<Timeframe>()
                    .unwrap_or(Timeframe::M1);
                if let Some(dataset) = series
                    .dataset_id
                    .as_deref()
                    .map(str::trim)
                    .filter(|name| !name.is_empty())
                {
                    data.panes[index].config = PaneConfig::dataset(dataset, timeframe);
                } else if !series.symbol.trim().is_empty() {
                    let venue = series
                        .venue
                        .clone()
                        .filter(|venue| !venue.trim().is_empty())
                        .unwrap_or_else(|| String::from(DEMO_VENUE));
                    data.panes[index].config = PaneConfig {
                        symbol: series.symbol.trim().to_owned(),
                        venue,
                        timeframe,
                        dataset: None,
                    };
                }
            }
        }
        data.active_pane = layout
            .active_pane
            .min(data.visible_panes().saturating_sub(1));
    } else {
        data.layout_mode = LayoutMode::Single;
        data.active_pane = 0;
    }
    let target_layout = data.layout_mode.layout_id().to_owned();
    // Reset every pane runtime and clear studies/drawings before hydrating.
    let theme_kind = data.settings.theme.chart_kind();
    for pane in &mut data.panes {
        pane.studies.clear();
        pane.bars.clear();
        pane.forming = None;
        pane.request_id = 0;
        pane.load = PaneLoadState::Loading;
        pane.series_revision = pane.series_revision.saturating_add(1);
        pane.study_job_id = 0;
        pane.last_study_incremental = None;
        pane.last_study_elapsed_ms = None;
        pane.chart = Chart::empty(pane.chart_rect, chart_theme(theme_kind, 1.0, true));
    }
    // Studies bound to the active layout (including hidden pane slots).
    for stored in &document.studies {
        let bound_ok = match stored.layout_id.as_deref() {
            None => true,
            Some(id) => {
                id == target_layout
                    || doc_layout_id.as_deref() == Some(id)
                    || stored.pane_id.is_some()
            }
        };
        if !bound_ok {
            continue;
        }
        let pane_index = match stored.pane_id.as_deref() {
            Some(pane_id) => match drawings_ui::pane_index_from_id(pane_id) {
                Some(index) => index,
                None => {
                    warnings.push(format!(
                        "Skipped study '{}': unknown pane '{}'.",
                        stored.id, pane_id
                    ));
                    continue;
                }
            },
            None => data.active_index(),
        };
        let settings = match studies::settings_from_storage(
            &data.catalog,
            &stored.indicator_id,
            &stored.settings,
        ) {
            Ok(settings) => settings,
            Err(reason) => {
                warnings.push(format!("Skipped study '{}': {reason}.", stored.id));
                continue;
            }
        };
        let Some(descriptor) = data
            .catalog
            .get(&stored.indicator_id)
            .map(|definition| definition.descriptor().clone())
        else {
            warnings.push(format!(
                "Skipped study '{}': unknown indicator '{}'.",
                stored.id, stored.indicator_id
            ));
            continue;
        };
        let prefix = format!("p{pane_index}-");
        let mut base_id = stored
            .id
            .strip_prefix(&prefix)
            .unwrap_or(stored.id.as_str())
            .to_owned();
        if base_id.is_empty() {
            base_id = String::from("Study");
        }
        let mut instance_id = base_id.clone();
        let mut suffix = 1u32;
        while data.panes[pane_index]
            .studies
            .iter()
            .any(|study| study.id == instance_id)
        {
            suffix += 1;
            instance_id = format!("{base_id}.{suffix}");
        }
        let mut instance = StudyInstance::loading(
            instance_id,
            stored.indicator_id.clone(),
            descriptor.name().to_owned(),
            settings,
        );
        instance.visible = stored.visible;
        data.panes[pane_index].studies.push(instance);
    }
    // Drawings: allowed layout ids are the active document layout id and target layout id.
    let mut allowed_layouts: Vec<&str> = vec![target_layout.as_str()];
    if let Some(doc_id) = doc_layout_id.as_deref() {
        allowed_layouts.push(doc_id);
    }
    let restored =
        drawings_ui::restore_stored_drawings(&document.drawings, &allowed_layouts, warnings);
    for (index, drawings) in restored.into_iter().enumerate() {
        if !drawings.is_empty() {
            data.panes[index].chart.restore_drawings(drawings);
        }
    }
}

fn build_recovery_notice(report: &RecoveryReport, skipped: &[String]) -> Option<RecoveryNotice> {
    let mut notice = recovery_notice(report);
    if skipped.is_empty() {
        return notice;
    }
    let summary = format!(
        "Skipped {} invalid saved record(s); open Details.",
        skipped.len()
    );
    match &mut notice {
        Some(existing) => {
            existing.details.push(summary.clone());
            existing.warnings.extend(skipped.iter().cloned());
            existing.summary = format!("{} {}", existing.summary, summary);
        }
        None => {
            let mut warnings = skipped.to_vec();
            if warnings.is_empty() {
                warnings.push(summary.clone());
            }
            notice = Some(RecoveryNotice {
                summary,
                details: skipped.to_vec(),
                warnings,
            });
        }
    }
    notice
}

fn recovery_notice(report: &RecoveryReport) -> Option<RecoveryNotice> {
    if report.is_clean() {
        return None;
    }
    let mut details: Vec<String> = Vec::new();
    if report.fresh_start {
        details.push(String::from(
            "started fresh after quarantining corrupt workspace files",
        ));
    }
    if report.recovered_from_backup {
        details.push(String::from("restored the previous backup snapshot"));
    }
    if report.discarded_journal_tail || report.discarded_journal_records > 0 {
        details.push(format!(
            "discarded {} incomplete or corrupt journal record(s)",
            report.discarded_journal_records
        ));
    }
    if !report.quarantined_files.is_empty() {
        details.push(format!(
            "{} corrupt file(s) preserved beside the workspace",
            report.quarantined_files.len()
        ));
    }
    if details.is_empty() {
        details.push(format!("{} recovery warning(s)", report.warnings.len()));
    }
    let summary = format!("Workspace recovered ({}).", details.join("; "));
    let mut warnings = report.warnings.clone();
    for path in &report.quarantined_files {
        let name = path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| path.display().to_string());
        warnings.push(format!("Preserved corrupt file as {name}"));
    }
    if report.warnings_omitted > 0 {
        warnings.push(format!(
            "{} additional warning(s) were omitted.",
            report.warnings_omitted
        ));
    }
    if warnings.is_empty() {
        warnings.push(summary.clone());
    }
    let banner = format!(
        "Workspace recovered - {} warning(s) recorded; open Details.",
        warnings.len()
    );
    Some(RecoveryNotice {
        summary: banner,
        details,
        warnings,
    })
}

// Keep otherwise unused imports referenced for documentation/tests builds.
#[allow(dead_code)]
fn _keep_imports(
    _: Option<DrawingAnchor>,
    _: Option<WorkspaceImportMode>,
    _: Option<ExportJobState>,
) {
}
