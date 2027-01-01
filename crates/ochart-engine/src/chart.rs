//! The chart state machine: panes, scales, crosshair, pointer/keyboard interaction, drawings
//! and display-list emission.
//!
//! [`Chart`] owns everything a single chart widget needs: pane models, the chart area in
//! physical pixels, the active theme, display timezone, drawing objects, selection, the active
//! drawing tool and the magnet flag. Input methods ([`Chart::pointer_down`],
//! [`Chart::pointer_move`], [`Chart::pointer_up`], [`Chart::pointer_leave`], [`Chart::wheel`])
//! update state and return a [`ChartEvent`] when the app needs to react (for example to push an
//! undo snapshot). [`Chart::build_display_list`] is pure and deterministic: it never measures
//! text and emits the same items for the same state.

use ochart_core::civil::TimeZone;
use ochart_core::{ClosedBar, FormingBar};
use ochart_render::{Color, DisplayList, Point, Rect};

use crate::PlacementMode;
use crate::drawing::{
    BRUSH_MAX_ANCHORS, BRUSH_SAMPLE_DISTANCE, DEFAULT_HIT_TOLERANCE, DataAnchor, Drawing,
    DrawingHit, DrawingId, DrawingStyle, DrawingTool, HANDLE_HIT_TOLERANCE, MagnetMode,
    PATH_MAX_ANCHORS, PlotTransform, constrain_tool_target, drag_move_anchors_with_mode,
    hit_handle, hit_test, resize_drawing_handle, resize_drawing_handle_to_anchor,
    snap_pixel_with_mode, translate_drawing,
};
use crate::drawing_catalogue::DrawingParams;
use crate::layout::{ChartLayout, MIN_PANE_HEIGHT, compute_layout, effective_price_scale};
use crate::model::{BarData, PaneId, PaneModel, PlotKind, PlotPlacement, SeriesData};
use crate::scale::{PriceScale, PriceScaleMode, TimeScale, series_bar_step_ms};
use crate::theme::{ChartTheme, ThemeKind};
use crate::watermark::Watermark;

/// Modifier keys passed to pointer and wheel methods.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct InputModifiers {
    /// Shift: constrain trendline/ray angles to 45 degrees while creating or resizing.
    pub shift: bool,
    /// Control: while held, drawing points and the crosshair price snap to the nearest OHLC of
    /// the bar under the cursor, and the wheel zooms the price axis instead of the time axis.
    pub ctrl: bool,
    /// Alt (reserved for future use).
    pub alt: bool,
}

impl InputModifiers {
    /// No modifier keys held.
    pub const NONE: Self = Self {
        shift: false,
        ctrl: false,
        alt: false,
    };

    /// Creates a modifier set.
    pub const fn new(shift: bool, ctrl: bool, alt: bool) -> Self {
        Self { shift, ctrl, alt }
    }

    /// Only Shift held.
    pub const fn shift() -> Self {
        Self::new(true, false, false)
    }

    /// Only Control held.
    pub const fn ctrl() -> Self {
        Self::new(false, true, false)
    }
}

/// Event returned by chart input methods so the app can update undo history or UI state.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChartEvent {
    /// A different pane became active; carries the new pane index.
    ActivePaneChanged(usize),
    /// The active drawing tool created a drawing; carries its new id.
    DrawingCreated(DrawingId),
    /// The drawing selection changed; `None` means nothing is selected.
    DrawingSelected(Option<DrawingId>),
    /// A drawing was moved or resized. Emitted on pointer moves that change the drawing and on
    /// pointer-up when the drag actually modified it.
    DrawingModified(DrawingId),
    /// The time or price view changed (pan, zoom, fit, splitter drag).
    ViewChanged,
}

/// Crosshair readout exposed by [`Chart::crosshair_info`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CrosshairInfo {
    /// Pane index the crosshair is over.
    pub pane: usize,
    /// Snapped bar slot index under the cursor: the nearest slot to the cursor x, clamped to
    /// `>= 0`. Slots at or beyond the series slot count are extrapolated empty slots to the
    /// right of the last candle and have no `bar`. `None` only when the pane's series has no
    /// slots.
    pub bar_index: Option<usize>,
    /// Prompt open time of the hovered slot: the bar's time for an existing slot, or the
    /// extrapolated slot time for an empty slot to the right of the last candle. Falls back to
    /// the time at the cursor x for a series with no slots.
    pub time: Option<i64>,
    /// Price at the crosshair y (nearest OHLC when effective snapping is active and the cursor
    /// slot holds an existing bar).
    pub price: f64,
    /// Bar sample for the hovered slot, if any (`None` for extrapolated empty slots).
    pub bar: Option<BarData>,
    /// True when `price` was snapped to one of the bar's open/high/low/close values.
    pub snapped_to_ohlc: bool,
}

/// One study plot value in [`LegendInfo`].
#[derive(Debug, Clone, PartialEq)]
pub struct LegendPlot {
    /// Owning study identifier.
    pub study_id: String,
    /// Plot identifier.
    pub plot_id: String,
    /// Display label.
    pub label: String,
    /// Value at the legend bar index (`None` during warmup or when no bar exists).
    pub value: Option<f64>,
    /// Plot color.
    pub color: Color,
    /// Overlay or own-pane placement.
    pub placement: PlotPlacement,
    /// Plot kind.
    pub kind: PlotKind,
}

/// Data for a pane header/legend: the hovered bar (or last bar when not hovering), its change
/// and every visible study plot value at that bar.
#[derive(Debug, Clone, PartialEq)]
pub struct LegendInfo {
    /// Pane index.
    pub pane: usize,
    /// Pane title.
    pub title: String,
    /// Series key.
    pub key: String,
    /// Bar shown in the legend (the hovered bar when an existing slot is under the crosshair on
    /// this pane; the last bar for an extrapolated empty slot or when not hovering this pane).
    pub bar: Option<BarData>,
    /// `close - open` of the legend bar.
    pub change: Option<f64>,
    /// `(close - open) / open * 100` of the legend bar.
    pub change_percent: Option<f64>,
    /// Visible study plots with their value at the legend bar.
    pub plots: Vec<LegendPlot>,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct PendingCreate {
    pub(crate) tool: DrawingTool,
    pub(crate) start: DataAnchor,
    pub(crate) current: DataAnchor,
    /// Last raw pointer pixel used to recompute `current` when the snap modifier changes.
    pub(crate) raw: Point,
    /// Whether Shift was held for the latest preview (45-degree trendline/ray constraint).
    pub(crate) shift: bool,
    /// Committed vertices for Path (all placed points) and sampled anchors for Brush. Empty for
    /// the fixed-count tools.
    pub(crate) points: Vec<DataAnchor>,
}

#[derive(Debug, Clone)]
pub(crate) struct CrosshairState {
    pub(crate) pane: usize,
    /// Raw cursor x, used only when no slot exists (an empty series).
    pub(crate) x: f32,
    pub(crate) raw: Point,
    /// Nearest bar slot (may be an extrapolated empty slot to the right of the last candle).
    pub(crate) bar_index: Option<usize>,
    /// Prompt slot time (bar time for existing slots, extrapolated slot time for empty slots).
    pub(crate) time: i64,
    pub(crate) price: f64,
    pub(crate) snapped: bool,
}

#[derive(Debug, Clone)]
enum DragState {
    Pan {
        last_x: f32,
    },
    Splitter {
        splitter: usize,
        last_y: f32,
    },
    MoveDrawing {
        id: DrawingId,
        /// Raw pointer pixel where the body drag started.
        press: Point,
        /// Latest raw pointer pixel.
        last: Point,
        /// Data-space point under the cursor at `press`; snapping lands this point on OHLC.
        grab: DataAnchor,
        /// Anchors of the drawing when the drag started (re-translated on every move and
        /// whenever the snap modifier changes).
        start_anchors: Vec<DataAnchor>,
        moved: bool,
    },
    ResizeDrawing {
        id: DrawingId,
        handle: usize,
        /// Latest raw pointer pixel.
        last: Point,
        /// Whether Shift constrained the last resize evaluation.
        shift: bool,
        moved: bool,
    },
    /// Stretch/compress the shared time scale by dragging the bottom time axis.
    TimeScale {
        /// Fixed x anchor (the press position), so dragging back to it restores the original
        /// bar width with no accumulated rounding drift.
        anchor_x: f32,
        /// Bar width at press time.
        start_bar_width: f32,
    },
    /// Stretch/compress one pane's price scale by dragging its right price axis.
    PriceScale {
        pane_index: usize,
        /// Fixed y anchor (the press position).
        anchor_y: f32,
        /// Effective scale at press time (frozen auto-scale).
        start_scale: PriceScale,
    },
}

/// Small controls shown on the time axis while stretching/compressing it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TimeAxisControl {
    /// Narrow the bars (zoom out).
    ZoomOut,
    /// Widen the bars (zoom in).
    ZoomIn,
    /// Fit the time scale to all bars.
    Reset,
    /// Scroll the visible range older (left).
    ScrollLeft,
    /// Scroll the visible range newer (right).
    ScrollRight,
}

/// Small controls drawn at the bottom of a pane's price axis (`A` auto-scale, `L` logarithmic).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PriceAxisControl {
    /// Toggle automatic price fitting (the `A` badge).
    AutoScale,
    /// Toggle logarithmic price mapping (the `L` badge).
    Logarithmic,
}

/// Captured bar-width/price-range anchor for `Lock price to bar ratio`.
#[derive(Debug, Clone, Copy)]
struct BarRatioAnchor {
    pane: usize,
    bar_width: f32,
    center: f64,
    range: f64,
}

/// Compact fingerprint of numeric chart state that affects the non-crosshair display list.
///
/// Used by [`Chart::display_list_for_frame`] to avoid rebuilding candles when only the
/// crosshair moves. Two independent FNV-1a streams make collisions negligible while keeping
/// the check allocation-free and independent of the visible bar count. Theme, drawings,
/// watermark, countdown, timezone and pending preview are compared exactly in
/// [`BaseDisplayCache`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct BaseDisplayKey(u64, u64);

impl BaseDisplayKey {
    fn new() -> Self {
        Self(0xcbf2_9ce4_8422_2325, 0x8422_2325_cbf2_9ce4)
    }

    fn string(&mut self, text: &str) {
        self.bytes(text.as_bytes());
        self.u64(0xff);
    }

    fn bytes(&mut self, bytes: &[u8]) {
        for byte in bytes {
            self.0 = (self.0 ^ u64::from(*byte)).wrapping_mul(0x100_0000_01b3);
            self.1 = (self.1 ^ u64::from(*byte).rotate_left(17)).wrapping_mul(0x100_0000_01b3);
        }
    }

    fn u64(&mut self, value: u64) {
        self.0 = (self.0 ^ value).wrapping_mul(0x100_0000_01b3);
        self.1 = (self.1 ^ value.rotate_left(31)).wrapping_mul(0x100_0000_01b3);
    }

    fn f64(&mut self, value: f64) {
        self.u64(value.to_bits());
    }

    fn f32(&mut self, value: f32) {
        self.u64(u64::from(value.to_bits()));
    }

    fn of(chart: &Chart) -> Self {
        let mut key = Self::new();
        key.f32(chart.area.x);
        key.f32(chart.area.y);
        key.f32(chart.area.w);
        key.f32(chart.area.h);
        key.u64(chart.active_pane as u64);
        key.u64(u64::from(chart.time_axis_controls));
        key.u64(u64::from(chart.price_scale_on_left));
        key.u64(u64::from(chart.price_bar_ratio_lock));
        for pane in &chart.panes {
            key.string(&pane.title);
            key.f32(pane.height_weight);
            key.f32(pane.time_scale.bar_width);
            key.f32(pane.time_scale.right_offset);
            key.u64(u64::from(pane.price_scale.auto));
            key.f64(pane.price_scale.min);
            key.f64(pane.price_scale.max);
            key.u64(u64::from(pane.price_scale.log));
            key.u64(u64::from(pane.price_scale.invert));
            key.u64(pane.price_scale.mode as u64);
            key.f64(f64::from(pane.price_scale.padding));
            let series = &pane.series;
            key.string(&series.key);
            key.u64(series.kind as u64);
            key.u64(u64::from(series.visible));
            key.u64(u64::from(series.show_volume));
            key.u64(u64::from(series.irregular_time));
            if let Some(color) = series.color {
                key.u64(
                    u64::from(color.r) << 24
                        | u64::from(color.g) << 16
                        | u64::from(color.b) << 8
                        | u64::from(color.a),
                );
            }
            key.u64(series.bars.len() as u64);
            key.u64(series.revision);
            if let Some(forming) = &series.forming {
                key.f64(forming.time() as f64);
                key.f64(forming.open());
                key.f64(forming.high());
                key.f64(forming.low());
                key.f64(forming.close());
                key.f64(forming.volume());
            }
            if let Some(last) = series.last_sample() {
                key.f64(last.time as f64);
                key.f64(last.open);
                key.f64(last.high);
                key.f64(last.low);
                key.f64(last.close);
                key.f64(last.volume);
                key.u64(u64::from(last.forming));
            }
            key.u64(pane.studies.len() as u64);
            for study in &pane.studies {
                key.string(&study.study_id);
                key.string(&study.plot_id);
                key.string(&study.label);
                key.u64(study.placement as u64);
                key.u64(study.kind as u64);
                key.u64(
                    u64::from(study.color.r) << 24
                        | u64::from(study.color.g) << 16
                        | u64::from(study.color.b) << 8
                        | u64::from(study.color.a),
                );
                key.u64(u64::from(study.visible));
                key.u64(study.values.len() as u64);
                for value in &study.values {
                    key.u64(value.to_bits());
                }
            }
        }
        key
    }
}

/// Cached non-crosshair display list for [`Chart::display_list_for_frame`].
#[derive(Debug, Clone)]
struct BaseDisplayCache {
    key: BaseDisplayKey,
    list: DisplayList,
    theme: ChartTheme,
    timezone: String,
    watermark: Option<Watermark>,
    history_start: Option<HistoryStart>,
    countdown: Option<i64>,
    drawings: Vec<Drawing>,
    pending: Option<PendingCreate>,
    selection: Option<DrawingId>,
}

impl BaseDisplayCache {
    fn matches(&self, chart: &Chart, key: BaseDisplayKey) -> bool {
        self.key == key
            && self.theme == chart.theme
            && self.timezone == chart.timezone
            && self.watermark == chart.watermark
            && self.history_start == chart.history_start
            && self.countdown == chart.countdown
            && self.drawings == chart.drawings
            && self.pending == chart.pending
            && self.selection == chart.selection
    }

    fn capture(chart: &Chart, key: BaseDisplayKey, list: DisplayList) -> Self {
        Self {
            key,
            list,
            theme: chart.theme.clone(),
            timezone: chart.timezone.clone(),
            watermark: chart.watermark.clone(),
            history_start: chart.history_start.clone(),
            countdown: chart.countdown,
            drawings: chart.drawings.clone(),
            pending: chart.pending.clone(),
            selection: chart.selection,
        }
    }
}
/// Marker drawn in the primary pane where loaded history begins (for example the first
/// trade of a tick chart or the oldest fetched bar of a live series).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HistoryStart {
    /// UTC epoch milliseconds of the first loaded bar or trade.
    pub time: i64,
    /// Short tag label, for example "History begins".
    pub label: String,
    /// Optional second line shown under the label (for example the UTC start time).
    pub detail: Option<String>,
}

impl HistoryStart {
    /// Creates a history-start marker at `time` with `label`.
    pub fn new(time: i64, label: impl Into<String>) -> Self {
        Self {
            time,
            label: label.into(),
            detail: None,
        }
    }

    /// Sets the optional detail line shown under the label.
    pub fn with_detail(mut self, detail: impl Into<String>) -> Self {
        self.detail = Some(detail.into());
        self
    }
}
/// Interactive chart state.
///
/// The public fields mirror the model the app reads and edits directly (`panes`, `area`,
/// `theme`, `drawings`, `selection`, `drawing_tool`, `magnet`, `timezone`, `sync_time`). After
/// replacing bar data in a pane call [`Chart::refresh_scales`] (or just rebuild; auto scales are
/// also fitted during layout) so stored auto bounds and the splitter layout stay current.
#[derive(Debug, Clone)]
pub struct Chart {
    /// Panes from top to bottom.
    pub panes: Vec<PaneModel>,
    /// Index of the active pane in `panes` (clamped when panes change).
    pub active_pane: usize,
    /// Chart widget bounds in physical pixels (window coordinates).
    pub area: Rect,
    /// Active theme.
    pub theme: ChartTheme,
    /// Drawing objects in z-order: later entries are drawn on top and hit-tested first.
    pub drawings: Vec<Drawing>,
    /// Selected drawing id, if any.
    pub selection: Option<DrawingId>,
    /// Active drawing tool ([`DrawingTool::Select`] pans and selects).
    pub drawing_tool: DrawingTool,
    /// When true, drawing anchors and the crosshair price snap to bar OHLC values.
    /// Kept in sync with [`Chart::magnet_mode`] for bool callers.
    pub magnet: bool,
    /// Persistent magnet sensitivity (`Off`, `Weak` or `Strong`), synced with `magnet`.
    pub magnet_mode: MagnetMode,
    /// True while the bottom time-axis `- / + / reset` controls are visible (during/after a
    /// time-axis stretch/compress drag).
    pub time_axis_controls: bool,
    /// When true, the price-axis column sits on the left of the plot (P1-10).
    pub price_scale_on_left: bool,
    /// When true, the locked pane's manual price range tracks its bar width (P1-10).
    pub price_bar_ratio_lock: bool,
    bar_ratio_anchor: Option<BarRatioAnchor>,
    /// When true (the platform snap modifier - Ctrl, or Cmd on macOS - is held), drawing points
    /// and the crosshair price snap to the nearest OHLC of the bar under the cursor while the
    /// modifier is held. Change it through [`Chart::set_snap_modifier`] so the active point is
    /// re-evaluated immediately. Holding Ctrl temporarily engages [`MagnetMode::Strong`] on top
    /// of the persistent [`MagnetMode`] (`Off`, `Weak` or `Strong`).
    snap_modifier: bool,
    /// Display timezone name (view-only). Must be a bundled zone; unknown names fall back to UTC.
    pub timezone: String,
    /// When true (default), pan/zoom applies to every pane's time scale and new panes copy the
    /// primary pane's time scale.
    pub sync_time: bool,
    /// Optional watermark drawn centered in the primary pane's plot behind the grid and series.
    pub watermark: Option<Watermark>,
    /// Remaining milliseconds until the current candle closes, supplied by the app clock.
    ///
    /// The engine never reads a clock: the app sets this every frame (already adjusted for the
    /// data source's server clock). Rendered beneath the last-price tag on the price axis while
    /// the last-price label is visible.
    pub countdown: Option<i64>,
    /// Optional dashed boundary and tag in the primary pane marking where loaded history
    /// begins. The app sets this from the pane's history-start state each frame.
    pub history_start: Option<HistoryStart>,
    pub(crate) crosshair: Option<CrosshairState>,
    pub(crate) pending: Option<PendingCreate>,
    drag: Option<DragState>,
    next_drawing_id: u64,
    base_display_cache: Option<BaseDisplayCache>,
}

impl Chart {
    /// Creates a single-pane chart with the dark theme, UTC display timezone and `Select` tool.
    pub fn new(area: Rect, series: SeriesData) -> Self {
        let title = series.key.clone();
        let pane = PaneModel::new(PaneId(1), title, series);
        Self::with_panes(area, ChartTheme::default(), vec![pane])
    }

    /// Creates a chart from existing panes. When `panes` is non-empty every pane's time scale is
    /// synchronized to the first pane's scale. Zero panes are allowed (an empty chart renders a
    /// background and empty time axis).
    pub fn with_panes(mut area: Rect, theme: ChartTheme, mut panes: Vec<PaneModel>) -> Self {
        if !area.w.is_finite() || area.w < 0.0 {
            area.w = 0.0;
        }
        if !area.h.is_finite() || area.h < 0.0 {
            area.h = 0.0;
        }
        if !area.x.is_finite() {
            area.x = 0.0;
        }
        if !area.y.is_finite() {
            area.y = 0.0;
        }
        if let Some(first) = panes.first() {
            let scale = first.time_scale;
            for pane in &mut panes {
                pane.time_scale = scale;
            }
        }
        Self {
            panes,
            active_pane: 0,
            area,
            theme,
            drawings: Vec::new(),
            selection: None,
            drawing_tool: DrawingTool::Select,
            magnet: false,
            magnet_mode: MagnetMode::Off,
            time_axis_controls: false,
            price_scale_on_left: false,
            price_bar_ratio_lock: false,
            bar_ratio_anchor: None,
            snap_modifier: false,
            timezone: String::from("UTC"),
            sync_time: true,
            watermark: None,
            countdown: None,
            history_start: None,
            crosshair: None,
            pending: None,
            drag: None,
            next_drawing_id: 1,
            base_display_cache: None,
        }
    }

    /// Creates an empty chart with the given theme and no panes.
    pub fn empty(area: Rect, theme: ChartTheme) -> Self {
        Self::with_panes(area, theme, Vec::new())
    }

    /// Returns the chart with a new area (builder style, chainable).
    pub fn with_area(mut self, area: Rect) -> Self {
        self.area = area;
        self
    }

    /// Returns the chart with a replaced theme (builder style, chainable).
    pub fn with_theme(mut self, theme: ChartTheme) -> Self {
        self.theme = theme;
        self
    }

    /// Sets or clears the primary-pane history-start marker (builder style, chainable).
    pub fn with_history_start(mut self, marker: Option<HistoryStart>) -> Self {
        self.history_start = marker;
        self
    }

    /// Sets or clears the primary-pane history-start marker.
    pub fn set_history_start(&mut self, marker: Option<HistoryStart>) {
        self.history_start = marker;
    }

    /// Sets the chart bounds in window pixels.
    pub fn set_area(&mut self, area: Rect) {
        if area.x.is_finite() && area.y.is_finite() && area.w.is_finite() && area.h.is_finite() {
            self.area = Rect::new(area.x, area.y, area.w.max(0.0), area.h.max(0.0));
        }
    }

    /// Resizes the chart to `width x height` keeping the origin of `area`.
    pub fn resize(&mut self, width: f32, height: f32) {
        if width.is_finite() && height.is_finite() {
            self.area.w = width.max(0.0);
            self.area.h = height.max(0.0);
        }
    }

    /// Switches to a built-in theme.
    pub fn set_theme(&mut self, theme: ChartTheme) {
        self.theme = theme;
    }

    /// Applies a theme by kind.
    pub fn set_theme_kind(&mut self, kind: ThemeKind) {
        self.theme = kind.theme();
    }

    /// Sets the display timezone if `name` is bundled; returns `false` and keeps the current
    /// timezone otherwise.
    pub fn set_timezone(&mut self, name: &str) -> bool {
        if TimeZone::bundled(name).is_some() {
            self.timezone = String::from(name);
            true
        } else {
            false
        }
    }

    /// Resolved display timezone (falls back to UTC for unknown names).
    pub fn resolved_timezone(&self) -> &'static TimeZone {
        TimeZone::bundled(&self.timezone).unwrap_or_else(|| TimeZone::utc())
    }

    /// Adds a pane at the bottom of the chart, copying the primary pane's time scale.
    pub fn add_pane(&mut self, mut pane: PaneModel) {
        if let Some(first) = self.panes.first() {
            pane.time_scale = first.time_scale;
        }
        self.panes.push(pane);
    }

    /// Removes a pane by index, returning it. Keeps `active_pane` and selection consistent.
    pub fn remove_pane(&mut self, index: usize) -> Option<PaneModel> {
        if index >= self.panes.len() {
            return None;
        }
        let removed = self.panes.remove(index);
        if self.panes.is_empty() {
            self.active_pane = 0;
        } else if self.active_pane >= self.panes.len() {
            self.active_pane = self.panes.len() - 1;
        } else if index < self.active_pane {
            self.active_pane -= 1;
        }
        self.crosshair = None;
        self.drag = None;
        Some(removed)
    }

    /// Primary pane (index 0).
    pub fn pane(&self, index: usize) -> Option<&PaneModel> {
        self.panes.get(index)
    }

    /// Mutable access to a pane.
    pub fn pane_mut(&mut self, index: usize) -> Option<&mut PaneModel> {
        self.panes.get_mut(index)
    }

    /// Active pane clamped to the pane list.
    pub fn active_pane_index(&self) -> Option<usize> {
        if self.panes.is_empty() {
            None
        } else {
            Some(self.active_pane.min(self.panes.len() - 1))
        }
    }

    /// Moves the active pane by `delta` panes (clamped).
    pub fn cycle_active_pane(&mut self, delta: i32) {
        if self.panes.is_empty() {
            self.active_pane = 0;
            return;
        }
        let last = (self.panes.len() - 1) as i32;
        let next = (self.active_pane as i32 + delta).clamp(0, last);
        self.active_pane = next as usize;
    }

    /// Computes the current pane/plot/axis/splitter layout for the chart area.
    pub fn layout(&self) -> ChartLayout {
        compute_layout(self)
    }

    /// Builds a frame display list, reusing the cached non-crosshair items when only the
    /// crosshair moved. Returns the same items as [`Chart::build_display_list`], without
    /// rebuilding candles, grid or study plots on crosshair hover.
    pub fn display_list_for_frame(&mut self) -> DisplayList {
        let key = BaseDisplayKey::of(self);
        let cached = self
            .base_display_cache
            .as_ref()
            .filter(|cache| cache.matches(self, key))
            .map(|cache| cache.list.clone());
        let mut list = match cached {
            Some(list) => list,
            None => {
                let base = self.build_base_display_list();
                self.base_display_cache = Some(BaseDisplayCache::capture(self, key, base.clone()));
                base
            }
        };
        list.items.extend(self.build_crosshair_overlay().items);
        list.items.extend(self.build_chrome_display_list().items);
        list
    }

    /// Pane whose full bounds contain `pixel`.
    pub fn pane_at(&self, pixel: Point) -> Option<usize> {
        compute_layout(self).pane_at(pixel)
    }

    /// Splitter index under `pixel` (tolerance 3 px by default).
    pub fn splitter_at(&self, pixel: Point) -> Option<usize> {
        compute_layout(self).splitter_at(pixel, 3.0)
    }

    /// Main plot rectangle of a pane.
    pub fn plot_rect(&self, pane_index: usize) -> Option<Rect> {
        compute_layout(self).plot_rect(pane_index)
    }

    /// Recomputes stored auto price bounds from the currently visible data. Manual scales are
    /// left untouched.
    pub fn refresh_scales(&mut self) {
        // Re-enabling auto-scale (including from the app via `enable_auto`) releases the lock.
        if self.price_bar_ratio_lock
            && self.bar_ratio_anchor.is_some_and(|anchor| {
                self.panes
                    .get(anchor.pane)
                    .is_some_and(|p| p.price_scale.auto)
            })
        {
            self.release_bar_ratio_lock();
        }
        // `Lock price to bar ratio` keeps price pixels per bar-width pixel constant: when the
        // time scale zooms, scale the frozen manual range around its captured midpoint.
        if self.price_bar_ratio_lock
            && let Some(anchor) = self.bar_ratio_anchor
            && anchor.bar_width > 0.0
            && let Some(pane) = self.panes.get_mut(anchor.pane)
        {
            let width = pane.time_scale.safe_bar_width();
            if (width - anchor.bar_width).abs() > 1e-4 {
                let ratio = f64::from(width) / f64::from(anchor.bar_width);
                let half = anchor.range * 0.5 * ratio;
                let min = anchor.center - half;
                let max = anchor.center + half;
                if min.is_finite() && max.is_finite() && max > min {
                    pane.price_scale.set_manual(min, max);
                }
            }
        }
        let layout = compute_layout(self);
        for (index, pane_layout) in layout.plots.iter().enumerate() {
            if let Some(pane) = self.panes.get_mut(index)
                && pane.price_scale.auto
            {
                let fitted = effective_price_scale(pane, pane_layout.main_plot);
                pane.price_scale.min = fitted.min;
                pane.price_scale.max = fitted.max;
            }
        }
        // Visible scales and in-place history replacements can change candles, grid and
        // price-axis labels; never reuse the cached base display list after a refresh.
        self.invalidate_display_cache();
    }

    /// Invalidates the cached non-crosshair display list.
    ///
    /// Call after mutating public engine fields in place (for example `series.bars`) when the
    /// mutation does not go through a revision-bumping `SeriesData` method or `refresh_scales`.
    pub fn invalidate_display_cache(&mut self) {
        self.base_display_cache = None;
    }

    /// Applies a coalesced live update batch to pane `pane_index`'s main series in place.
    ///
    /// Appends each closed bar strictly newer than the history in place through
    /// [`SeriesData::push_closed`] (no history clone and no `SeriesData` rebuild), sets the
    /// pane's forming bar to `forming`, and refreshes auto price scales once for the whole
    /// batch. Returns the number of closed bars appended (0 when the pane does not exist or
    /// every bar was not newer than the existing history).
    pub fn append_live_bars(
        &mut self,
        pane_index: usize,
        closed: &[ClosedBar],
        forming: Option<FormingBar>,
    ) -> usize {
        let Some(pane) = self.panes.get_mut(pane_index) else {
            return 0;
        };
        let added = pane.series.extend_closed(closed);
        pane.series.set_forming(forming);
        self.refresh_scales();
        added
    }

    /// Builds the pixel/data transform for a pane's main plot using its effective price scale.
    pub fn transform(&self, pane_index: usize) -> Option<PlotTransform> {
        let layout = compute_layout(self);
        let pane = self.panes.get(pane_index)?;
        let plot = layout.plots.get(pane_index)?.main_plot;
        let scale = effective_price_scale(pane, plot);
        Some(PlotTransform::new(
            plot,
            pane.time_scale,
            scale,
            &pane.series,
        ))
    }

    /// Converts a data point in a pane to a pixel position.
    pub fn data_to_pixel(&self, pane_index: usize, time: i64, price: f64) -> Option<Point> {
        let tf = self.transform(pane_index)?;
        Some(tf.anchor_to_point(&DataAnchor::new(time, price)))
    }

    /// Converts a pixel in a pane's main plot to a data anchor.
    pub fn pixel_to_data(&self, pane_index: usize, pixel: Point) -> Option<DataAnchor> {
        let tf = self.transform(pane_index)?;
        Some(tf.point_to_anchor(pixel))
    }

    /// Fits every pane's time scale to its full series and restores the default right margin.
    pub fn fit_time_all(&mut self) {
        let layout = compute_layout(self);
        for (index, pane_layout) in layout.plots.iter().enumerate() {
            if let Some(pane) = self.panes.get_mut(index) {
                let total = pane.series.total_slots();
                pane.time_scale.fit_all(pane_layout.main_plot.w, total);
            }
        }
        if self.sync_time
            && let Some(first) = self.panes.first()
        {
            let scale = first.time_scale;
            for pane in &mut self.panes {
                pane.time_scale = scale;
            }
        }
        self.refresh_scales();
    }

    /// Resets time scales to fit all bars and re-enables automatic price scales.
    pub fn reset_view(&mut self) {
        self.fit_time_all();
        for pane in &mut self.panes {
            pane.price_scale.auto = true;
            pane.price_scale.set_invert(false);
            pane.price_scale.set_mode(PriceScaleMode::Regular);
        }
        self.time_axis_controls = false;
        self.price_bar_ratio_lock = false;
        self.bar_ratio_anchor = None;
        self.refresh_scales();
    }

    /// Jumps to the oldest bar by placing it at the left edge of the plot.
    pub fn jump_to_first(&mut self) -> bool {
        let layout = compute_layout(self);
        let active = self.active_pane.min(self.panes.len().saturating_sub(1));
        let mut changed = false;
        for (index, pane) in self.panes.iter_mut().enumerate() {
            if !self.sync_time && index != active {
                continue;
            }
            if let Some(plot) = layout.plots.get(index) {
                let total = pane.series.total_slots();
                let visible = pane.time_scale.visible_bars(plot.main_plot.w);
                let first = if total as f32 >= visible {
                    visible - total as f32
                } else {
                    -(total.saturating_sub(1) as f32)
                };
                changed |= pane
                    .time_scale
                    .set_right_offset(first, plot.main_plot.w, total);
            }
        }
        changed
    }

    /// Jumps to the newest bar, restoring the default right margin.
    pub fn jump_to_last(&mut self) -> bool {
        let layout = compute_layout(self);
        let active = self.active_pane.min(self.panes.len().saturating_sub(1));
        let mut changed = false;
        for (index, pane) in self.panes.iter_mut().enumerate() {
            if !self.sync_time && index != active {
                continue;
            }
            if let Some(plot) = layout.plots.get(index) {
                changed |= pane.time_scale.set_right_offset(
                    TimeScale::DEFAULT_RIGHT_OFFSET,
                    plot.main_plot.w,
                    pane.series.total_slots(),
                );
            }
        }
        changed
    }

    /// Toggles automatic price fitting on `pane_index`.
    ///
    /// Freezing captures the currently effective scale (including visible overlay studies) so
    /// there is no visual jump; re-enabling fits the visible bars on the next layout.
    /// Returns the new auto-scale state (`None` when the pane does not exist).
    pub fn toggle_auto_scale(&mut self, pane_index: usize) -> Option<bool> {
        let layout = compute_layout(self);
        let plot = layout.plots.get(pane_index)?.main_plot;
        let pane = self.panes.get_mut(pane_index)?;
        if pane.price_scale.auto {
            pane.price_scale = effective_price_scale(pane, plot);
            pane.price_scale.auto = false;
            Some(false)
        } else {
            pane.price_scale.enable_auto();
            self.release_bar_ratio_lock();
            self.refresh_scales();
            Some(true)
        }
    }

    /// Toggles logarithmic price mapping on `pane_index`, returning the new state.
    pub fn toggle_log_scale(&mut self, pane_index: usize) -> Option<bool> {
        let pane = self.panes.get_mut(pane_index)?;
        let next = pane.price_scale.mode != PriceScaleMode::Logarithmic;
        pane.price_scale.set_mode(if next {
            PriceScaleMode::Logarithmic
        } else {
            PriceScaleMode::Regular
        });
        self.refresh_scales();
        Some(next)
    }

    /// Toggles the inverted price mapping on `pane_index`, returning the new state.
    pub fn toggle_invert_scale(&mut self, pane_index: usize) -> Option<bool> {
        let pane = self.panes.get_mut(pane_index)?;
        let next = !pane.price_scale.invert;
        pane.price_scale.set_invert(next);
        Some(next)
    }

    /// Sets the display mode of `pane_index`'s price scale.
    pub fn set_price_scale_mode(&mut self, pane_index: usize, mode: PriceScaleMode) -> bool {
        let Some(pane) = self.panes.get_mut(pane_index) else {
            return false;
        };
        pane.price_scale.set_mode(mode);
        self.refresh_scales();
        true
    }

    /// Releases the bar-ratio lock when a manual price zoom or auto-scale re-enables takes over.
    fn release_bar_ratio_lock(&mut self) {
        self.price_bar_ratio_lock = false;
        self.bar_ratio_anchor = None;
    }

    /// Locks `pane_index`'s manual price range to its bar width (P1-10).
    ///
    /// Captures the currently effective price scale (freezing auto-fit) and its bar width;
    /// [`Chart::refresh_scales`] then scales the range proportionally whenever the time scale
    /// zooms, keeping the price-to-bar-width ratio constant. Returns the new lock state.
    pub fn toggle_price_bar_ratio_lock(&mut self, pane_index: usize) -> Option<bool> {
        if self.price_bar_ratio_lock {
            self.price_bar_ratio_lock = false;
            self.bar_ratio_anchor = None;
            return Some(false);
        }
        let layout = compute_layout(self);
        let plot = layout.plots.get(pane_index)?.main_plot;
        let pane = self.panes.get_mut(pane_index)?;
        let scale = effective_price_scale(pane, plot);
        let (min, max) = scale.sanitized();
        if !min.is_finite() || !max.is_finite() || max <= min {
            return None;
        }
        let bar_width = pane.time_scale.safe_bar_width();
        pane.price_scale = scale;
        pane.price_scale.auto = false;
        self.bar_ratio_anchor = Some(BarRatioAnchor {
            pane: pane_index,
            bar_width,
            center: (min + max) * 0.5,
            range: max - min,
        });
        self.price_bar_ratio_lock = true;
        self.refresh_scales();
        Some(true)
    }

    /// Moves the price-axis column to the left (`true`) or back to the right (`false`).
    pub fn set_price_scale_on_left(&mut self, on_left: bool) {
        if self.price_scale_on_left != on_left {
            self.price_scale_on_left = on_left;
            self.invalidate_display_cache();
        }
    }

    /// Rectangles, actions and active states of the `A` and `L` price-axis badges.
    ///
    /// Every pane with a visible price-axis column exposes two small badges at its bottom;
    /// the third tuple element reports whether the corresponding scale mode is active.
    pub fn price_axis_control_rects(&self) -> Vec<(Rect, PriceAxisControl, bool)> {
        let layout = compute_layout(self);
        let mut rects = Vec::with_capacity(layout.plots.len() * 2);
        for (index, plot) in layout.plots.iter().enumerate() {
            let axis = plot.price_axis;
            if !axis.is_finite_non_empty() || axis.w < 30.0 || axis.h < 24.0 {
                continue;
            }
            let Some(pane) = self.panes.get(index) else {
                continue;
            };
            let size = (axis.w - 6.0).clamp(12.0, 18.0).min(axis.h - 4.0);
            if size < 12.0 {
                continue;
            }
            let right = axis.right() - 3.0;
            let y = axis.bottom() - size - 3.0;
            let l_rect = Rect::new(right - size, y, size, size);
            let a_rect = Rect::new(l_rect.x - 3.0 - size, y, size, size);
            rects.push((a_rect, PriceAxisControl::AutoScale, pane.price_scale.auto));
            rects.push((
                l_rect,
                PriceAxisControl::Logarithmic,
                pane.price_scale.mode == PriceScaleMode::Logarithmic,
            ));
        }
        rects
    }

    /// Price-axis badge under `pixel`, if any.
    pub fn price_axis_control_at(&self, pixel: Point) -> Option<PriceAxisControl> {
        self.price_axis_control_rects()
            .into_iter()
            .find(|(rect, _, _)| rect.contains(pixel.x, pixel.y))
            .map(|(_, control, _)| control)
    }

    /// Rectangles and actions of the bottom time-axis `- / + / reset / < / >` controls.
    ///
    /// Empty when [`Chart::time_axis_controls`] is false or the time axis is hidden.
    pub fn time_axis_control_rects(&self) -> Vec<(Rect, TimeAxisControl)> {
        if !self.time_axis_controls {
            return Vec::new();
        }
        let axis = self.layout().time_axis;
        if !axis.is_finite_non_empty() || axis.w < 140.0 {
            return Vec::new();
        }
        let size = (axis.h - 4.0).max(10.0).min(axis.w / 7.0).min(22.0);
        let gap = 4.0;
        let mut right = axis.right() - 4.0;
        let mut rects = Vec::with_capacity(5);
        for (control, label_width) in [
            (TimeAxisControl::Reset, size * 1.6),
            (TimeAxisControl::ZoomIn, size),
            (TimeAxisControl::ZoomOut, size),
            (TimeAxisControl::ScrollRight, size),
            (TimeAxisControl::ScrollLeft, size),
        ] {
            let x = right - label_width;
            rects.push((Rect::new(x, axis.y + 2.0, label_width, size), control));
            right = x - gap;
        }
        rects.reverse();
        rects
    }

    /// Time-axis control under `pixel`, if the controls are visible.
    pub fn time_axis_control_at(&self, pixel: Point) -> Option<TimeAxisControl> {
        self.time_axis_control_rects()
            .into_iter()
            .find(|(rect, _)| rect.contains(pixel.x, pixel.y))
            .map(|(_, control)| control)
    }

    /// Pans the time axis by a pixel delta (positive = drag content right / older bars).
    ///
    /// Applies to every pane when `sync_time` is true, otherwise only to the active pane.
    pub fn pan_by_pixels(&mut self, delta_x: f32) -> bool {
        if !delta_x.is_finite() || delta_x == 0.0 || self.panes.is_empty() {
            return false;
        }
        let layout = compute_layout(self);
        let active = self.active_pane.min(self.panes.len() - 1);
        let mut changed = false;
        for (index, pane) in self.panes.iter_mut().enumerate() {
            if !self.sync_time && index != active {
                continue;
            }
            if let Some(pane_layout) = layout.plots.get(index) {
                let total = pane.series.total_slots();
                changed |= pane
                    .time_scale
                    .pan_pixels(delta_x, pane_layout.main_plot.w, total);
            }
        }
        changed
    }

    /// Pans by bar slots: positive `delta_bars` moves forward toward newer bars.
    pub fn pan_by_bars(&mut self, delta_bars: f32) -> bool {
        if !delta_bars.is_finite() || delta_bars == 0.0 || self.panes.is_empty() {
            return false;
        }
        let layout = compute_layout(self);
        let active = self.active_pane.min(self.panes.len() - 1);
        let mut changed = false;
        for (index, pane) in self.panes.iter_mut().enumerate() {
            if !self.sync_time && index != active {
                continue;
            }
            if let Some(pane_layout) = layout.plots.get(index) {
                let total = pane.series.total_slots();
                changed |= pane
                    .time_scale
                    .pan_bars(delta_bars, pane_layout.main_plot.w, total);
            }
        }
        changed
    }

    fn zoom_time_at(
        &mut self,
        anchor_x: f32,
        factor: f32,
        layout: &ChartLayout,
        pane_index: usize,
    ) -> bool {
        let Some(plot) = layout.plots.get(pane_index).map(|plot| plot.main_plot) else {
            return false;
        };
        let clamped_x = anchor_x.clamp(plot.x, plot.right());
        let active = self.active_pane.min(self.panes.len().saturating_sub(1));
        let mut changed = false;
        for (index, pane) in self.panes.iter_mut().enumerate() {
            if !self.sync_time && index != pane_index && index != active {
                continue;
            }
            if !self.sync_time && index != pane_index {
                continue;
            }
            if let Some(pane_layout) = layout.plots.get(index) {
                let total = pane.series.total_slots();
                let plot = pane_layout.main_plot;
                changed |= pane
                    .time_scale
                    .zoom_at(clamped_x, factor, plot.x, plot.w, total);
            }
        }
        if changed {
            // Interactive zoom (wheel, Ctrl+Arrows, `-`/`+`, time-axis drag) goes through
            // `zoom_time_at`; recompute auto scales and apply `Lock price to bar ratio` there.
            self.refresh_scales();
        }
        changed
    }

    /// Zooms the time axis around the center of the active pane.
    ///
    /// `factor > 1` zooms in (wider bars), `factor < 1` zooms out. Returns `true` when the bar
    /// width changed.
    pub fn zoom_by(&mut self, factor: f32) -> bool {
        if !factor.is_finite() || factor <= 0.0 || self.panes.is_empty() {
            return false;
        }
        let layout = compute_layout(self);
        let pane_index = self.active_pane.min(self.panes.len() - 1);
        let Some(plot) = layout.plots.get(pane_index).map(|plot| plot.main_plot) else {
            return false;
        };
        let center = plot.x + plot.w * 0.5;
        self.zoom_time_at(center, factor, &layout, pane_index)
    }

    /// Keyboard zoom-in helper (25% wider bars).
    pub fn zoom_in(&mut self) -> bool {
        self.zoom_by(1.25)
    }

    /// Keyboard zoom-out helper (20% narrower bars).
    pub fn zoom_out(&mut self) -> bool {
        self.zoom_by(0.8)
    }

    /// Handles a mouse wheel event at `pixel`.
    ///
    /// With no modifiers the time axis zooms around the cursor (`delta_y / 100` notches, 10% per
    /// notch, clamped to ±5 notches) so the bar under the cursor stays under it. With `ctrl` the
    /// price axis of the pane under the cursor zooms around the cursor y (switching that pane to
    /// a manual price scale). Returns [`ChartEvent::ViewChanged`] when something changed.
    pub fn wheel(
        &mut self,
        pixel: Point,
        delta_y: f32,
        modifiers: InputModifiers,
    ) -> Option<ChartEvent> {
        if !pixel.is_finite() || !delta_y.is_finite() || delta_y == 0.0 || self.panes.is_empty() {
            return None;
        }
        let layout = compute_layout(self);
        let pane_index = layout.pane_at(pixel)?;
        let plot = layout.plots.get(pane_index)?.main_plot;
        let notches = (delta_y / 100.0).clamp(-5.0, 5.0);
        if notches == 0.0 {
            return None;
        }
        let factor = 1.1f32.powf(notches);
        if modifiers.ctrl {
            if pixel.y < plot.y || pixel.y > plot.bottom() {
                return None;
            }
            let mut scale = effective_price_scale(self.panes.get(pane_index)?, plot);
            if scale.zoom_at(pixel.y, factor, plot.y, plot.h) {
                scale.auto = false;
                self.release_bar_ratio_lock();
                self.panes[pane_index].price_scale = scale;
                return Some(ChartEvent::ViewChanged);
            }
            return None;
        }
        if modifiers.shift {
            // Shift + wheel pans horizontally (positive delta = older bars).
            return self
                .pan_by_pixels(notches * 24.0)
                .then_some(ChartEvent::ViewChanged);
        }
        let anchor_x = pixel.x.clamp(plot.x, plot.right());
        if self.zoom_time_at(anchor_x, factor, &layout, pane_index) {
            Some(ChartEvent::ViewChanged)
        } else {
            None
        }
    }

    fn drag_splitter(&mut self, splitter: usize, dy: f32) {
        if !dy.is_finite() || dy == 0.0 || splitter + 1 >= self.panes.len() {
            return;
        }
        let layout = compute_layout(self);
        let (Some(upper), Some(lower)) =
            (layout.plots.get(splitter), layout.plots.get(splitter + 1))
        else {
            return;
        };
        let upper_height = upper.bounds.h;
        let lower_height = lower.bounds.h;
        let total_height = upper_height + lower_height;
        if total_height <= 0.0 {
            return;
        }
        let minimum = MIN_PANE_HEIGHT.min(total_height * 0.5);
        let new_upper = (upper_height + dy).clamp(minimum, total_height - minimum);
        if (new_upper - upper_height).abs() < 1e-4 {
            return;
        }
        let upper_weight = sanitize_weight(self.panes[splitter].height_weight);
        let lower_weight = sanitize_weight(self.panes[splitter + 1].height_weight);
        let weight_sum = upper_weight + lower_weight;
        let new_upper_weight = (new_upper / total_height) * weight_sum;
        self.panes[splitter].height_weight = new_upper_weight.max(0.001);
        self.panes[splitter + 1].height_weight = (weight_sum - new_upper_weight).max(0.001);
    }

    /// Effective magnet mode for a pointer event: persistent mode, or `Strong` while the snap
    /// modifier (Ctrl) is held. Releasing Ctrl immediately restores the persistent mode.
    fn effective_snap_mode(&self, modifiers: InputModifiers) -> MagnetMode {
        if modifiers.ctrl || self.snap_modifier {
            MagnetMode::Strong
        } else {
            self.magnet_mode
        }
    }

    /// Updates crosshair state for a raw hover pixel using the shared [`snap_pixel`] path.
    fn hover_update(&mut self, pixel: Point, modifiers: InputModifiers) {
        if !pixel.is_finite() || self.panes.is_empty() {
            self.crosshair = None;
            return;
        }
        let layout = compute_layout(self);
        let Some(pane_index) = layout.main_plot_at(pixel) else {
            self.crosshair = None;
            return;
        };
        let Some(plot) = layout.plots.get(pane_index).map(|plot| plot.main_plot) else {
            self.crosshair = None;
            return;
        };
        let pane = &self.panes[pane_index];
        let scale = effective_price_scale(pane, plot);
        let tf = PlotTransform::new(plot, pane.time_scale, scale, &pane.series);
        // Price snapping uses the shared helper with the raw cursor pixel: it only snaps when an
        // existing bar slot lies under the cursor (empty extrapolated slots stay free).
        let snap = snap_pixel_with_mode(
            &pane.series,
            &tf,
            pixel,
            self.effective_snap_mode(modifiers),
        );
        let mut price = snap.anchor.price;
        let snapped = snap.snapped_to_ohlc;
        if !price.is_finite() {
            price = tf.y_to_price(plot.y + plot.h * 0.5);
        }
        // The vertical crosshair snaps to the centre of the nearest bar slot, clamped to >= 0.
        // Slots beyond the series slot count are extrapolated empty slots to the right.
        let (bar_index, time) = if pane.series.total_slots() == 0 {
            (None, tf.x_to_time(pixel.x))
        } else {
            let raw_index = tf.x_to_index(pixel.x);
            let slot = if raw_index.is_finite() {
                raw_index.round().clamp(0.0, 1_000_000_000.0) as usize
            } else {
                0
            };
            let time = pane
                .series
                .sample_at(slot)
                .map(|bar| bar.time)
                .unwrap_or_else(|| tf.index_to_time(slot as f32));
            (Some(slot), time)
        };
        self.crosshair = Some(CrosshairState {
            pane: pane_index,
            x: pixel.x,
            raw: pixel,
            bar_index,
            time,
            price,
            snapped,
        });
    }

    /// Processes a pointer press at `pixel` (window physical pixels).
    ///
    /// The behaviour depends on the active tool:
    ///
    /// - `Select`: starts a splitter drag when over a pane splitter; otherwise activates the
    ///   pane under the cursor, starts resizing a handle of the selected drawing or moving /
    ///   selecting the topmost drawing under the cursor, or starts a pan drag on empty plot
    ///   space (clearing the selection).
    /// - One-click tools (`HorizontalLine`, `VerticalLine`, `Text`): create a drawing anchored
    ///   at the click in pane 0's main plot.
    /// - Two-click tools (`Trendline`, `Ray`, `Rectangle`, `Fibonacci`, `Measure`): the first
    ///   click stores the start anchor, the second click completes the drawing (Shift constrains
    ///   trendline/ray angles). A click with a different tool restarts the pending drawing.
    ///
    /// Effective magnet mode (persistent `MagnetMode`, or `Strong` while Ctrl/the snap modifier
    /// is held) snaps
    /// anchors to the nearest bar and its nearest OHLC price through [`snap_pixel`].
    pub fn pointer_down(&mut self, pixel: Point, modifiers: InputModifiers) -> Option<ChartEvent> {
        if !pixel.is_finite() || self.panes.is_empty() {
            return None;
        }
        let layout = compute_layout(self);
        if let Some(control) = self.price_axis_control_at(pixel) {
            let price_pane = layout
                .plots
                .iter()
                .position(|plot| {
                    plot.price_axis.contains(pixel.x, pixel.y) && !plot.main_plot.is_empty()
                })
                .unwrap_or(self.active_pane.min(self.panes.len().saturating_sub(1)));
            let mut event = None;
            if price_pane != self.active_pane {
                self.active_pane = price_pane;
                event = Some(ChartEvent::ActivePaneChanged(price_pane));
            }
            match control {
                PriceAxisControl::AutoScale => {
                    self.toggle_auto_scale(price_pane);
                }
                PriceAxisControl::Logarithmic => {
                    self.toggle_log_scale(price_pane);
                }
            }
            self.time_axis_controls = false;
            return event;
        }
        if let Some(control) = self.time_axis_control_at(pixel) {
            // Scroll buttons stay visible for repeated clicks; zoom/reset dismiss the cluster.
            if !matches!(
                control,
                TimeAxisControl::ScrollLeft | TimeAxisControl::ScrollRight
            ) {
                self.time_axis_controls = false;
            }
            return None;
        }
        if let Some(splitter) = layout.splitter_at(pixel, 3.0) {
            self.drag = Some(DragState::Splitter {
                splitter,
                last_y: pixel.y,
            });
            return None;
        }
        // Dragging the bottom time axis stretches/compresses the time scale (never pans).
        if layout.time_axis.contains(pixel.x, pixel.y) {
            let active = self.active_pane.min(self.panes.len() - 1);
            let start_bar_width = self.panes[active].time_scale.safe_bar_width();
            self.drag = Some(DragState::TimeScale {
                anchor_x: pixel.x,
                start_bar_width,
            });
            self.time_axis_controls = true;
            return None;
        }
        // Dragging a pane's price axis stretches/compresses that pane's price scale and freezes
        // its auto-scale; other panes remain independent.
        if let Some(price_pane) = layout.plots.iter().position(|plot| {
            plot.price_axis.contains(pixel.x, pixel.y) && !plot.main_plot.is_empty()
        }) {
            let mut event: Option<ChartEvent> = None;
            if price_pane != self.active_pane {
                self.active_pane = price_pane;
                event = Some(ChartEvent::ActivePaneChanged(price_pane));
            }
            let plot = layout.plots[price_pane].main_plot;
            let start_scale = effective_price_scale(&self.panes[price_pane], plot);
            self.drag = Some(DragState::PriceScale {
                pane_index: price_pane,
                anchor_y: pixel.y,
                start_scale,
            });
            self.time_axis_controls = false;
            return event;
        }
        self.time_axis_controls = false;
        let pane_index = layout.pane_at(pixel)?;
        let mut event: Option<ChartEvent> = None;
        if pane_index != self.active_pane {
            self.active_pane = pane_index;
            event = Some(ChartEvent::ActivePaneChanged(pane_index));
        }
        let Some(plot) = layout.plots.get(pane_index).map(|plot| plot.main_plot) else {
            return event;
        };
        let in_main_plot = plot.contains(pixel.x, pixel.y);
        if self.drawing_tool.is_drawing() {
            if pane_index != 0 || !in_main_plot {
                return event;
            }
            let Some(tf) = self.transform(0) else {
                return event;
            };
            let mode = self.effective_snap_mode(modifiers);
            let anchor = snap_pixel_with_mode(&self.panes[0].series, &tf, pixel, mode).anchor;
            if !anchor.is_finite() {
                return event;
            }
            let tool = self.drawing_tool;
            let placement = tool.spec().placement;
            if matches!(placement, PlacementMode::TwoClick) {
                let pending_start = self
                    .pending
                    .as_ref()
                    .filter(|pending| pending.tool == tool)
                    .map(|pending| pending.start);
                if let Some(start) = pending_start {
                    let end_anchor = preview_anchor(
                        &self.panes[0].series,
                        &tf,
                        tool,
                        start,
                        pixel,
                        modifiers.shift,
                        mode,
                    );
                    self.pending = None;
                    if let Some(id) = self.create_drawing(tool, vec![start, end_anchor]) {
                        return Some(ChartEvent::DrawingCreated(id));
                    }
                    return event;
                }
                self.pending = Some(PendingCreate {
                    tool,
                    start: anchor,
                    current: anchor,
                    raw: pixel,
                    shift: modifiers.shift,
                    points: Vec::new(),
                });
            } else if let PlacementMode::Sequential(count) = placement {
                let finished = if let Some(pending) =
                    self.pending.as_mut().filter(|pending| pending.tool == tool)
                {
                    pending.points.push(anchor);
                    pending.current = anchor;
                    pending.raw = pixel;
                    pending.shift = modifiers.shift;
                    pending.points.len() >= count
                } else {
                    self.pending = Some(PendingCreate {
                        tool,
                        start: anchor,
                        current: anchor,
                        raw: pixel,
                        shift: modifiers.shift,
                        points: vec![anchor],
                    });
                    false
                };
                if finished
                    && let Some(points) = self.pending.take().map(|pending| pending.points)
                    && let Some(id) = self.create_drawing(tool, points)
                {
                    return Some(ChartEvent::DrawingCreated(id));
                }
            } else if matches!(placement, PlacementMode::Path) {
                if let Some(pending) = self.pending.as_mut().filter(|pending| pending.tool == tool)
                {
                    let first = pending.points.first().copied();
                    let last = pending.points.last().copied();
                    let near = |point: Option<DataAnchor>| {
                        point.is_some_and(|anchor| {
                            let point = tf.anchor_to_point(&anchor);
                            point.is_finite()
                                && ((point.x - pixel.x).powi(2) + (point.y - pixel.y).powi(2))
                                    <= HANDLE_HIT_TOLERANCE * HANDLE_HIT_TOLERANCE
                        })
                    };
                    let can_finish = pending.points.len() >= 2;
                    let near_endpoint = can_finish && (near(first) || near(last));
                    if near_endpoint || pending.points.len() >= PATH_MAX_ANCHORS {
                        let points = pending.points.clone();
                        self.pending = None;
                        if let Some(id) = self.create_drawing(tool, points) {
                            return Some(ChartEvent::DrawingCreated(id));
                        }
                        return event;
                    }
                    pending.points.push(anchor);
                    pending.current = anchor;
                    pending.raw = pixel;
                    pending.shift = modifiers.shift;
                } else {
                    self.pending = Some(PendingCreate {
                        tool,
                        start: anchor,
                        current: anchor,
                        raw: pixel,
                        shift: modifiers.shift,
                        points: vec![anchor],
                    });
                }
            } else if matches!(placement, PlacementMode::Freehand) {
                self.pending = Some(PendingCreate {
                    tool,
                    start: anchor,
                    current: anchor,
                    raw: pixel,
                    shift: modifiers.shift,
                    points: vec![anchor],
                });
            } else if matches!(placement, PlacementMode::OneClick) {
                self.pending = None;
                if let Some(id) = self.create_drawing(tool, vec![anchor]) {
                    return Some(ChartEvent::DrawingCreated(id));
                }
            }
            return event;
        }
        // Select tool: handles of the selected drawing take priority.
        if pane_index == 0
            && let Some(selected) = self.selection
            && let Some(tf) = self.transform(0)
            && let Some(drawing) = self.drawing(selected)
            && let Some(handle) = hit_handle(drawing, &tf, pixel, HANDLE_HIT_TOLERANCE)
        {
            self.drag = Some(DragState::ResizeDrawing {
                id: selected,
                handle,
                last: pixel,
                shift: modifiers.shift,
                moved: false,
            });
            return event;
        }
        // Topmost drawable under the cursor.
        if pane_index == 0
            && let Some(tf) = self.transform(0)
        {
            let hit = self.drawings.iter().rev().find_map(|drawing| {
                hit_test(drawing, &tf, pixel, DEFAULT_HIT_TOLERANCE).map(|hit| (drawing.id, hit))
            });
            if let Some((id, hit)) = hit {
                let selection_changed = self.selection != Some(id);
                self.selection = Some(id);
                match hit {
                    DrawingHit::Handle(handle) => {
                        self.drag = Some(DragState::ResizeDrawing {
                            id,
                            handle,
                            last: pixel,
                            shift: modifiers.shift,
                            moved: false,
                        });
                    }
                    DrawingHit::Body => {
                        let start_anchors = self
                            .drawing(id)
                            .map(|drawing| drawing.anchors.clone())
                            .unwrap_or_default();
                        self.drag = Some(DragState::MoveDrawing {
                            id,
                            press: pixel,
                            last: pixel,
                            grab: tf.point_to_anchor(pixel),
                            start_anchors,
                            moved: false,
                        });
                    }
                }
                if selection_changed {
                    return Some(ChartEvent::DrawingSelected(Some(id)));
                }
                return event;
            }
        }
        // Empty space: deselect and start panning inside a plot region.
        let in_plot = layout.in_plot_region(pane_index, pixel);
        if self.selection.is_some() {
            self.selection = None;
            if in_plot {
                self.drag = Some(DragState::Pan { last_x: pixel.x });
            }
            return Some(ChartEvent::DrawingSelected(None));
        }
        if in_plot {
            self.drag = Some(DragState::Pan { last_x: pixel.x });
        }
        event
    }

    /// Processes a pointer move at raw `pixel`. Returns [`ChartEvent::DrawingModified`],
    /// [`ChartEvent::ViewChanged`] or the active pane change when the move had an effect.
    ///
    /// Drawing moves and resizes honor the effective [`MagnetMode`] (including `Weak` sensitivity
    /// and the temporary `Strong` Ctrl toggle) through [`snap_pixel_with_mode`]: a resized handle snaps to the nearest OHLC of
    /// the bar under the cursor and a dragged body lands its grabbed point on that OHLC while
    /// preserving the drawing's shape. Free movement is the default.
    pub fn pointer_move(&mut self, pixel: Point, modifiers: InputModifiers) -> Option<ChartEvent> {
        if !pixel.is_finite() {
            return None;
        }
        if let Some(drag) = self.drag.take() {
            match drag {
                DragState::Pan { last_x } => {
                    let dx = pixel.x - last_x;
                    self.drag = Some(DragState::Pan { last_x: pixel.x });
                    if dx != 0.0 && self.pan_by_pixels(dx) {
                        return Some(ChartEvent::ViewChanged);
                    }
                    None
                }
                DragState::Splitter { splitter, last_y } => {
                    let dy = pixel.y - last_y;
                    self.drag = Some(DragState::Splitter {
                        splitter,
                        last_y: pixel.y,
                    });
                    if dy != 0.0 {
                        self.drag_splitter(splitter, dy);
                        return Some(ChartEvent::ViewChanged);
                    }
                    None
                }
                DragState::MoveDrawing {
                    id,
                    press,
                    last: _,
                    grab,
                    start_anchors,
                    mut moved,
                } => {
                    let mode = self.effective_snap_mode(modifiers);
                    let mut changed = false;
                    if let Some(tf) = self.transform(0)
                        && let Some(drawing) = self.drawings.iter_mut().find(|d| d.id == id)
                        && !drawing.locked
                    {
                        let next = drag_move_anchors_with_mode(
                            &start_anchors,
                            &tf,
                            &self.panes[0].series,
                            press,
                            pixel,
                            grab,
                            mode,
                        );
                        if next != drawing.anchors {
                            drawing.anchors = next;
                            changed = true;
                        }
                    }
                    moved |= changed;
                    self.drag = Some(DragState::MoveDrawing {
                        id,
                        press,
                        last: pixel,
                        grab,
                        start_anchors,
                        moved,
                    });
                    if changed {
                        Some(ChartEvent::DrawingModified(id))
                    } else {
                        None
                    }
                }
                DragState::TimeScale {
                    anchor_x,
                    start_bar_width,
                } => {
                    self.drag = Some(DragState::TimeScale {
                        anchor_x,
                        start_bar_width,
                    });
                    let dx = pixel.x - anchor_x;
                    let desired = (start_bar_width * (dx / 100.0).exp())
                        .clamp(TimeScale::MIN_BAR_WIDTH, TimeScale::MAX_BAR_WIDTH);
                    let active = self.active_pane.min(self.panes.len() - 1);
                    let current = self.panes[active].time_scale.safe_bar_width();
                    if (desired - current).abs() <= 1e-6 {
                        return None;
                    }
                    let layout = compute_layout(self);
                    self.zoom_time_at(anchor_x, desired / current, &layout, active)
                        .then_some(ChartEvent::ViewChanged)
                }
                DragState::PriceScale {
                    pane_index,
                    anchor_y,
                    start_scale,
                } => {
                    self.drag = Some(DragState::PriceScale {
                        pane_index,
                        anchor_y,
                        start_scale: start_scale.clone(),
                    });
                    let dy = pixel.y - anchor_y;
                    let mut scale = start_scale;
                    let layout = compute_layout(self);
                    let plot = layout.plots.get(pane_index).map(|p| p.main_plot)?;
                    // Drag up stretches the price scale (narrows the visible price range);
                    // dragging back to the press y restores the exact starting scale.
                    if scale.zoom_at(anchor_y, (-dy / 100.0).exp(), plot.y, plot.h) {
                        self.release_bar_ratio_lock();
                        if let Some(pane) = self.panes.get_mut(pane_index) {
                            pane.price_scale = scale;
                        }
                        return Some(ChartEvent::ViewChanged);
                    }
                    None
                }
                DragState::ResizeDrawing {
                    id,
                    handle,
                    last: _,
                    shift: _,
                    mut moved,
                } => {
                    let mode = self.effective_snap_mode(modifiers);
                    let mut changed = false;
                    if let Some(tf) = self.transform(0) {
                        let snap_result =
                            snap_pixel_with_mode(&self.panes[0].series, &tf, pixel, mode);
                        let snapped = snap_result.snapped_to_ohlc.then_some(snap_result.anchor);
                        if let Some(drawing) = self.drawings.iter_mut().find(|d| d.id == id)
                            && !drawing.locked
                        {
                            changed = match snapped {
                                Some(anchor) => resize_drawing_handle_to_anchor(
                                    drawing,
                                    &tf,
                                    handle,
                                    anchor,
                                    modifiers.shift,
                                ),
                                None => resize_drawing_handle(
                                    drawing,
                                    &tf,
                                    handle,
                                    pixel,
                                    modifiers.shift,
                                ),
                            };
                        }
                    }
                    moved |= changed;
                    self.drag = Some(DragState::ResizeDrawing {
                        id,
                        handle,
                        last: pixel,
                        shift: modifiers.shift,
                        moved,
                    });
                    if changed {
                        Some(ChartEvent::DrawingModified(id))
                    } else {
                        None
                    }
                }
            }
        } else if let Some((tool, start, mode)) = self.pending.as_ref().map(|pending| {
            (
                pending.tool,
                pending.start,
                self.effective_snap_mode(modifiers),
            )
        }) {
            let tf = self.transform(0)?;
            let current = preview_anchor(
                &self.panes[0].series,
                &tf,
                tool,
                start,
                pixel,
                modifiers.shift,
                mode,
            );
            let mut appended: Option<DataAnchor> = None;
            if matches!(tool.spec().placement, PlacementMode::Freehand)
                && let Some(pending) = self.pending.as_ref()
                && pending.points.len() < BRUSH_MAX_ANCHORS
                && !pending.points.is_empty()
            {
                let far_enough = pending.points.last().is_none_or(|last| {
                    let last_px = tf.anchor_to_point(last);
                    last_px.is_finite()
                        && ((last_px.x - pixel.x).powi(2) + (last_px.y - pixel.y).powi(2))
                            >= BRUSH_SAMPLE_DISTANCE * BRUSH_SAMPLE_DISTANCE
                });
                if far_enough {
                    appended = Some(current);
                }
            }
            if let Some(pending) = self.pending.as_mut() {
                pending.raw = pixel;
                pending.shift = modifiers.shift;
                pending.current = current;
                if let Some(anchor) = appended {
                    pending.points.push(anchor);
                }
            }
            None
        } else {
            self.hover_update(pixel, modifiers);
            None
        }
    }

    /// Ends an in-progress drag at `pixel` and updates the hover crosshair.
    ///
    /// Returns [`ChartEvent::DrawingModified`] when a drawing was actually moved or resized.
    /// Releasing a Brush stroke creates the Brush drawing when at least two anchors were sampled
    /// (returning [`ChartEvent::DrawingCreated`]); a click without a drag discards it. Other
    /// pending previews stay active.
    pub fn pointer_up(&mut self, pixel: Point, modifiers: InputModifiers) -> Option<ChartEvent> {
        let drag = self.drag.take();
        let had_drag = drag.is_some();
        let event = match drag {
            Some(DragState::MoveDrawing { id, moved, .. }) if moved => {
                Some(ChartEvent::DrawingModified(id))
            }
            Some(DragState::ResizeDrawing { id, moved, .. }) if moved => {
                Some(ChartEvent::DrawingModified(id))
            }
            _ => None,
        };
        let mut created = None;
        if !had_drag
            && let Some(pending) = self
                .pending
                .as_ref()
                .filter(|pending| matches!(pending.tool.spec().placement, PlacementMode::Freehand))
        {
            let pending_tool = pending.tool;
            let mut points = pending.points.clone();
            if pixel.is_finite()
                && points.len() < BRUSH_MAX_ANCHORS
                && let Some(tf) = self.transform(0)
            {
                let endpoint = snap_pixel_with_mode(
                    &self.panes[0].series,
                    &tf,
                    pixel,
                    self.effective_snap_mode(modifiers),
                )
                .anchor;
                let far_enough = points.last().is_none_or(|last| {
                    let last_px = tf.anchor_to_point(last);
                    last_px.is_finite()
                        && ((last_px.x - pixel.x).powi(2) + (last_px.y - pixel.y).powi(2)) > 0.25
                });
                if far_enough && endpoint.is_finite() {
                    points.push(endpoint);
                }
            }
            self.pending = None;
            if points.len() >= 2
                && let Some(id) = self.create_drawing(pending_tool, points)
            {
                created = Some(ChartEvent::DrawingCreated(id));
            }
        }
        if pixel.is_finite() {
            self.hover_update(pixel, modifiers);
        }
        created.or(event)
    }

    /// Finishes the active Path or Brush creation preview (Enter key or explicit UI action).
    ///
    /// Creates the drawing when the pending Path has at least two vertices (or a Brush has at
    /// least two sampled anchors) and returns [`ChartEvent::DrawingCreated`]. Returns `None` and
    /// leaves incomplete previews and other tools untouched.
    pub fn finish_pending(&mut self) -> Option<ChartEvent> {
        let can_finish = self.pending.as_ref().is_some_and(|pending| {
            matches!(
                pending.tool.spec().placement,
                PlacementMode::Path | PlacementMode::Freehand
            ) && pending.points.len() >= 2
        });
        if !can_finish {
            return None;
        }
        let pending = self.pending.take()?;
        let id = self.create_drawing(pending.tool, pending.points)?;
        Some(ChartEvent::DrawingCreated(id))
    }

    /// True while a creation preview (two-click tool, Path vertices or Brush stroke) is active.
    pub fn has_pending(&self) -> bool {
        self.pending.is_some()
    }

    /// Clears the crosshair when the pointer leaves the chart. Active drags keep running so
    /// pointer capture outside the widget still works; call [`Chart::pointer_up`] when released.
    pub fn pointer_leave(&mut self) {
        self.crosshair = None;
    }

    /// Cancels a pending two-click drawing preview (Escape). Returns `true` if one was pending.
    pub fn cancel_pending(&mut self) -> bool {
        self.pending.take().is_some()
    }

    /// Cancels pending drawing previews, active drags and the crosshair.
    pub fn cancel_interaction(&mut self) {
        self.pending = None;
        self.drag = None;
        self.crosshair = None;
        self.time_axis_controls = false;
    }

    /// Sets the active drawing tool, cancelling any pending preview and drag.
    pub fn set_drawing_tool(&mut self, tool: DrawingTool) {
        self.drawing_tool = tool;
        self.pending = None;
        self.drag = None;
    }

    /// Enables or disables the persistent OHLC magnet mode.
    ///
    /// Changing the flag re-evaluates the active point (pending preview, active drawing drag or
    /// hover crosshair) from the last raw pointer pixel so snapping turns on or off immediately.
    pub fn set_magnet(&mut self, magnet: bool) {
        self.set_magnet_mode(if magnet {
            MagnetMode::Strong
        } else {
            MagnetMode::Off
        });
    }

    /// Sets the persistent magnet sensitivity, keeping the `magnet` bool in sync and
    /// re-evaluating the active point immediately.
    pub fn set_magnet_mode(&mut self, mode: MagnetMode) {
        let enabled = mode.is_enabled();
        if self.magnet == enabled && self.magnet_mode == mode {
            return;
        }
        self.magnet = enabled;
        self.magnet_mode = mode;
        self.reevaluate_snap();
    }

    /// Persistent magnet sensitivity.
    pub fn magnet_mode(&self) -> MagnetMode {
        self.magnet_mode
    }

    /// Sets whether the platform snap modifier (Ctrl, or Cmd on macOS) is currently held.
    ///
    /// Holding Ctrl temporarily engages [`MagnetMode::Strong`] on top of the persistent
    /// magnet mode. When the state changes, the active point
    /// is re-evaluated immediately from the last raw pointer pixel - a pending preview anchor,
    /// an active handle resize or body drag, or the hover crosshair - so releasing the modifier
    /// returns to free movement without waiting for another pointer move, and pressing it
    /// mid-gesture snaps the active point. Returns `true` when the modifier state changed.
    pub fn set_snap_modifier(&mut self, held: bool) -> bool {
        if self.snap_modifier == held {
            return false;
        }
        self.snap_modifier = held;
        self.reevaluate_snap();
        true
    }

    /// True while the explicit snap modifier is held (latched by [`Chart::set_snap_modifier`]).
    pub fn snap_modifier(&self) -> bool {
        self.snap_modifier
    }

    /// Re-evaluates the active point from its last raw pointer pixel with the current effective
    /// snap state. Used when the snap modifier or magnet flag changes between pointer events.
    fn reevaluate_snap(&mut self) {
        let mode = self.effective_snap_mode(InputModifiers::NONE);
        if let Some(drag) = self.drag.take() {
            match drag {
                DragState::MoveDrawing {
                    id,
                    press,
                    last,
                    grab,
                    start_anchors,
                    mut moved,
                } => {
                    if let Some(tf) = self.transform(0) {
                        let next = drag_move_anchors_with_mode(
                            &start_anchors,
                            &tf,
                            &self.panes[0].series,
                            press,
                            last,
                            grab,
                            mode,
                        );
                        if let Some(drawing) = self.drawings.iter_mut().find(|d| d.id == id)
                            && !drawing.locked
                            && drawing.anchors != next
                        {
                            drawing.anchors = next;
                            moved = true;
                        }
                    }
                    self.drag = Some(DragState::MoveDrawing {
                        id,
                        press,
                        last,
                        grab,
                        start_anchors,
                        moved,
                    });
                }
                DragState::ResizeDrawing {
                    id,
                    handle,
                    last,
                    shift,
                    mut moved,
                } => {
                    if let Some(tf) = self.transform(0) {
                        let snap_result =
                            snap_pixel_with_mode(&self.panes[0].series, &tf, last, mode);
                        let snapped = snap_result.snapped_to_ohlc.then_some(snap_result.anchor);
                        let changed = if let Some(drawing) =
                            self.drawings.iter_mut().find(|d| d.id == id)
                            && !drawing.locked
                        {
                            match snapped {
                                Some(anchor) => resize_drawing_handle_to_anchor(
                                    drawing, &tf, handle, anchor, shift,
                                ),
                                None => resize_drawing_handle(drawing, &tf, handle, last, shift),
                            }
                        } else {
                            false
                        };
                        if changed {
                            moved = true;
                        }
                    }
                    self.drag = Some(DragState::ResizeDrawing {
                        id,
                        handle,
                        last,
                        shift,
                        moved,
                    });
                }
                other => self.drag = Some(other),
            }
            return;
        }
        if let Some((tool, start, raw, shift)) = self
            .pending
            .as_ref()
            .map(|pending| (pending.tool, pending.start, pending.raw, pending.shift))
        {
            if let Some(tf) = self.transform(0) {
                let current =
                    preview_anchor(&self.panes[0].series, &tf, tool, start, raw, shift, mode);
                if let Some(pending) = self.pending.as_mut() {
                    pending.current = current;
                }
            }
            return;
        }
        if let Some(raw) = self.crosshair.as_ref().map(|crosshair| crosshair.raw) {
            self.hover_update(raw, InputModifiers::NONE);
        }
    }

    /// Crosshair readout for the current hover position.
    pub fn crosshair_info(&self) -> Option<CrosshairInfo> {
        let crosshair = self.crosshair.as_ref()?;
        let pane = self.panes.get(crosshair.pane)?;
        let bar = crosshair
            .bar_index
            .and_then(|index| pane.series.sample_at(index));
        Some(CrosshairInfo {
            pane: crosshair.pane,
            bar_index: crosshair.bar_index,
            time: Some(crosshair.time),
            price: crosshair.price,
            bar,
            snapped_to_ohlc: crosshair.snapped,
        })
    }

    /// Legend data for a pane: the hovered bar (or last bar) plus study values.
    ///
    /// Hovering an existing slot shows that bar; hovering an extrapolated empty slot to the
    /// right of the last candle, or not hovering this pane at all, shows the latest bar.
    pub fn legend_info(&self, pane_index: usize) -> Option<LegendInfo> {
        let pane = self.panes.get(pane_index)?;
        let hovered_index = self
            .crosshair
            .as_ref()
            .filter(|crosshair| crosshair.pane == pane_index)
            .and_then(|crosshair| crosshair.bar_index);
        let hovered_bar = hovered_index.and_then(|index| {
            pane.series
                .sample_at(index)
                .map(|sample| (Some(index), Some(sample)))
        });
        let (index, bar) = hovered_bar.unwrap_or_else(|| {
            (
                pane.series.total_slots().checked_sub(1),
                pane.series.last_sample(),
            )
        });
        let change = bar.map(|sample| sample.close - sample.open);
        let change_percent = match (bar, change) {
            (Some(sample), Some(change)) if sample.open != 0.0 => {
                Some(change / sample.open * 100.0)
            }
            _ => None,
        };
        let plots = pane
            .studies
            .iter()
            .filter(|plot| plot.visible)
            .map(|plot| LegendPlot {
                study_id: plot.study_id.clone(),
                plot_id: plot.plot_id.clone(),
                label: plot.label.clone(),
                value: index.and_then(|index| plot.value_at(index)),
                color: plot.color,
                placement: plot.placement,
                kind: plot.kind,
            })
            .collect();
        Some(LegendInfo {
            pane: pane_index,
            title: pane.title.clone(),
            key: pane.series.key.clone(),
            bar,
            change,
            change_percent,
            plots,
        })
    }

    // ---- Drawing management -------------------------------------------------------------

    fn allocate_drawing_id(&mut self) -> DrawingId {
        let raw = self.next_drawing_id.max(1);
        self.next_drawing_id = raw.saturating_add(1);
        DrawingId(raw)
    }

    /// Returns a drawing by id.
    pub fn drawing(&self, id: DrawingId) -> Option<&Drawing> {
        self.drawings.iter().find(|drawing| drawing.id == id)
    }

    /// Returns the index of a drawing in z-order (0 = back, last = front).
    pub fn drawing_index(&self, id: DrawingId) -> Option<usize> {
        self.drawings.iter().position(|drawing| drawing.id == id)
    }

    /// The selected drawing, if any.
    pub fn selected_drawing(&self) -> Option<&Drawing> {
        self.selection.and_then(|id| self.drawing(id))
    }

    /// Selects a drawing (if it exists) or clears the selection with `None`. Returns `false` when
    /// the id does not exist.
    pub fn select_drawing(&mut self, id: Option<DrawingId>) -> bool {
        match id {
            None => {
                self.selection = None;
                true
            }
            Some(id) if self.drawing(id).is_some() => {
                self.selection = Some(id);
                true
            }
            Some(_) => false,
        }
    }

    /// Creates a drawing from data anchors, assigns a fresh id, appends it on top and selects it.
    ///
    /// Returns `None` for `Select`, when fewer anchors than `tool.anchor_count()` are supplied,
    /// or when any used anchor has a non-finite price. Extra anchors are ignored.
    pub fn create_drawing(
        &mut self,
        tool: DrawingTool,
        anchors: Vec<DataAnchor>,
    ) -> Option<DrawingId> {
        if !tool.is_drawing() {
            return None;
        }
        if !tool.valid_anchor_count(anchors.len()) {
            return None;
        }
        if anchors.iter().any(|anchor| !anchor.is_finite()) {
            return None;
        }
        let id = self.allocate_drawing_id();
        self.drawings
            .push(Drawing::new(id, tool, anchors).with_style(tool.default_style()));
        self.selection = Some(id);
        Some(id)
    }

    /// Adds a prepared drawing (for example restored from storage or a copy), assigning a fresh
    /// id and selecting it. Returns `None` when the drawing is invalid (wrong anchor count for
    /// its tool or non-finite prices).
    pub fn add_drawing(&mut self, mut drawing: Drawing) -> Option<DrawingId> {
        if !drawing.is_valid() {
            return None;
        }
        let id = self.allocate_drawing_id();
        drawing.id = id;
        self.drawings.push(drawing);
        self.selection = Some(id);
        Some(id)
    }

    /// Replaces the whole drawing list (undo/redo snapshot restore).
    ///
    /// Invalid drawings (wrong anchor count or non-finite prices) are skipped. The id allocator
    /// is advanced past every restored id, the selection is cleared when it no longer exists and
    /// any pending drag is cancelled.
    pub fn restore_drawings(&mut self, drawings: Vec<Drawing>) {
        self.drawings = drawings.into_iter().filter(Drawing::is_valid).collect();
        let max_id = self
            .drawings
            .iter()
            .map(|drawing| drawing.id.raw())
            .max()
            .unwrap_or(0);
        self.next_drawing_id = max_id.saturating_add(1).max(1);
        if let Some(selected) = self.selection
            && self.drawing(selected).is_none()
        {
            self.selection = None;
        }
        self.drag = None;
        self.pending = None;
    }

    /// Snapshot of all drawings for undo history (equivalent to cloning `drawings`).
    pub fn snapshot_drawings(&self) -> Vec<Drawing> {
        self.drawings.clone()
    }

    /// Deletes a drawing, returning the removed value for undo. Clears the selection and any
    /// drag when it referred to the drawing.
    pub fn delete_drawing(&mut self, id: DrawingId) -> Option<Drawing> {
        let index = self.drawing_index(id)?;
        let removed = self.drawings.remove(index);
        if self.selection == Some(id) {
            self.selection = None;
        }
        self.cancel_drag_for(id);
        Some(removed)
    }

    /// Duplicates a drawing with a fresh id, shifted forward by one bar and unlocked, placed on
    /// top and selected.
    pub fn duplicate_drawing(&mut self, id: DrawingId) -> Option<DrawingId> {
        let mut source = self.drawing(id)?.clone();
        let step = self
            .panes
            .first()
            .map(|pane| series_bar_step_ms(&pane.series))
            .unwrap_or(60_000)
            .max(1);
        let new_id = self.allocate_drawing_id();
        source.id = new_id;
        source.locked = false;
        for anchor in &mut source.anchors {
            anchor.time = anchor.time.saturating_add(step);
        }
        self.drawings.push(source);
        self.selection = Some(new_id);
        Some(new_id)
    }

    /// Locks or unlocks a drawing. Locked drawings render normally but ignore hit-testing.
    pub fn set_drawing_locked(&mut self, id: DrawingId, locked: bool) -> bool {
        let Some(drawing) = self.drawings.iter_mut().find(|drawing| drawing.id == id) else {
            return false;
        };
        drawing.locked = locked;
        if locked {
            self.cancel_drag_for(id);
        }
        true
    }

    /// Hides or shows a drawing. Hiding the selected drawing clears the selection.
    pub fn set_drawing_visible(&mut self, id: DrawingId, visible: bool) -> bool {
        let Some(drawing) = self.drawings.iter_mut().find(|drawing| drawing.id == id) else {
            return false;
        };
        drawing.visible = visible;
        if !visible {
            if self.selection == Some(id) {
                self.selection = None;
            }
            self.cancel_drag_for(id);
        }
        true
    }

    /// Replaces the anchors of a drawing. Returns `false` when the drawing is missing, the
    /// anchor count is invalid for the tool (`DrawingTool::valid_anchor_count`: exact count for
    /// fixed tools, 2..=64 for Path/Brush) or a price is non-finite.
    pub fn set_drawing_anchors(&mut self, id: DrawingId, anchors: Vec<DataAnchor>) -> bool {
        let Some(drawing) = self.drawings.iter_mut().find(|drawing| drawing.id == id) else {
            return false;
        };
        if !drawing.tool.valid_anchor_count(anchors.len())
            || anchors.iter().any(|anchor| !anchor.is_finite())
        {
            return false;
        }
        drawing.anchors = anchors;
        true
    }

    /// Replaces the style of a drawing.
    pub fn set_drawing_style(&mut self, id: DrawingId, style: DrawingStyle) -> bool {
        let Some(drawing) = self.drawings.iter_mut().find(|drawing| drawing.id == id) else {
            return false;
        };
        drawing.style = style;
        true
    }

    /// Sets the text of a drawing (used by the Text tool).
    pub fn set_drawing_text(&mut self, id: DrawingId, text: impl Into<String>) -> bool {
        let Some(drawing) = self.drawings.iter_mut().find(|drawing| drawing.id == id) else {
            return false;
        };
        drawing.text = Some(text.into());
        true
    }

    /// Replaces the string parameters of a drawing (used for OChart-native object groups).
    /// Returns `false` when the drawing is missing.
    pub fn set_drawing_params(&mut self, id: DrawingId, params: DrawingParams) -> bool {
        let Some(drawing) = self.drawings.iter_mut().find(|drawing| drawing.id == id) else {
            return false;
        };
        drawing.params = params;
        true
    }

    /// Moves a drawing to the front of the z-order. Returns `false` when missing.
    pub fn bring_to_front(&mut self, id: DrawingId) -> bool {
        let Some(index) = self.drawing_index(id) else {
            return false;
        };
        if index + 1 == self.drawings.len() {
            return true;
        }
        let drawing = self.drawings.remove(index);
        self.drawings.push(drawing);
        true
    }

    /// Moves a drawing to the back of the z-order. Returns `false` when missing.
    pub fn send_to_back(&mut self, id: DrawingId) -> bool {
        let Some(index) = self.drawing_index(id) else {
            return false;
        };
        if index == 0 {
            return true;
        }
        let drawing = self.drawings.remove(index);
        self.drawings.insert(0, drawing);
        true
    }

    /// Raises a drawing one step toward the front. Returns `false` when missing or already in
    /// front.
    pub fn raise_drawing(&mut self, id: DrawingId) -> bool {
        let Some(index) = self.drawing_index(id) else {
            return false;
        };
        if index + 1 >= self.drawings.len() {
            return false;
        }
        self.drawings.swap(index, index + 1);
        true
    }

    /// Lowers a drawing one step toward the back. Returns `false` when missing or already at the
    /// back.
    pub fn lower_drawing(&mut self, id: DrawingId) -> bool {
        let Some(index) = self.drawing_index(id) else {
            return false;
        };
        if index == 0 {
            return false;
        }
        self.drawings.swap(index, index - 1);
        true
    }

    /// Nudges a drawing by a pixel delta (for keyboard arrow movement). Locked or missing
    /// drawings are ignored.
    pub fn nudge_drawing(&mut self, id: DrawingId, dx: f32, dy: f32) -> bool {
        if !dx.is_finite() || !dy.is_finite() || (dx == 0.0 && dy == 0.0) {
            return false;
        }
        let Some(tf) = self.transform(0) else {
            return false;
        };
        let Some(drawing) = self.drawings.iter_mut().find(|drawing| drawing.id == id) else {
            return false;
        };
        if drawing.locked {
            return false;
        }
        translate_drawing(drawing, &tf, dx, dy);
        true
    }

    fn cancel_drag_for(&mut self, id: DrawingId) {
        let matches = match &self.drag {
            Some(DragState::MoveDrawing { id: drag_id, .. })
            | Some(DragState::ResizeDrawing { id: drag_id, .. }) => *drag_id == id,
            _ => false,
        };
        if matches {
            self.drag = None;
        }
    }
}

fn sanitize_weight(weight: f32) -> f32 {
    if weight.is_finite() && weight > 0.0 {
        weight
    } else {
        1.0
    }
}

/// Snapped-or-free anchor for the active creation point at raw `pixel`.
///
/// Snapping goes through [`snap_pixel`]; when `shift` is held, trendline and ray points are then
/// constrained to 45-degree steps around `start` (the first anchor).
fn preview_anchor(
    series: &SeriesData,
    tf: &PlotTransform,
    tool: DrawingTool,
    start: DataAnchor,
    pixel: Point,
    shift: bool,
    mode: MagnetMode,
) -> DataAnchor {
    let mut anchor = snap_pixel_with_mode(series, tf, pixel, mode).anchor;
    if shift {
        let origin = tf.anchor_to_point(&start);
        let target = tf.anchor_to_point(&anchor);
        anchor = tf.point_to_anchor(constrain_tool_target(tool, origin, target));
    }
    anchor
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::drawing::snap_pixel;
    use crate::drawing::{fibonacci_prices, handle_positions};
    use crate::model::{PlotKind, SeriesKind, StudyPlot};
    use crate::scale::{PriceScale, TimeScale};
    use crate::ticks::time_ticks;
    use ochart_core::ClosedBar;
    use ochart_core::format::{decimals_for_range, format_price};
    use ochart_render::DisplayItem;

    fn bar(time: i64, open: f64, high: f64, low: f64, close: f64, volume: f64) -> ClosedBar {
        ClosedBar::new(time, open, high, low, close, volume).expect("valid bar")
    }

    fn series(count: usize) -> SeriesData {
        let bars: Vec<ClosedBar> = (0..count)
            .map(|index| {
                let base = 100.0 + index as f64 * 1.5;
                let open = base;
                let close = if index % 2 == 0 {
                    base + 1.0
                } else {
                    base - 0.5
                };
                let high = open.max(close) + 1.0;
                let low = open.min(close) - 1.0;
                bar(
                    index as i64 * 60_000,
                    open,
                    high,
                    low,
                    close,
                    10.0 + index as f64,
                )
            })
            .collect();
        SeriesData::new("DEMO:BTCUSD", SeriesKind::Candles, bars)
    }

    fn chart() -> Chart {
        let mut chart = Chart::new(Rect::new(0.0, 0.0, 800.0, 500.0), series(60));
        chart.panes[0].time_scale = TimeScale::with_bar_width(8.0);
        chart.refresh_scales();
        chart
    }

    fn pointer(x: f32, y: f32) -> Point {
        Point::new(x, y)
    }

    #[test]
    fn new_chart_defaults_and_view_accessors() {
        let mut chart = chart();
        assert_eq!(chart.panes.len(), 1);
        assert_eq!(chart.active_pane, 0);
        assert_eq!(chart.theme, ChartTheme::dark());
        assert_eq!(chart.timezone, "UTC");
        assert!(chart.sync_time);
        assert!(!chart.magnet);
        assert_eq!(chart.drawing_tool, DrawingTool::Select);
        assert!(chart.set_timezone("America/New_York"));
        assert_eq!(chart.resolved_timezone().format(0, "%z"), "-0500");
        assert!(!chart.set_timezone("Mars/Olympus"));
        assert_eq!(chart.timezone, "America/New_York");
        chart.set_theme_kind(ThemeKind::Light);
        assert_eq!(chart.theme, ChartTheme::light());
        assert_eq!(chart.active_pane_index(), Some(0));

        let layout = chart.layout();
        assert_eq!(layout.plots.len(), 1);
        let pane_layout = &layout.plots[0];
        assert_eq!(pane_layout.bounds, Rect::new(0.0, 0.0, 800.0, 476.0));
        assert_eq!(pane_layout.main_plot.x, 0.0);
        assert_eq!(pane_layout.main_plot.w, 800.0 - chart.theme.axis_width);
        assert_eq!(pane_layout.price_axis.x, pane_layout.main_plot.right());
        assert_eq!(layout.time_axis, Rect::new(0.0, 476.0, 732.0, 24.0));
        assert_eq!(pane_layout.time_axis, Some(layout.time_axis));
        assert!(layout.splitters.is_empty());
        assert_eq!(chart.pane_at(pointer(100.0, 100.0)), Some(0));
        assert_eq!(chart.pane_at(pointer(900.0, 100.0)), None);
        assert_eq!(chart.plot_rect(0), Some(pane_layout.main_plot));

        // Auto-fitted price scale covers the visible bars with padding.
        let scale = &chart.panes[0].price_scale;
        assert!(scale.auto);
        assert!(scale.min < 98.0);
        assert!(scale.max > 191.0);
        let tf = chart.transform(0).expect("transform");
        let anchor = DataAnchor::new(10 * 60_000, 120.0);
        let pixel = chart
            .data_to_pixel(0, anchor.time, anchor.price)
            .expect("pixel");
        assert!((pixel.x - tf.anchor_to_point(&anchor).x).abs() < 1e-3);
        let back = chart.pixel_to_data(0, pixel).expect("anchor");
        assert_eq!(back.time, anchor.time);
        assert!((back.price - anchor.price).abs() < 0.5);
    }

    fn micro_series(base: f64, step: f64) -> SeriesData {
        let bars: Vec<ClosedBar> = (0..60)
            .map(|index| {
                let open = base + index as f64 * step;
                let close = open + step * 0.5;
                let high = open.max(close) + step * 0.25;
                let low = open.min(close) - step * 0.25;
                bar(index as i64 * 60_000, open, high, low, close, 1000.0)
            })
            .collect();
        SeriesData::new("BINANCE:PEPEUSDT", SeriesKind::Candles, bars)
    }

    fn price_axis_texts(chart: &Chart) -> Vec<(String, Option<f32>)> {
        let layout = chart.layout();
        let axis = layout.plots[0].price_axis;
        chart
            .build_display_list()
            .items
            .into_iter()
            .filter_map(|item| match item {
                DisplayItem::Text {
                    x, max_width, text, ..
                } if x >= axis.x - 0.5 && x <= axis.right() + 0.5 => Some((text, max_width)),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn micro_priced_chart_labels_are_nonzero_and_fit_the_price_axis() {
        // PEPE/SHIB-like micro prices keep the default 68 px axis (10-character labels fit).
        let mut chart = Chart::new(
            Rect::new(0.0, 0.0, 800.0, 500.0),
            micro_series(0.00000370, 0.000000005),
        );
        chart.panes[0].time_scale = TimeScale::with_bar_width(8.0);
        chart.refresh_scales();
        let layout = chart.layout();
        assert_eq!(layout.plots[0].price_axis.w, 68.0);
        let texts = price_axis_texts(&chart);
        let numeric: Vec<&(String, Option<f32>)> = texts
            .iter()
            .filter(|(text, _)| text.replace(',', "").parse::<f64>().is_ok())
            .collect();
        assert!(
            numeric.len() >= 3,
            "expected tick labels and tag: {texts:?}"
        );
        assert!(
            numeric
                .iter()
                .all(|(text, _)| text.replace(',', "").parse::<f64>().is_ok_and(|v| v > 0.0)),
            "no price label may collapse to zero: {texts:?}"
        );
        assert!(
            texts.iter().any(|(text, _)| text == "0.00000400"),
            "tag: {texts:?}"
        );
        for (text, max_width) in &texts {
            if text.contains(':') {
                continue; // countdown label
            }
            assert!(
                text.chars().count() <= 10,
                "label {text:?} too long for the default axis"
            );
            let fit = max_width.expect("axis labels carry a max width");
            assert!(
                text.chars().count() as f32 * 6.0 <= fit + 0.01,
                "{text:?} exceeds {fit}"
            );
        }

        // Ultra-tiny prices need more than 8 decimals; the axis widens so labels still fit.
        let mut tiny = Chart::new(
            Rect::new(0.0, 0.0, 800.0, 500.0),
            micro_series(0.00000000123, 0.000000000005),
        );
        tiny.panes[0].time_scale = TimeScale::with_bar_width(8.0);
        tiny.refresh_scales();
        let layout = tiny.layout();
        let axis_w = layout.plots[0].price_axis.w;
        assert!(axis_w > 68.0, "tiny price axis should widen, got {axis_w}");
        assert!(
            (layout.plots[0].main_plot.w - (800.0 - axis_w)).abs() < 1e-3,
            "plot shrinks by the widened axis"
        );
        let texts = price_axis_texts(&tiny);
        let numeric: Vec<&(String, Option<f32>)> = texts
            .iter()
            .filter(|(text, _)| text.replace(',', "").parse::<f64>().is_ok())
            .collect();
        assert!(
            numeric.len() >= 3,
            "expected tick labels and tag: {texts:?}"
        );
        assert!(
            numeric
                .iter()
                .all(|(text, _)| text.replace(',', "").parse::<f64>().is_ok_and(|v| v > 0.0)),
            "no tiny price label may collapse to zero: {texts:?}"
        );
        for (text, max_width) in &texts {
            if text.contains(':') {
                continue;
            }
            let fit = max_width.expect("axis labels carry a max width");
            assert!(
                text.chars().count() as f32 * 6.0 <= fit + 0.01,
                "tiny label {text:?} exceeds widened width {fit}"
            );
        }
    }

    #[test]
    fn multi_pane_layout_splits_heights_and_supports_own_pane_subplots() {
        let mut chart = Chart::empty(Rect::new(0.0, 0.0, 900.0, 600.0), ChartTheme::dark());
        let mut pane_a = PaneModel::new(PaneId(1), "A", series(40));
        pane_a.add_study(StudyPlot::own_pane(
            "rsi",
            "rsi",
            "RSI",
            PlotKind::Line,
            chart.theme.series[1],
            (0..40).map(|index| 40.0 + index as f64).collect(),
        ));
        let mut pane_b = PaneModel::new(PaneId(2), "B", series(40));
        pane_b.height_weight = 2.0;
        chart.add_pane(pane_a);
        chart.add_pane(pane_b);
        let layout = chart.layout();
        assert_eq!(layout.plots.len(), 2);
        assert_eq!(layout.splitters.len(), 1);
        let a = &layout.plots[0];
        let b = &layout.plots[1];
        let plot_total = 600.0 - 24.0 - 6.0;
        let a_height = plot_total / 3.0;
        let b_height = plot_total * 2.0 / 3.0;
        assert!((a.bounds.h - a_height).abs() < 0.01);
        assert!((b.bounds.h - b_height).abs() < 0.01);
        assert_eq!(a.bounds.bottom() + 6.0, b.bounds.y);
        assert_eq!(
            layout.splitters[0],
            Rect::new(0.0, a.bounds.bottom(), 900.0, 6.0)
        );
        assert!(a.time_axis.is_none());
        assert_eq!(b.time_axis, Some(layout.time_axis));
        // Pane A has one own-pane study (RSI) taking 35% of the pane below the main plot.
        assert_eq!(a.sub_plots.len(), 1);
        assert_eq!(a.sub_plots[0].study_id, "rsi");
        assert!((a.main_plot.h - a.bounds.h * 0.65).abs() < 0.01);
        assert!((a.sub_plots[0].rect.y - a.main_plot.bottom()).abs() < 0.01);
        assert!((a.sub_plots[0].rect.h - a.bounds.h * 0.35).abs() < 0.01);
        let scale = &a.sub_plots[0].scale;
        assert!(scale.min < 40.0 && scale.max > 79.0);
        // Hiding every plot of the own-pane study releases its sub-pane and gives the height back.
        for plot in &mut chart.panes[0].studies {
            plot.visible = false;
        }
        let collapsed = chart.layout();
        assert!(collapsed.plots[0].sub_plots.is_empty());
        assert!((collapsed.plots[0].main_plot.h - collapsed.plots[0].bounds.h).abs() < 0.01);
        for plot in &mut chart.panes[0].studies {
            plot.visible = true;
        }
        assert_eq!(chart.layout().plots[0].sub_plots.len(), 1);
        // Time scales are synchronized across panes.
        assert_eq!(chart.panes[0].time_scale, chart.panes[1].time_scale);
        // Splitter hit detection.
        assert_eq!(
            chart.splitter_at(pointer(400.0, a.bounds.bottom() + 3.0)),
            Some(0)
        );
        assert_eq!(
            chart.splitter_at(pointer(400.0, a.bounds.bottom() + 30.0)),
            None
        );
        // Active pane selection via pointer down.
        chart.set_drawing_tool(DrawingTool::Select);
        let event = chart.pointer_down(pointer(100.0, b.bounds.y + 50.0), InputModifiers::NONE);
        assert_eq!(event, Some(ChartEvent::ActivePaneChanged(1)));
        assert_eq!(chart.active_pane, 1);
        chart.pointer_up(pointer(100.0, b.bounds.y + 50.0), InputModifiers::NONE);
        // Removing a pane keeps the active index valid.
        let removed = chart.remove_pane(0).expect("removed pane");
        assert_eq!(removed.id, PaneId(1));
        assert_eq!(chart.panes.len(), 1);
        assert_eq!(chart.active_pane, 0);
    }

    #[test]
    fn splitter_drag_redistributes_pane_heights_within_minimums() {
        let mut chart = Chart::empty(Rect::new(0.0, 0.0, 800.0, 560.0), ChartTheme::dark());
        chart.add_pane(PaneModel::new(PaneId(1), "A", series(20)));
        chart.add_pane(PaneModel::new(PaneId(2), "B", series(20)));
        let before = chart.layout();
        let splitter_y = before.splitters[0].y + before.splitters[0].h * 0.5;
        chart.pointer_down(pointer(200.0, splitter_y), InputModifiers::NONE);
        let moved = chart.pointer_move(pointer(200.0, splitter_y + 60.0), InputModifiers::NONE);
        assert_eq!(moved, Some(ChartEvent::ViewChanged));
        let after = chart.layout();
        assert!((after.plots[0].bounds.h - before.plots[0].bounds.h - 60.0).abs() < 0.5);
        assert!((after.plots[1].bounds.h - before.plots[1].bounds.h + 60.0).abs() < 0.5);
        // Dragging beyond the minimum clamps.
        chart.pointer_move(pointer(200.0, splitter_y + 10_000.0), InputModifiers::NONE);
        let clamped = chart.layout();
        assert!(clamped.plots[1].bounds.h >= MIN_PANE_HEIGHT - 0.01);
        chart.pointer_move(pointer(200.0, splitter_y - 10_000.0), InputModifiers::NONE);
        let clamped = chart.layout();
        assert!(clamped.plots[0].bounds.h >= MIN_PANE_HEIGHT - 0.01);
        chart.pointer_up(pointer(200.0, 0.0), InputModifiers::NONE);
    }

    #[test]
    fn wheel_zoom_is_anchored_at_the_cursor_and_drag_pans() {
        let mut chart = chart();
        let tf = chart.transform(0).expect("transform");
        let plot = tf.plot;
        let cursor = pointer(plot.x + 300.0, plot.y + 150.0);
        let anchor_index = tf.x_to_index(cursor.x);
        let event = chart.wheel(cursor, 120.0, InputModifiers::NONE);
        assert_eq!(event, Some(ChartEvent::ViewChanged));
        let tf_after = chart.transform(0).expect("transform");
        assert!(tf_after.time.bar_width > tf.time.bar_width);
        let index_after = tf_after.x_to_index(cursor.x);
        assert!(
            (index_after - anchor_index).abs() < 0.05,
            "bar under cursor moved: {anchor_index} -> {index_after}"
        );
        // Zoom out.
        let wide_before = tf_after.time.bar_width;
        assert_eq!(
            chart.wheel(cursor, -120.0, InputModifiers::NONE),
            Some(ChartEvent::ViewChanged)
        );
        assert!(chart.transform(0).expect("transform").time.bar_width < wide_before);
        assert_eq!(chart.wheel(cursor, 0.0, InputModifiers::NONE), None);
        assert_eq!(chart.wheel(cursor, f32::NAN, InputModifiers::NONE), None);

        // Drag pan on empty plot space moves the time offset and does not change selection.
        let before = chart.panes[0].time_scale.right_offset;
        chart.pointer_down(cursor, InputModifiers::NONE);
        let event = chart.pointer_move(pointer(cursor.x + 48.0, cursor.y), InputModifiers::NONE);
        assert_eq!(event, Some(ChartEvent::ViewChanged));
        chart.pointer_up(pointer(cursor.x + 48.0, cursor.y), InputModifiers::NONE);
        let after = chart.panes[0].time_scale.right_offset;
        // Dragging right by 48 px at 8 px/bar shifts the right offset by 6 bars (minus zoom-out delta).
        assert!(
            after < before,
            "drag right reveals older bars: {before} -> {after}"
        );
        // Keyboard helpers.
        let zoom_before = chart.panes[0].time_scale.bar_width;
        assert!(chart.zoom_in());
        assert!(chart.panes[0].time_scale.bar_width > zoom_before);
        assert!(chart.zoom_out());
        let offset_before = chart.panes[0].time_scale.right_offset;
        assert!(chart.pan_by_bars(1.0));
        assert!((chart.panes[0].time_scale.right_offset - offset_before - 1.0).abs() < 1e-3);
        assert!(chart.pan_by_bars(-1.0));
        // Wheel anywhere over the pane (including its price axis) zooms the time scale.
        assert_eq!(
            chart.wheel(pointer(790.0, 300.0), 120.0, InputModifiers::NONE),
            Some(ChartEvent::ViewChanged)
        );
        assert_eq!(
            chart.wheel(pointer(900.0, 300.0), 120.0, InputModifiers::NONE),
            None
        );
    }

    #[test]
    fn ctrl_wheel_zooms_price_axis_around_cursor_and_switches_to_manual() {
        let mut chart = chart();
        let tf = chart.transform(0).expect("transform");
        let plot = tf.plot;
        let cursor = pointer(plot.x + 200.0, plot.y + plot.h * 0.3);
        let price_at_cursor = tf.y_to_price(cursor.y);
        let range_before = tf.price.max - tf.price.min;
        assert_eq!(
            chart.wheel(cursor, 120.0, InputModifiers::ctrl()),
            Some(ChartEvent::ViewChanged)
        );
        let tf_after = chart.transform(0).expect("transform");
        assert!(!tf_after.price.auto, "price zoom switches to manual");
        assert!(tf_after.price.max - tf_after.price.min < range_before);
        let price_after = tf_after.y_to_price(cursor.y);
        assert!((price_after - price_at_cursor).abs() / price_at_cursor < 1e-4);
        // Manual price scales are preserved by refresh_scales and time zoom.
        chart.refresh_scales();
        let manual_min = chart.panes[0].price_scale.min;
        chart.wheel(
            pointer(plot.x + 100.0, cursor.y),
            120.0,
            InputModifiers::NONE,
        );
        assert_eq!(chart.panes[0].price_scale.min, manual_min);
        assert!(!chart.panes[0].price_scale.auto);
        // reset_view restores auto price scale.
        chart.reset_view();
        assert!(chart.panes[0].price_scale.auto);
        // Ctrl+wheel near the time axis is ignored.
        assert_eq!(
            chart.wheel(
                pointer(plot.x + 100.0, 499.0),
                120.0,
                InputModifiers::ctrl()
            ),
            None
        );
    }

    #[test]
    fn auto_price_scale_follows_data_until_manually_scaled() {
        let mut chart = chart();
        let before = chart.panes[0].price_scale.max;
        // Append much higher bars; refresh_scales auto-fits the visible range.
        let mut bars = chart.panes[0].series.bars.clone();
        for index in 60..80 {
            let base = 250.0 + index as f64;
            bars.push(bar(
                index as i64 * 60_000,
                base,
                base + 2.0,
                base - 2.0,
                base + 1.0,
                5.0,
            ));
        }
        chart.panes[0].series.bars = bars;
        chart.reset_view();
        assert!(chart.panes[0].price_scale.max > before + 50.0);
        // Manual scale is not overwritten by refresh_scales.
        chart.panes[0].price_scale.set_manual(10.0, 20.0);
        chart.refresh_scales();
        assert_eq!(
            (
                chart.panes[0].price_scale.min,
                chart.panes[0].price_scale.max
            ),
            (10.0, 20.0)
        );
        // Auto-fit excludes bars scrolled out of view.
        let mut zoomed = self::chart();
        zoomed.panes[0].time_scale.bar_width = 20.0;
        zoomed.panes[0].time_scale.right_offset = 0.0;
        zoomed.panes[0].time_scale.pan_pixels(0.0, 700.0, 60);
        let visible = zoomed.transform(0).expect("transform").price;
        let first_visible = zoomed.panes[0]
            .time_scale
            .data_range(zoomed.plot_rect(0).expect("plot").w, 60)
            .map(|(first, _)| first)
            .unwrap_or(0);
        assert!(first_visible > 0);
        let expected_low = zoomed.panes[0].series.bars[first_visible].low();
        assert!(
            visible.min <= expected_low,
            "auto fit starts at the first visible bar"
        );
    }

    #[test]
    fn crosshair_snaps_to_bar_and_ohlc_with_magnet() {
        let mut chart = chart();
        let tf = chart.transform(0).expect("transform");
        // Hover bar 20, slightly off its centre and near bar 20's high.
        let bar20 = chart.panes[0].series.sample_at(20).expect("bar");
        let x = tf.index_to_x(20.0) + 2.0;
        let y = tf.price_to_y(bar20.high) + 0.5;
        chart.pointer_move(pointer(x, y), InputModifiers::NONE);
        let info = chart.crosshair_info().expect("crosshair");
        assert_eq!(info.pane, 0);
        assert_eq!(info.bar_index, Some(20));
        assert_eq!(info.bar.map(|sample| sample.time), Some(20 * 60_000));
        assert!(!info.snapped_to_ohlc);
        assert!((info.price - tf.y_to_price(y)).abs() < 1e-6);
        // With magnet on the price snaps to the nearest OHLC.
        chart.set_magnet(true);
        chart.pointer_move(pointer(x, y), InputModifiers::NONE);
        let info = chart.crosshair_info().expect("crosshair");
        assert!(info.snapped_to_ohlc);
        assert_eq!(info.price, bar20.high);
        // Legend follows the hovered bar and includes study values.
        chart.panes[0].add_study(StudyPlot::overlay(
            "sma",
            "sma",
            "SMA",
            PlotKind::Line,
            chart.theme.series[0],
            (0..60).map(|index| index as f64).collect(),
        ));
        let legend = chart.legend_info(0).expect("legend");
        assert_eq!(legend.bar.map(|sample| sample.time), Some(20 * 60_000));
        assert_eq!(legend.plots.len(), 1);
        assert_eq!(legend.plots[0].value, Some(20.0));
        assert!((legend.change.unwrap() - (bar20.close - bar20.open)).abs() < 1e-9);
        // Leaving clears the crosshair; hovering the time axis does not set it.
        chart.pointer_leave();
        assert!(chart.crosshair_info().is_none());
        chart.pointer_move(pointer(100.0, 495.0), InputModifiers::NONE);
        assert!(chart.crosshair_info().is_none());
        // Hovering an extrapolated empty slot to the right of the data snaps the vertical line to
        // that slot, reports the extrapolated slot time, has no bar, and keeps the legend and
        // study values on the latest bar.
        let total = chart.panes[0].series.total_slots();
        let right = pointer(730.0, 200.0);
        let expected_slot = tf.x_to_index(right.x).round() as usize;
        assert!(
            expected_slot >= total,
            "expected an empty extrapolated slot, got {expected_slot}"
        );
        chart.pointer_move(right, InputModifiers::NONE);
        let info = chart.crosshair_info().expect("extrapolated crosshair");
        assert_eq!(info.bar_index, Some(expected_slot));
        assert!(info.bar.is_none());
        assert_eq!(info.time, Some(tf.index_to_time(expected_slot as f32)));
        assert_eq!(info.time, Some(expected_slot as i64 * 60_000));
        assert!(!info.snapped_to_ohlc);
        let legend = chart.legend_info(0).expect("legend");
        assert_eq!(legend.bar.map(|sample| sample.time), Some(59 * 60_000));
        assert_eq!(legend.plots[0].value, Some(59.0));
        assert!(chart.legend_info(5).is_none());
    }

    #[test]
    fn one_click_tools_create_horizontal_vertical_and_text_drawings() {
        let mut chart = chart();
        let tf = chart.transform(0).expect("transform");
        let plot = tf.plot;
        let click = pointer(plot.x + 200.0, plot.y + 120.0);

        chart.set_drawing_tool(DrawingTool::HorizontalLine);
        let event = chart.pointer_down(click, InputModifiers::NONE);
        let id = match event {
            Some(ChartEvent::DrawingCreated(id)) => id,
            other => panic!("expected DrawingCreated, got {other:?}"),
        };
        assert_eq!(chart.selection, Some(id));
        let drawing = chart.drawing(id).expect("drawing");
        assert_eq!(drawing.tool, DrawingTool::HorizontalLine);
        assert_eq!(drawing.anchors.len(), 1);
        assert!((drawing.anchors[0].price - tf.y_to_price(click.y)).abs() < 1.0);

        chart.set_drawing_tool(DrawingTool::VerticalLine);
        let Some(ChartEvent::DrawingCreated(v_id)) =
            chart.pointer_down(click, InputModifiers::NONE)
        else {
            panic!("vertical line created");
        };
        assert_eq!(
            chart.drawing(v_id).expect("drawing").tool,
            DrawingTool::VerticalLine
        );

        chart.set_drawing_tool(DrawingTool::Text);
        let Some(ChartEvent::DrawingCreated(t_id)) =
            chart.pointer_down(click, InputModifiers::NONE)
        else {
            panic!("text created");
        };
        assert_eq!(chart.drawing(t_id).expect("text").anchors.len(), 1);
        assert!(chart.set_drawing_text(t_id, "Note"));

        // Clicking outside the primary pane's main plot creates nothing.
        chart.set_drawing_tool(DrawingTool::HorizontalLine);
        assert_eq!(
            chart.pointer_down(pointer(790.0, 100.0), InputModifiers::NONE),
            None
        );
        assert_eq!(chart.drawings.len(), 3);
    }

    #[test]
    fn two_click_tools_create_drawings_and_shift_constrains_trendline_angles() {
        let mut chart = chart();
        let tf = chart.transform(0).expect("transform");
        let plot = tf.plot;
        let a = pointer(plot.x + 120.0, plot.y + 100.0);
        let b = pointer(plot.x + 320.0, plot.y + 104.0);

        // Trendline: first click arms the preview, moves update it, second click creates.
        chart.set_drawing_tool(DrawingTool::Trendline);
        assert_eq!(chart.pointer_down(a, InputModifiers::NONE), None);
        assert!(chart.pending.is_some());
        assert_eq!(chart.pointer_move(b, InputModifiers::shift()), None);
        let pending = chart.pending.as_ref().expect("pending");
        let start_px = tf.anchor_to_point(&pending.start);
        let end_px = tf.anchor_to_point(&pending.current);
        assert!(
            (end_px.y - start_px.y).abs() < 0.01,
            "shift makes preview horizontal"
        );
        let event = chart.pointer_down(b, InputModifiers::shift());
        let Some(ChartEvent::DrawingCreated(id)) = event else {
            panic!("trendline created, got {event:?}");
        };
        assert!(chart.pending.is_none());
        let drawing = chart.drawing(id).expect("drawing");
        assert_eq!(drawing.tool, DrawingTool::Trendline);
        assert_eq!(drawing.anchors.len(), 2);
        let p0 = tf.anchor_to_point(&drawing.anchors[0]);
        let p1 = tf.anchor_to_point(&drawing.anchors[1]);
        assert!((p0.y - p1.y).abs() < 0.01);
        assert!((p1.x - b.x).abs() < 0.5);

        // Rectangles, Fibonacci and Measure complete on the second click without shift.
        for tool in [
            DrawingTool::Rectangle,
            DrawingTool::Fibonacci,
            DrawingTool::Measure,
            DrawingTool::Ray,
        ] {
            chart.set_drawing_tool(tool);
            assert_eq!(chart.pointer_down(a, InputModifiers::NONE), None);
            let event = chart.pointer_down(b, InputModifiers::NONE);
            assert!(
                matches!(event, Some(ChartEvent::DrawingCreated(_))),
                "{tool:?}"
            );
        }
        assert_eq!(chart.drawings.len(), 5);
        // Escape cancels a pending preview.
        chart.set_drawing_tool(DrawingTool::Trendline);
        chart.pointer_down(a, InputModifiers::NONE);
        assert!(chart.cancel_pending());
        assert!(!chart.cancel_pending());
        // A click outside the plot while armed creates nothing.
        chart.pointer_down(pointer(790.0, 100.0), InputModifiers::NONE);
        assert!(!chart.cancel_pending());
    }

    #[test]
    fn magnet_snaps_created_anchors_to_ohlc() {
        let mut chart = chart();
        chart.set_magnet(true);
        let tf = chart.transform(0).expect("transform");
        let bar5 = chart.panes[0].series.sample_at(5).expect("bar");
        let x = tf.index_to_x(5.0) + 3.0;
        let y = tf.price_to_y(bar5.low) - 2.0;
        chart.set_drawing_tool(DrawingTool::HorizontalLine);
        let Some(ChartEvent::DrawingCreated(id)) =
            chart.pointer_down(pointer(x, y), InputModifiers::NONE)
        else {
            panic!("created");
        };
        let anchor = chart.drawing(id).expect("drawing").anchors[0];
        assert_eq!(anchor.time, bar5.time);
        assert_eq!(anchor.price, bar5.low);
    }

    #[test]
    fn select_tool_hits_moves_resizes_and_respects_shift_constraint() {
        let mut chart = chart();
        let tf = chart.transform(0).expect("transform");
        // Create a trendline directly with known data anchors.
        let id = chart
            .create_drawing(
                DrawingTool::Trendline,
                vec![
                    DataAnchor::new(10 * 60_000, 110.0),
                    DataAnchor::new(30 * 60_000, 130.0),
                ],
            )
            .expect("created");
        let p0 = tf.anchor_to_point(&chart.drawing(id).expect("drawing").anchors[0]);
        let p1 = tf.anchor_to_point(&chart.drawing(id).expect("drawing").anchors[1]);
        let mid = pointer((p0.x + p1.x) * 0.5, (p0.y + p1.y) * 0.5);

        // Move the whole drawing by dragging its body.
        chart.pointer_down(mid, InputModifiers::NONE);
        let moved_event =
            chart.pointer_move(pointer(mid.x + 20.0, mid.y - 10.0), InputModifiers::NONE);
        assert_eq!(moved_event, Some(ChartEvent::DrawingModified(id)));
        chart.pointer_up(pointer(mid.x + 20.0, mid.y - 10.0), InputModifiers::NONE);
        let new_p0 = tf.anchor_to_point(&chart.drawing(id).expect("drawing").anchors[0]);
        assert!((new_p0.x - p0.x - 20.0).abs() < 0.05);
        assert!((new_p0.y - p0.y + 10.0).abs() < 0.05);

        // Deselect by clicking on empty space, which starts a pan instead of modifying.
        let empty = pointer(700.0, 40.0);
        let selection_event = chart.pointer_down(empty, InputModifiers::NONE);
        assert_eq!(selection_event, Some(ChartEvent::DrawingSelected(None)));
        assert_eq!(chart.selection, None);
        chart.pointer_up(empty, InputModifiers::NONE);

        // Clicking the body selects it again.
        let p0 = tf.anchor_to_point(&chart.drawing(id).expect("drawing").anchors[0]);
        let p1 = tf.anchor_to_point(&chart.drawing(id).expect("drawing").anchors[1]);
        let mid = pointer((p0.x + p1.x) * 0.5, (p0.y + p1.y) * 0.5);
        assert_eq!(
            chart.pointer_down(mid, InputModifiers::NONE),
            Some(ChartEvent::DrawingSelected(Some(id)))
        );
        chart.pointer_up(mid, InputModifiers::NONE);

        // Resize the end handle to the right of the start at nearly the same height (shift).
        chart.pointer_down(p1, InputModifiers::NONE);
        let target = pointer(p1.x + 60.0, p0.y + 4.0);
        let resize_event = chart.pointer_move(target, InputModifiers::shift());
        assert_eq!(resize_event, Some(ChartEvent::DrawingModified(id)));
        assert_eq!(
            chart.pointer_up(target, InputModifiers::shift()),
            Some(ChartEvent::DrawingModified(id))
        );
        let p1_after = tf.anchor_to_point(&chart.drawing(id).expect("drawing").anchors[1]);
        assert!(
            (p1_after.y - p0.y).abs() < 0.05,
            "shift snaps to horizontal"
        );
        assert!((p1_after.x - target.x).abs() < 0.5);

        // A click without movement does not report a modification.
        chart.pointer_down(mid, InputModifiers::NONE);
        assert_eq!(chart.pointer_up(mid, InputModifiers::NONE), None);
    }

    #[test]
    fn all_thirteen_tools_are_hit_testable_through_the_chart() {
        let mut chart = chart();
        let tf = chart.transform(0).expect("transform");
        let plot = tf.plot;
        let a = DataAnchor::new(10 * 60_000, 110.0);
        let b = DataAnchor::new(25 * 60_000, 140.0);
        let circle_a = DataAnchor::new(28 * 60_000, 120.0);
        let circle_b = DataAnchor::new(34 * 60_000, 150.0);
        let path = vec![
            DataAnchor::new(36 * 60_000, 115.0),
            DataAnchor::new(39 * 60_000, 155.0),
            DataAnchor::new(42 * 60_000, 125.0),
        ];
        let brush = vec![
            DataAnchor::new(43 * 60_000, 120.0),
            DataAnchor::new(45 * 60_000, 160.0),
            DataAnchor::new(47 * 60_000, 130.0),
        ];
        let pos_a = DataAnchor::new(48 * 60_000, 130.0);
        let pos_b = DataAnchor::new(54 * 60_000, 170.0);
        let ids: Vec<DrawingId> = [
            (DrawingTool::Trendline, vec![a, b]),
            (DrawingTool::Ray, vec![a, b]),
            (DrawingTool::HorizontalLine, vec![a]),
            (DrawingTool::VerticalLine, vec![a]),
            (DrawingTool::Rectangle, vec![a, b]),
            (DrawingTool::Fibonacci, vec![a, b]),
            (DrawingTool::Text, vec![a]),
            (DrawingTool::Measure, vec![a, b]),
            (DrawingTool::Circle, vec![circle_a, circle_b]),
            (DrawingTool::Path, path.clone()),
            (DrawingTool::Brush, brush.clone()),
            (DrawingTool::LongPosition, vec![pos_a, pos_b]),
            (DrawingTool::ShortPosition, vec![pos_a, pos_b]),
        ]
        .into_iter()
        .map(|(tool, anchors)| chart.create_drawing(tool, anchors).expect("created"))
        .collect();
        chart.set_drawing_text(ids[6], "Label");
        chart.selection = None;
        // Each tool's unique target pixel for selection.
        let pa = tf.anchor_to_point(&a);
        let pb = tf.anchor_to_point(&b);
        let ca = tf.anchor_to_point(&circle_a);
        let cb = tf.anchor_to_point(&circle_b);
        let path_a = tf.anchor_to_point(&path[0]);
        let path_b = tf.anchor_to_point(&path[1]);
        let brush_a = tf.anchor_to_point(&brush[0]);
        let brush_b = tf.anchor_to_point(&brush[1]);
        let pos_a_px = tf.anchor_to_point(&pos_a);
        let pos_b_px = tf.anchor_to_point(&pos_b);
        let targets = [
            pointer((pa.x + pb.x) * 0.5, (pa.y + pb.y) * 0.5), // trendline
            pointer(pb.x + (pb.x - pa.x), pb.y + (pb.y - pa.y)), // ray extension
            pointer(plot.x + 50.0, tf.price_to_y(a.price)),    // horizontal
            pointer(tf.anchor_to_point(&a).x, plot.y + 40.0),  // vertical
            pointer((pa.x + pb.x) * 0.5, (pa.y + pb.y) * 0.5), // rectangle interior
            pointer((pa.x + pb.x) * 0.5, (pa.y + pb.y) * 0.5), // fibonacci interior
            pointer(pa.x + 12.0, pa.y + 8.0),                  // text box
            pointer((pa.x + pb.x) * 0.5, (pa.y + pb.y) * 0.5), // measure interior
            pointer((ca.x + cb.x) * 0.5, (ca.y + cb.y) * 0.5), // circle centre
            pointer((path_a.x + path_b.x) * 0.5, (path_a.y + path_b.y) * 0.5), // path segment
            pointer((brush_a.x + brush_b.x) * 0.5, (brush_a.y + brush_b.y) * 0.5), // brush segment
            pointer(
                (pos_a_px.x + pos_b_px.x) * 0.5,
                (pos_a_px.y + pos_b_px.y) * 0.5,
            ), // long box
            pointer(
                (pos_a_px.x + pos_b_px.x) * 0.5,
                (pos_a_px.y + pos_b_px.y) * 0.5,
            ), // short box
        ];
        // Only the topmost drawing at a shared pixel is selected; hiding topmost ones exposes
        // the drawings underneath.
        let mut selected_tools = Vec::new();
        for (index, target) in targets.iter().enumerate() {
            // Hide everything above so the target drawing is topmost at this pixel.
            for id in &ids[index + 1..] {
                chart.set_drawing_visible(*id, false);
            }
            if index > 0 {
                chart.set_drawing_visible(ids[index], true);
            }
            chart.selection = None;
            chart.pointer_down(*target, InputModifiers::NONE);
            chart.pointer_up(*target, InputModifiers::NONE);
            if let Some(drawing) = chart.selected_drawing() {
                selected_tools.push(drawing.tool);
            }
            for id in &ids {
                chart.set_drawing_visible(*id, true);
            }
        }
        assert_eq!(selected_tools, DrawingTool::DRAWING_TOOLS.to_vec());
    }

    #[test]
    fn drawing_mutations_lock_hide_duplicate_zorder_and_restore() {
        let mut chart = chart();
        let id = chart
            .create_drawing(
                DrawingTool::Rectangle,
                vec![
                    DataAnchor::new(10 * 60_000, 110.0),
                    DataAnchor::new(20 * 60_000, 125.0),
                ],
            )
            .expect("created");
        let snapshot = chart.snapshot_drawings();
        assert_eq!(snapshot.len(), 1);

        // Duplicate shifts by one bar, gets a new id and becomes selected.
        let dup = chart.duplicate_drawing(id).expect("duplicated");
        assert_ne!(dup, id);
        assert_eq!(chart.selection, Some(dup));
        let original = chart.drawing(id).expect("original");
        let copy = chart.drawing(dup).expect("copy");
        assert_eq!(copy.anchors[0].time, original.anchors[0].time + 60_000);
        assert_eq!(chart.drawings.len(), 2);

        // Z-order helpers.
        assert_eq!(chart.drawing_index(dup), Some(1));
        assert!(chart.send_to_back(dup));
        assert_eq!(chart.drawing_index(dup), Some(0));
        assert!(chart.bring_to_front(dup));
        assert_eq!(chart.drawing_index(dup), Some(1));
        assert!(chart.lower_drawing(dup));
        assert_eq!(chart.drawing_index(dup), Some(0));
        assert!(!chart.lower_drawing(dup));
        assert!(chart.raise_drawing(dup));
        assert!(!chart.raise_drawing(dup));
        assert!(chart.bring_to_front(dup));

        // Lock prevents hit-testing; hide clears the selection.
        chart.select_drawing(Some(dup));
        assert!(chart.set_drawing_locked(dup, true));
        let tf = chart.transform(0).expect("transform");
        let center = {
            let drawing = chart.drawing(dup).expect("copy");
            let a = tf.anchor_to_point(&drawing.anchors[0]);
            let b = tf.anchor_to_point(&drawing.anchors[1]);
            pointer((a.x + b.x) * 0.5, (a.y + b.y) * 0.5)
        };
        // Topmost is locked, so the click falls through to the unlocked original underneath.
        let event = chart.pointer_down(center, InputModifiers::NONE);
        assert_eq!(event, Some(ChartEvent::DrawingSelected(Some(id))));
        chart.pointer_up(center, InputModifiers::NONE);
        assert!(chart.set_drawing_locked(dup, false));
        assert!(chart.set_drawing_visible(dup, false));
        assert!(!chart.drawing(dup).expect("copy").visible);
        chart.select_drawing(Some(dup));
        assert!(chart.set_drawing_visible(dup, true));
        chart.select_drawing(Some(dup));
        assert!(chart.set_drawing_visible(dup, false));
        assert_eq!(
            chart.selection, None,
            "hiding the selected drawing clears the selection"
        );

        // Style, text and anchors.
        let style = DrawingStyle::new().with_width(3.0).with_fill_alpha(12);
        assert!(chart.set_drawing_style(id, style.clone()));
        assert_eq!(chart.drawing(id).expect("original").style, style);
        assert!(chart.set_drawing_text(id, "Box"));
        assert_eq!(
            chart.drawing(id).expect("original").text.as_deref(),
            Some("Box")
        );
        let invalid_anchors = vec![DataAnchor::new(0, 1.0)];
        assert!(!chart.set_drawing_anchors(id, invalid_anchors));
        let valid_anchors = vec![
            DataAnchor::new(5 * 60_000, 100.0),
            DataAnchor::new(8 * 60_000, 101.0),
        ];
        assert!(chart.set_drawing_anchors(id, valid_anchors.clone()));
        assert_eq!(chart.drawing(id).expect("original").anchors, valid_anchors);

        // Nudge moves the selected drawing in pixel space.
        let before = tf.anchor_to_point(&chart.drawing(id).expect("original").anchors[0]);
        assert!(chart.nudge_drawing(id, 8.0, 4.0));
        let after = tf.anchor_to_point(&chart.drawing(id).expect("original").anchors[0]);
        assert!((after.x - before.x - 8.0).abs() < 0.05);
        assert!((after.y - before.y - 4.0).abs() < 0.05);

        // Delete returns the removed drawing and clears the selection.
        let removed = chart.delete_drawing(id).expect("deleted");
        assert_eq!(removed.id, id);
        assert_eq!(chart.drawings.len(), 1);
        assert_eq!(chart.selection, None);
        assert!(chart.delete_drawing(id).is_none());

        // Restore the original snapshot (undo): ids and locks come back, allocator advances.
        chart.restore_drawings(snapshot);
        assert_eq!(chart.drawings.len(), 1);
        assert_eq!(chart.drawings[0].id, id);
        let fresh = chart
            .create_drawing(DrawingTool::HorizontalLine, vec![DataAnchor::new(0, 100.0)])
            .expect("created after restore");
        assert!(fresh.raw() > id.raw());
        // Invalid drawings are skipped on restore and missing selections cleared.
        chart.selection = Some(DrawingId(999));
        chart.restore_drawings(vec![Drawing::new(
            DrawingId(50),
            DrawingTool::Rectangle,
            vec![DataAnchor::new(0, 1.0)],
        )]);
        assert!(chart.drawings.is_empty());
        assert_eq!(chart.selection, None);
        // Creation validation.
        assert!(chart.create_drawing(DrawingTool::Select, vec![]).is_none());
        assert!(
            chart
                .create_drawing(DrawingTool::Trendline, vec![DataAnchor::new(0, 1.0)])
                .is_none()
        );
        assert!(
            chart
                .create_drawing(
                    DrawingTool::Trendline,
                    vec![DataAnchor::new(0, f64::NAN), DataAnchor::new(0, 1.0)]
                )
                .is_none()
        );
        let added = chart
            .add_drawing(Drawing::new(
                DrawingId(77),
                DrawingTool::HorizontalLine,
                vec![DataAnchor::new(0, 100.0)],
            ))
            .expect("added");
        assert_eq!(
            added,
            DrawingId(1),
            "fresh ids restart after restoring an empty list"
        );
        assert_eq!(chart.drawing(added).expect("added").id, added);
        assert!(
            chart
                .add_drawing(Drawing::new(DrawingId(2), DrawingTool::Select, vec![]))
                .is_none()
        );
    }

    #[test]
    fn fibonacci_and_measure_geometry_flow_through_chart_transforms() {
        let mut chart = chart();
        let fib = chart
            .create_drawing(
                DrawingTool::Fibonacci,
                vec![
                    DataAnchor::new(5 * 60_000, 100.0),
                    DataAnchor::new(20 * 60_000, 200.0),
                ],
            )
            .expect("fib");
        let prices = fibonacci_prices(chart.drawing(fib).expect("fib"));
        assert_eq!(prices.len(), 7);
        assert_eq!(prices[3], (0.5, 150.0));
        let measure = chart
            .create_drawing(
                DrawingTool::Measure,
                vec![
                    DataAnchor::new(5 * 60_000, 100.0),
                    DataAnchor::new(15 * 60_000, 110.0),
                ],
            )
            .expect("measure");
        let tf = chart.transform(0).expect("transform");
        let stats = tf
            .measure_stats(chart.drawing(measure).expect("measure"))
            .expect("stats");
        assert_eq!(stats.bars, 10);
        assert!((stats.percent - 10.0).abs() < 1e-9);
        assert!((stats.price_delta - 10.0).abs() < 1e-9);
        assert_eq!(stats.duration_ms, 10 * 60_000);
        let handles = handle_positions(chart.drawing(measure).expect("measure"), &tf);
        assert_eq!(handles.len(), 2);
    }

    #[test]
    fn shared_time_axis_uses_upper_pane_when_bottom_pane_is_empty() {
        let mut chart = Chart::empty(Rect::new(0.0, 0.0, 640.0, 420.0), ChartTheme::dark());
        let mut upper = PaneModel::new(PaneId(1), "UPPER", series(80));
        upper.time_scale = TimeScale::with_bar_width(6.0);
        chart.add_pane(upper);
        chart.panes[0].time_scale = TimeScale::with_bar_width(6.0);
        let lower = PaneModel::new(
            PaneId(2),
            "EMPTY",
            SeriesData::new("EMPTY", SeriesKind::Candles, Vec::new()),
        );
        chart.add_pane(lower);
        assert!(chart.panes[1].series.is_empty());
        let layout = chart.layout();
        let upper_plot = layout.plots[0].main_plot;
        let expected_ticks = time_ticks(
            &chart.panes[0].time_scale,
            &chart.panes[0].series,
            upper_plot.x,
            upper_plot.w,
            chart.resolved_timezone(),
            12,
        );
        assert!(!expected_ticks.is_empty());
        let expected_labels: Vec<String> = expected_ticks
            .iter()
            .map(|tick| tick.label.clone())
            .collect();
        let list = chart.build_display_list();
        let axis_bottom = layout.time_axis.bottom();
        let axis_top = layout.time_axis.y;
        let axis_labels: Vec<String> = list
            .items
            .iter()
            .filter_map(|item| match item {
                DisplayItem::Text { text, y, .. } if *y >= axis_top && *y < axis_bottom => {
                    Some(text.clone())
                }
                _ => None,
            })
            .collect();
        assert!(
            axis_labels
                .iter()
                .any(|label| expected_labels.contains(label)),
            "shared time axis labels {axis_labels:?} should include upper-pane ticks {expected_labels:?}"
        );
        // Tick marks exist on the shared time axis even though the bottom pane has no bars.
        let tick_marks = list
            .items
            .iter()
            .filter(|item| match item {
                DisplayItem::Line { from, to, .. } => {
                    from.y >= axis_top && to.y <= axis_top + 6.0 && from.x == to.x
                }
                _ => false,
            })
            .count();
        assert!(tick_marks >= 2, "expected tick marks, found {tick_marks}");
    }

    #[test]
    fn empty_and_degenerate_charts_never_panic() {
        let empty = SeriesData::new("EMPTY", SeriesKind::Candles, Vec::new());
        let mut chart = Chart::new(Rect::new(0.0, 0.0, 640.0, 400.0), empty);
        assert!(chart.transform(0).is_some());
        assert!(
            chart
                .legend_info(0)
                .is_some_and(|legend| legend.bar.is_none())
        );
        chart.pointer_move(pointer(100.0, 100.0), InputModifiers::NONE);
        let info = chart
            .crosshair_info()
            .expect("free crosshair on empty chart");
        assert!(info.bar.is_none());
        assert!(info.price.is_finite());
        chart.pointer_down(pointer(100.0, 100.0), InputModifiers::NONE);
        chart.pointer_move(pointer(140.0, 100.0), InputModifiers::NONE);
        chart.pointer_up(pointer(140.0, 100.0), InputModifiers::NONE);
        assert!(chart.zoom_in());
        assert!(chart.zoom_out());
        assert!(
            chart
                .wheel(pointer(100.0, 100.0), 120.0, InputModifiers::NONE)
                .is_some()
        );
        chart.reset_view();
        chart.refresh_scales();

        // Zero panes and zero area.
        let mut none = Chart::empty(Rect::new(0.0, 0.0, 0.0, 0.0), ChartTheme::light());
        let layout = none.layout();
        assert!(layout.plots.is_empty());
        assert!(none.pane_at(pointer(10.0, 10.0)).is_none());
        assert!(none.transform(0).is_none());
        assert_eq!(
            none.pointer_down(pointer(0.0, 0.0), InputModifiers::NONE),
            None
        );
        assert_eq!(
            none.wheel(pointer(0.0, 0.0), 100.0, InputModifiers::NONE),
            None
        );
        none.fit_time_all();
        none.reset_view();
        none.refresh_scales();
        none.pointer_leave();

        // NaN area and NaN pointer inputs.
        let mut nan_chart = Chart::new(Rect::new(f32::NAN, 0.0, f32::NAN, 300.0), series(5));
        let _ = nan_chart.layout();
        assert_eq!(
            nan_chart.pointer_down(pointer(f32::NAN, f32::NAN), InputModifiers::NONE),
            None
        );
        assert_eq!(
            nan_chart.pointer_move(pointer(f32::INFINITY, 0.0), InputModifiers::NONE),
            None
        );
        assert_eq!(
            nan_chart.wheel(pointer(10.0, 10.0), f32::NAN, InputModifiers::NONE),
            None
        );
        // A series whose prices are all identical maps cleanly.
        let flat: Vec<ClosedBar> = (0..10)
            .map(|index| bar(index as i64 * 60_000, 50.0, 50.0, 50.0, 50.0, 0.0))
            .collect();
        let mut flat_chart = Chart::new(
            Rect::new(0.0, 0.0, 400.0, 300.0),
            SeriesData::new("FLAT", SeriesKind::Line, flat),
        );
        flat_chart.refresh_scales();
        assert!(flat_chart.panes[0].price_scale.max > flat_chart.panes[0].price_scale.min);
        let tf = flat_chart.transform(0).expect("transform");
        assert!(tf.price_to_y(50.0).is_finite());
    }

    #[test]
    fn panes_with_independent_time_scales_only_move_the_active_pane() {
        let mut chart = Chart::empty(Rect::new(0.0, 0.0, 800.0, 560.0), ChartTheme::dark());
        chart.add_pane(PaneModel::new(PaneId(1), "A", series(80)));
        chart.add_pane(PaneModel::new(PaneId(2), "B", series(80)));
        chart.sync_time = false;
        chart.active_pane = 1;
        let before_other = chart.panes[0].time_scale;
        let before_active = chart.panes[1].time_scale;
        let layout = chart.layout();
        let plot = layout.plots[1].main_plot;
        let cursor = pointer(plot.x + 200.0, plot.y + 80.0);
        assert!(chart.wheel(cursor, 120.0, InputModifiers::NONE).is_some());
        assert_eq!(chart.panes[0].time_scale, before_other);
        assert_ne!(chart.panes[1].time_scale, before_active);
        let active_after = chart.panes[1].time_scale;
        assert!(chart.pan_by_bars(1.0));
        assert_eq!(chart.panes[0].time_scale, before_other);
        assert_ne!(chart.panes[1].time_scale, active_after);
        // With sync on, both panes zoom together.
        chart.sync_time = true;
        chart.panes[0].time_scale = chart.panes[1].time_scale;
        let both_before = chart.panes[1].time_scale.bar_width;
        assert!(chart.zoom_in());
        assert_eq!(chart.panes[0].time_scale, chart.panes[1].time_scale);
        assert!(chart.panes[0].time_scale.bar_width > both_before);
        // Price pan on a manual scale.
        let mut manual = PriceScale::manual(100.0, 200.0).expect("manual");
        assert!(!manual.auto);
        chart.panes[1].price_scale = manual.clone();
        manual.pan_pixels(10.0, 0.0, 100.0);
        assert!(manual.min > 100.0);
    }

    fn free_drawing_translation(
        start: &[DataAnchor],
        tf: &PlotTransform,
        press: Point,
        last: Point,
    ) -> Vec<DataAnchor> {
        let mut drawing = Drawing::new(DrawingId(999), DrawingTool::Trendline, start.to_vec());
        translate_drawing(&mut drawing, tf, last.x - press.x, last.y - press.y);
        drawing.anchors
    }

    #[test]
    fn ctrl_snap_creation_all_tools_and_pending_release_reverts_immediately() {
        // Every drawing tool snaps its created points to the nearest OHLC while the snap
        // modifier is held, through the single shared helper.
        for tool in DrawingTool::DRAWING_TOOLS
            .into_iter()
            .filter(|tool| tool.requires_two_clicks() || tool.is_one_click())
        {
            let mut chart = chart();
            let tf = chart.transform(0).expect("transform");
            let bar5 = chart.panes[0].series.sample_at(5).expect("bar 5");
            let bar12 = chart.panes[0].series.sample_at(12).expect("bar 12");
            let first = pointer(tf.index_to_x(5.0) + 2.5, tf.price_to_y(bar5.high - 0.4));
            let second = pointer(tf.index_to_x(12.0) - 2.5, tf.price_to_y(bar12.low + 0.4));
            let expected_first = snap_pixel(&chart.panes[0].series, &tf, first, true).anchor;
            let expected_second = snap_pixel(&chart.panes[0].series, &tf, second, true).anchor;
            assert_eq!(expected_first.time, bar5.time);
            assert_eq!(expected_first.price, bar5.high);
            assert_eq!(expected_second.time, bar12.time);
            assert_eq!(expected_second.price, bar12.low);
            chart.set_drawing_tool(tool);
            // Ctrl from the event modifiers alone (no latched snap modifier yet).
            let id = match chart.pointer_down(first, InputModifiers::ctrl()) {
                Some(ChartEvent::DrawingCreated(id)) => id,
                None if tool.requires_two_clicks() => {
                    match chart.pointer_down(second, InputModifiers::ctrl()) {
                        Some(ChartEvent::DrawingCreated(id)) => id,
                        other => panic!("{tool:?}: expected DrawingCreated, got {other:?}"),
                    }
                }
                other => panic!("{tool:?}: unexpected {other:?}"),
            };
            let drawing = chart.drawing(id).expect("drawing");
            assert_eq!(drawing.anchors[0], expected_first, "{tool:?} first anchor");
            if tool.requires_two_clicks() {
                assert_eq!(
                    drawing.anchors[1], expected_second,
                    "{tool:?} second anchor"
                );
            } else {
                assert_eq!(drawing.anchors.len(), 1);
            }
        }

        // Two-click pending preview: Ctrl snaps the placed start and the live preview;
        // releasing the latched snap modifier at the same raw pixel returns the preview to its
        // free anchor immediately, without another pointer move, while the start stays placed.
        let mut chart = chart();
        let tf = chart.transform(0).expect("transform");
        let bar5 = chart.panes[0].series.sample_at(5).expect("bar 5");
        let bar12 = chart.panes[0].series.sample_at(12).expect("bar 12");
        let first = pointer(tf.index_to_x(5.0) + 2.0, tf.price_to_y(bar5.high - 0.4));
        let second = pointer(tf.index_to_x(12.0) - 2.0, tf.price_to_y(bar12.low + 0.4));
        let free_second = snap_pixel(&chart.panes[0].series, &tf, second, false).anchor;
        assert_ne!(free_second.price, bar12.low);
        chart.set_drawing_tool(DrawingTool::Trendline);
        assert!(chart.set_snap_modifier(true));
        assert!(chart.snap_modifier());
        assert_eq!(chart.pointer_down(first, InputModifiers::NONE), None);
        assert_eq!(
            chart.pending.as_ref().expect("pending").start.price,
            bar5.high
        );
        assert_eq!(chart.pointer_move(second, InputModifiers::NONE), None);
        let pending = chart.pending.as_ref().expect("pending");
        assert_eq!(pending.current.time, bar12.time);
        assert_eq!(pending.current.price, bar12.low);
        // Release Ctrl at the same pixel: preview becomes free immediately.
        assert!(chart.set_snap_modifier(false));
        assert!(!chart.snap_modifier());
        let pending = chart.pending.as_ref().expect("pending survives release");
        assert_eq!(pending.current.time, free_second.time);
        assert!((pending.current.price - free_second.price).abs() < 1e-9);
        assert_ne!(pending.current.price, bar12.low);
        assert_eq!(pending.start.price, bar5.high, "placed start stays snapped");
        // Press Ctrl again mid-preview: the live preview snaps without a pointer move.
        assert!(chart.set_snap_modifier(true));
        assert_eq!(
            chart.pending.as_ref().expect("pending").current.price,
            bar12.low
        );
        assert!(chart.set_snap_modifier(false));
        // A second click while released commits the free anchor.
        let Some(ChartEvent::DrawingCreated(id)) = chart.pointer_down(second, InputModifiers::NONE)
        else {
            panic!("trendline created");
        };
        let drawing = chart.drawing(id).expect("trendline");
        assert_eq!(drawing.anchors[0].price, bar5.high);
        assert_eq!(drawing.anchors[1].time, free_second.time);
        assert!((drawing.anchors[1].price - free_second.price).abs() < 1e-9);
        assert_ne!(drawing.anchors[1].price, bar12.low);
    }

    #[test]
    fn ctrl_snap_path_vertices_and_brush_samples() {
        // Path: every clicked vertex snaps to the nearest OHLC while Ctrl is held, and the
        // finished Path has three snapped anchors.
        let mut path_chart = chart();
        let tf = path_chart.transform(0).expect("transform");
        let bar5 = path_chart.panes[0].series.sample_at(5).expect("bar 5");
        let bar12 = path_chart.panes[0].series.sample_at(12).expect("bar 12");
        let bar20 = path_chart.panes[0].series.sample_at(20).expect("bar 20");
        let p1 = pointer(tf.index_to_x(5.0) + 2.0, tf.price_to_y(bar5.high - 0.4));
        let p2 = pointer(tf.index_to_x(12.0) - 2.0, tf.price_to_y(bar12.low + 0.4));
        let p3 = pointer(tf.index_to_x(20.0) + 2.0, tf.price_to_y(bar20.high - 0.4));
        let expected: Vec<DataAnchor> = [p1, p2, p3]
            .into_iter()
            .map(|pixel| snap_pixel(&path_chart.panes[0].series, &tf, pixel, true).anchor)
            .collect();
        assert_eq!(
            (expected[0].time, expected[0].price),
            (bar5.time, bar5.high)
        );
        assert_eq!(
            (expected[1].time, expected[1].price),
            (bar12.time, bar12.low)
        );
        assert_eq!(
            (expected[2].time, expected[2].price),
            (bar20.time, bar20.high)
        );
        path_chart.set_drawing_tool(DrawingTool::Path);
        assert_eq!(path_chart.pointer_down(p1, InputModifiers::ctrl()), None);
        assert_eq!(path_chart.pointer_down(p2, InputModifiers::ctrl()), None);
        assert_eq!(path_chart.pointer_down(p3, InputModifiers::ctrl()), None);
        let Some(ChartEvent::DrawingCreated(path_id)) = path_chart.finish_pending() else {
            panic!("expected snapped path created");
        };
        let path = path_chart.drawing(path_id).expect("path");
        assert_eq!(path.anchors, expected, "every Path vertex snaps under Ctrl");

        // Brush: the press anchor, sampled drag points and the release endpoint snap under Ctrl.
        let mut brush_chart = chart();
        let tf = brush_chart.transform(0).expect("transform");
        let bar5 = brush_chart.panes[0].series.sample_at(5).expect("bar 5");
        let bar12 = brush_chart.panes[0].series.sample_at(12).expect("bar 12");
        let bar20 = brush_chart.panes[0].series.sample_at(20).expect("bar 20");
        let start = pointer(tf.index_to_x(5.0) + 2.0, tf.price_to_y(bar5.high - 0.4));
        let middle = pointer(tf.index_to_x(12.0) - 2.0, tf.price_to_y(bar12.low + 0.4));
        let end = pointer(tf.index_to_x(20.0) + 2.0, tf.price_to_y(bar20.high - 0.4));
        let expected_start = snap_pixel(&brush_chart.panes[0].series, &tf, start, true).anchor;
        let expected_middle = snap_pixel(&brush_chart.panes[0].series, &tf, middle, true).anchor;
        let expected_end = snap_pixel(&brush_chart.panes[0].series, &tf, end, true).anchor;
        brush_chart.set_drawing_tool(DrawingTool::Brush);
        assert_eq!(
            brush_chart.pointer_down(start, InputModifiers::ctrl()),
            None
        );
        assert_eq!(
            brush_chart.pointer_move(middle, InputModifiers::ctrl()),
            None
        );
        assert_eq!(
            brush_chart
                .pending
                .as_ref()
                .expect("brush pending")
                .points
                .last()
                .copied(),
            Some(expected_middle),
            "brush drag sample snaps under Ctrl"
        );
        let Some(ChartEvent::DrawingCreated(brush_id)) =
            brush_chart.pointer_up(end, InputModifiers::ctrl())
        else {
            panic!("expected snapped brush created");
        };
        let brush = brush_chart.drawing(brush_id).expect("brush");
        assert!(brush.anchors.len() >= 3);
        assert_eq!(brush.anchors[0], expected_start, "brush start snaps");
        assert_eq!(brush.anchors[1], expected_middle, "brush sample snaps");
        assert_eq!(
            *brush.anchors.last().expect("last anchor"),
            expected_end,
            "brush release endpoint snaps"
        );
    }

    #[test]
    fn ctrl_resize_handle_snaps_release_reverts_and_drag_survives() {
        let mut chart = chart();
        let tf = chart.transform(0).expect("transform");
        let id = chart
            .create_drawing(
                DrawingTool::Trendline,
                vec![
                    DataAnchor::new(10 * 60_000, 110.0),
                    DataAnchor::new(30 * 60_000, 130.0),
                ],
            )
            .expect("created");
        chart.select_drawing(Some(id));
        let p1 = tf.anchor_to_point(&chart.drawing(id).expect("drawing").anchors[1]);
        let bar20 = chart.panes[0].series.sample_at(20).expect("bar 20");
        let target = pointer(tf.index_to_x(20.0) + 2.5, tf.price_to_y(bar20.high - 0.1));
        let snapped_anchor = snap_pixel(&chart.panes[0].series, &tf, target, true).anchor;
        assert_eq!(snapped_anchor.time, bar20.time);
        assert_eq!(snapped_anchor.price, bar20.high);
        let free_target = snap_pixel(&chart.panes[0].series, &tf, target, false).anchor;
        assert_ne!(free_target.price, bar20.high);

        chart.set_snap_modifier(true);
        assert_eq!(chart.pointer_down(p1, InputModifiers::NONE), None);
        assert_eq!(
            chart.pointer_move(target, InputModifiers::NONE),
            Some(ChartEvent::DrawingModified(id))
        );
        let resized = chart.drawing(id).expect("drawing").anchors[1];
        assert_eq!(resized, snapped_anchor);

        // Release Ctrl at the same raw pixel: the handle returns to its free target at once,
        // and the drag is still active.
        assert!(chart.set_snap_modifier(false));
        let released = chart.drawing(id).expect("drawing").anchors[1];
        assert_eq!(released.time, free_target.time);
        assert!((released.price - free_target.price).abs() < 1e-6);
        assert_ne!(released.price, bar20.high);

        // Pressing Ctrl mid-drag snaps the active handle again.
        assert!(chart.set_snap_modifier(true));
        assert_eq!(
            chart.drawing(id).expect("drawing").anchors[1],
            snapped_anchor
        );
        assert!(chart.set_snap_modifier(false));

        // The drag was not committed or lost: a later move still resizes, and pointer-up
        // reports the modification.
        let target2 = pointer(tf.index_to_x(22.0) + 1.0, tf.price_to_y(130.5));
        let free22 = snap_pixel(&chart.panes[0].series, &tf, target2, false).anchor;
        assert_eq!(
            chart.pointer_move(target2, InputModifiers::NONE),
            Some(ChartEvent::DrawingModified(id))
        );
        let moved = chart.drawing(id).expect("drawing").anchors[1];
        assert_eq!(moved.time, free22.time);
        assert!((moved.price - free22.price).abs() < 1e-6);
        assert_eq!(
            chart.pointer_up(target2, InputModifiers::NONE),
            Some(ChartEvent::DrawingModified(id))
        );
        assert_eq!(
            chart.drawing(id).expect("drawing").anchors[1].time,
            free22.time
        );

        // Event-level Ctrl works without the latched modifier too (and Shift still constrains
        // the angle while snapping).
        let p1 = tf.anchor_to_point(&chart.drawing(id).expect("drawing").anchors[1]);
        chart.pointer_down(p1, InputModifiers::NONE);
        let target3 = pointer(tf.index_to_x(18.0), tf.price_to_y(bar20.low + 0.3));
        let snapped3 = snap_pixel(&chart.panes[0].series, &tf, target3, true).anchor;
        assert_eq!(
            chart.pointer_move(target3, InputModifiers::ctrl()),
            Some(ChartEvent::DrawingModified(id))
        );
        assert_eq!(chart.drawing(id).expect("drawing").anchors[1], snapped3);
        // Without Ctrl on the next move the handle is free again.
        assert_eq!(
            chart.pointer_move(target3, InputModifiers::NONE),
            Some(ChartEvent::DrawingModified(id))
        );
        assert_ne!(chart.drawing(id).expect("drawing").anchors[1], snapped3);
        chart.pointer_up(target3, InputModifiers::NONE);
    }

    #[test]
    fn ctrl_body_drag_snaps_grab_point_release_reverts_and_drag_survives() {
        let mut chart = chart();
        let tf = chart.transform(0).expect("transform");
        let id = chart
            .create_drawing(
                DrawingTool::Trendline,
                vec![
                    DataAnchor::new(10 * 60_000, 110.0),
                    DataAnchor::new(30 * 60_000, 130.0),
                ],
            )
            .expect("created");
        chart.select_drawing(Some(id));
        let start = chart.drawing(id).expect("drawing").anchors.clone();
        let p0 = tf.anchor_to_point(&start[0]);
        let p1 = tf.anchor_to_point(&start[1]);
        let press = pointer((p0.x + p1.x) * 0.5, (p0.y + p1.y) * 0.5);
        let grab = tf.point_to_anchor(press);
        let bar20 = chart.panes[0].series.sample_at(20).expect("bar 20");
        let last = pointer(tf.index_to_x(20.0) + 2.0, tf.price_to_y(bar20.low + 0.4));
        let target = snap_pixel(&chart.panes[0].series, &tf, last, true).anchor;
        assert_eq!(target.time, bar20.time);
        assert_eq!(target.price, bar20.low);
        let free_expected = free_drawing_translation(&start, &tf, press, last);

        chart.set_snap_modifier(true);
        assert_eq!(chart.pointer_down(press, InputModifiers::NONE), None);
        assert_eq!(
            chart.pointer_move(last, InputModifiers::NONE),
            Some(ChartEvent::DrawingModified(id))
        );
        let snapped_anchors = chart.drawing(id).expect("drawing").anchors.clone();
        let time_delta = target.time - grab.time;
        let price_delta = target.price - grab.price;
        for (before, after) in start.iter().zip(snapped_anchors.iter()) {
            assert_eq!(after.time, before.time + time_delta);
            assert!((after.price - (before.price + price_delta)).abs() < 1e-9);
        }
        // Shape preserved: both anchors moved by the same data-space delta.
        assert_eq!(
            snapped_anchors[1].time - snapped_anchors[0].time,
            start[1].time - start[0].time
        );
        assert!(
            (snapped_anchors[1].price
                - snapped_anchors[0].price
                - (start[1].price - start[0].price))
                .abs()
                < 1e-9
        );

        // Release Ctrl at the same raw pixel: free translation from the raw pointer delta from
        // the press pixel is restored immediately and the drag stays active.
        assert!(chart.set_snap_modifier(false));
        let released = chart.drawing(id).expect("drawing").anchors.clone();
        assert_eq!(released.len(), free_expected.len());
        for (actual, expected) in released.iter().zip(free_expected.iter()) {
            assert_eq!(actual.time, expected.time);
            assert!((actual.price - expected.price).abs() < 1e-6);
        }
        assert_ne!(released, snapped_anchors);

        // Pressing Ctrl mid-drag snaps the active point again.
        assert!(chart.set_snap_modifier(true));
        assert_eq!(chart.drawing(id).expect("drawing").anchors, snapped_anchors);
        assert!(chart.set_snap_modifier(false));

        // Continue the drag to a new pixel: free translation still applies and pointer-up
        // commits the modified drawing.
        let last2 = pointer(tf.index_to_x(24.0) - 3.0, tf.price_to_y(128.0));
        let free2 = free_drawing_translation(&start, &tf, press, last2);
        assert_eq!(
            chart.pointer_move(last2, InputModifiers::NONE),
            Some(ChartEvent::DrawingModified(id))
        );
        let moved = chart.drawing(id).expect("drawing").anchors.clone();
        for (actual, expected) in moved.iter().zip(free2.iter()) {
            assert_eq!(actual.time, expected.time);
            assert!((actual.price - expected.price).abs() < 1e-6);
        }
        assert_eq!(
            chart.pointer_up(last2, InputModifiers::NONE),
            Some(ChartEvent::DrawingModified(id))
        );
        assert_eq!(chart.drawing(id).expect("drawing").anchors, moved);

        // The persistent magnet also snaps body drags; releasing Ctrl keeps magnet snapping.
        chart.set_magnet(true);
        let before_magnet = chart.drawing(id).expect("drawing").anchors.clone();
        let p0 = tf.anchor_to_point(&before_magnet[0]);
        let p1 = tf.anchor_to_point(&before_magnet[1]);
        let press2 = pointer((p0.x + p1.x) * 0.5, (p0.y + p1.y) * 0.5);
        chart.pointer_down(press2, InputModifiers::NONE);
        assert_eq!(
            chart.pointer_move(last, InputModifiers::NONE),
            Some(ChartEvent::DrawingModified(id))
        );
        let magnet_anchors = chart.drawing(id).expect("drawing").anchors.clone();
        assert_ne!(magnet_anchors, before_magnet);
        chart.set_snap_modifier(true);
        chart.set_snap_modifier(false);
        assert_eq!(
            chart.drawing(id).expect("drawing").anchors,
            magnet_anchors,
            "magnet keeps snapping when the modifier is released"
        );
        chart.pointer_up(last, InputModifiers::NONE);
        chart.set_magnet(false);
    }

    #[test]
    fn crosshair_ctrl_snap_and_release_reverts_from_last_raw_pixel() {
        let mut chart = chart();
        let tf = chart.transform(0).expect("transform");
        let bar20 = chart.panes[0].series.sample_at(20).expect("bar 20");
        let x = tf.index_to_x(20.0) + 2.0;
        let y = tf.price_to_y(bar20.high - 0.1);
        let raw_price = tf.y_to_price(y);
        let hover = pointer(x, y);
        chart.pointer_move(hover, InputModifiers::NONE);
        let info = chart.crosshair_info().expect("crosshair");
        assert!(!info.snapped_to_ohlc);
        assert_eq!(info.bar_index, Some(20));
        assert!((info.price - raw_price).abs() < 1e-6);

        // Pressing Ctrl without another pointer move snaps the crosshair price immediately.
        assert!(chart.set_snap_modifier(true));
        let info = chart.crosshair_info().expect("crosshair");
        assert!(info.snapped_to_ohlc);
        assert_eq!(info.price, bar20.high);
        assert_eq!(info.bar_index, Some(20));
        // Releasing Ctrl reverts to the free price at the same raw pixel.
        assert!(chart.set_snap_modifier(false));
        let info = chart.crosshair_info().expect("crosshair");
        assert!(!info.snapped_to_ohlc);
        assert!((info.price - raw_price).abs() < 1e-6);

        // Modifiers on pointer events route through the same helper.
        chart.pointer_move(hover, InputModifiers::ctrl());
        let info = chart.crosshair_info().expect("crosshair");
        assert!(info.snapped_to_ohlc);
        assert_eq!(info.price, bar20.high);
        chart.pointer_move(hover, InputModifiers::NONE);
        let info = chart.crosshair_info().expect("crosshair");
        assert!(!info.snapped_to_ohlc);

        // Magnet persists; releasing Ctrl keeps magnet snapping, turning magnet off reverts.
        chart.set_magnet(true);
        chart.pointer_move(hover, InputModifiers::NONE);
        let info = chart.crosshair_info().expect("crosshair");
        assert!(info.snapped_to_ohlc);
        assert_eq!(info.price, bar20.high);
        chart.set_magnet(false);
        let info = chart.crosshair_info().expect("crosshair");
        assert!(!info.snapped_to_ohlc);
        assert!((info.price - raw_price).abs() < 1e-6);

        // Left of the first bar the vertical crosshair clamps to slot 0 (bar 0 centre and time),
        // but Ctrl does not snap the price because the raw cursor is not over an existing slot.
        chart.pointer_move(pointer(tf.plot.x + 5.0, y), InputModifiers::ctrl());
        let info = chart.crosshair_info().expect("crosshair");
        assert!(!info.snapped_to_ohlc);
        assert_eq!(info.bar_index, Some(0));
        assert_eq!(info.time, Some(0));
        assert_eq!(info.bar.map(|bar| bar.time), Some(0));
        assert!((info.price - raw_price).abs() < 1e-6);
    }

    #[test]
    fn shift_angle_constraint_applies_with_ctrl_snap() {
        let mut chart = chart();
        let tf = chart.transform(0).expect("transform");
        let bar5 = chart.panes[0].series.sample_at(5).expect("bar 5");
        let start = pointer(tf.index_to_x(5.0) + 2.0, tf.price_to_y(bar5.high - 0.4));
        let end = pointer(tf.index_to_x(12.0) - 2.0, tf.price_to_y(bar5.high - 0.5));
        chart.set_drawing_tool(DrawingTool::Trendline);
        chart.set_snap_modifier(true);
        assert_eq!(chart.pointer_down(start, InputModifiers::NONE), None);
        let start_px = tf.anchor_to_point(&chart.pending.as_ref().expect("pending").start);
        assert_eq!(chart.pointer_move(end, InputModifiers::shift()), None);
        let preview = chart.pending.as_ref().expect("pending").current;
        let Some(ChartEvent::DrawingCreated(id)) = chart.pointer_down(end, InputModifiers::shift())
        else {
            panic!("trendline created");
        };
        let drawing = chart.drawing(id).expect("drawing");
        assert_eq!(
            drawing.anchors[1], preview,
            "preview and commit agree with Ctrl+Shift"
        );
        let a = tf.anchor_to_point(&drawing.anchors[0]);
        assert!((a.x - start_px.x).abs() < 1e-3 && (a.y - start_px.y).abs() < 1e-3);
        let b = tf.anchor_to_point(&drawing.anchors[1]);
        let angle = (b.y - a.y).atan2(b.x - a.x).to_degrees();
        let off = (angle % 45.0).min(45.0 - (angle % 45.0));
        assert!(off < 0.05, "angle {angle} must be a 45 degree step");
    }

    fn display_texts(chart: &Chart) -> Vec<String> {
        chart
            .build_display_list()
            .items
            .into_iter()
            .filter_map(|item| match item {
                DisplayItem::Text { text, .. } => Some(text),
                _ => None,
            })
            .collect()
    }

    fn crosshair_vertical_xs(chart: &Chart) -> Vec<f32> {
        let crosshair = chart.theme.crosshair;
        chart
            .build_display_list()
            .items
            .into_iter()
            .filter_map(|item| match item {
                DisplayItem::Line {
                    from, to, color, ..
                } if color == crosshair
                    && (from.x - to.x).abs() < 0.01
                    && (to.y - from.y).abs() > 0.5 =>
                {
                    Some(from.x)
                }
                _ => None,
            })
            .collect()
    }

    fn half_pixel(value: f32) -> f32 {
        value.floor() + 0.5
    }

    #[test]
    fn crosshair_snaps_to_slot_centre_updates_axis_tags_and_extrapolates_empty_slots() {
        let mut chart = chart();
        chart.panes[0].add_study(StudyPlot::overlay(
            "sma",
            "sma",
            "SMA",
            PlotKind::Line,
            chart.theme.series[0],
            (0..60).map(|index| index as f64).collect(),
        ));
        let tf = chart.transform(0).expect("transform");
        let plot = tf.plot;
        let bar20 = chart.panes[0].series.sample_at(20).expect("bar 20");
        let decimals = decimals_for_range(tf.price.min, tf.price.max);

        // Existing slot: hovering off-centre inside the slot places the vertical line and the
        // time tag on the slot centre, keeps the price free, and shows the hovered bar in the
        // legend and study values.
        let off_centre = pointer(tf.index_to_x(20.0) + 3.0, tf.price_to_y(bar20.close) + 1.0);
        chart.pointer_move(off_centre, InputModifiers::NONE);
        let info = chart.crosshair_info().expect("crosshair");
        assert_eq!(info.bar_index, Some(20));
        assert_eq!(info.time, Some(20 * 60_000));
        assert_eq!(info.bar, Some(bar20));
        assert!(!info.snapped_to_ohlc);
        assert!((info.price - tf.y_to_price(off_centre.y)).abs() < 1e-6);
        let legend = chart.legend_info(0).expect("legend");
        assert_eq!(legend.bar, Some(bar20));
        assert_eq!(legend.plots[0].value, Some(20.0));
        let expected_x = half_pixel(tf.index_to_x(20.0));
        let xs = crosshair_vertical_xs(&chart);
        assert!(!xs.is_empty());
        assert!(
            xs.iter().all(|x| (*x - expected_x).abs() < 1e-4),
            "{xs:?} vs {expected_x}"
        );
        let texts = display_texts(&chart);
        assert!(
            texts.iter().any(|text| *text
                == chart
                    .resolved_timezone()
                    .format(20 * 60_000, "%Y-%m-%d %H:%M")),
            "{texts:?}"
        );
        assert!(
            texts
                .iter()
                .any(|text| *text == format!("+{}", format_price(info.price, decimals))),
            "{texts:?}"
        );

        // Empty extrapolated slot to the right of the last candle: its own slot index/centre and
        // extrapolated slot time, no bar, free price (even with Ctrl), latest-bar legend/studies.
        let total = chart.panes[0].series.total_slots();
        let empty_slot = total + 2;
        let empty_x = tf.index_to_x(empty_slot as f32);
        assert!(
            plot.contains(empty_x, plot.y + plot.h * 0.5),
            "empty slot centre {empty_x} inside {plot:?}"
        );
        let empty_pixel = pointer(empty_x + 1.5, plot.y + plot.h * 0.45);
        let empty_time = tf.index_to_time(empty_slot as f32);
        assert_eq!(empty_time, (empty_slot as i64) * 60_000);
        chart.pointer_move(empty_pixel, InputModifiers::NONE);
        let info = chart.crosshair_info().expect("extrapolated crosshair");
        assert_eq!(info.bar_index, Some(empty_slot));
        assert_eq!(info.time, Some(empty_time));
        assert!(info.bar.is_none());
        assert!(!info.snapped_to_ohlc);
        let free_price = tf.y_to_price(empty_pixel.y);
        assert!((info.price - free_price).abs() < 1e-6);
        let legend = chart.legend_info(0).expect("legend");
        assert_eq!(legend.bar.map(|bar| bar.time), Some(59 * 60_000));
        assert_eq!(legend.plots[0].value, Some(59.0));
        let expected_empty_x = half_pixel(tf.index_to_x(empty_slot as f32));
        let xs = crosshair_vertical_xs(&chart);
        assert!(!xs.is_empty());
        assert!(
            xs.iter().all(|x| (*x - expected_empty_x).abs() < 1e-4),
            "{xs:?} vs {expected_empty_x}"
        );
        let texts = display_texts(&chart);
        assert!(
            texts.iter().any(|text| {
                *text
                    == chart
                        .resolved_timezone()
                        .format(empty_time, "%Y-%m-%d %H:%M")
            }),
            "{texts:?}"
        );
        assert!(
            texts
                .iter()
                .any(|text| *text == format!("+{}", format_price(free_price, decimals))),
            "{texts:?}"
        );

        // Ctrl snap on the empty slot: no candle, so the price stays free and no OHLC snap is
        // reported while the slot and extrapolated time stay the same.
        chart.set_snap_modifier(true);
        let info = chart
            .crosshair_info()
            .expect("extrapolated crosshair with Ctrl");
        assert_eq!(info.bar_index, Some(empty_slot));
        assert_eq!(info.time, Some(empty_time));
        assert!(info.bar.is_none());
        assert!(!info.snapped_to_ohlc);
        assert!((info.price - free_price).abs() < 1e-6);
        chart.set_snap_modifier(false);

        // Ctrl on an existing slot: the price snaps through the shared helper, the snapped price
        // is the price-axis tag, and releasing immediately restores the free price/tag at the
        // same raw pixel without another pointer move.
        let near_low = pointer(tf.index_to_x(20.0) - 2.0, tf.price_to_y(bar20.low + 0.25));
        let raw_low_price = tf.y_to_price(near_low.y);
        assert_ne!(
            format_price(raw_low_price, decimals),
            format_price(bar20.low, decimals),
            "raw price must differ visibly from the snapped low"
        );
        chart.pointer_move(near_low, InputModifiers::NONE);
        let free_info = chart.crosshair_info().expect("free crosshair");
        assert!(!free_info.snapped_to_ohlc);
        assert!((free_info.price - raw_low_price).abs() < 1e-6);
        assert!(
            display_texts(&chart)
                .iter()
                .any(|text| *text == format!("+{}", format_price(raw_low_price, decimals)))
        );

        chart.set_snap_modifier(true);
        let snapped_info = chart.crosshair_info().expect("snapped crosshair");
        assert!(snapped_info.snapped_to_ohlc);
        assert_eq!(snapped_info.price, bar20.low);
        assert_eq!(snapped_info.bar_index, Some(20));
        assert_eq!(snapped_info.time, Some(20 * 60_000));
        let xs = crosshair_vertical_xs(&chart);
        assert!(xs.iter().all(|x| (*x - expected_x).abs() < 1e-4));
        let texts = display_texts(&chart);
        assert!(
            texts
                .iter()
                .any(|text| *text == format_price(bar20.low, decimals)),
            "{texts:?}"
        );
        assert!(
            !texts
                .iter()
                .any(|text| *text == format!("+{}", format_price(raw_low_price, decimals))),
            "{texts:?}"
        );

        chart.set_snap_modifier(false);
        let released = chart.crosshair_info().expect("released crosshair");
        assert!(!released.snapped_to_ohlc);
        assert!((released.price - raw_low_price).abs() < 1e-6);
        let texts = display_texts(&chart);
        assert!(
            texts
                .iter()
                .any(|text| *text == format!("+{}", format_price(raw_low_price, decimals))),
            "{texts:?}"
        );
        assert!(
            !texts
                .iter()
                .any(|text| *text == format_price(bar20.low, decimals)),
            "{texts:?}"
        );

        // Leaving clears the crosshair (no crosshair lines remain) and restores latest-bar data.
        chart.pointer_leave();
        assert!(chart.crosshair_info().is_none());
        assert!(crosshair_vertical_xs(&chart).is_empty());
        let legend = chart.legend_info(0).expect("legend after leave");
        assert_eq!(legend.bar.map(|bar| bar.time), Some(59 * 60_000));
        assert_eq!(legend.plots[0].value, Some(59.0));
    }

    #[test]
    fn crosshair_legend_follows_existing_slots_and_falls_back_for_empty_slots_and_leave() {
        let mut chart = chart();
        chart.panes[0].add_study(StudyPlot::overlay(
            "sma",
            "sma",
            "SMA",
            PlotKind::Line,
            chart.theme.series[0],
            (0..60).map(|index| index as f64).collect(),
        ));
        let tf = chart.transform(0).expect("transform");
        let mid_y = tf.plot.y + tf.plot.h * 0.5;
        let hover = |chart: &mut Chart, slot: usize| {
            let x = tf.index_to_x(slot as f32) + 1.0;
            chart.pointer_move(pointer(x, mid_y), InputModifiers::NONE);
        };

        hover(&mut chart, 12);
        let legend = chart.legend_info(0).expect("legend");
        assert_eq!(legend.bar.map(|bar| bar.time), Some(12 * 60_000));
        assert_eq!(legend.plots[0].value, Some(12.0));

        let total = chart.panes[0].series.total_slots();
        hover(&mut chart, total + 3);
        let info = chart.crosshair_info().expect("extrapolated crosshair");
        assert_eq!(info.bar_index, Some(total + 3));
        assert!(info.bar.is_none());
        assert_eq!(info.time, Some(tf.index_to_time((total + 3) as f32)));
        let legend = chart.legend_info(0).expect("empty-slot legend");
        assert_eq!(legend.bar.map(|bar| bar.time), Some(59 * 60_000));
        assert_eq!(legend.plots[0].value, Some(59.0));

        hover(&mut chart, 5);
        let legend = chart.legend_info(0).expect("legend");
        assert_eq!(legend.bar.map(|bar| bar.time), Some(5 * 60_000));
        assert_eq!(legend.plots[0].value, Some(5.0));

        chart.pointer_leave();
        assert!(chart.crosshair_info().is_none());
        let legend = chart.legend_info(0).expect("legend after leave");
        assert_eq!(legend.bar.map(|bar| bar.time), Some(59 * 60_000));
        assert_eq!(legend.plots[0].value, Some(59.0));

        // Multi-pane: the crosshair only affects the legend of the pane it is over; the other
        // pane keeps its latest bar.
        let mut multi = Chart::new(Rect::new(0.0, 0.0, 800.0, 600.0), series(30));
        multi.add_pane(PaneModel::new(PaneId(2), "SECOND", series(30)));
        multi.refresh_scales();
        let layout = multi.layout();
        let plot1 = layout.plots[1].main_plot;
        let tf1 = multi.transform(1).expect("transform pane 1");
        let x1 = tf1.index_to_x(7.0) + 1.0;
        let y1 = plot1.y + plot1.h * 0.5;
        multi.pointer_move(pointer(x1, y1), InputModifiers::NONE);
        let info = multi.crosshair_info().expect("crosshair pane 1");
        assert_eq!(info.pane, 1);
        assert_eq!(info.bar_index, Some(7));
        assert_eq!(info.time, Some(7 * 60_000));
        let legend0 = multi.legend_info(0).expect("pane 0 legend");
        assert_eq!(legend0.bar.map(|bar| bar.time), Some(29 * 60_000));
        let legend1 = multi.legend_info(1).expect("pane 1 legend");
        assert_eq!(legend1.bar.map(|bar| bar.time), Some(7 * 60_000));
        multi.pointer_leave();
        let legend1 = multi.legend_info(1).expect("pane 1 legend after leave");
        assert_eq!(legend1.bar.map(|bar| bar.time), Some(29 * 60_000));
    }

    #[test]
    fn append_live_bars_appends_in_place_and_refreshes_auto_scale_once() {
        let mut chart = Chart::empty(Rect::new(0.0, 0.0, 800.0, 560.0), ChartTheme::dark());
        chart.add_pane(PaneModel::new(PaneId(1), "A", series(80)));
        let before_len = chart.panes[0].series.len();
        let last = *chart.panes[0].series.bars.last().expect("last bar");
        let next_a = bar(last.time() + 60_000, 180.0, 181.0, 179.0, 180.5, 5.0);
        let next_b = bar(last.time() + 120_000, 180.5, 520.0, 180.0, 500.0, 9.0);
        let forming = FormingBar::new(last.time() + 180_000, 500.0, 505.0, 499.0, 503.0, 2.0)
            .expect("forming");
        let scale_before = chart.panes[0].price_scale.max;
        let added = chart.append_live_bars(0, &[next_a, next_b], Some(forming));
        assert_eq!(added, 2);
        assert_eq!(chart.panes[0].series.len(), before_len + 2);
        assert_eq!(chart.panes[0].series.bars.last(), Some(&next_b));
        assert_eq!(chart.panes[0].series.forming, Some(forming));
        assert!(
            chart.panes[0].price_scale.max > scale_before,
            "auto price scale refreshed from the appended high"
        );
        assert!(chart.panes[0].price_scale.max >= 520.0);
        // Repeating the same bars is ignored and the forming bar still applies.
        let cleared = chart.append_live_bars(0, &[next_b], None);
        assert_eq!(cleared, 0);
        assert_eq!(chart.panes[0].series.len(), before_len + 2);
        assert_eq!(chart.panes[0].series.forming, None);
        // Out-of-range pane indexes are a no-op.
        assert_eq!(chart.append_live_bars(9, &[next_b], None), 0);
    }

    #[test]
    fn history_start_marker_emits_dashed_boundary_and_two_line_tag() {
        let mut chart = chart();
        assert!(chart.history_start.is_none());
        let list = chart.build_display_list();
        assert!(!list.items.iter().any(|item| matches!(
            item,
            DisplayItem::Text { text, .. } if text == "History begins"
        )));
        let marker = HistoryStart::new(0, "History begins")
            .with_detail("Tick history starts 2026-01-01 00:00 UTC");
        chart.set_history_start(Some(marker.clone()));
        assert_eq!(chart.history_start.as_ref(), Some(&marker));
        let list = chart.build_display_list();
        let mut label = false;
        let mut detail = false;
        for item in &list.items {
            if let DisplayItem::Text { text, .. } = item {
                label |= text == "History begins";
                detail |= text == "Tick history starts 2026-01-01 00:00 UTC";
            }
        }
        assert!(label, "marker label text emitted");
        assert!(detail, "marker detail text emitted");
        let plot = chart.plot_rect(0).expect("plot");
        let scale = chart.panes[0].price_scale.clone();
        let tf = crate::drawing::PlotTransform::new(
            plot,
            chart.panes[0].time_scale,
            scale,
            &chart.panes[0].series,
        );
        let marker_x = tf.time_to_x(0).clamp(plot.x, plot.right());
        let dashed_segments = list
            .items
            .iter()
            .filter(|item| {
                matches!(
                    item,
                    DisplayItem::Line { from, to, color, .. }
                        if (from.x - marker_x).abs() <= 0.5
                            && (to.x - marker_x).abs() <= 0.5
                            && *color == chart.theme.alert
                )
            })
            .count();
        assert!(
            dashed_segments >= 3,
            "dashed boundary drawn: {dashed_segments}"
        );
        chart.set_history_start(None);
        assert!(chart.history_start.is_none());
    }
}
