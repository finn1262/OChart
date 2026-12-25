//! Application orchestrator: headless-testable state machine, workspace persistence on a
//! background worker, background data/study/export workers, command dispatch, chart input
//! routing and display-list assembly.

use std::fmt;
use std::sync::Arc;

use ochart_core::civil::TimeZone;
use ochart_core::{ClosedBar, FormingBar, SeriesKey, Timeframe};
use ochart_engine::{
    Chart, ChartTheme, Drawing, DrawingId, DrawingTool, InputModifiers, SeriesData, SeriesKind,
    ThemeKind as ChartThemeKind, TimeScale,
};
use ochart_indicators::{BuiltinCatalog, CancelToken};
use ochart_platform::{Clipboard, InputEvent, Key, Modifiers};
use ochart_render::{Color, Rect};
use ochart_storage::{
    DrawingAnchor, Layout, Pane as StoredPane, RecoveryReport, SCHEMA_VERSION, SeriesRef,
    StudyInstance as StoredStudy, Theme as StoredTheme, Watchlist as StoredWatchlist,
    WorkspaceDocument, WorkspaceStore,
};
use ochart_text::TextRasterizer;
use ochart_ui::{FrameInput, Id, Ui, UiOutput};

use crate::commands::{
    self, CMD_ABOUT, CMD_ALERTS, CMD_DIAGNOSTICS, CMD_DRAW_DELETE, CMD_DRAW_FRONT, CMD_EXPORT,
    CMD_IMPORT, CMD_IMPORT_OPEN, CMD_LAYOUT_GRID, CMD_LAYOUT_HORIZONTAL, CMD_LAYOUT_SINGLE,
    CMD_LAYOUT_VERTICAL, CMD_PALETTE, CMD_REDO, CMD_REPLAY, CMD_RESET_VIEW, CMD_SAVE_SNAPSHOT,
    CMD_SETTINGS, CMD_STUDIES_PANEL, CMD_STUDY_TOGGLE_SWARM, CMD_SWARM_COMPARE, CMD_THEME_DARK,
    CMD_THEME_HIGH_CONTRAST, CMD_THEME_LIGHT, CMD_TOGGLE_THEME, CMD_TOGGLE_WATCHLIST, CMD_UNDO,
    CMD_ZOOM_IN, CMD_ZOOM_OUT, EditSnapshot, ViewSnapshot,
};
use crate::drawings_ui;
use crate::export::{ExportJobState, PendingWorkspaceImport, WorkspaceImportMode};
use crate::feed::{self, FeedManager, WorkerMessage};
use crate::ids;
use crate::persist::{PersistManager, PersistMessage};
use crate::prefs::load_prefs;
use crate::probe::{NoopHook, WorkHook};
use crate::state::SwarmCompareState;
use crate::state::{
    APP_NAME, APP_VERSION, AppData, AppOptions, AppSettings, AppThemeKind, AutosaveState,
    BUILTIN_STUDIES, DEFAULT_BAR_WIDTH_DIP, DEFAULT_WATCHLIST, DEMO_SYMBOLS, DEMO_VENUE, Dialog,
    FeedState, ImportFormatChoice, ImportPhase, ImportPreviewState, ImportSummary, LayoutMode,
    MAX_PANES, MemoryClipboard, PANE_DEFAULT_SYMBOLS, PaneConfig, PaneLoadState, PaneRuntime,
    PlatformHooks, Quote, RecoveryNotice, Toast, Viewport,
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
        let export_mgr = crate::export::ExportManager::spawn(hook).map_err(AppError::new)?;
        let mut data = AppData::new(
            options.dirs.clone(),
            options.demo_bars.max(1),
            options.end_time_ms,
            catalog,
        );
        let mut warnings: Vec<String> = Vec::new();
        hydrate_document(&mut data, &base_document, &mut warnings);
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
        };
        app.sync_visible_loads();
        app.request_quotes();
        app.data.pending_jobs = app.feed.pending_jobs();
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

    /// Number of background data jobs still pending.
    pub fn pending_jobs(&self) -> usize {
        self.feed.pending_jobs()
    }

    /// True when every visible pane has loaded bars and no worker jobs are pending.
    pub fn is_ready(&self) -> bool {
        self.feed.pending_jobs() == 0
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
        self.pump_workers();
        self.maybe_autosave(now_ms);
    }

    /// Builds one frame: pumps workers, runs the UI toolkit, applies actions, routes chart
    /// input and splices engine chart display lists (plus study legends) into the shell list.
    pub fn frame(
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
                |ui| ui_shell::build(ui, &*data),
            )
        };
        let actions = out.actions.clone();
        self.handle_actions(&actions, now_ms);
        self.handle_chart_input(events, &out, dpi);
        self.attach_charts(&mut out, dpi);
        self.data.now_ms = now_ms;
        out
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
            );
        }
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
        self.pump_persist();
        self.pump_studies();
        self.pump_exports();
        self.data.pending_jobs = self.feed.pending_jobs();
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
        let Some(pane) = self.data.panes.get_mut(index) else {
            return false;
        };
        pane.bars.push(bar);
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
        self.mark_dirty();
        true
    }

    pub(crate) fn submit_studies(&mut self, pane_index: usize) {
        if let Some(token) = self.study_tokens[pane_index].take() {
            token.cancel();
        }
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
                (
                    series,
                    pane.series_revision,
                    Arc::new(pane.bars.clone()),
                    pane.forming,
                    specs,
                )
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
    }

    fn on_history_done(
        &mut self,
        job_id: u64,
        pane_index: usize,
        series: SeriesKey,
        bars: Vec<ClosedBar>,
        forming: Option<FormingBar>,
    ) {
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
        for study in &mut pane.studies {
            study.mark_calculating();
        }
        self.rebuild_pane_study_plots(pane_index);
        self.prune_selection();
        self.submit_studies(pane_index);
    }

    fn on_dataset_loaded(
        &mut self,
        job_id: u64,
        pane_index: usize,
        dataset: String,
        result: Result<Vec<ClosedBar>, String>,
    ) {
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
        let sent = if let Some(dataset) = pane.config.dataset.clone() {
            self.feed
                .request_dataset(job_id, index, dataset, self.data.dirs.datasets_dir.clone())
        } else {
            self.feed
                .request_history(job_id, index, series, demo_bars_count, end_time_ms)
        };
        if !sent && let Some(pane) = self.data.panes.get_mut(index) {
            pane.load = PaneLoadState::Error(String::from("Data worker is not running"));
        }
        self.rebuild_pane_study_plots(index);
        self.data.pending_jobs = self.feed.pending_jobs();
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

    /// Undoes the most recent undoable edit (view, drawings or studies).
    pub fn undo(&mut self) -> bool {
        let current = self.capture_edit();
        let Some((_label, target)) = self.data.history.undo(&current) else {
            return false;
        };
        self.restore_edit(target);
        true
    }

    /// Redoes the most recently undone edit.
    pub fn redo(&mut self) -> bool {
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
        self.data.dialog = None;
    }

    /// Text currently held by the app clipboard.
    pub fn clipboard_text(&mut self) -> Option<String> {
        self.clipboard.get_text()
    }

    // ----- chart edits used by commands ---------------------------------------------------

    pub(crate) fn set_pane_symbol_impl(&mut self, index: usize, symbol: &str, label: &str) {
        let before = self.capture_edit();
        let Some(pane) = self.data.panes.get_mut(index) else {
            return;
        };
        let was_dataset = pane.config.dataset.is_some();
        if pane.config.symbol == symbol && !was_dataset {
            return;
        }
        pane.config.symbol = symbol.to_owned();
        pane.config.dataset = None;
        if pane.config.venue == crate::state::DATASET_VENUE {
            pane.config.venue = String::from(DEMO_VENUE);
        }
        if was_dataset {
            // Leaving a cached dataset pane returns to the demo feed state.
            self.data.feed_state = FeedState::Live;
        }
        self.reset_pane_runtime(index);
        if index < self.data.visible_panes() {
            self.request_pane_history(index);
        }
        self.record_edit(label, before);
    }

    pub(crate) fn set_pane_timeframe_impl(
        &mut self,
        index: usize,
        timeframe: Timeframe,
        label: &str,
    ) {
        let before = self.capture_edit();
        let Some(pane) = self.data.panes.get_mut(index) else {
            return;
        };
        if pane.config.timeframe == timeframe {
            return;
        }
        pane.config.timeframe = timeframe;
        self.reset_pane_runtime(index);
        if index < self.data.visible_panes() {
            self.request_pane_history(index);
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
        self.set_pane_symbol_impl(index, symbol, "Change symbol");
        true
    }

    /// Sets the timeframe of the active pane and starts loading its demo history.
    pub fn set_active_pane_timeframe(&mut self, timeframe: Timeframe) -> bool {
        let index = self.data.active_index();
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
