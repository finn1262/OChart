//! Application state: settings, layout modes, panes, feed states, dialogs, toasts and options.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use ochart_core::{ClosedBar, FormingBar, SeriesKey, Timeframe};
use ochart_data::ImportFormat;
use ochart_engine::{Chart, ChartTheme};
use ochart_platform::Clipboard;
use ochart_render::{Color, Rect};
use ochart_ui::{BuiltinIcon, Id, StatusKind, Theme, ThemeKind as UiThemeKind, id};

use crate::commands::{CommandStack, ViewSnapshot};
use crate::feed::CancelToken;
use crate::probe::WorkHook;

/// Product name shown in the shell and About dialog.
pub const APP_NAME: &str = "OChart";
/// Build version taken from the workspace manifest at compile time.
pub const APP_VERSION: &str = env!("CARGO_PKG_VERSION");
/// Venue identifier used by the deterministic synthetic demo feed.
pub const DEMO_VENUE: &str = "DEMO";
/// Demo symbols offered by symbol search and the watchlist picker.
pub const DEMO_SYMBOLS: [&str; 8] = [
    "BTCUSD", "ETHUSD", "SOLUSD", "XRPUSD", "ADAUSD", "DOGEUSD", "BNBUSD", "LTCUSD",
];
/// Default watchlist symbols on a fresh workspace.
pub const DEFAULT_WATCHLIST: [&str; 3] = ["BTCUSD", "ETHUSD", "SOLUSD"];
/// Fixed synthetic demo cutoff: 2026-01-01T00:00:00Z in UTC epoch milliseconds.
pub const DEMO_END_TIME_MS: i64 = 1_767_225_600_000;
/// Default number of closed 1m demo bars generated per pane.
pub const DEFAULT_DEMO_BARS: usize = 20_000;
/// Default bar slot width in logical DIPs for a freshly loaded chart.
pub const DEFAULT_BAR_WIDTH_DIP: f32 = 7.0;
/// Maximum number of panes the 4-grid layout can show.
pub const MAX_PANES: usize = 4;
/// Height of the recovery notice banner inside the chart column, in logical DIPs.
pub const NOTICE_BANNER_HEIGHT: f32 = 36.0;
/// Height of the bottom status strip in logical DIPs (32 so 28 DIP controls fit unclipped).
pub const STATUS_STRIP_HEIGHT: f32 = 32.0;
/// Height of a pane header row in logical DIPs.
pub const PANE_HEADER_HEIGHT: f32 = 28.0;
/// Height of the top toolbar in logical DIPs (design token 40).
pub const TOP_BAR_HEIGHT: f32 = 40.0;
/// Built-in study catalog entries shown in the Indicator menu: `(key, label, placement)`.
pub const BUILTIN_STUDIES: [(&str, &str, &str); 9] = [
    ("sma", "SMA", "Overlay"),
    ("ema", "EMA", "Overlay"),
    ("vwap", "VWAP", "Overlay"),
    ("bollinger", "Bollinger Bands", "Overlay"),
    ("rsi", "RSI", "Own pane"),
    ("macd", "MACD", "Own pane"),
    ("atr", "ATR", "Own pane"),
    ("stochastic", "Stochastic", "Own pane"),
    ("volume", "Volume", "Own pane"),
];

/// Chart layout arrangement in the chart column.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum LayoutMode {
    /// One full-size pane.
    Single,
    /// Two panes stacked vertically.
    TwoVertical,
    /// Two panes side by side.
    TwoHorizontal,
    /// Four panes in a 2x2 grid.
    FourGrid,
}

impl LayoutMode {
    /// All layout modes in menu order.
    pub const ALL: [Self; 4] = [
        Self::Single,
        Self::TwoVertical,
        Self::TwoHorizontal,
        Self::FourGrid,
    ];

    /// Short label for buttons and status text.
    pub const fn label(self) -> &'static str {
        match self {
            Self::Single => "Single",
            Self::TwoVertical => "2 vertical",
            Self::TwoHorizontal => "2 horizontal",
            Self::FourGrid => "4 grid",
        }
    }

    /// Menu label shown in the Layout menu and command palette.
    pub const fn menu_label(self) -> &'static str {
        match self {
            Self::Single => "Single pane",
            Self::TwoVertical => "2 panes vertical",
            Self::TwoHorizontal => "2 panes horizontal",
            Self::FourGrid => "4 panes grid",
        }
    }

    /// Stable identifier used as the persisted workspace layout id.
    pub const fn layout_id(self) -> &'static str {
        match self {
            Self::Single => "main.single",
            Self::TwoVertical => "main.vertical2",
            Self::TwoHorizontal => "main.horizontal2",
            Self::FourGrid => "main.grid4",
        }
    }

    /// Parses a persisted layout id back into a layout mode.
    pub fn from_layout_id(id: &str) -> Option<Self> {
        match id {
            "main.single" => Some(Self::Single),
            "main.vertical2" => Some(Self::TwoVertical),
            "main.horizontal2" => Some(Self::TwoHorizontal),
            "main.grid4" => Some(Self::FourGrid),
            _ => None,
        }
    }

    /// Number of panes visible in this layout.
    pub const fn pane_count(self) -> usize {
        match self {
            Self::Single => 1,
            Self::TwoVertical | Self::TwoHorizontal => 2,
            Self::FourGrid => 4,
        }
    }
}

/// Theme choices exposed in Settings and the command palette.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum AppThemeKind {
    /// Dark palette (default).
    Dark,
    /// Light palette.
    Light,
    /// High-contrast dark palette.
    HighContrast,
}

impl AppThemeKind {
    /// All choices in menu order.
    pub const ALL: [Self; 3] = [Self::Dark, Self::Light, Self::HighContrast];

    /// Human label.
    pub const fn label(self) -> &'static str {
        match self {
            Self::Dark => "Dark",
            Self::Light => "Light",
            Self::HighContrast => "High contrast",
        }
    }

    /// Stable identifier persisted in the app preferences sidecar.
    pub const fn id(self) -> &'static str {
        match self {
            Self::Dark => "dark",
            Self::Light => "light",
            Self::HighContrast => "high_contrast",
        }
    }

    /// Parses a stored preference identifier.
    pub fn from_id(id: &str) -> Option<Self> {
        match id {
            "dark" => Some(Self::Dark),
            "light" => Some(Self::Light),
            "high_contrast" => Some(Self::HighContrast),
            _ => None,
        }
    }

    /// UI toolkit theme tokens.
    pub fn theme(self) -> Theme {
        match self {
            Self::Dark => Theme::dark(),
            Self::Light => Theme::light(),
            Self::HighContrast => Theme::high_contrast_dark(),
        }
    }

    /// Engine chart theme kind.
    pub const fn chart_kind(self) -> ochart_engine::ThemeKind {
        match self {
            Self::Dark => ochart_engine::ThemeKind::Dark,
            Self::Light => ochart_engine::ThemeKind::Light,
            Self::HighContrast => ochart_engine::ThemeKind::HighContrastDark,
        }
    }

    /// Toolkit theme kind identifier used in about diagnostics.
    pub const fn ui_kind_id(self) -> &'static str {
        match self {
            Self::Dark => UiThemeKind::Dark.id(),
            Self::Light => UiThemeKind::Light.id(),
            Self::HighContrast => UiThemeKind::HighContrastDark.id(),
        }
    }
}

/// Explicit feed state shown by the status chip and pane header chip.
///
/// The six states are mutually exclusive and each combines a distinct glyph, text label and
/// color so a degraded feed is never shown as live by color alone.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum FeedState {
    /// Streaming normally.
    Live,
    /// Connection lost; retrying.
    Reconnecting,
    /// Connected but no fresh data within the threshold.
    Stale,
    /// Streaming but behind venue time.
    Delayed,
    /// No connection; cached bars may be shown.
    Offline,
    /// Replay mode; cursor-bounded bars only.
    Replay,
}

impl FeedState {
    /// All six states in status-strip order.
    pub const ALL: [Self; 6] = [
        Self::Live,
        Self::Reconnecting,
        Self::Stale,
        Self::Delayed,
        Self::Offline,
        Self::Replay,
    ];

    /// Uppercase text label rendered next to the glyph.
    pub const fn label(self) -> &'static str {
        match self {
            Self::Live => "LIVE",
            Self::Reconnecting => "RECONNECTING",
            Self::Stale => "STALE",
            Self::Delayed => "DELAYED",
            Self::Offline => "OFFLINE",
            Self::Replay => "REPLAY",
        }
    }

    /// Distinct built-in glyph paired with the label.
    pub const fn icon(self) -> BuiltinIcon {
        match self {
            Self::Live => BuiltinIcon::Success,
            Self::Reconnecting => BuiltinIcon::Refresh,
            Self::Stale => BuiltinIcon::Warning,
            Self::Delayed => BuiltinIcon::Info,
            Self::Offline => BuiltinIcon::Error,
            Self::Replay => BuiltinIcon::Play,
        }
    }

    /// Foreground color token from the active UI theme.
    pub fn color(self, theme: &Theme) -> Color {
        match self {
            Self::Live => theme.feed.live,
            Self::Reconnecting => theme.feed.reconnecting,
            Self::Stale => theme.feed.stale,
            Self::Delayed => theme.feed.delayed,
            Self::Offline => theme.feed.offline,
            Self::Replay => theme.feed.replay,
        }
    }

    /// Subtle background color token from the active UI theme.
    pub fn subtle(self, theme: &Theme) -> Color {
        match self {
            Self::Live => theme.feed.live_subtle,
            Self::Reconnecting => theme.feed.reconnecting_subtle,
            Self::Stale => theme.feed.stale_subtle,
            Self::Delayed => theme.feed.delayed_subtle,
            Self::Offline => theme.feed.offline_subtle,
            Self::Replay => theme.feed.replay_subtle,
        }
    }

    /// Plain-language tooltip description of the state.
    pub const fn description(self) -> &'static str {
        match self {
            Self::Live => "Streaming: latest bars are arriving on time.",
            Self::Reconnecting => {
                "Connection lost: retrying with backoff; cached bars remain visible."
            }
            Self::Stale => "No fresh data within the expected interval.",
            Self::Delayed => "Streaming, but data is behind venue time.",
            Self::Offline => "Offline: cached bars may be shown and are not live.",
            Self::Replay => "Replay: only bars up to the replay cursor are visible.",
        }
    }
}

/// Loading state of one chart pane.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PaneLoadState {
    /// History is being generated/fetched on a worker thread.
    Loading,
    /// Bars are available and the engine chart is rendered.
    Loaded,
    /// The range produced no bars.
    Empty(String),
    /// The load failed with a plain-language reason.
    Error(String),
}

/// Persisted symbol and timeframe configuration of one pane.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PaneConfig {
    /// Instrument symbol such as `BTCUSD`.
    pub symbol: String,
    /// Venue identifier; the Phase A synthetic feed uses `DEMO`.
    pub venue: String,
    /// Timeframe shown by the pane.
    pub timeframe: Timeframe,
}

impl Default for PaneConfig {
    fn default() -> Self {
        Self {
            symbol: String::from("BTCUSD"),
            venue: String::from(DEMO_VENUE),
            timeframe: Timeframe::M1,
        }
    }
}

impl PaneConfig {
    /// Creates a demo pane config.
    pub fn demo(symbol: impl Into<String>, timeframe: Timeframe) -> Self {
        Self {
            symbol: symbol.into(),
            venue: String::from(DEMO_VENUE),
            timeframe,
        }
    }

    /// Canonical series key for the configured pane.
    pub fn series_key(&self) -> Option<SeriesKey> {
        SeriesKey::new(self.venue.as_str(), self.symbol.as_str(), self.timeframe).ok()
    }

    /// Display label such as `DEMO:BTCUSD 1m`.
    pub fn display_key(&self) -> String {
        format!("{}:{} {}", self.venue, self.symbol, self.timeframe.code())
    }
}

/// Default symbols for the four runtime pane slots.
pub const PANE_DEFAULT_SYMBOLS: [&str; MAX_PANES] = ["BTCUSD", "ETHUSD", "SOLUSD", "XRPUSD"];

/// Runtime state of one pane (never serialized directly).
pub struct PaneRuntime {
    /// Persisted symbol/timeframe configuration.
    pub config: PaneConfig,
    /// Current load state.
    pub load: PaneLoadState,
    /// Loaded closed bars (empty while loading or failed).
    pub bars: Vec<ClosedBar>,
    /// Optional provisional forming bar from the feed.
    pub forming: Option<FormingBar>,
    /// Request identifier of the in-flight history job.
    pub request_id: u64,
    /// Engine chart instance for this pane.
    pub chart: Chart,
    /// Physical client rectangle reported by the last rendered chart marker.
    pub chart_rect: Rect,
}

impl PaneRuntime {
    /// Creates an idle pane in the loading state with an empty chart.
    pub fn new(config: PaneConfig) -> Self {
        Self {
            config,
            load: PaneLoadState::Loading,
            bars: Vec::new(),
            forming: None,
            request_id: 0,
            chart: Chart::empty(Rect::new(0.0, 0.0, 1.0, 1.0), ChartTheme::dark()),
            chart_rect: Rect::new(0.0, 0.0, 1.0, 1.0),
        }
    }

    /// True when the pane has bars ready to draw.
    pub fn is_loaded(&self) -> bool {
        self.load == PaneLoadState::Loaded
    }
}

/// Last quote shown for a watchlist symbol.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Quote {
    /// Last close price.
    pub last: f64,
    /// Percent change against the previous close.
    pub change_percent: f64,
}

/// Toast kinds accepted by the shell (re-exported for callers creating toasts).
pub type ToastKind = StatusKind;

/// One active toast message.
#[derive(Clone, Debug, PartialEq)]
pub struct Toast {
    /// Stable toolkit id.
    pub id: Id,
    /// Severity kind.
    pub kind: StatusKind,
    /// Bold title.
    pub title: String,
    /// Secondary message.
    pub message: String,
    /// Optional action `(id, label)`.
    pub action: Option<(Id, String)>,
}

/// Modal dialogs owned by the app.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Dialog {
    /// Settings dialog.
    Settings,
    /// About dialog.
    About,
    /// Import data dialog.
    Import,
    /// Alerts placeholder dialog.
    Alerts,
    /// Workspace recovery details dialog.
    Recovery,
}

impl Dialog {
    /// Stable toolkit modal id.
    pub fn modal_id(self) -> Id {
        match self {
            Self::Settings => id("dlg.settings"),
            Self::About => id("dlg.about"),
            Self::Import => id("dlg.import"),
            Self::Alerts => id("dlg.alerts"),
            Self::Recovery => id("dlg.recovery"),
        }
    }

    /// Dialog header title.
    pub const fn title(self) -> &'static str {
        match self {
            Self::Settings => "Settings",
            Self::About => "About OChart",
            Self::Import => "Import data",
            Self::Alerts => "Alerts",
            Self::Recovery => "Workspace recovery",
        }
    }
}

/// Import format override selected in the Import dialog.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ImportFormatChoice {
    /// Sniff CSV or JSON from the first non-whitespace byte.
    Auto,
    /// Force CSV parsing.
    Csv,
    /// Force JSON parsing.
    Json,
}

impl ImportFormatChoice {
    /// Choices in dropdown order.
    pub const ALL: [Self; 3] = [Self::Auto, Self::Csv, Self::Json];

    /// Label shown in the dropdown.
    pub const fn label(self) -> &'static str {
        match self {
            Self::Auto => "Auto",
            Self::Csv => "CSV",
            Self::Json => "JSON",
        }
    }

    /// Maps to the data-layer format option.
    pub const fn to_format(self) -> ImportFormat {
        match self {
            Self::Auto => ImportFormat::Auto,
            Self::Csv => ImportFormat::Csv,
            Self::Json => ImportFormat::Json,
        }
    }
}

/// Result summary of one import job.
#[derive(Clone, Debug, PartialEq)]
pub struct ImportSummary {
    /// True when parsing and dataset save both succeeded.
    pub ok: bool,
    /// Dataset name.
    pub dataset: String,
    /// Saved `.ochb` path (empty on failure).
    pub saved_path: String,
    /// Number of accepted bars.
    pub bars: usize,
    /// Data rows read.
    pub rows_read: usize,
    /// Rows accepted before duplicate collapsing.
    pub rows_accepted: usize,
    /// Rows skipped in total.
    pub rows_skipped: usize,
    /// Duplicate rows removed.
    pub duplicates_removed: usize,
    /// First few skipped rows as `line N: reason` strings.
    pub skipped_details: Vec<String>,
    /// Failure reason when `ok` is false.
    pub error: Option<String>,
}

/// Phase of the Import dialog.
#[derive(Clone, Debug, PartialEq)]
pub enum ImportPhase {
    /// Configure path, format and dataset name.
    Configure,
    /// Worker job running.
    Running {
        /// Job identifier matched against worker results.
        job_id: u64,
    },
    /// Worker job finished with a summary.
    Done(ImportSummary),
}

/// State of the Import dialog.
#[derive(Clone, Debug, PartialEq)]
pub struct ImportDialogState {
    /// Input file path typed by the user or picked with the platform dialog.
    pub path: String,
    /// Dataset name under the datasets directory.
    pub dataset_name: String,
    /// Selected format override.
    pub format: ImportFormatChoice,
    /// Current phase.
    pub phase: ImportPhase,
}

impl Default for ImportDialogState {
    fn default() -> Self {
        Self {
            path: String::new(),
            dataset_name: String::from("imported_1m"),
            format: ImportFormatChoice::Auto,
            phase: ImportPhase::Configure,
        }
    }
}

/// Visible recovery notice describing repairs made while opening the workspace.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RecoveryNotice {
    /// One-line banner summary.
    pub summary: String,
    /// Short description lines shown at the top of the recovery dialog.
    pub details: Vec<String>,
    /// Full warning lines shown in the recovery dialog.
    pub warnings: Vec<String>,
}

/// Autosave status shown in the status strip.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AutosaveState {
    /// All changes are persisted.
    Saved,
    /// Changes are waiting for the autosave debounce.
    Pending,
    /// The last persistence attempt failed.
    Failed(String),
}

/// Viewport size and DPI scale of the app surface.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Viewport {
    /// Client width in physical pixels.
    pub width_px: u32,
    /// Client height in physical pixels.
    pub height_px: u32,
    /// DPI scale factor.
    pub dpi_scale: f32,
}

impl Default for Viewport {
    fn default() -> Self {
        Self {
            width_px: 1440,
            height_px: 900,
            dpi_scale: 1.0,
        }
    }
}

/// Application settings persisted with the workspace (workspace preferences + app sidecar).
#[derive(Clone, Debug, PartialEq)]
pub struct AppSettings {
    /// Active UI and chart theme.
    pub theme: AppThemeKind,
    /// Display timezone IANA name (view-only; stored times stay UTC).
    pub timezone: String,
    /// Reduce motion in the toolkit (spinner static, etc.).
    pub reduced_motion: bool,
    /// Play a sound when alerts fire (Phase B delivery).
    pub sound: bool,
    /// Snap drawing anchors and the crosshair to OHLC values.
    pub magnet: bool,
    /// Explicit opt-in for local/private webhook endpoints (Phase B delivery).
    pub local_webhook_opt_in: bool,
    /// Placeholder swarm concurrency (worker count) persisted for Phase B.
    pub swarm_workers: u32,
    /// Placeholder swarm work budget in deterministic work units.
    pub swarm_budget_units: u64,
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            theme: AppThemeKind::Dark,
            timezone: String::from("UTC"),
            reduced_motion: false,
            sound: false,
            magnet: false,
            local_webhook_opt_in: false,
            swarm_workers: 4,
            swarm_budget_units: 10_000,
        }
    }
}

/// App data directories supplied by the composition root.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AppDirs {
    /// Directory holding the workspace store files.
    pub workspace_dir: PathBuf,
    /// Directory holding imported `.ochb` datasets.
    pub datasets_dir: PathBuf,
}

/// Options for opening a headless or windowed app instance.
pub struct AppOptions {
    /// Workspace and dataset directories.
    pub dirs: AppDirs,
    /// Closed bars generated per demo history request.
    pub demo_bars: usize,
    /// Deterministic as-of timestamp for demo bars (UTC epoch ms).
    pub end_time_ms: i64,
    /// Optional work hook used by tests to prove data work stays off the UI thread.
    pub work_hook: Option<Arc<dyn WorkHook>>,
    /// Optional platform dialogs (used only by the windowed build).
    pub platform: Option<Box<dyn PlatformHooks>>,
    /// Clipboard implementation; defaults to an in-memory clipboard.
    pub clipboard: Option<Box<dyn Clipboard>>,
}

impl AppOptions {
    /// Creates options rooted at `root` with `workspace` and `datasets` subdirectories.
    pub fn headless(root: impl AsRef<Path>) -> Self {
        let root = root.as_ref();
        Self {
            dirs: AppDirs {
                workspace_dir: root.join("workspace"),
                datasets_dir: root.join("datasets"),
            },
            demo_bars: DEFAULT_DEMO_BARS,
            end_time_ms: DEMO_END_TIME_MS,
            work_hook: None,
            platform: None,
            clipboard: None,
        }
    }

    /// Overrides the number of demo bars generated per pane.
    pub fn with_demo_bars(mut self, bars: usize) -> Self {
        self.demo_bars = bars.max(1);
        self
    }

    /// Overrides the deterministic demo cutoff.
    pub fn with_end_time_ms(mut self, end_time_ms: i64) -> Self {
        self.end_time_ms = end_time_ms;
        self
    }

    /// Installs a work hook.
    pub fn with_work_hook(mut self, hook: Arc<dyn WorkHook>) -> Self {
        self.work_hook = Some(hook);
        self
    }

    /// Installs platform dialogs.
    pub fn with_platform(mut self, platform: Box<dyn PlatformHooks>) -> Self {
        self.platform = Some(platform);
        self
    }

    /// Installs a clipboard implementation.
    pub fn with_clipboard(mut self, clipboard: Box<dyn Clipboard>) -> Self {
        self.clipboard = Some(clipboard);
        self
    }
}

/// Platform services needed by the app shell that are not part of the pure headless path.
pub trait PlatformHooks: Send {
    /// Shows a native open-file dialog for picking an import file; returns the chosen path.
    fn pick_import_file(&mut self) -> Option<String>;
}

/// Simple in-memory clipboard used by headless runs and tests.
#[derive(Debug, Default)]
pub struct MemoryClipboard {
    text: Option<String>,
}

impl MemoryClipboard {
    /// Creates an empty clipboard.
    pub fn new() -> Self {
        Self::default()
    }

    /// Current clipboard text.
    pub fn text(&self) -> Option<&str> {
        self.text.as_deref()
    }
}

impl Clipboard for MemoryClipboard {
    fn get_text(&mut self) -> Option<String> {
        self.text.clone()
    }

    fn set_text(&mut self, text: &str) {
        self.text = Some(text.to_owned());
    }
}

/// Complete mutable app state shared by the shell renderer, dialogs and event handlers.
pub(crate) struct AppData {
    pub dirs: AppDirs,
    pub settings: AppSettings,
    pub layout_mode: LayoutMode,
    pub panes: Vec<PaneRuntime>,
    pub active_pane: usize,
    pub watchlist: Vec<String>,
    pub wl_candidate: usize,
    pub quotes: BTreeMap<String, Quote>,
    pub search_text: String,
    pub feed_state: FeedState,
    pub dialog: Option<Dialog>,
    pub import: ImportDialogState,
    pub import_cancel: Option<CancelToken>,
    pub import_next_id: u64,
    pub recovery_notice: Option<RecoveryNotice>,
    pub toasts: Vec<Toast>,
    pub next_toast_id: u64,
    pub show_watchlist: bool,
    pub hide_drawings: bool,
    pub lock_drawings: bool,
    pub undo: CommandStack<ViewSnapshot>,
    pub autosave: AutosaveState,
    pub dirty: bool,
    pub last_change_ms: i64,
    pub last_snapshot_ms: i64,
    pub now_ms: i64,
    pub viewport: Viewport,
    pub demo_bars: usize,
    pub end_time_ms: i64,
    pub backend_name: String,
    pub request_counter: u64,
    pub pending_jobs: usize,
}

impl AppData {
    /// Creates default state for the given dirs before workspace restore runs.
    pub fn new(dirs: AppDirs, demo_bars: usize, end_time_ms: i64) -> Self {
        let mut panes = Vec::with_capacity(MAX_PANES);
        for symbol in PANE_DEFAULT_SYMBOLS {
            panes.push(PaneRuntime::new(PaneConfig::demo(symbol, Timeframe::M1)));
        }
        Self {
            dirs,
            settings: AppSettings::default(),
            layout_mode: LayoutMode::Single,
            panes,
            active_pane: 0,
            watchlist: DEFAULT_WATCHLIST.iter().map(|s| (*s).to_owned()).collect(),
            wl_candidate: 0,
            quotes: BTreeMap::new(),
            search_text: String::new(),
            feed_state: FeedState::Live,
            dialog: None,
            import: ImportDialogState::default(),
            import_cancel: None,
            import_next_id: 0,
            recovery_notice: None,
            toasts: Vec::new(),
            next_toast_id: 1,
            show_watchlist: true,
            hide_drawings: false,
            lock_drawings: false,
            undo: CommandStack::with_default_capacity(),
            autosave: AutosaveState::Saved,
            dirty: false,
            last_change_ms: 0,
            last_snapshot_ms: 0,
            now_ms: 0,
            viewport: Viewport::default(),
            demo_bars,
            end_time_ms,
            backend_name: String::from("CPU reference (headless)"),
            request_counter: 1,
            pending_jobs: 0,
        }
    }

    /// Number of visible panes in the current layout.
    pub fn visible_panes(&self) -> usize {
        self.layout_mode.pane_count().min(self.panes.len())
    }

    /// Active pane index, always a valid index.
    pub fn active_index(&self) -> usize {
        self.active_pane.min(self.panes.len().saturating_sub(1))
    }

    /// Mutable active pane.
    pub fn active_pane_mut(&mut self) -> &mut PaneRuntime {
        let idx = self.active_index();
        &mut self.panes[idx]
    }

    /// Index of the active pane's symbol in the watchlist, when present.
    pub fn active_watchlist_index(&self) -> Option<usize> {
        let active = &self.panes[self.active_index()].config.symbol;
        self.watchlist.iter().position(|symbol| symbol == active)
    }

    /// Demo symbols that can still be added to the watchlist.
    pub fn add_candidates(&self) -> Vec<&'static str> {
        DEMO_SYMBOLS
            .iter()
            .copied()
            .filter(|symbol| !self.watchlist.iter().any(|item| item == symbol))
            .collect()
    }
}
