//! Application orchestrator: headless-testable state machine, workspace persistence, background
//! worker integration, command dispatch, chart input routing and display-list assembly.

use std::fmt;
use std::path::PathBuf;
use std::sync::Arc;

use ochart_core::civil::TimeZone;
use ochart_core::{ClosedBar, FormingBar, SeriesKey, Timeframe};
use ochart_engine::{
    Chart, ChartTheme, DrawingTool, InputModifiers, SeriesData, SeriesKind,
    ThemeKind as ChartThemeKind, TimeScale,
};
use ochart_platform::{Clipboard, InputEvent, Key, Modifiers, MouseButton};
use ochart_render::{Color, DisplayItem, Point, Rect};
use ochart_storage::{
    Layout, Pane as StoredPane, RecoveryReport, SCHEMA_VERSION, SeriesRef, Theme as StoredTheme,
    Watchlist as StoredWatchlist, WorkspaceDocument, WorkspaceStore,
};
use ochart_text::TextRasterizer;
use ochart_ui::{FrameInput, Id, Role, StatusKind, Ui, UiAction, UiOutput};

use crate::commands::{
    self, CMD_ABOUT, CMD_ALERTS, CMD_IMPORT, CMD_LAYOUT_GRID, CMD_LAYOUT_HORIZONTAL,
    CMD_LAYOUT_SINGLE, CMD_LAYOUT_VERTICAL, CMD_PALETTE, CMD_REDO, CMD_REPLAY, CMD_RESET_VIEW,
    CMD_SAVE_SNAPSHOT, CMD_SETTINGS, CMD_THEME_DARK, CMD_THEME_HIGH_CONTRAST, CMD_THEME_LIGHT,
    CMD_TOGGLE_THEME, CMD_TOGGLE_WATCHLIST, CMD_UNDO, CMD_ZOOM_IN, CMD_ZOOM_OUT, ViewSnapshot,
};
use crate::feed::{self, FeedManager, WorkerMessage};
use crate::ids;
use crate::prefs::{self, load_prefs};
use crate::probe::{NoopHook, WorkHook};
use crate::state::{
    APP_NAME, APP_VERSION, AppData, AppOptions, AppSettings, AppThemeKind, AutosaveState,
    DEFAULT_BAR_WIDTH_DIP, DEFAULT_WATCHLIST, DEMO_VENUE, Dialog, FeedState, ImportFormatChoice,
    ImportPhase, LayoutMode, MAX_PANES, MemoryClipboard, PaneConfig, PaneLoadState, PaneRuntime,
    PlatformHooks, Quote, RecoveryNotice, Toast, Viewport,
};
use crate::ui_shell;

/// Autosave debounce after the last change, in milliseconds.
pub const AUTOSAVE_DEBOUNCE_MS: i64 = 250;
/// Periodic full snapshot interval during continuous editing, in milliseconds.
pub const AUTOSAVE_SNAPSHOT_INTERVAL_MS: i64 = 30_000;
/// Maximum visible/demo toasts kept in memory.
const MAX_TOASTS: usize = 8;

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

/// OChart application instance. Runs windowed (driven by `gfx_loop`) or headless (tests).
pub struct App {
    ui: Ui,
    clipboard: Box<dyn Clipboard>,
    store: WorkspaceStore,
    data: AppData,
    feed: FeedManager,
    platform: Option<Box<dyn PlatformHooks>>,
    interaction_pane: Option<usize>,
    modifiers: Modifiers,
}

fn trimmed_name(value: &str) -> String {
    value.trim().to_owned()
}

fn chart_theme(kind: ChartThemeKind, dpi: f32, active: bool) -> ChartTheme {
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
    /// Opens the workspace and starts the background data worker.
    pub fn open(options: AppOptions) -> Result<Self, AppError> {
        let (store, report) = WorkspaceStore::open(&options.dirs.workspace_dir)
            .map_err(|error| AppError::new(format!("workspace open failed: {error}")))?;
        let mut data = AppData::new(
            options.dirs.clone(),
            options.demo_bars.max(1),
            options.end_time_ms,
        );
        apply_document(&mut data, store.document());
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
        if let Some(notice) = recovery_notice(&report) {
            data.recovery_notice = Some(notice);
        }
        let mut ui = Ui::with_theme(data.settings.theme.theme());
        ui.set_reduced_motion(data.settings.reduced_motion);
        for spec in commands::command_specs() {
            ui.register_command(spec);
        }
        let hook: Arc<dyn WorkHook> = options.work_hook.unwrap_or_else(|| Arc::new(NoopHook));
        let feed = FeedManager::spawn(hook).map_err(AppError::new)?;
        let clipboard = options
            .clipboard
            .unwrap_or_else(|| Box::new(MemoryClipboard::new()));
        let mut app = Self {
            ui,
            clipboard,
            store,
            data,
            feed,
            platform: options.platform,
            interaction_pane: None,
            modifiers: Modifiers::NONE,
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

    /// Timeframe configured for pane slot `index`.
    pub fn pane_timeframe(&self, index: usize) -> Option<Timeframe> {
        self.data.panes.get(index).map(|pane| pane.config.timeframe)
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

    /// Feed state shown by the status chip and pane headers.
    pub fn feed_state(&self) -> FeedState {
        self.data.feed_state
    }

    /// Active recovery notice, when the workspace was repaired on open.
    pub fn recovery_notice(&self) -> Option<&RecoveryNotice> {
        self.data.recovery_notice.as_ref()
    }

    /// Autosave state.
    pub fn autosave_state(&self) -> &AutosaveState {
        &self.data.autosave
    }

    /// Number of undo steps available.
    pub fn undo_depth(&self) -> usize {
        self.data.undo.undo_depth()
    }

    /// Number of redo steps available.
    pub fn redo_depth(&self) -> usize {
        self.data.undo.redo_depth()
    }

    /// Undo stack capacity.
    pub fn undo_capacity(&self) -> usize {
        self.data.undo.capacity()
    }

    /// Number of background jobs still pending.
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

    /// Pumps worker results and runs autosave. Called at the start of every frame.
    pub fn tick(&mut self, now_ms: i64) {
        self.data.now_ms = now_ms;
        self.pump_worker();
        self.maybe_autosave(now_ms);
    }

    /// Builds one frame: pumps workers, runs the UI toolkit, applies actions, routes chart
    /// input and splices engine chart display lists into the shell display list.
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
        }
    }

    // ----- persistence -------------------------------------------------------------------

    fn capture_view(&self) -> ViewSnapshot {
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

    fn build_document(&self) -> WorkspaceDocument {
        let mut doc = self.store.document().clone();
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
        let visible = self.data.visible_panes();
        let panes: Vec<StoredPane> = (0..visible)
            .map(|index| {
                let config = &self.data.panes[index].config;
                StoredPane {
                    id: format!("pane{index}"),
                    title: None,
                    series: Some(SeriesRef {
                        symbol: config.symbol.clone(),
                        venue: Some(config.venue.clone()),
                        timeframe: config.timeframe.code().to_owned(),
                        dataset_id: None,
                    }),
                }
            })
            .collect();
        let layout = Layout {
            id: self.data.layout_mode.layout_id().to_owned(),
            name: String::from("Main"),
            active_pane: self.data.active_index().min(visible.saturating_sub(1)),
            panes,
        };
        doc.active_layout = Some(layout.id.clone());
        doc.layouts = vec![layout];
        doc
    }

    fn persist(&mut self, snapshot: bool, now_ms: i64) -> Result<(), String> {
        let doc = self.build_document();
        self.store
            .save_document(&doc)
            .map_err(|error| error.to_string())?;
        if snapshot {
            self.store.snapshot().map_err(|error| error.to_string())?;
            self.data.last_snapshot_ms = now_ms;
        }
        prefs::save_prefs(
            &self.data.dirs.workspace_dir,
            &self.data.settings,
            self.data.show_watchlist,
        )
        .map_err(|error| format!("preferences save failed: {error}"))?;
        self.data.dirty = false;
        self.data.autosave = AutosaveState::Saved;
        Ok(())
    }

    fn mark_dirty(&mut self) {
        self.data.dirty = true;
        self.data.autosave = AutosaveState::Pending;
        self.data.last_change_ms = self.data.now_ms;
    }

    fn maybe_autosave(&mut self, now_ms: i64) {
        if !self.data.dirty {
            return;
        }
        if now_ms.saturating_sub(self.data.last_change_ms) < AUTOSAVE_DEBOUNCE_MS {
            return;
        }
        let snapshot =
            now_ms.saturating_sub(self.data.last_snapshot_ms) >= AUTOSAVE_SNAPSHOT_INTERVAL_MS;
        if let Err(error) = self.persist(snapshot, now_ms) {
            self.data.autosave = AutosaveState::Failed(error.clone());
            self.data.dirty = false;
            self.push_error_toast("Autosave failed", error);
        }
    }

    /// Persists the workspace and writes a snapshot to disk immediately.
    pub fn save_snapshot(&mut self) -> Result<(), String> {
        let now = self.data.now_ms;
        self.persist(true, now)
    }

    /// Flushes pending changes and takes a final snapshot; call before exiting the app.
    pub fn shutdown(&mut self) {
        self.pump_worker();
        if self.data.dirty || self.store.has_unsnapshotted_changes() {
            let now = self.data.now_ms;
            if let Err(error) = self.persist(true, now) {
                self.data.autosave = AutosaveState::Failed(error);
            }
        }
    }

    fn viewport_dpi(&self) -> f32 {
        self.data.viewport.dpi_scale.max(0.5)
    }

    // ----- worker results -----------------------------------------------------------------

    fn pump_worker(&mut self) {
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
            }
        }
        self.data.pending_jobs = self.feed.pending_jobs();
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
            }
            return;
        }
        if let Some(quote) = quote_from_bars(&bars) {
            self.data.quotes.insert(series.symbol().to_owned(), quote);
        }
        let settings = self.data.settings.clone();
        let Some(pane) = self.data.panes.get_mut(pane_index) else {
            return;
        };
        let chart = build_chart(
            &settings,
            &pane.config,
            &bars,
            forming,
            pane.chart_rect,
            dpi,
        );
        pane.bars = bars;
        pane.forming = forming;
        pane.load = PaneLoadState::Loaded;
        pane.chart = chart;
    }

    fn on_import_done(&mut self, job_id: u64, summary: crate::state::ImportSummary) {
        if self.data.dialog != Some(Dialog::Import) {
            if summary.ok {
                self.push_toast(
                    StatusKind::Success,
                    "Import complete",
                    format!("{} bars saved to dataset {}", summary.bars, summary.dataset),
                    None,
                );
            }
            return;
        }
        if self.data.import.phase != (ImportPhase::Running { job_id }) {
            return;
        }
        self.data.import.phase = ImportPhase::Done(summary.clone());
        self.data.import_cancel = None;
        if summary.ok {
            self.push_toast(
                StatusKind::Success,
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
    }

    fn request_pane_history(&mut self, index: usize) {
        let dpi = self.data.viewport.dpi_scale;
        let job_id = self.data.request_counter;
        self.data.request_counter = self.data.request_counter.wrapping_add(1);
        let demo_bars_count = self.data.demo_bars;
        let end_time_ms = self.data.end_time_ms;
        let theme = self.data.settings.theme.chart_kind();
        let settings = self.data.settings.clone();
        let Some(pane) = self.data.panes.get_mut(index) else {
            return;
        };
        pane.request_id = job_id;
        pane.bars.clear();
        pane.forming = None;
        pane.load = PaneLoadState::Loading;
        pane.chart = Chart::empty(pane.chart_rect, chart_theme(theme, dpi, true));
        let Some(series) = pane.config.series_key() else {
            pane.load = PaneLoadState::Error(String::from("Invalid series identifier"));
            return;
        };
        let _ = settings;
        let sent = self
            .feed
            .request_history(job_id, index, series, demo_bars_count, end_time_ms);
        if !sent {
            pane.load = PaneLoadState::Error(String::from("Data worker is not running"));
        }
        self.data.pending_jobs = self.feed.pending_jobs();
    }

    fn sync_visible_loads(&mut self) {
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

    fn request_quotes(&mut self) {
        let symbols = self.data.watchlist.clone();
        let end_time_ms = self.data.end_time_ms;
        // Sample the same deterministic bar count the chart panes load so a watchlist quote
        // always matches the last close a pane shows for that symbol.
        let bars = self.data.demo_bars;
        if self.feed.request_quotes(symbols, bars, end_time_ms) {
            self.data.pending_jobs = self.feed.pending_jobs();
        }
    }

    // ----- edits, undo/redo ---------------------------------------------------------------

    fn record_edit(&mut self, label: &str, before: ViewSnapshot) {
        let after = self.capture_view();
        if after != before {
            self.data.undo.record(label, before);
            self.mark_dirty();
        }
    }

    fn restore_view(&mut self, snapshot: ViewSnapshot) {
        let view = snapshot.sanitized();
        let dpi = self.data.viewport.dpi_scale;
        let theme = self.data.settings.theme.chart_kind();
        let old_watchlist = self.data.watchlist.clone();
        self.data.watchlist = view.watchlist;
        self.data.layout_mode = view.layout_mode;
        self.data.active_pane = view
            .active_pane
            .min(view.layout_mode.pane_count().max(1) - 1);
        for (index, config) in view.panes.into_iter().enumerate() {
            if let Some(pane) = self.data.panes.get_mut(index)
                && pane.config != config
            {
                pane.config = config;
                pane.request_id = 0;
                pane.load = PaneLoadState::Loading;
                pane.bars.clear();
                pane.forming = None;
                pane.chart = Chart::empty(pane.chart_rect, chart_theme(theme, dpi, true));
            }
        }
        self.sync_visible_loads();
        if self.data.watchlist != old_watchlist {
            self.request_quotes();
        }
        self.mark_dirty();
    }

    /// Undoes the most recent undoable view edit.
    pub fn undo(&mut self) -> bool {
        let current = self.capture_view();
        let Some((_label, target)) = self.data.undo.undo(&current) else {
            return false;
        };
        self.restore_view(target);
        true
    }

    /// Redoes the most recently undone edit.
    pub fn redo(&mut self) -> bool {
        let current = self.capture_view();
        let Some((_label, target)) = self.data.undo.redo(&current) else {
            return false;
        };
        self.restore_view(target);
        true
    }

    fn set_pane_symbol_impl(&mut self, index: usize, symbol: &str, label: &str) {
        let before = self.capture_view();
        let Some(pane) = self.data.panes.get_mut(index) else {
            return;
        };
        if pane.config.symbol == symbol {
            return;
        }
        pane.config.symbol = symbol.to_owned();
        pane.request_id = 0;
        pane.load = PaneLoadState::Loading;
        pane.bars.clear();
        pane.forming = None;
        if index < self.data.visible_panes() {
            self.request_pane_history(index);
        }
        self.record_edit(label, before);
    }

    fn set_pane_timeframe_impl(&mut self, index: usize, timeframe: Timeframe, label: &str) {
        let before = self.capture_view();
        let Some(pane) = self.data.panes.get_mut(index) else {
            return;
        };
        if pane.config.timeframe == timeframe {
            return;
        }
        pane.config.timeframe = timeframe;
        pane.request_id = 0;
        pane.load = PaneLoadState::Loading;
        pane.bars.clear();
        pane.forming = None;
        if index < self.data.visible_panes() {
            self.request_pane_history(index);
        }
        self.record_edit(label, before);
    }

    fn set_layout_mode_impl(&mut self, mode: LayoutMode) {
        if self.data.layout_mode == mode {
            return;
        }
        let before = self.capture_view();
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
        if !crate::state::DEMO_SYMBOLS.contains(&symbol) {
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
            self.mark_dirty();
        }
    }

    /// Adds a demo symbol to the watchlist as an undoable edit.
    pub fn add_watchlist_symbol(&mut self, symbol: &str) -> bool {
        if !crate::state::DEMO_SYMBOLS.contains(&symbol)
            || self.data.watchlist.iter().any(|item| item == symbol)
        {
            return false;
        }
        let before = self.capture_view();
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
        let before = self.capture_view();
        self.data.watchlist.remove(index);
        let candidates = self.data.add_candidates().len();
        self.data.wl_candidate = self.data.wl_candidate.min(candidates.saturating_sub(1));
        self.record_edit("Remove symbol", before);
        self.push_toast(
            StatusKind::Info,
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
            let dpi = self.data.viewport.dpi_scale;
            let theme = self.data.settings.theme.chart_kind();
            pane.chart = Chart::empty(pane.chart_rect, chart_theme(theme, dpi, true));
        }
    }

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
            if matches!(self.data.import.phase, ImportPhase::Done(_)) {
                self.data.import.phase = ImportPhase::Configure;
            }
        }
        self.data.dialog = None;
    }

    /// Text currently held by the app clipboard.
    pub fn clipboard_text(&mut self) -> Option<String> {
        self.clipboard.get_text()
    }

    // ----- toasts -------------------------------------------------------------------------

    fn push_toast(
        &mut self,
        kind: StatusKind,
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

    fn push_error_toast(&mut self, title: impl Into<String>, message: impl Into<String>) {
        let id = ids::toast(self.data.next_toast_id);
        self.data.next_toast_id = self.data.next_toast_id.wrapping_add(1);
        let action = Some((ids::toast_dismiss(id), String::from("Dismiss")));
        self.data.toasts.push(Toast {
            id,
            kind: StatusKind::Error,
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

    fn execute_command(&mut self, command: &str, now_ms: i64) -> bool {
        match command {
            CMD_PALETTE => self.ui.open_command_palette(),
            CMD_IMPORT => self.open_dialog(Dialog::Import),
            CMD_SETTINGS => self.open_dialog(Dialog::Settings),
            CMD_ABOUT => self.open_dialog(Dialog::About),
            CMD_ALERTS => self.open_dialog(Dialog::Alerts),
            CMD_REPLAY => {
                let _ = self.push_toast(
                    StatusKind::Info,
                    "Replay",
                    "Replay mode arrives in the next update.",
                    None,
                );
            }
            CMD_SAVE_SNAPSHOT => self.save_snapshot_command(now_ms),
            CMD_UNDO => {
                self.undo();
            }
            CMD_REDO => {
                self.redo();
            }
            CMD_TOGGLE_THEME => {
                let next = match self.data.settings.theme {
                    AppThemeKind::Dark => AppThemeKind::Light,
                    AppThemeKind::Light | AppThemeKind::HighContrast => AppThemeKind::Dark,
                };
                self.set_theme(next);
            }
            CMD_THEME_DARK => self.set_theme(AppThemeKind::Dark),
            CMD_THEME_LIGHT => self.set_theme(AppThemeKind::Light),
            CMD_THEME_HIGH_CONTRAST => self.set_theme(AppThemeKind::HighContrast),
            CMD_LAYOUT_SINGLE => self.set_layout_mode_impl(LayoutMode::Single),
            CMD_LAYOUT_VERTICAL => self.set_layout_mode_impl(LayoutMode::TwoVertical),
            CMD_LAYOUT_HORIZONTAL => self.set_layout_mode_impl(LayoutMode::TwoHorizontal),
            CMD_LAYOUT_GRID => self.set_layout_mode_impl(LayoutMode::FourGrid),
            CMD_TOGGLE_WATCHLIST => {
                self.data.show_watchlist = !self.data.show_watchlist;
                self.mark_dirty();
            }
            CMD_ZOOM_IN => {
                self.data.active_pane_mut().chart.zoom_in();
            }
            CMD_ZOOM_OUT => {
                self.data.active_pane_mut().chart.zoom_out();
            }
            CMD_RESET_VIEW => {
                let dpi = self.viewport_dpi();
                let chart = &mut self.data.active_pane_mut().chart;
                chart.reset_view();
                for pane in &mut chart.panes {
                    let mut scale =
                        TimeScale::with_bar_width(DEFAULT_BAR_WIDTH_DIP * dpi.clamp(0.5, 4.0));
                    scale.right_offset = 5.0;
                    pane.time_scale = scale;
                }
                chart.refresh_scales();
            }
            _ => return false,
        }
        true
    }

    fn save_snapshot_command(&mut self, now_ms: i64) {
        match self.persist(true, now_ms) {
            Ok(()) => {
                let _ = self.push_toast(
                    StatusKind::Success,
                    "Workspace saved",
                    "Snapshot written to the local workspace.",
                    None,
                );
            }
            Err(error) => self.push_error_toast("Save failed", error),
        }
    }

    fn diagnostics_text(&self) -> String {
        format!(
            "{APP_NAME} {APP_VERSION}\nBackend: {}\nTheme: {}\nTimezone: {}\nDPI scale: {:.2}\nViewport: {}x{}\nReduced motion: {}\nLayout: {}\nActive pane: {} {} {}\nWorkspace schema: {}\n",
            self.data.backend_name,
            self.data.settings.theme.id(),
            self.data.settings.timezone,
            self.data.viewport.dpi_scale,
            self.data.viewport.width_px,
            self.data.viewport.height_px,
            self.data.settings.reduced_motion,
            self.data.layout_mode.label(),
            self.data.panes[self.data.active_index()].config.venue,
            self.data.panes[self.data.active_index()].config.symbol,
            self.data.panes[self.data.active_index()]
                .config
                .timeframe
                .code(),
            SCHEMA_VERSION,
        )
    }

    // ----- action handling ----------------------------------------------------------------

    fn handle_actions(&mut self, actions: &[UiAction], now_ms: i64) {
        for action in actions {
            match action {
                UiAction::Clicked(widget) => self.handle_click(*widget, now_ms),
                UiAction::Toggled { id: widget, value } => {
                    self.handle_toggle(*widget, *value);
                }
                UiAction::TextChanged { id: widget, text } => {
                    self.handle_text_changed(*widget, text);
                }
                UiAction::TextSubmitted { id: widget, text } => {
                    self.handle_text_submitted(*widget, text, now_ms);
                }
                UiAction::DropdownSelected { id: widget, index } => {
                    self.handle_dropdown(*widget, *index, now_ms);
                }
                UiAction::NumericChanged { id: widget, value } => {
                    self.handle_numeric(*widget, *value);
                }
                UiAction::ListSelected { id: widget, index }
                | UiAction::ListItemActivated { id: widget, index }
                    if *widget == ids::wl_list() =>
                {
                    self.select_watchlist_index(*index, now_ms);
                }
                UiAction::Command(command) => {
                    self.execute_command(command, now_ms);
                }
                UiAction::ModalClosed(modal) => {
                    if self.data.dialog.map(Dialog::modal_id) == Some(*modal) {
                        self.close_dialog();
                    }
                }
                UiAction::ToastDismissed(toast_id) => {
                    self.data.toasts.retain(|toast| toast.id != *toast_id);
                }
                UiAction::ToastAction { toast, action } => {
                    self.handle_toast_action(*toast, *action, now_ms);
                }
                _ => {}
            }
        }
        self.data.pending_jobs = self.feed.pending_jobs();
    }

    fn handle_toast_action(&mut self, toast: Id, action: Id, _now_ms: i64) {
        if action == ids::toast_action_undo() {
            self.undo();
            self.data.toasts.retain(|item| item.id != toast);
        } else if action == ids::toast_dismiss(toast) {
            self.data.toasts.retain(|item| item.id != toast);
        }
    }

    fn handle_click(&mut self, widget: Id, now_ms: i64) {
        if widget == ids::top_palette() {
            self.ui.open_command_palette();
        } else if widget == ids::top_settings() {
            self.open_dialog(Dialog::Settings);
        } else if widget == ids::top_alerts() {
            self.open_dialog(Dialog::Alerts);
        } else if widget == ids::top_replay() {
            self.execute_command(CMD_REPLAY, now_ms);
        } else if widget == ids::layout_single() {
            self.set_layout_mode_impl(LayoutMode::Single);
        } else if widget == ids::layout_vertical() {
            self.set_layout_mode_impl(LayoutMode::TwoVertical);
        } else if widget == ids::layout_horizontal() {
            self.set_layout_mode_impl(LayoutMode::TwoHorizontal);
        } else if widget == ids::layout_grid() {
            self.set_layout_mode_impl(LayoutMode::FourGrid);
        } else if widget == ids::wl_add() {
            let candidates = self.data.add_candidates();
            if let Some(symbol) = candidates
                .get(
                    self.data
                        .wl_candidate
                        .min(candidates.len().saturating_sub(1)),
                )
                .copied()
            {
                self.add_watchlist_symbol(symbol);
            }
        } else if widget == ids::wl_remove() {
            if let Some(index) = self.data.active_watchlist_index()
                && let Some(symbol) = self.data.watchlist.get(index).cloned()
            {
                self.remove_watchlist_symbol(&symbol);
            }
        } else if widget == ids::notice_details() || widget == ids::status_recovered() {
            if self.data.recovery_notice.is_some() {
                self.open_dialog(Dialog::Recovery);
            }
        } else if widget == ids::notice_dismiss() {
            self.data.recovery_notice = None;
        } else if widget == ids::settings_done()
            || widget == ids::about_close()
            || widget == ids::alerts_close()
            || widget == ids::recovery_close()
        {
            self.close_dialog();
        } else if widget == ids::about_copy() {
            let text = self.diagnostics_text();
            self.clipboard.set_text(&text);
            self.push_toast(
                StatusKind::Success,
                "Diagnostics copied",
                "App version, theme, renderer and layout details copied to the clipboard.",
                None,
            );
        } else if widget == ids::import_browse() {
            self.browse_import_file();
        } else if widget == ids::import_run() {
            self.start_import(now_ms);
        } else if widget == ids::import_cancel() {
            match &self.data.import.phase {
                ImportPhase::Running { .. } => {
                    if let Some(token) = self.data.import_cancel.take() {
                        token.cancel();
                    }
                    self.data.import.phase = ImportPhase::Configure;
                }
                ImportPhase::Done(_) => {
                    self.data.import.phase = ImportPhase::Configure;
                }
                ImportPhase::Configure => {}
            }
        } else if widget == ids::import_close() {
            self.close_dialog();
        } else if widget == ids::rail_undo() {
            self.undo();
        } else if widget == ids::rail_redo() {
            self.redo();
        } else if widget == ids::rail_delete() {
            let removed = {
                let chart = &mut self.data.active_pane_mut().chart;
                chart
                    .selection
                    .is_some_and(|selected| chart.delete_drawing(selected).is_some())
            };
            if removed {
                self.push_toast(
                    StatusKind::Info,
                    "Drawing deleted",
                    "The selected drawing was removed from this pane.",
                    None,
                );
            }
        } else {
            // Indicator menu placeholders.
            for (key, label, placement) in crate::state::BUILTIN_STUDIES {
                if widget == ochart_ui::id(&format!("top.indicator.{key}")) {
                    self.push_toast(
                        StatusKind::Info,
                        format!("{label} indicator"),
                        format!(
                            "{label} ({placement}) is planned for Phase B; this build ships the chart shell only."
                        ),
                        None,
                    );
                    return;
                }
            }
            // Tool rail buttons.
            for (index, tool) in DrawingTool::ALL.iter().enumerate() {
                if widget == ids::rail_tool(index) {
                    let chart = &mut self.data.active_pane_mut().chart;
                    chart.set_drawing_tool(*tool);
                    return;
                }
            }
            // Pane retry buttons.
            for index in 0..self.data.visible_panes() {
                if widget == ids::pane_retry(index) {
                    self.request_pane_history(index);
                    return;
                }
            }
        }
    }

    fn handle_toggle(&mut self, widget: Id, value: bool) {
        if widget == ids::settings_magnet() || widget == ids::rail_magnet() {
            self.set_magnet(value);
        } else if widget == ids::settings_reduced_motion() {
            self.set_reduced_motion(value);
        } else if widget == ids::settings_sound() {
            if self.data.settings.sound != value {
                self.data.settings.sound = value;
                self.mark_dirty();
            }
        } else if widget == ids::settings_webhook() {
            if self.data.settings.local_webhook_opt_in != value {
                self.data.settings.local_webhook_opt_in = value;
                self.mark_dirty();
            }
        } else if widget == ids::rail_hide() {
            self.data.hide_drawings = value;
            self.apply_drawing_flags();
        } else if widget == ids::rail_lock() {
            self.data.lock_drawings = value;
            self.apply_drawing_flags();
        }
    }

    fn apply_drawing_flags(&mut self) {
        let hide = self.data.hide_drawings;
        let lock = self.data.lock_drawings;
        for pane in &mut self.data.panes {
            let ids: Vec<_> = pane
                .chart
                .drawings
                .iter()
                .map(|drawing| drawing.id)
                .collect();
            for id in ids {
                pane.chart.set_drawing_visible(id, !hide);
                pane.chart.set_drawing_locked(id, lock);
            }
        }
    }

    fn handle_text_changed(&mut self, widget: Id, text: &str) {
        if widget == ids::top_search() {
            self.data.search_text = text.to_owned();
        } else if widget == ids::import_path() {
            self.data.import.path = text.to_owned();
        } else if widget == ids::import_dataset() {
            self.data.import.dataset_name = text.to_owned();
        }
    }

    fn clear_search(&mut self) {
        self.data.search_text.clear();
        self.ui.set_text(ids::top_search(), "");
    }

    fn handle_text_submitted(&mut self, widget: Id, _text: &str, now_ms: i64) {
        if widget == ids::top_search() {
            if let Some(symbol) = ui_shell::filtered_symbols(&self.data.search_text)
                .first()
                .copied()
            {
                let index = self.data.active_index();
                self.set_pane_symbol_impl(index, symbol, "Change symbol");
                self.clear_search();
            }
        } else if widget == ids::import_path() || widget == ids::import_dataset() {
            self.start_import(now_ms);
        }
    }

    fn handle_dropdown(&mut self, widget: Id, index: usize, _now_ms: i64) {
        if widget == ids::top_symbol() {
            let matches = ui_shell::filtered_symbols(&self.data.search_text);
            if let Some(symbol) = matches.get(index).copied() {
                let pane_index = self.data.active_index();
                self.set_pane_symbol_impl(pane_index, symbol, "Change symbol");
                self.clear_search();
            }
        } else if widget == ids::top_timeframe() {
            if let Some(timeframe) = Timeframe::ALL.get(index).copied() {
                let pane_index = self.data.active_index();
                self.set_pane_timeframe_impl(pane_index, timeframe, "Change timeframe");
            }
        } else if widget == ids::status_timezone() || widget == ids::settings_timezone() {
            if let Some(zone) = TimeZone::available().get(index).copied() {
                self.set_timezone(zone);
            }
        } else if widget == ids::settings_theme() {
            if let Some(kind) = AppThemeKind::ALL.get(index).copied() {
                self.set_theme(kind);
            }
        } else if widget == ids::import_format() {
            if let Some(choice) = ImportFormatChoice::ALL.get(index).copied() {
                self.data.import.format = choice;
            }
        } else if widget == ids::wl_candidate() {
            let candidates = self.data.add_candidates();
            self.data.wl_candidate = index.min(candidates.len().saturating_sub(1));
        }
    }

    fn handle_numeric(&mut self, widget: Id, value: f64) {
        if !value.is_finite() {
            return;
        }
        if widget == ids::settings_swarm_workers() {
            let workers = value.round().clamp(1.0, 16.0) as u32;
            if self.data.settings.swarm_workers != workers {
                self.data.settings.swarm_workers = workers;
                self.mark_dirty();
            }
        } else if widget == ids::settings_swarm_budget() {
            let budget = ((value / 100.0).round() * 100.0).clamp(100.0, 1_000_000.0) as u64;
            if self.data.settings.swarm_budget_units != budget {
                self.data.settings.swarm_budget_units = budget;
                self.mark_dirty();
            }
        }
    }

    fn select_watchlist_index(&mut self, index: usize, now_ms: i64) {
        let _ = now_ms;
        let Some(symbol) = self.data.watchlist.get(index).cloned() else {
            return;
        };
        let pane_index = self.data.active_index();
        self.set_pane_symbol_impl(pane_index, &symbol, "Change symbol");
    }

    // ----- import -------------------------------------------------------------------------

    fn browse_import_file(&mut self) {
        let picked = self
            .platform
            .as_mut()
            .and_then(|platform| platform.pick_import_file());
        if let Some(path) = picked {
            self.data.import.path = path;
            self.ui.set_text(ids::import_path(), &self.data.import.path);
        } else if self.platform.is_none() {
            self.push_toast(
                StatusKind::Info,
                "File picker unavailable",
                "Type a file path, or run the desktop window for the native dialog.",
                None,
            );
        }
    }

    fn start_import(&mut self, _now_ms: i64) {
        if self.data.dialog != Some(Dialog::Import) {
            return;
        }
        if !matches!(self.data.import.phase, ImportPhase::Configure) {
            return;
        }
        let path = trimmed_name(&self.data.import.path);
        if path.is_empty() {
            self.push_error_toast("Import", "Enter a file path or pick a file first.");
            return;
        }
        let mut dataset = trimmed_name(&self.data.import.dataset_name);
        if dataset.is_empty() {
            dataset = String::from("imported_1m");
        }
        let job_id = self.data.import_next_id.max(1);
        self.data.import_next_id = job_id.wrapping_add(1);
        let cancel = ochart_data::CancelToken::new();
        self.data.import_cancel = Some(cancel.clone());
        self.data.import.phase = ImportPhase::Running { job_id };
        let format = self.data.import.format.to_format();
        let sent = self.feed.request_import(
            job_id,
            PathBuf::from(path),
            format,
            dataset,
            self.data.dirs.datasets_dir.clone(),
            cancel,
        );
        if !sent {
            self.data.import.phase = ImportPhase::Configure;
            self.data.import_cancel = None;
            self.push_error_toast("Import", "The background data worker is not running.");
        }
        self.data.pending_jobs = self.feed.pending_jobs();
    }

    // ----- chart input --------------------------------------------------------------------

    fn pane_at_point(&self, x: f32, y: f32, dpi: f32, include_header: bool) -> Option<usize> {
        let header_h = if include_header {
            crate::state::PANE_HEADER_HEIGHT * dpi
        } else {
            0.0
        };
        for index in 0..self.data.visible_panes() {
            let Some(pane) = self.data.panes.get(index) else {
                continue;
            };
            let rect = pane.chart_rect;
            if rect.w <= 1.0 || rect.h <= 1.0 {
                continue;
            }
            let top = rect.y - header_h;
            if x >= rect.x && x <= rect.right() && y >= top && y <= rect.bottom() {
                return Some(index);
            }
        }
        None
    }

    fn handle_chart_input(&mut self, events: &[InputEvent], out: &UiOutput, dpi: f32) {
        let overlay_open =
            out.active_modal.is_some() || out.palette_open || has_popup_semantics(out);
        for event in events {
            match event {
                InputEvent::KeyDown { key, modifiers, .. } => {
                    self.modifiers = *modifiers;
                    if *key == Key::Escape && !overlay_open {
                        let chart = &mut self.data.active_pane_mut().chart;
                        chart.cancel_pending();
                        if chart.drawing_tool != DrawingTool::Select {
                            chart.set_drawing_tool(DrawingTool::Select);
                        } else {
                            chart.cancel_interaction();
                        }
                    }
                }
                InputEvent::KeyUp { modifiers, .. } => {
                    self.modifiers = *modifiers;
                }
                InputEvent::Focused(false) => {
                    for pane in &mut self.data.panes {
                        pane.chart.pointer_leave();
                    }
                    self.interaction_pane = None;
                }
                InputEvent::MouseDown {
                    button: MouseButton::Left,
                    x,
                    y,
                    modifiers,
                } => {
                    self.modifiers = *modifiers;
                    if overlay_open {
                        continue;
                    }
                    let Some(index) = self.pane_at_point(*x, *y, dpi, true) else {
                        continue;
                    };
                    if self.data.active_pane != index {
                        self.data.active_pane = index;
                        self.mark_dirty();
                    }
                    let Some(pane) = self.data.panes.get_mut(index) else {
                        continue;
                    };
                    if *y < pane.chart_rect.y {
                        // Click in the pane header: activation only.
                        continue;
                    }
                    let event = pane
                        .chart
                        .pointer_down(Point::new(*x, *y), engine_modifiers(*modifiers));
                    self.interaction_pane = Some(index);
                    if matches!(event, Some(ochart_engine::ChartEvent::DrawingCreated(_))) {
                        pane.chart.set_drawing_tool(DrawingTool::Select);
                    }
                }
                InputEvent::MouseMove { x, y } => {
                    if overlay_open {
                        continue;
                    }
                    if let Some(index) = self.interaction_pane {
                        if let Some(pane) = self.data.panes.get_mut(index) {
                            pane.chart
                                .pointer_move(Point::new(*x, *y), engine_modifiers(self.modifiers));
                        }
                    } else if let Some(index) = self.pane_at_point(*x, *y, dpi, false) {
                        for (other, pane) in self.data.panes.iter_mut().enumerate() {
                            if other == index {
                                pane.chart.pointer_move(
                                    Point::new(*x, *y),
                                    engine_modifiers(self.modifiers),
                                );
                            } else {
                                pane.chart.pointer_leave();
                            }
                        }
                    } else {
                        for pane in &mut self.data.panes {
                            pane.chart.pointer_leave();
                        }
                    }
                }
                InputEvent::MouseUp {
                    button: MouseButton::Left,
                    x,
                    y,
                    modifiers,
                } => {
                    self.modifiers = *modifiers;
                    if let Some(index) = self.interaction_pane.take()
                        && let Some(pane) = self.data.panes.get_mut(index)
                    {
                        pane.chart
                            .pointer_up(Point::new(*x, *y), engine_modifiers(*modifiers));
                    }
                }
                InputEvent::Wheel {
                    x,
                    y,
                    delta_y,
                    modifiers,
                    ..
                } => {
                    self.modifiers = *modifiers;
                    if overlay_open {
                        continue;
                    }
                    if let Some(index) = self.pane_at_point(*x, *y, dpi, false)
                        && let Some(pane) = self.data.panes.get_mut(index)
                    {
                        let _ = pane.chart.wheel(
                            Point::new(*x, *y),
                            *delta_y,
                            engine_modifiers(*modifiers),
                        );
                    }
                }
                _ => {}
            }
        }
    }

    // ----- display-list assembly ----------------------------------------------------------

    fn attach_charts(&mut self, out: &mut UiOutput, dpi: f32) {
        let mut marker_rects: [Option<Rect>; MAX_PANES] = [None; MAX_PANES];
        for item in &out.display_list.items {
            if let DisplayItem::Rect {
                rect,
                radius,
                fill: Some(fill),
                border: None,
            } = item
                && *radius == 0.0
                && let Some(index) = ui_shell::marker_index(*fill)
                && index < MAX_PANES
            {
                marker_rects[index] = Some(*rect);
            }
        }
        let mut lists: Vec<Option<ochart_render::DisplayList>> = vec![None; MAX_PANES];
        let active_index = self.data.active_index();
        let theme_kind = self.data.settings.theme.chart_kind();
        let timezone = self.data.settings.timezone.clone();
        let magnet = self.data.settings.magnet;
        let visible = self.data.visible_panes();
        for index in 0..visible.min(MAX_PANES) {
            let Some(rect) = marker_rects[index] else {
                continue;
            };
            let Some(pane) = self.data.panes.get_mut(index) else {
                continue;
            };
            if pane.chart_rect != rect {
                pane.chart_rect = rect;
            }
            if pane.chart.area != rect {
                pane.chart.set_area(rect);
            }
            pane.chart
                .set_theme(chart_theme(theme_kind, dpi, index == active_index));
            let _ = pane.chart.set_timezone(&timezone);
            pane.chart.magnet = magnet;
            lists[index] = Some(pane.chart.build_display_list());
        }
        let old_items = std::mem::take(&mut out.display_list.items);
        let mut merged = Vec::with_capacity(old_items.len());
        for item in old_items {
            let mut replaced = false;
            if let DisplayItem::Rect {
                rect,
                radius,
                fill: Some(fill),
                border: None,
            } = &item
                && *radius == 0.0
                && let Some(index) = ui_shell::marker_index(*fill)
                && index < MAX_PANES
                && marker_rects[index] == Some(*rect)
            {
                if let Some(list) = lists[index].as_ref() {
                    merged.extend(list.items.iter().cloned());
                }
                replaced = true;
            }
            if !replaced {
                merged.push(item);
            }
        }
        out.display_list.items = merged;
    }
}

fn has_popup_semantics(out: &UiOutput) -> bool {
    let mut found = false;
    if let Some(root) = out.semantics_root() {
        root.visit(&mut |node| {
            if node.role == Role::Menu || (node.role == Role::List && node.name == "Options") {
                found = true;
            }
        });
    }
    found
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

fn apply_document(data: &mut AppData, document: &WorkspaceDocument) {
    // Preferences that map directly onto workspace preferences.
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
    // Watchlist restore: an existing "default" watchlist wins even when emptied.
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
    // Layout restore.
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
    if let Some(layout) = layout {
        if let Some(mode) = LayoutMode::from_layout_id(&layout.id) {
            data.layout_mode = mode;
        } else {
            data.layout_mode = match layout.panes.len() {
                1 => LayoutMode::Single,
                2 => LayoutMode::TwoVertical,
                4 => LayoutMode::FourGrid,
                _ => LayoutMode::Single,
            };
        }
        for (index, pane) in layout.panes.iter().take(MAX_PANES).enumerate() {
            if let Some(series) = &pane.series
                && !series.symbol.trim().is_empty()
            {
                let timeframe = series
                    .timeframe
                    .parse::<Timeframe>()
                    .unwrap_or(Timeframe::M1);
                let venue = series
                    .venue
                    .clone()
                    .filter(|venue| !venue.trim().is_empty())
                    .unwrap_or_else(|| String::from(DEMO_VENUE));
                data.panes[index].config = PaneConfig {
                    symbol: series.symbol.trim().to_owned(),
                    venue,
                    timeframe,
                };
            }
        }
        data.active_pane = layout
            .active_pane
            .min(data.visible_panes().saturating_sub(1));
    }
}
