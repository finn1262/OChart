//! Workspace document schema v1.
//!
//! [`WorkspaceDocument`] is the single persisted representation of everything a user configures in
//! OChart: preferences, watchlists, chart layouts (panes and their series references), studies,
//! drawings, alert rules and local dataset metadata. The structs are plain public serde types so
//! the application can construct, mutate and serialize them directly; [`WorkspaceDocument::validate`]
//! enforces referential integrity, character rules, finite numbers and collection caps before any
//! document is written or imported.
//!
//! All structs use container-level `#[serde(default)]`: fields missing from a JSON object are
//! filled from the type's `Default` implementation, so the schema evolves compatibly within a
//! schema version. Missing required identities (ids, names, symbols) default to empty strings and
//! are then rejected by validation instead of causing a deserialization panic or a deep error.
//!
//! # Persistent data boundary
//!
//! Drawings anchor in data space (`time_ms` + `price`), never in pixels. Alert records store rule
//! definitions only; webhook secrets and delivery state belong to `ochart-alerts` and are never
//! written into the workspace document.

use std::collections::BTreeMap;

use ochart_core::{Expiry, MarketType};
use serde::{Deserialize, Serialize};

/// Current workspace document schema version written by this build.
pub const SCHEMA_VERSION: u32 = 1;

/// Maximum number of validation issues collected for one document.
pub const MAX_REPORTED_ISSUES: usize = 64;

/// Maximum length in bytes of an identifier (watchlists, layouts, panes, studies, ...).
pub const MAX_ID_LEN: usize = 64;
/// Maximum length in bytes of a display name (watchlist, layout, alert).
pub const MAX_NAME_LEN: usize = 128;
/// Maximum length in bytes of a series symbol.
pub const MAX_SYMBOL_LEN: usize = 64;
/// Maximum length in bytes of free-form labels, notes and drawing text.
pub const MAX_TEXT_LEN: usize = 512;
/// Maximum length in bytes of a study setting key.
pub const MAX_SETTING_KEY_LEN: usize = 64;
/// Maximum length in bytes of a string-valued study setting.
pub const MAX_SETTING_STRING_LEN: usize = 256;
/// Maximum number of settings on one study instance.
pub const MAX_SETTINGS_PER_STUDY: usize = 128;
/// Maximum number of watchlists in one workspace.
pub const MAX_WATCHLISTS: usize = 128;
/// Maximum number of entries in one watchlist.
pub const MAX_WATCHLIST_ENTRIES: usize = 1_000;
/// Maximum number of chart layouts in one workspace.
pub const MAX_LAYOUTS: usize = 64;
/// Maximum number of panes in one chart layout.
pub const MAX_PANES_PER_LAYOUT: usize = 32;
/// Maximum number of study instances in one workspace.
pub const MAX_STUDIES: usize = 512;
/// Maximum number of drawings in one workspace.
pub const MAX_DRAWINGS: usize = 20_000;
/// Maximum number of anchors on one drawing.
pub const MAX_DRAWING_ANCHORS: usize = 64;
/// Maximum number of alert rules in one workspace.
pub const MAX_ALERTS: usize = 1_000;
/// Maximum number of dataset records in one workspace.
pub const MAX_DATASETS: usize = 1_000;
/// Maximum number of recently used symbols kept in preferences.
pub const MAX_RECENT_SYMBOLS: usize = 50;
/// Maximum size in bytes of a compact serialized workspace document (also used as the default
/// store limit).
pub const MAX_DOCUMENT_BYTES: usize = 16 * 1024 * 1024;
/// Maximum length in bytes of a dataset path stored in the workspace.
pub const MAX_DATASET_PATH_LEN: usize = 256;
/// Minimum supported UI scale preference.
pub const MIN_UI_SCALE: f32 = 0.5;
/// Maximum supported UI scale preference.
pub const MAX_UI_SCALE: f32 = 4.0;
/// Minimum supported UI font size preference in pixels.
pub const MIN_FONT_SIZE_PX: f32 = 8.0;
/// Maximum supported UI font size preference in pixels.
pub const MAX_FONT_SIZE_PX: f32 = 48.0;
/// Minimum supported drawing line width.
pub const MIN_LINE_WIDTH: f32 = 0.25;
/// Maximum supported drawing line width.
pub const MAX_LINE_WIDTH: f32 = 32.0;

/// The complete persisted workspace (schema v1).
///
/// `Default` produces a valid, empty workspace at the current schema version.
///
/// # Examples
///
/// ```
/// use ochart_storage::{SeriesRef, Watchlist, WorkspaceDocument};
///
/// let mut workspace = WorkspaceDocument::default();
/// workspace.watchlists.push(Watchlist {
///     id: "majors".into(),
///     name: "Majors".into(),
///     entries: vec![SeriesRef {
///         symbol: "BTCUSDT".into(),
///         ..SeriesRef::default()
///     }],
/// });
/// workspace.validate().expect("valid workspace");
/// ```
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct WorkspaceDocument {
    /// Schema version of this document; must equal [`SCHEMA_VERSION`] once loaded or saved.
    pub schema_version: u32,
    /// Application-wide user preferences.
    pub preferences: Preferences,
    /// Named watchlists of series references.
    pub watchlists: Vec<Watchlist>,
    /// Chart layouts, each holding one or more panes.
    pub layouts: Vec<Layout>,
    /// Identifier of the layout shown on startup, if any; must reference an entry in `layouts`.
    pub active_layout: Option<String>,
    /// Indicator instances placed on chart panes.
    pub studies: Vec<StudyInstance>,
    /// Drawing objects anchored in data space.
    pub drawings: Vec<Drawing>,
    /// Bar-close alert rules.
    pub alerts: Vec<AlertRecord>,
    /// Metadata records for locally imported datasets.
    pub datasets: Vec<DatasetRecord>,
}

impl Default for WorkspaceDocument {
    fn default() -> Self {
        Self {
            schema_version: SCHEMA_VERSION,
            preferences: Preferences::default(),
            watchlists: Vec::new(),
            layouts: Vec::new(),
            active_layout: None,
            studies: Vec::new(),
            drawings: Vec::new(),
            alerts: Vec::new(),
            datasets: Vec::new(),
        }
    }
}

/// Color theme preference.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Theme {
    /// Dark charting theme (default).
    #[default]
    Dark,
    /// Light charting theme.
    Light,
    /// Follow the Windows application theme.
    System,
}

/// Application-wide preferences.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Preferences {
    /// Color theme.
    pub theme: Theme,
    /// Display timezone as an IANA name such as `UTC` or `America/New_York`. View-only: stored
    /// bar timestamps always stay UTC epoch milliseconds.
    pub timezone: String,
    /// Whether charts draw grid lines.
    pub show_grid: bool,
    /// Whether charts show the crosshair.
    pub show_crosshair: bool,
    /// Whether the crosshair snaps to bar OHLC values.
    pub snap_to_ohlc: bool,
    /// Default timeframe code for new charts, for example `1m` or `1h`.
    pub default_timeframe: String,
    /// UI scale factor.
    pub ui_scale: f32,
    /// Base UI font size in physical pixels.
    pub font_size_px: f32,
    /// Recently opened symbols, most recent first.
    pub recent_symbols: Vec<String>,
}

impl Default for Preferences {
    fn default() -> Self {
        Self {
            theme: Theme::Dark,
            timezone: "UTC".into(),
            show_grid: true,
            show_crosshair: true,
            snap_to_ohlc: false,
            default_timeframe: "1m".into(),
            ui_scale: 1.0,
            font_size_px: 13.0,
            recent_symbols: Vec::new(),
        }
    }
}

/// Reference to one chartable series: a symbol, an optional venue/adapter, market identity and
/// timeframe.
///
/// Missing `market_type`/`expiry` in saved JSON default to [`MarketType::Spot`] and `None`, so
/// pre-multi-market documents and imports keep their spot meaning.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SeriesRef {
    /// Instrument symbol, for example `BTCUSDT` or `BTC/USD`.
    pub symbol: String,
    /// Venue or adapter identifier such as `binance`; `None` selects the default/demo source.
    pub venue: Option<String>,
    /// Canonical timeframe code (`1m`, `5m`, `15m`, `30m`, `1h`, `4h`, `1d`, `1w`).
    pub timeframe: String,
    /// Market type of the instrument; legacy records default to spot.
    #[serde(
        default,
        serialize_with = "crate::market_serde::serialize_market_type",
        deserialize_with = "crate::market_serde::deserialize_market_type"
    )]
    pub market_type: MarketType,
    /// UTC settlement date of a dated futures contract; `None` for spot and perpetuals.
    #[serde(
        default,
        serialize_with = "crate::market_serde::serialize_expiry",
        deserialize_with = "crate::market_serde::deserialize_expiry"
    )]
    pub expiry: Option<Expiry>,
    /// Optional identifier of a local dataset in [`WorkspaceDocument::datasets`]. This is a soft
    /// reference: if the dataset was removed the chart falls back to the venue or demo source.
    pub dataset_id: Option<String>,
}

impl Default for SeriesRef {
    fn default() -> Self {
        Self {
            symbol: String::new(),
            venue: None,
            timeframe: "1m".into(),
            market_type: MarketType::Spot,
            expiry: None,
            dataset_id: None,
        }
    }
}

/// A named list of series the user follows.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Watchlist {
    /// Unique identifier within [`WorkspaceDocument::watchlists`].
    pub id: String,
    /// Display name.
    pub name: String,
    /// Ordered series entries.
    pub entries: Vec<SeriesRef>,
}

/// A chart layout: a vertical stack of panes with one active pane.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Layout {
    /// Unique identifier within [`WorkspaceDocument::layouts`].
    pub id: String,
    /// Display name.
    pub name: String,
    /// Index of the focused pane; must be a valid index into `panes`.
    pub active_pane: usize,
    /// Panes of the layout; at least one and at most [`MAX_PANES_PER_LAYOUT`].
    pub panes: Vec<Pane>,
}

/// One pane inside a [`Layout`].
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Pane {
    /// Identifier unique within its layout.
    pub id: String,
    /// Optional pane title; `None` lets the UI derive one from the series.
    pub title: Option<String>,
    /// Series displayed in the pane, if any.
    pub series: Option<SeriesRef>,
}

/// A scalar value for a study input setting.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum SettingValue {
    /// Boolean input.
    Bool(bool),
    /// Integer input.
    Int(i64),
    /// Floating-point input; must be finite.
    Float(f64),
    /// Text or choice input.
    Text(String),
}

/// One configured indicator instance.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct StudyInstance {
    /// Unique identifier within [`WorkspaceDocument::studies`].
    pub id: String,
    /// Indicator identifier from its descriptor, for example `sma` or `builtin.rsi`.
    pub indicator_id: String,
    /// Layout the study is displayed on. `None` binds the study to the active layout.
    pub layout_id: Option<String>,
    /// Pane the study is displayed on. Requires `layout_id`; `None` binds to that layout's
    /// active pane.
    pub pane_id: Option<String>,
    /// Optional display label overriding the indicator name.
    pub label: Option<String>,
    /// Whether the study is drawn.
    pub visible: bool,
    /// Input values keyed by input identifier.
    pub settings: BTreeMap<String, SettingValue>,
}

impl Default for StudyInstance {
    fn default() -> Self {
        Self {
            id: String::new(),
            indicator_id: String::new(),
            layout_id: None,
            pane_id: None,
            label: None,
            visible: true,
            settings: BTreeMap::new(),
        }
    }
}

/// One data-space anchor of a drawing.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct DrawingAnchor {
    /// UTC epoch milliseconds of the anchor.
    pub time_ms: i64,
    /// Price coordinate of the anchor; must be finite.
    pub price: f64,
}

impl Default for DrawingAnchor {
    fn default() -> Self {
        Self {
            time_ms: 0,
            price: 0.0,
        }
    }
}

/// Stroke pattern of a drawing.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LineStyle {
    /// Continuous line (default).
    #[default]
    Solid,
    /// Evenly dashed line.
    Dashed,
    /// Dotted line.
    Dotted,
}

/// Visual style of a drawing. Colors are straight-alpha RGBA tuples.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct DrawingStyle {
    /// Primary stroke/text color as RGBA.
    pub color: [u8; 4],
    /// Optional fill color as RGBA.
    pub fill: Option<[u8; 4]>,
    /// Stroke width in logical pixels.
    pub line_width: f32,
    /// Stroke pattern.
    pub line_style: LineStyle,
    /// Whether price/time labels are shown next to the drawing.
    pub show_labels: bool,
    /// Stroke/fill/label opacity multiplier (`0..=255`; default 255 = opaque). Added for the
    /// full drawing style editor; older records default to opaque.
    pub stroke_alpha: u8,
    /// Fill alpha for closed shapes and label boxes (`0..=255`; default 46).
    pub fill_alpha: u8,
    /// Drawing label font size in logical pixels (`8..=48`; default 12).
    pub font_size_px: f32,
}

impl Default for DrawingStyle {
    fn default() -> Self {
        Self {
            color: [59, 130, 246, 255],
            fill: None,
            line_width: 1.5,
            line_style: LineStyle::Solid,
            show_labels: false,
            stroke_alpha: 255,
            fill_alpha: 46,
            font_size_px: 12.0,
        }
    }
}

/// A drawing object anchored in data space (never in pixels).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Drawing {
    /// Unique identifier within [`WorkspaceDocument::drawings`].
    pub id: String,
    /// Drawing tool identifier, for example `trend_line` or `horizontal_line`.
    pub tool: String,
    /// Layout the drawing belongs to. `None` binds it to the active layout.
    pub layout_id: Option<String>,
    /// Pane the drawing belongs to. Requires `layout_id`; `None` binds to the active pane.
    pub pane_id: Option<String>,
    /// Venue (or `DATASET`) the drawing is bound to together with `symbol`. `None` is a legacy
    /// unbound record that belongs to the series the pane shows when loaded.
    pub venue: Option<String>,
    /// Symbol (or dataset name) the drawing is bound to. `None` is a legacy unbound record.
    pub symbol: Option<String>,
    /// Market type of the instrument the drawing is bound to; legacy records default to spot.
    #[serde(
        default,
        serialize_with = "crate::market_serde::serialize_market_type",
        deserialize_with = "crate::market_serde::deserialize_market_type"
    )]
    pub market_type: MarketType,
    /// UTC settlement date of a dated futures contract; `None` for spot and perpetuals.
    #[serde(
        default,
        serialize_with = "crate::market_serde::serialize_expiry",
        deserialize_with = "crate::market_serde::deserialize_expiry"
    )]
    pub expiry: Option<Expiry>,
    /// Data-space anchors in drawing order.
    pub anchors: Vec<DrawingAnchor>,
    /// Visual style.
    pub style: DrawingStyle,
    /// Optional text label.
    pub text: Option<String>,
    /// Whether the drawing is visible.
    pub visible: bool,
    /// Whether the drawing is locked against edits.
    pub locked: bool,
    /// Optional forward-compatible geometry parameters (Fibonacci levels, Gann increment,
    /// option strike, icon glyph, ...). Legacy records without this field default to empty.
    pub params: BTreeMap<String, String>,
    /// UTC epoch milliseconds when the drawing was created.
    pub created_at_ms: i64,
}

impl Default for Drawing {
    fn default() -> Self {
        Self {
            id: String::new(),
            tool: String::new(),
            layout_id: None,
            pane_id: None,
            venue: None,
            symbol: None,
            market_type: MarketType::Spot,
            expiry: None,
            anchors: Vec::new(),
            style: DrawingStyle::default(),
            text: None,
            visible: true,
            locked: false,
            params: BTreeMap::new(),
            created_at_ms: 0,
        }
    }
}

/// Trigger condition of a bar-close price alert.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AlertCondition {
    /// Trigger when a closed bar's close price crosses from at or below `price` to above it.
    PriceCrossAbove {
        /// Trigger price; must be finite.
        price: f64,
    },
    /// Trigger when a closed bar's close price crosses from at or above `price` to below it.
    PriceCrossBelow {
        /// Trigger price; must be finite.
        price: f64,
    },
}

impl Default for AlertCondition {
    fn default() -> Self {
        Self::PriceCrossAbove { price: 0.0 }
    }
}

/// A bar-close alert rule definition.
///
/// Webhook endpoints, secrets and delivery/dedupe state are owned by `ochart-alerts` and are not
/// stored in the workspace document.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AlertRecord {
    /// Unique identifier within [`WorkspaceDocument::alerts`].
    pub id: String,
    /// Display name.
    pub name: String,
    /// Series the rule evaluates.
    pub series: SeriesRef,
    /// Market type of the series the rule evaluates; legacy records default to spot.
    #[serde(
        default,
        serialize_with = "crate::market_serde::serialize_market_type",
        deserialize_with = "crate::market_serde::deserialize_market_type"
    )]
    pub market_type: MarketType,
    /// UTC settlement date of a dated futures contract; `None` for spot and perpetuals.
    #[serde(
        default,
        serialize_with = "crate::market_serde::serialize_expiry",
        deserialize_with = "crate::market_serde::deserialize_expiry"
    )]
    pub expiry: Option<Expiry>,
    /// Trigger condition.
    pub condition: AlertCondition,
    /// Whether the rule is evaluated.
    pub enabled: bool,
    /// When true the rule fires at most once and then stops; when false it fires on every cross.
    pub once: bool,
    /// Optional note shown with the alert.
    pub note: Option<String>,
    /// UTC epoch milliseconds when the rule was created.
    pub created_at_ms: i64,
}

impl Default for AlertRecord {
    fn default() -> Self {
        Self {
            id: String::new(),
            name: String::new(),
            series: SeriesRef::default(),
            market_type: MarketType::Spot,
            expiry: None,
            condition: AlertCondition::default(),
            enabled: true,
            once: false,
            note: None,
            created_at_ms: 0,
        }
    }
}

/// Metadata record for a locally imported dataset (the bars themselves live in a `.ochb` file).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct DatasetRecord {
    /// Unique identifier within [`WorkspaceDocument::datasets`].
    pub id: String,
    /// Display name.
    pub name: String,
    /// Instrument symbol, when known.
    pub symbol: Option<String>,
    /// Source venue or adapter, when known.
    pub venue: Option<String>,
    /// Canonical timeframe code of the stored bars.
    pub timeframe: String,
    /// Relative path of the dataset file inside the workspace data directory, using `/`
    /// separators (for example `datasets/btc_1m.ochb`). Absolute paths and `..` segments are
    /// rejected.
    pub path: String,
    /// Number of closed bars stored in the dataset.
    pub bar_count: u64,
    /// UTC epoch milliseconds of the first bar's open time, when known.
    pub first_time_ms: Option<i64>,
    /// UTC epoch milliseconds of the last bar's open time, when known.
    pub last_time_ms: Option<i64>,
    /// UTC epoch milliseconds when the dataset was imported.
    pub imported_at_ms: i64,
    /// Free-form provenance description (for example the original file name).
    pub source: Option<String>,
    /// Optional lowercase hex SHA-256 of the dataset file.
    pub checksum_sha256: Option<String>,
}

impl Default for DatasetRecord {
    fn default() -> Self {
        Self {
            id: String::new(),
            name: String::new(),
            symbol: None,
            venue: None,
            timeframe: "1m".into(),
            path: String::new(),
            bar_count: 0,
            first_time_ms: None,
            last_time_ms: None,
            imported_at_ms: 0,
            source: None,
            checksum_sha256: None,
        }
    }
}

/// Serializes `document` into its canonical JSON value and compact JSON bytes.
///
/// The value form is what the store wraps in checksummed envelopes; the byte form is what the
/// SHA-256 checksum is computed over.
pub(crate) fn document_value_and_bytes(
    document: &WorkspaceDocument,
) -> Result<(serde_json::Value, Vec<u8>), crate::error::StorageError> {
    let value = serde_json::to_value(document)
        .map_err(|source| crate::error::StorageError::json("workspace document", source))?;
    let bytes = serde_json::to_vec(&value)
        .map_err(|source| crate::error::StorageError::json("workspace document", source))?;
    Ok((value, bytes))
}

/// Fails with [`StorageError::SizeLimit`] when a compact document exceeds `limit` bytes.
pub(crate) fn ensure_document_size(
    bytes: usize,
    limit: usize,
) -> Result<(), crate::error::StorageError> {
    if bytes > limit {
        Err(crate::error::StorageError::SizeLimit {
            what: "workspace document",
            bytes,
            limit,
        })
    } else {
        Ok(())
    }
}
