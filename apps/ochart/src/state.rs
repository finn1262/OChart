//! Application state: settings, layout modes, panes, feed states, dialogs, import/export
//! state, study/drawing editing state, toasts and options.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use ochart_adapters::{AssetClass, ExchangeType};
use ochart_core::{ClosedBar, Expiry, FormingBar, MarketType, SeriesKey, Timeframe};
use ochart_data::{ImportFormat, TimestampUnit};
use ochart_engine::{
    Chart, ChartTheme, DataAnchor, Drawing, DrawingId, DrawingTool, LineStyle, MagnetMode,
};
use ochart_indicators::BuiltinCatalog;
use ochart_platform::Clipboard;
use ochart_render::{Color, Rect};

use ochart_storage::WorkspaceDocument;
use ochart_ui::{BuiltinIcon, Id, StatusKind, Theme, ThemeKind as UiThemeKind, id};

use crate::commands::CommandStack;
use crate::export::ExportDialogState;
use crate::feed::CancelToken;
use crate::probe::WorkHook;
use crate::studies::{StudyEditorState, StudyInstance, SwarmCompareResult, SwarmRunInfo};

/// Product name shown in the shell and About dialog.
pub const APP_NAME: &str = "OChart";
/// Build version taken from the workspace manifest at compile time.
pub const APP_VERSION: &str = env!("CARGO_PKG_VERSION");
/// Venue identifier used by the deterministic synthetic demo feed.
pub const DEMO_VENUE: &str = "DEMO";
/// Venue identifier shown for panes showing a local imported dataset.
pub const DATASET_VENUE: &str = "DATASET";
/// Demo symbols offered by symbol search and the watchlist picker.
pub const DEMO_SYMBOLS: [&str; 8] = [
    "BTCUSD", "ETHUSD", "SOLUSD", "XRPUSD", "ADAUSD", "DOGEUSD", "BNBUSD", "LTCUSD",
];
/// Default watchlist symbols on a fresh workspace.
pub const DEFAULT_WATCHLIST: [&str; 3] = ["BTCUSD", "ETHUSD", "SOLUSD"];
/// Default tools shown on the draggable floating favourites toolbar.
pub const DEFAULT_FAVOURITE_TOOLS: [DrawingTool; 7] = [
    DrawingTool::Trendline,
    DrawingTool::HorizontalLine,
    DrawingTool::Fibonacci,
    DrawingTool::Rectangle,
    DrawingTool::Brush,
    DrawingTool::Text,
    DrawingTool::Measure,
];
/// Default logical offset of the floating favourites toolbar inside the active chart area.
pub const DEFAULT_TOOLBAR_OFFSET: (f32, f32) = (12.0, 10.0);
/// Colour preset swatches offered by the Drawing properties dialog (display order). The preset
/// button id is `ids::drawing_prop_color_preset(index)`.
pub const DRAWING_COLOR_PRESETS: [Color; 8] = [
    Color::rgb(0x3B, 0x82, 0xF6),
    Color::rgb(0x22, 0xC5, 0x5E),
    Color::rgb(0xEF, 0x44, 0x44),
    Color::rgb(0xEA, 0xB3, 0x08),
    Color::rgb(0xA8, 0x55, 0xF7),
    Color::rgb(0xF9, 0x73, 0x16),
    Color::rgb(0xFF, 0xFF, 0xFF),
    Color::rgb(0x9C, 0xA3, 0xAF),
];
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
            Self::Offline => "Offline: cached or local data may be shown and are not live.",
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

/// Persisted symbol, market identity and timeframe configuration of one pane.
///
/// Spot panes (the default) keep the exact legacy display and series key behaviour; non-spot
/// panes carry their market type and optional settlement expiry through the whole app.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PaneConfig {
    /// Instrument symbol such as `BTCUSD`, or the dataset name for dataset panes.
    pub symbol: String,
    /// Venue identifier; demo panes use `DEMO`, dataset panes use `DATASET`.
    pub venue: String,
    /// Timeframe shown by the pane.
    pub timeframe: Timeframe,
    /// Market type of the instrument; legacy and demo panes use [`MarketType::Spot`].
    pub market_type: MarketType,
    /// UTC settlement date of a dated futures contract; `None` for spot and perpetuals.
    pub expiry: Option<Expiry>,
    /// Local imported dataset name when the pane shows a `.ochb` dataset.
    pub dataset: Option<String>,
}

impl Default for PaneConfig {
    fn default() -> Self {
        Self {
            symbol: String::from("BTCUSD"),
            venue: String::from(DEMO_VENUE),
            timeframe: Timeframe::M1,
            market_type: MarketType::Spot,
            expiry: None,
            dataset: None,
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
            ..Self::default()
        }
    }

    /// Creates a pane config showing an imported dataset.
    pub fn dataset(name: impl Into<String>, timeframe: Timeframe) -> Self {
        let name = name.into();
        Self {
            symbol: name.clone(),
            venue: String::from(DATASET_VENUE),
            timeframe,
            dataset: Some(name),
            ..Self::default()
        }
    }

    /// Creates a pane config for one venue instrument with explicit market identity.
    pub fn for_market(
        venue: impl Into<String>,
        symbol: impl Into<String>,
        market_type: MarketType,
        expiry: Option<Expiry>,
        timeframe: Timeframe,
    ) -> Self {
        Self {
            symbol: symbol.into(),
            venue: venue.into(),
            timeframe,
            market_type,
            expiry,
            dataset: None,
        }
    }

    /// True when the pane shows an imported dataset rather than the demo feed.
    pub fn is_dataset(&self) -> bool {
        self.dataset.is_some()
    }

    /// Canonical full-identity series key for the configured pane.
    ///
    /// Spot keys stay on the legacy [`SeriesKey::new`] path so existing adapters and saved
    /// spot workspaces behave exactly as before; explicit non-spot keys use
    /// [`SeriesKey::for_market`].
    pub fn series_key(&self) -> Option<SeriesKey> {
        self.series_key_for_timeframe(self.timeframe)
    }

    /// Canonical full-identity series key for this pane on another timeframe.
    ///
    /// Spot keys keep the legacy [`SeriesKey::new`] path so existing adapters that treat legacy
    /// spot keys permissively continue to work; explicit non-spot keys use
    /// [`SeriesKey::for_market`].
    pub fn series_key_for_timeframe(&self, timeframe: Timeframe) -> Option<SeriesKey> {
        let (venue, symbol) = match &self.dataset {
            Some(dataset) => (DATASET_VENUE, dataset.as_str()),
            None => (self.venue.as_str(), self.symbol.as_str()),
        };
        if self.market_type == MarketType::Spot && self.expiry.is_none() {
            SeriesKey::new(venue, symbol, timeframe).ok()
        } else {
            SeriesKey::for_market(venue, self.market_type, symbol, self.expiry, timeframe).ok()
        }
    }

    /// Display label such as `DEMO:BTCUSD 1m`, `BINANCE:BTCUSDT:perp 1m` or
    /// `DERIBIT:BTC-27MAR26:future:2026-03-27 1m`.
    pub fn display_key(&self) -> String {
        if let Some(dataset) = &self.dataset {
            return format!("{DATASET_VENUE}:{dataset}");
        }
        match self.series_key() {
            Some(key) if self.market_type != MarketType::Spot || self.expiry.is_some() => {
                format!("{key} {}", self.timeframe.code())
            }
            _ => format!("{}:{} {}", self.venue, self.symbol, self.timeframe.code()),
        }
    }

    /// Source label shown in pane headers and the status strip.
    pub fn source_label(&self) -> String {
        match &self.dataset {
            Some(dataset) => format!("{DATASET_VENUE} {dataset} local dataset"),
            None if self.market_type == MarketType::Spot && self.expiry.is_none() => {
                format!("{} {}", self.venue, self.symbol)
            }
            None => match self.expiry {
                Some(expiry) => format!(
                    "{} {} {} ({expiry})",
                    self.venue,
                    self.symbol,
                    self.market_type.label()
                ),
                None => format!(
                    "{} {} {}",
                    self.venue,
                    self.symbol,
                    self.market_type.label()
                ),
            },
        }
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
    /// Request identifier of the in-flight history/dataset job.
    pub request_id: u64,
    /// Engine chart instance for this pane.
    pub chart: Chart,
    /// Physical client rectangle reported by the last rendered chart marker.
    pub chart_rect: Rect,
    /// Studies configured on this pane (in display order).
    pub studies: Vec<StudyInstance>,
    /// Series revision incremented on history replacement and by one per appended closed bar.
    pub series_revision: u64,
    /// Identifier of the latest submitted study compute job.
    pub study_job_id: u64,
    /// Whether the last completed study compute for this pane was incremental.
    pub last_study_incremental: Option<bool>,
    /// Worker elapsed milliseconds of the last completed study batch.
    pub last_study_elapsed_ms: Option<u64>,
    /// Explicit live-feed state of this pane (`Demo` for demo panes).
    pub feed_state: PaneFeedState,
    /// App tick timestamp of the last valid live message for this pane.
    pub feed_last_message_ms: Option<i64>,
    /// Last protocol/delivery issue recorded for this pane (plain text, no secrets).
    pub feed_error: Option<String>,
    /// Number of malformed WebSocket messages ignored for this pane.
    pub feed_malformed: u64,
    /// True while an older-history pagination fetch is in flight for this pane.
    pub older_loading: bool,
    /// Number of older bars requested by the in-flight pagination fetch.
    pub older_requested: usize,
    /// True when the venue returned no more older history (pagination stops).
    pub history_exhausted: bool,
    /// Consecutive failed older-history page fetches (drives retry backoff).
    pub older_retries: u32,
    /// App-clock timestamp (ms) before which a failed older-history page is not retried.
    pub older_retry_after_ms: i64,
    /// Series and closed-bar count the study worker's per-pane history mirror is known to
    /// hold. `Some((series, len))` lets the next study job send only appended closed bars
    /// instead of cloning the full history on the UI thread; `None` forces a full snapshot
    /// (history load, refetch, older-history prepend, gap heal, replay or series change).
    pub study_worker_bars: Option<(SeriesKey, usize)>,
    /// Incremental builder for trade-derived second, tick and range timeframes (`None` for
    /// candle-derived timeframes and before the trade history snapshot arrives).
    pub tick_builder: Option<crate::trade_bars::TradeBarBuilder>,
    /// Trades accumulated in the current forming trade-defined bar (0 when none is open).
    pub tick_forming_trades: u32,
    /// UTC epoch milliseconds where the loaded trade history begins (marker position).
    pub tick_history_start_ms: Option<i64>,
    /// Trades loaded in the initial trade-history snapshot (diagnostic/caption detail).
    pub tick_history_trades: usize,
    /// True when the venue streams live trades only (no public REST trade history).
    pub tick_stream_only: bool,
    /// Honest plain-language note about the trade history boundary, limits or gaps.
    pub tick_history_note: Option<String>,
}

impl PaneRuntime {
    /// Price decimals used by the pane header, status line, study legends and alert labels.
    ///
    /// Derived from the low/high range of the most recent 120 closed bars through
    /// [`ochart_core::format::decimals_for_range`]: normal-priced instruments keep 2-4 decimals,
    /// while micro-priced values (for example PEPE-like `0.00000391`) keep enough significant
    /// digits (up to 12 decimals) so OHLC readouts never round to `0.0000`. Falls back to 2
    /// decimals when no finite bars are loaded.
    pub fn price_decimals(&self) -> u32 {
        let start = self.bars.len().saturating_sub(120);
        let mut low = f64::INFINITY;
        let mut high = f64::NEG_INFINITY;
        for bar in &self.bars[start..] {
            low = low.min(bar.low());
            high = high.max(bar.high());
        }
        if low.is_finite() && high.is_finite() {
            ochart_core::format::decimals_for_range(low, high)
        } else {
            2
        }
    }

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
            studies: Vec::new(),
            series_revision: 0,
            study_job_id: 0,
            last_study_incremental: None,
            last_study_elapsed_ms: None,
            feed_state: PaneFeedState::Demo,
            feed_last_message_ms: None,
            feed_error: None,
            feed_malformed: 0,
            older_loading: false,
            older_requested: 0,
            history_exhausted: false,
            older_retries: 0,
            older_retry_after_ms: 0,
            study_worker_bars: None,
            tick_builder: None,
            tick_forming_trades: 0,
            tick_history_start_ms: None,
            tick_history_trades: 0,
            tick_stream_only: false,
            tick_history_note: None,
        }
    }

    /// Clears trade-derived bar state when the pane source, timeframe or history is reset.
    pub fn clear_tick_state(&mut self) {
        self.tick_builder = None;
        self.tick_forming_trades = 0;
        self.tick_history_start_ms = None;
        self.tick_history_trades = 0;
        self.tick_stream_only = false;
        self.tick_history_note = None;
    }

    /// True when the pane has bars ready to draw.
    pub fn is_loaded(&self) -> bool {
        self.load == PaneLoadState::Loaded
    }

    /// Invalidates the study worker's closed-history mirror for this pane so the next study
    /// job submits a full snapshot instead of an incremental append delta.
    pub fn invalidate_study_bars(&mut self) {
        self.study_worker_bars = None;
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

/// Chart right-click context-menu target: the pane it was opened on and the drawing that was
/// hit (when the right-click landed on a visible, unlocked drawing). Cleared when the menu
/// closes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DrawingContextMenu {
    /// Pane slot the context menu was opened on.
    pub pane: usize,
    /// Drawing selected by the right-click, when one was hit.
    pub target: Option<DrawingId>,
}

/// Price-axis right-click context-menu target: the pane whose price scale the menu edits.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PriceScaleContextMenu {
    /// Pane slot the menu was opened on.
    pub pane: usize,
}

/// Modal dialogs owned by the app.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Dialog {
    /// Settings dialog.
    Settings,
    /// Chart appearance settings dialog (colours, background, grid, crosshair, scales, price
    /// line, countdown, timezone, status OHLC, watermark).
    ChartSettings,
    /// About dialog.
    About,
    /// Import data dialog.
    Import,
    /// Alerts placeholder dialog.
    Alerts,
    /// Workspace recovery details dialog.
    Recovery,
    /// Studies panel for the active pane.
    Studies,
    /// Descriptor-driven study settings editor.
    StudySettings,
    /// Compute-swarm diagnostics and comparison dialog.
    Diagnostics,
    /// Export / workspace transfer dialog.
    Export,
    /// Text editor for the text drawing tool.
    DrawingText,
    /// Drawing properties dialog (colour, opacity, width, line style, lock/hide, text).
    DrawingProperties,
    /// Confirmation modal for applying an imported workspace.
    WorkspaceImportConfirm,
    /// Alert rule editor (create or edit a bar-close alert rule).
    AlertEditor,
    /// Replay start modal (start position choice).
    ReplayStart,
}

impl Dialog {
    /// Stable toolkit modal id.
    pub fn modal_id(self) -> Id {
        match self {
            Self::Settings => id("dlg.settings"),
            Self::ChartSettings => id("dlg.chart_settings"),
            Self::About => id("dlg.about"),
            Self::Import => id("dlg.import"),
            Self::Alerts => id("dlg.alerts"),
            Self::Recovery => id("dlg.recovery"),
            Self::Studies => id("dlg.studies"),
            Self::StudySettings => id("dlg.study_settings"),
            Self::Diagnostics => id("dlg.diagnostics"),
            Self::Export => id("dlg.export"),
            Self::DrawingText => id("dlg.drawing_text"),
            Self::DrawingProperties => id("dlg.drawing_properties"),
            Self::WorkspaceImportConfirm => id("dlg.ws_import"),
            Self::AlertEditor => id("dlg.alert_editor"),
            Self::ReplayStart => id("dlg.replay_start"),
        }
    }

    /// Dialog header title.
    pub const fn title(self) -> &'static str {
        match self {
            Self::Settings => "Settings",
            Self::ChartSettings => "Chart settings",
            Self::About => "About OChart",
            Self::Import => "Import data",
            Self::Alerts => "Alerts",
            Self::Recovery => "Workspace recovery",
            Self::Studies => "Studies",
            Self::StudySettings => "Study settings",
            Self::Diagnostics => "Compute diagnostics",
            Self::Export => "Export and import",
            Self::DrawingText => "Drawing text",
            Self::DrawingProperties => "Drawing properties",
            Self::WorkspaceImportConfirm => "Import workspace",
            Self::AlertEditor => "Alert rule",
            Self::ReplayStart => "Start replay",
        }
    }
}

/// Explicit per-pane live-feed state. Demo panes report `Demo`; live venue panes move through
/// `Connecting`, `Live`, `Reconnecting`, `Stale`, `Delayed` and `Offline`/`Error`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PaneFeedState {
    /// Deterministic synthetic demo feed (no network).
    Demo,
    /// Initial history fetch or first WebSocket connection in progress.
    Connecting,
    /// Streaming normally.
    Live,
    /// Connection lost; backing off before reconnect attempt `attempt` (1-based).
    Reconnecting {
        /// Current reconnect attempt number.
        attempt: u32,
    },
    /// Connected but no valid live data within the stale threshold.
    Stale,
    /// Streaming but behind the expected venue time.
    Delayed,
    /// History fetch failed or the adapter/endpoint is unavailable; cached bars may remain.
    /// Transient socket failures stay `Reconnecting` and retry automatically.
    Offline(String),
    /// Configuration/adapter error (unsupported symbol, missing adapter, ...).
    Error(String),
}

impl PaneFeedState {
    /// Uppercase label shown in the pane header chip.
    pub fn label(&self) -> &'static str {
        match self {
            Self::Demo => "DEMO",
            Self::Connecting => "CONNECTING",
            Self::Live => "LIVE",
            Self::Reconnecting { .. } => "RECONNECTING",
            Self::Stale => "STALE",
            Self::Delayed => "DELAYED",
            Self::Offline(_) => "OFFLINE",
            Self::Error(_) => "ERROR",
        }
    }

    /// Distinct icon paired with the label.
    pub fn icon(&self) -> BuiltinIcon {
        match self {
            Self::Demo => BuiltinIcon::Chart,
            Self::Connecting | Self::Reconnecting { .. } => BuiltinIcon::Refresh,
            Self::Live => BuiltinIcon::Success,
            Self::Stale => BuiltinIcon::Warning,
            Self::Delayed => BuiltinIcon::Info,
            Self::Offline(_) => BuiltinIcon::Error,
            Self::Error(_) => BuiltinIcon::Close,
        }
    }

    /// Distinct color token paired with the label and icon.
    pub fn color(&self, theme: &Theme) -> Color {
        match self {
            Self::Demo => theme.text.muted,
            Self::Live => theme.feed.live,
            Self::Connecting | Self::Reconnecting { .. } => theme.feed.reconnecting,
            Self::Stale => theme.feed.stale,
            Self::Delayed => theme.feed.delayed,
            Self::Offline(_) | Self::Error(_) => theme.feed.offline,
        }
    }

    /// Maps to the status-strip chip vocabulary.
    pub fn to_feed_state(&self) -> FeedState {
        match self {
            Self::Demo | Self::Live => FeedState::Live,
            Self::Connecting | Self::Reconnecting { .. } => FeedState::Reconnecting,
            Self::Stale => FeedState::Stale,
            Self::Delayed => FeedState::Delayed,
            Self::Offline(_) | Self::Error(_) => FeedState::Offline,
        }
    }

    /// Plain-language detail for offline/error states.
    pub fn detail(&self) -> Option<&str> {
        match self {
            Self::Offline(detail) | Self::Error(detail) => Some(detail),
            _ => None,
        }
    }
}

/// Venue metadata shown by the venue picker tooltip and About dialog.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VenueInfo {
    /// Venue code such as `BINANCE`.
    pub code: String,
    /// Human display name.
    pub display_name: String,
    /// Attribution text from the venue descriptor.
    pub attribution: String,
    /// Terms class description.
    pub terms_class: String,
    /// Date the terms snapshot was recorded.
    pub terms_snapshot: String,
    /// Documentation URL.
    pub docs_url: String,
    /// Keyless local-use notice.
    pub local_use_notice: String,
    /// History depth/cap note.
    pub history_note: String,
    /// Asset class served by the venue (for the symbol search category chip).
    pub asset_class: AssetClass,
    /// Exchange type (CEX/DEX) for the symbol search exchange-type filter.
    pub exchange_type: ExchangeType,
    /// One-line rate-limit summary.
    pub rate_limit: String,
    /// Canonical default symbols.
    pub symbols: Vec<String>,
    /// Whether the adapter supports REST history.
    pub supports_history: bool,
    /// Whether the adapter supports live updates.
    pub supports_live: bool,
    /// Whether the venue publishes a trade feed usable for tick timeframes.
    pub supports_trades: bool,
    /// Honest trade-feed coverage and paging note from the venue descriptor.
    pub trade_history_note: String,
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

/// Timestamp unit choice for the Import dialog (auto or explicit override).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TimestampUnitChoice {
    /// Detect from leading rows.
    Auto,
    /// Unix epoch seconds.
    Seconds,
    /// Unix epoch milliseconds.
    Millis,
    /// Unix epoch microseconds.
    Micros,
}

impl TimestampUnitChoice {
    /// Choices in dropdown order.
    pub const ALL: [Self; 4] = [Self::Auto, Self::Seconds, Self::Millis, Self::Micros];

    /// Label shown in the dropdown.
    pub const fn label(self) -> &'static str {
        match self {
            Self::Auto => "Auto-detect",
            Self::Seconds => "Seconds (s)",
            Self::Millis => "Milliseconds (ms)",
            Self::Micros => "Microseconds (us)",
        }
    }

    /// Maps to `ochart_data::TimestampUnit`.
    pub const fn to_unit(self) -> TimestampUnit {
        match self {
            Self::Auto => TimestampUnit::Auto,
            Self::Seconds => TimestampUnit::Seconds,
            Self::Millis => TimestampUnit::Millis,
            Self::Micros => TimestampUnit::Micros,
        }
    }
}

/// Duplicate timestamp policy choice for the Import dialog.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DuplicatePolicyChoice {
    /// Keep the last row for a duplicate timestamp.
    KeepLatest,
    /// Keep the first row for a duplicate timestamp.
    KeepFirst,
    /// Reject duplicate rows and report them as skipped.
    Reject,
}

impl DuplicatePolicyChoice {
    /// Choices in dropdown order.
    pub const ALL: [Self; 3] = [Self::KeepLatest, Self::KeepFirst, Self::Reject];

    /// Label shown in the dropdown.
    pub const fn label(self) -> &'static str {
        match self {
            Self::KeepLatest => "Keep latest",
            Self::KeepFirst => "Keep first",
            Self::Reject => "Reject duplicates",
        }
    }

    /// Maps to `ochart_data::DuplicatePolicy`.
    pub const fn to_policy(self) -> ochart_data::DuplicatePolicy {
        match self {
            Self::KeepLatest => ochart_data::DuplicatePolicy::KeepLatest,
            Self::KeepFirst => ochart_data::DuplicatePolicy::KeepFirst,
            Self::Reject => ochart_data::DuplicatePolicy::Reject,
        }
    }
}

/// Column map field indices used by the Import dialog and tests.
pub const COLUMN_MAP_FIELDS: [&str; 6] = ["time", "open", "high", "low", "close", "volume"];

/// First valid rows and validation report produced by a background import preview.
#[derive(Clone, Debug, PartialEq)]
pub struct ImportPreview {
    /// Detected/source column names.
    pub headers: Vec<String>,
    /// Whether header names came from the input.
    pub header_detected: bool,
    /// Detected timestamp unit/format description.
    pub detected_unit: String,
    /// First valid bars (up to five).
    pub rows: Vec<ClosedBar>,
    /// Data rows read.
    pub rows_read: usize,
    /// Rows accepted before duplicate collapsing.
    pub rows_accepted: usize,
    /// Rows skipped in total.
    pub rows_skipped: usize,
    /// Duplicate rows removed.
    pub duplicates_removed: usize,
    /// First skipped-row details.
    pub skipped_details: Vec<String>,
}

/// Preview phase of the Import dialog.
#[derive(Clone, Debug, PartialEq)]
pub enum ImportPreviewState {
    /// No preview requested yet.
    Idle,
    /// Preview job running on the data worker.
    Running {
        /// Matching job id.
        job_id: u64,
    },
    /// Preview finished with first valid rows and a validation report.
    Done(ImportPreview),
    /// Preview failed with a message.
    Failed(String),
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
    /// Detected or overridden timestamp unit/format.
    pub detected_unit: String,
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
    /// Optional explicit column mapping fields (`time, open, high, low, close, volume`); all empty
    /// means auto-detection.
    pub column_map: [String; 6],
    /// Timestamp unit override.
    pub timestamp_unit: TimestampUnitChoice,
    /// Duplicate timestamp policy.
    pub duplicate_policy: DuplicatePolicyChoice,
    /// Preview state.
    pub preview: ImportPreviewState,
    /// Current import phase.
    pub phase: ImportPhase,
}

impl Default for ImportDialogState {
    fn default() -> Self {
        Self {
            path: String::new(),
            dataset_name: String::from("imported_1m"),
            format: ImportFormatChoice::Auto,
            column_map: std::array::from_fn(|_| String::new()),
            timestamp_unit: TimestampUnitChoice::Auto,
            duplicate_policy: DuplicatePolicyChoice::KeepLatest,
            preview: ImportPreviewState::Idle,
            phase: ImportPhase::Configure,
        }
    }
}

impl ImportDialogState {
    /// True when any column map field is non-empty.
    pub fn has_partial_column_map(&self) -> bool {
        self.column_map.iter().any(|field| !field.trim().is_empty())
    }

    /// True when all six column map fields are filled.
    pub fn has_full_column_map(&self) -> bool {
        self.column_map.iter().all(|field| !field.trim().is_empty())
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
    /// Changes are waiting for autosave or the persistence worker.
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
    /// Play a sound when alerts fire (Phase B2 delivery).
    pub sound: bool,
    /// Snap drawing anchors and the crosshair to OHLC values (kept in sync with `magnet_mode`).
    pub magnet: bool,
    /// Persistent magnet sensitivity for crosshair and drawing snapping (P2-23).
    pub magnet_mode: MagnetMode,
    /// Arm repeated placement of the active drawing tool (P2-24).
    pub keep_drawing: bool,
    /// Magnet flyout "Snap to indicators" option (advisory note for v1).
    pub snap_to_indicators: bool,
    /// Remove objects flyout "Always remove locked drawings" option (P2-25).
    pub always_remove_locked: bool,
    /// Explicit opt-in for local/private webhook endpoints (Phase B2 delivery).
    pub local_webhook_opt_in: bool,
    /// Compute-swarm concurrency (producer worker count).
    pub swarm_workers: u32,
    /// Compute-swarm work budget in deterministic work units.
    pub swarm_budget_units: u64,
    /// Execute studies through `ochart_indicators::ComputeSwarm` instead of the incremental
    /// runtime.
    pub study_swarm_enabled: bool,
    /// Default PNG export scale (true = 2x).
    pub export_scale_2x: bool,
    /// Default PNG export includes drawings.
    pub export_include_drawings: bool,
    /// Chart appearance settings (colours, background, grid, crosshair, scales, price line,
    /// countdown, status-line OHLC, watermark); persisted in the preferences sidecar.
    pub chart: crate::chart_settings::ChartSettings,
    /// Tools shown in the draggable floating favourites toolbar (persisted in the sidecar).
    pub drawing_favourites: Vec<DrawingTool>,
    /// Starred interval favourites shown in the compact timeframe dropdown.
    pub timeframe_favourites: Vec<Timeframe>,
    /// Intervals checked for display in the compact timeframe dropdown (Edit list view).
    pub timeframe_menu_intervals: Vec<Timeframe>,
    /// Logical offset of the favourites toolbar from the active chart's top-left corner.
    pub drawing_toolbar_offset: (f32, f32),
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            theme: AppThemeKind::Dark,
            timezone: String::from("UTC"),
            reduced_motion: false,
            sound: false,
            magnet: false,
            magnet_mode: MagnetMode::Off,
            keep_drawing: false,
            snap_to_indicators: false,
            always_remove_locked: false,
            local_webhook_opt_in: false,
            swarm_workers: 4,
            swarm_budget_units: 10_000,
            study_swarm_enabled: false,
            export_scale_2x: false,
            export_include_drawings: true,
            chart: crate::chart_settings::ChartSettings::default(),
            drawing_favourites: DEFAULT_FAVOURITE_TOOLS.to_vec(),
            timeframe_favourites: Timeframe::DEFAULT_FAVORITES.to_vec(),
            timeframe_menu_intervals: Timeframe::ALL_PRESETS.to_vec(),
            drawing_toolbar_offset: DEFAULT_TOOLBAR_OFFSET,
        }
    }
}

/// Temporary two-point Measure readout created by Shift+click (P2-28).
///
/// Stored in data space (UTC ms + price); rendered as an ephemeral overlay without creating a
/// persisted Measure drawing.
#[derive(Clone, Debug, PartialEq)]
pub struct TemporaryMeasure {
    /// First clicked anchor.
    pub start: DataAnchor,
    /// Second clicked anchor.
    pub end: DataAnchor,
    /// Price change (`end.price - start.price`).
    pub price_delta: f64,
    /// Percent price change relative to `start.price`.
    pub percent: f64,
    /// Elapsed bars between the two clicked bar times.
    pub bars: i64,
    /// Elapsed time in milliseconds.
    pub duration_ms: i64,
    /// Logical-pixel position of the readout overlay.
    pub anchor_pixel: ochart_render::Point,
}

/// Draft form state for the Drawing properties dialog. Text fields hold raw user input until
/// Apply validates and commits them as one undoable edit.
#[derive(Clone, Debug, PartialEq)]
pub struct DrawingPropertiesForm {
    /// Pane index owning the target drawing.
    pub pane: usize,
    /// Target drawing id.
    pub id: DrawingId,
    /// Hex colour draft (`#RRGGBB` or `#RRGGBBAA`).
    pub color: String,
    /// Opacity percent draft (0-100, maps to engine stroke_alpha 0..=255).
    pub opacity: String,
    /// Stroke width draft in pixels (0.5-8.0).
    pub width: String,
    /// Selected line style index in `LineStyle::ALL` (0 solid, 1 dashed, 2 dotted).
    pub line_style: usize,
    /// Per-drawing lock toggle.
    pub locked: bool,
    /// Per-drawing hide toggle (false hides).
    pub visible: bool,
    /// Text content draft (Text drawings only; ignored for other tools).
    pub text: String,
    /// True when the target is a Text drawing with editable content.
    pub edit_text: bool,
    /// Inline validation error shown under the fields.
    pub error: Option<String>,
}

impl DrawingPropertiesForm {
    /// Builds a draft form from the current properties of `drawing`.
    pub fn from_drawing(pane: usize, drawing: &Drawing) -> Self {
        let color = drawing.style.color.unwrap_or(Color::rgb(59, 130, 246));
        // Keep one decimal of percent so parsing back reproduces every alpha byte exactly
        // (integer percent would drift by 1/255 on unchanged Apply for many values).
        let percent = f64::from(drawing.style.stroke_alpha) * 100.0 / 255.0;
        let rounded = (percent * 10.0).round() / 10.0;
        let opacity = if (rounded - rounded.round()).abs() < 1e-9 {
            format!("{}", rounded.round() as u32)
        } else {
            format!("{rounded:.1}")
        };
        Self {
            pane,
            id: drawing.id,
            color: crate::chart_settings::format_hex_color(color),
            opacity,
            width: format!("{:.2}", drawing.style.stroke_width()),
            line_style: LineStyle::ALL
                .iter()
                .position(|style| *style == drawing.style.line_style)
                .unwrap_or(0),
            locked: drawing.locked,
            visible: drawing.visible,
            text: drawing.text.clone().unwrap_or_default(),
            edit_text: drawing.tool == DrawingTool::Text,
            error: None,
        }
    }

    /// Parses the colour, opacity and width drafts into an engine style.
    pub fn parse_style(&self) -> Result<(Color, u8, f32, LineStyle), String> {
        let color = crate::chart_settings::parse_hex_color(&self.color)?;
        let opacity_value: f32 = self
            .opacity
            .trim()
            .parse()
            .map_err(|_| String::from("Invalid opacity: enter a number from 0 to 100."))?;
        if !opacity_value.is_finite() || !(0.0..=100.0).contains(&opacity_value) {
            return Err(String::from(
                "Invalid opacity: enter a number from 0 to 100.",
            ));
        }
        let opacity = ((opacity_value * 255.0 / 100.0).round() as u32).min(255) as u8;
        let width: f32 = self
            .width
            .trim()
            .parse()
            .map_err(|_| String::from("Invalid width: enter a number from 0.5 to 8.0."))?;
        if !width.is_finite() || !(0.5..=8.0).contains(&width) {
            return Err(String::from(
                "Invalid width: enter a number from 0.5 to 8.0.",
            ));
        }
        let line_style = LineStyle::ALL
            .get(self.line_style)
            .copied()
            .unwrap_or(LineStyle::Solid);
        Ok((color, opacity, width, line_style))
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
    /// Adapter provider used for live venue validation and feeds (wave-1 by default).
    pub adapter_provider: Option<Arc<dyn crate::live_feed::AdapterProvider>>,
    /// Live-feed timing (stale/delayed thresholds, reconnect backoff and attempts).
    pub live_feed: crate::live_feed::LiveFeedOptions,
    /// Native notification/beep sink for triggered alerts.
    pub notifier: Option<Box<dyn crate::alerts_ui::AlertNotifier>>,
    /// Webhook retry/timing configuration.
    pub webhook: crate::alerts_ui::AlertWebhookOptions,
    /// Optional override for the alert save worker's webhook URL validator (tests inject a
    /// slow/recording validator); `None` uses the system DNS resolve-then-check validator.
    pub webhook_validator: Option<Arc<dyn crate::alerts_ui::WebhookValidator>>,
    /// Optional override for the alert save worker's secret store (tests inject a
    /// slow/recording store); `None` uses the DPAPI secret store under the app data root.
    pub alert_secret_store: Option<Arc<dyn crate::alerts_ui::AlertSecretStore>>,
    /// Replay pace: milliseconds between reveals at 1x.
    pub replay_base_interval_ms: u64,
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
            adapter_provider: None,
            live_feed: crate::live_feed::LiveFeedOptions::default(),
            notifier: None,
            webhook: crate::alerts_ui::AlertWebhookOptions::default(),
            webhook_validator: None,
            alert_secret_store: None,
            replay_base_interval_ms: ochart_replay::DEFAULT_BASE_INTERVAL_MS,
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

    /// Installs a venue adapter provider (tests point adapters at local mock servers).
    pub fn with_adapter_provider(
        mut self,
        provider: Arc<dyn crate::live_feed::AdapterProvider>,
    ) -> Self {
        self.adapter_provider = Some(provider);
        self
    }

    /// Overrides live-feed timing options.
    pub fn with_live_feed_options(mut self, options: crate::live_feed::LiveFeedOptions) -> Self {
        self.live_feed = options;
        self
    }

    /// Installs a native notification/beep sink for triggered alerts.
    pub fn with_notifier(mut self, notifier: Box<dyn crate::alerts_ui::AlertNotifier>) -> Self {
        self.notifier = Some(notifier);
        self
    }

    /// Overrides webhook retry/timing options.
    pub fn with_webhook_options(mut self, options: crate::alerts_ui::AlertWebhookOptions) -> Self {
        self.webhook = options;
        self
    }

    /// Installs a webhook URL validator for the alert save worker (tests use a slow/recording
    /// validator to prove validation runs off the UI thread).
    pub fn with_webhook_validator(
        mut self,
        validator: Arc<dyn crate::alerts_ui::WebhookValidator>,
    ) -> Self {
        self.webhook_validator = Some(validator);
        self
    }

    /// Installs a secret store backend for the alert save worker (tests use a slow/recording
    /// store to prove DPAPI writes run off the UI thread).
    pub fn with_alert_secret_store(
        mut self,
        store: Arc<dyn crate::alerts_ui::AlertSecretStore>,
    ) -> Self {
        self.alert_secret_store = Some(store);
        self
    }

    /// Overrides the replay pace (milliseconds per bar at 1x).
    pub fn with_replay_base_interval_ms(mut self, interval_ms: u64) -> Self {
        self.replay_base_interval_ms = interval_ms.max(1);
        self
    }
}

/// Kind of file chosen through the platform save dialog.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SaveFileKind {
    /// PNG image.
    Png,
    /// CSV data.
    Csv,
    /// Exported workspace JSON.
    Workspace,
}

/// Platform services needed by the app shell that are not part of the pure headless path.
pub trait PlatformHooks: Send {
    /// Shows a native open-file dialog for picking an import file; returns the chosen path.
    fn pick_import_file(&mut self) -> Option<String>;

    /// Shows a native open-file dialog for picking a workspace JSON file to import.
    fn pick_workspace_file(&mut self) -> Option<String> {
        None
    }

    /// Shows a native save-file dialog; returns the chosen path.
    fn pick_save_file(&mut self, _kind: SaveFileKind, _default_name: &str) -> Option<String> {
        None
    }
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

/// State of the compute-swarm comparison run in the diagnostics dialog.
#[derive(Clone, Debug, PartialEq)]
pub enum SwarmCompareState {
    /// No comparison run yet.
    Idle,
    /// Comparison running on the study worker.
    Running {
        /// Request identifier.
        request_id: u64,
    },
}

/// State of the grouped timeframe dropdown (compact menu, Edit list and custom entry).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TimeframeMenuState {
    /// Whether the dropdown is open.
    pub open: bool,
    /// True when the Edit list view (checkboxes + star buttons) is shown.
    pub edit_list: bool,
    /// Draft text in the "Search or add: 5m, 2h, 1D" textbox.
    pub search: String,
    /// Inline validation or capability error for `search`.
    pub error: Option<String>,
}

/// Fixed row height of a symbol search result row, in logical DIPs.
pub const SYMBOL_SEARCH_ROW_HEIGHT: f32 = 44.0;

/// Height of the symbol search result list for a window of `logical_h` DIPs.
pub fn symbol_search_list_height(logical_h: f32) -> f32 {
    (logical_h * 0.56).clamp(220.0, 480.0)
}

/// Centred multi-source symbol search popup state.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SymbolSearchState {
    /// Whether the popup modal is open.
    pub open: bool,
    /// Current query (seeded by the first typed character or the active pane symbol).
    pub query: String,
    /// Active filters; `None` fields mean "all" and are clamped to loaded catalog values.
    pub filters: crate::symbol_search::SearchFilters,
    /// Tickers whose multi-source group is expanded to show every source.
    pub expanded: BTreeSet<String>,
    /// Selected row index in the flattened display list (clamped to the last row).
    pub selected: usize,
    /// Grouped presentation rows for the current query and filters at `catalog_revision`.
    pub rows: Vec<crate::symbol_search::SearchRow>,
    /// Maps each flattened virtual-list row to `(index in rows, optional index in a group's hits)`.
    pub display_map: Vec<(usize, Option<usize>)>,
    /// Categories actually present in the loaded catalogs.
    pub available_categories: Vec<AssetClass>,
    /// Venue codes actually present in the loaded catalogs.
    pub available_sources: Vec<String>,
    /// Market types actually present in the loaded catalogs for the active source.
    pub available_market_types: Vec<ochart_adapters::MarketType>,
    /// Exchange types actually present in the loaded catalogs for the active source.
    pub available_exchange_types: Vec<ExchangeType>,
    /// Short notices for sources whose background refresh failed.
    pub notices: Vec<String>,
    /// Footer summary text cached when the rows were last recomputed.
    pub summary: String,
    /// Catalog revision the rows were computed at.
    pub catalog_revision: u64,
    /// Keyboard modifiers from the last input frame (guards the chart-typing shortcut).
    pub modifiers: ochart_platform::Modifiers,
}

/// One resolved row of the flattened symbol search result list.
#[derive(Clone, Copy, Debug)]
pub(crate) enum DisplayRowRef<'a> {
    /// Single ungrouped hit.
    Hit(&'a crate::symbol_search::SearchHit),
    /// Group header (collapsed or expanded) for a ticker present on several sources.
    Group {
        /// Shared ticker.
        ticker: &'a str,
        /// Hits in deterministic venue order.
        hits: &'a [crate::symbol_search::SearchHit],
        /// Whether the group is currently expanded.
        expanded: bool,
    },
    /// One source row inside an expanded group.
    GroupHit(&'a crate::symbol_search::SearchHit),
}

impl<'a> DisplayRowRef<'a> {
    /// First hit represented by this row, used when activating with Enter or a row click.
    pub(crate) fn primary_hit(self) -> Option<&'a crate::symbol_search::SearchHit> {
        match self {
            Self::Hit(hit) | Self::GroupHit(hit) => Some(hit),
            Self::Group { hits, .. } => hits.first(),
        }
    }
}

impl SymbolSearchState {
    /// Resolves a flattened display row index into the underlying grouped row (O(1)).
    pub(crate) fn display_row(&self, index: usize) -> Option<DisplayRowRef<'_>> {
        let &(row_index, hit_index) = self.display_map.get(index)?;
        let row = self.rows.get(row_index)?;
        match (row, hit_index) {
            (crate::symbol_search::SearchRow::Hit(hit), None) => Some(DisplayRowRef::Hit(hit)),
            (
                crate::symbol_search::SearchRow::Group {
                    ticker,
                    hits,
                    expanded,
                },
                None,
            ) => Some(DisplayRowRef::Group {
                ticker,
                hits,
                expanded: *expanded,
            }),
            (crate::symbol_search::SearchRow::Group { hits, .. }, Some(j)) => {
                hits.get(j).map(DisplayRowRef::GroupHit)
            }
            _ => None,
        }
    }
}

/// State saved while one pane is maximized by a plot double-click or `Alt+Enter` (P1-08).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct MaximizedPane {
    /// Layout to restore on the second toggle.
    pub layout_mode: LayoutMode,
    /// Pane slot swapped into slot 0 while maximized.
    pub source_index: usize,
}

/// Complete mutable app state shared by the shell renderer, dialogs and event handlers.
pub(crate) struct AppData {
    pub dirs: AppDirs,
    pub settings: AppSettings,
    pub layout_mode: LayoutMode,
    /// Non-None while a pane is maximized (sole visible pane).
    pub maximized_pane: Option<MaximizedPane>,
    pub panes: Vec<PaneRuntime>,
    pub active_pane: usize,
    pub watchlist: Vec<String>,
    pub wl_candidate: usize,
    pub quotes: BTreeMap<String, Quote>,
    pub feed_state: FeedState,
    pub dialog: Option<Dialog>,
    pub import: ImportDialogState,
    pub import_cancel: Option<CancelToken>,
    pub import_next_id: u64,
    pub last_import: Option<ImportSummary>,
    pub recovery_notice: Option<RecoveryNotice>,
    pub load_warnings: Vec<String>,
    pub toasts: Vec<Toast>,
    pub next_toast_id: u64,
    pub show_watchlist: bool,
    /// Right-side Object tree / Data window panel visibility (P2-26).
    pub show_object_tree: bool,
    /// Selected tab of the Object tree panel (0 = Object tree, 1 = Data window).
    pub object_tree_tab: usize,
    /// Multi-selection of drawing rows in the Object tree panel.
    pub object_tree_selected: Vec<DrawingId>,
    /// Temporary Shift+click Measure readout (P2-28); no persisted ruler drawing.
    pub temporary_measure: Option<TemporaryMeasure>,
    pub temporary_measure_start: Option<DataAnchor>,
    pub cursor_mode_pixel: Option<ochart_render::Point>,
    pub zoom_rect_current: Option<ochart_render::Point>,
    /// Press point of an active Zoom-in rectangular selection drag (P2-20).
    pub zoom_rect_armed: bool,
    pub zoom_rect_press: Option<ochart_render::Point>,
    /// Hide indicators utility flag (P2-20/P2-25).
    pub hide_indicators: bool,
    /// Hide positions and orders utility flag (P2-20/P2-25).
    pub hide_positions_and_orders: bool,
    pub hide_drawings: bool,
    pub lock_drawings: bool,
    pub history: CommandStack<crate::commands::EditSnapshot>,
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
    pub catalog: BuiltinCatalog,
    pub base_document: WorkspaceDocument,
    pub studies_panel_add: usize,
    pub study_editor: Option<StudyEditorState>,
    pub swarm_last: Option<SwarmRunInfo>,
    pub swarm_compare: Option<SwarmCompareState>,
    pub swarm_compare_result: Option<SwarmCompareResult>,
    pub swarm_compare_error: Option<String>,
    pub selected_drawings: Vec<DrawingId>,
    pub context_menu: Option<DrawingContextMenu>,
    /// Price-axis context menu target, when open.
    pub price_scale_menu: Option<PriceScaleContextMenu>,
    pub drawing_clipboard: Vec<Drawing>,
    pub drawing_text_draft: String,
    pub drawing_text_target: Option<(usize, DrawingId)>,
    /// Stored drawings for layouts/series not currently displayed on a pane; merged back into
    /// the saved workspace document so switching symbols never loses another symbol's drawings.
    pub inactive_drawings: Vec<ochart_storage::Drawing>,
    /// Draft state of the Drawing properties dialog while open.
    pub drawing_properties: Option<DrawingPropertiesForm>,
    /// Grouped timeframe dropdown / Edit list / custom-interval entry state.
    pub timeframe_menu: TimeframeMenuState,
    pub export: ExportDialogState,
    // Persistence worker bookkeeping (UI thread only).
    pub persist_in_flight: bool,
    pub persist_seq: u64,
    pub persist_sent_seq: u64,
    pub persist_pending_snapshot: bool,
    pub persist_notify_save: bool,
    pub persist_unsnapshotted: bool,
    pub study_job_counter: u64,
    pub export_request_ids: BTreeMap<u64, ExportRequestKind>,
    /// UI-only alert dialog/editor state.
    pub alert_ui: crate::alerts_ui::AlertUiState,
    /// In-app notification center entries, newest last.
    pub notifications: Vec<crate::alerts_ui::NotificationEntry>,
    pub next_notification_id: u64,
    /// Replay start dialog and jump-to-date drafts.
    pub replay_ui: crate::replay_ui::ReplayUiState,
    /// Venue metadata catalog (wave-1 adapters) for the picker and About dialog.
    pub venue_catalog: Vec<VenueInfo>,
    /// Full venue descriptors keyed by venue code, used for honest interval capability notes.
    pub venue_descriptors: BTreeMap<String, ochart_adapters::VenueDescriptor>,
    /// Per-venue symbol catalogs (background discovery, persistent cache, ranked search).
    pub symbol_catalog: crate::symbol_catalog::SymbolCatalogStore,
    /// Centred multi-source symbol search popup state.
    pub symbol_search: SymbolSearchState,
    /// Recent per-pane feed state transitions (diagnostics and tests; bounded to 256 entries).
    pub feed_transitions: Vec<(usize, PaneFeedState)>,
    /// Raw watermark draft for the open Chart settings dialog.
    pub chart_form: crate::chart_settings::ChartSettingsForm,
    /// Draft, live preview, revert snapshot and colour picker of the open Chart settings
    /// dialog; `None` when the dialog is closed.
    pub chart_dialog: Option<crate::chart_settings::ChartDialogState>,
    /// Per-venue source clock offsets sampled from venue server-time endpoints.
    pub source_clock: crate::source_clock::SourceClockState,
    /// Deterministic demo clock: `end_time_ms` plus app-clock time elapsed since start.
    pub demo_now_ms: i64,
    /// App-clock timestamp of the first tick (anchors the deterministic demo clock).
    pub clock_started_ms: Option<i64>,
}

/// Which export entry a background request id belongs to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExportRequestKind {
    /// PNG export.
    Png,
    /// CSV export.
    Csv,
    /// Workspace JSON export.
    WorkspaceExport,
    /// Workspace JSON import parse.
    WorkspaceImport,
}

impl AppData {
    /// Chart settings that drive rendering: the open Chart settings dialog's live preview while
    /// the dialog is open, otherwise the committed settings.
    pub fn effective_chart(&self) -> &crate::chart_settings::ChartSettings {
        self.chart_dialog
            .as_ref()
            .map_or(&self.settings.chart, |dialog| &dialog.preview)
    }

    /// Display timezone that drives the time axis, status-line clock and hover timestamps: the
    /// dialog's live preview while Chart settings is open, otherwise the committed timezone.
    pub fn effective_timezone(&self) -> &str {
        self.chart_dialog
            .as_ref()
            .map_or(self.settings.timezone.as_str(), |dialog| {
                dialog.preview_timezone.as_str()
            })
    }

    /// Creates default state for the given dirs before workspace restore runs.
    pub fn new(dirs: AppDirs, demo_bars: usize, end_time_ms: i64, catalog: BuiltinCatalog) -> Self {
        let mut panes = Vec::with_capacity(MAX_PANES);
        for symbol in PANE_DEFAULT_SYMBOLS {
            panes.push(PaneRuntime::new(PaneConfig::demo(symbol, Timeframe::M1)));
        }
        let venue_catalog = crate::live_feed::venue_catalog();
        let venue_descriptors = ochart_adapters::AdapterRegistry::wave1()
            .adapters()
            .iter()
            .map(|adapter| {
                (
                    adapter.descriptor().venue_code().to_ascii_uppercase(),
                    adapter.descriptor().clone(),
                )
            })
            .collect();
        let symbol_catalog =
            crate::symbol_catalog::SymbolCatalogStore::from_venue_info(&venue_catalog);
        Self {
            dirs,
            settings: AppSettings::default(),
            layout_mode: LayoutMode::Single,
            maximized_pane: None,
            panes,
            active_pane: 0,
            watchlist: DEFAULT_WATCHLIST.iter().map(|s| (*s).to_owned()).collect(),
            wl_candidate: 0,
            quotes: BTreeMap::new(),
            feed_state: FeedState::Live,
            dialog: None,
            import: ImportDialogState::default(),
            import_cancel: None,
            import_next_id: 0,
            last_import: None,
            recovery_notice: None,
            load_warnings: Vec::new(),
            toasts: Vec::new(),
            next_toast_id: 1,
            show_watchlist: true,
            show_object_tree: false,
            object_tree_tab: 0,
            object_tree_selected: Vec::new(),
            temporary_measure: None,
            temporary_measure_start: None,
            cursor_mode_pixel: None,
            zoom_rect_current: None,
            zoom_rect_armed: false,
            zoom_rect_press: None,
            hide_indicators: false,
            hide_positions_and_orders: false,
            hide_drawings: false,
            lock_drawings: false,
            history: CommandStack::with_default_capacity(),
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
            catalog,
            base_document: WorkspaceDocument::default(),
            studies_panel_add: 0,
            study_editor: None,
            swarm_last: None,
            swarm_compare: None,
            swarm_compare_result: None,
            swarm_compare_error: None,
            selected_drawings: Vec::new(),
            context_menu: None,
            price_scale_menu: None,
            drawing_clipboard: Vec::new(),
            drawing_text_draft: String::new(),
            drawing_text_target: None,
            inactive_drawings: Vec::new(),
            drawing_properties: None,
            timeframe_menu: TimeframeMenuState::default(),
            export: ExportDialogState::default(),
            persist_in_flight: false,
            persist_seq: 0,
            persist_sent_seq: 0,
            persist_pending_snapshot: false,
            persist_notify_save: false,
            persist_unsnapshotted: false,
            study_job_counter: 1,
            export_request_ids: BTreeMap::new(),
            alert_ui: crate::alerts_ui::AlertUiState::default(),
            notifications: Vec::new(),
            next_notification_id: 1,
            replay_ui: crate::replay_ui::ReplayUiState::default(),
            venue_catalog,
            venue_descriptors,
            symbol_catalog,
            symbol_search: SymbolSearchState::default(),
            feed_transitions: Vec::new(),
            chart_form: crate::chart_settings::ChartSettingsForm::new(),
            chart_dialog: None,
            source_clock: crate::source_clock::SourceClockState::default(),
            demo_now_ms: end_time_ms,
            clock_started_ms: None,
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
