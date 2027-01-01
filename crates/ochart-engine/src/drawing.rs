//! Data-space drawing tools: geometry, transforms, hit-testing, handles, Fibonacci levels,
//! measurement statistics and interaction math.
//!
//! Every drawing stores its anchors as [`DataAnchor`] pairs (UTC open time in milliseconds and
//! price). Pixel coordinates are derived through a [`PlotTransform`], so drawings survive pan,
//! zoom, scale changes and window resizes, and extrapolate cleanly beyond the data range.

use std::collections::BTreeMap;

use ochart_render::{Point, Rect};

use crate::drawing_catalogue::DrawingParams;

use crate::model::SeriesData;
use crate::scale::{PriceScale, TimeScale, series_bar_step_ms};

/// Standard Fibonacci retracement levels drawn by the Fibonacci tool.
pub const FIBONACCI_LEVELS: [f64; 7] = [0.0, 0.236, 0.382, 0.5, 0.618, 0.786, 1.0];

/// Drawn handle radius in pixels (handles are 8x8 squares centred on anchors).
pub const HANDLE_RADIUS: f32 = 4.0;

/// Pointer distance in pixels within which an anchor handle is hit.
pub const HANDLE_HIT_TOLERANCE: f32 = 7.0;

/// Default pointer tolerance in pixels for drawing bodies and lines.
pub const DEFAULT_HIT_TOLERANCE: f32 = 6.0;

/// Angle increment in degrees used by the Shift constraint on trendlines and rays.
pub const ANGLE_SNAP_STEP_DEGREES: f32 = 45.0;

/// Maximum number of anchors stored by a Path drawing.
pub const PATH_MAX_ANCHORS: usize = 64;

/// Maximum number of anchors stored by a Brush drawing.
pub const BRUSH_MAX_ANCHORS: usize = 64;

/// Minimum pointer distance in pixels between two sampled Brush anchors.
pub const BRUSH_SAMPLE_DISTANCE: f32 = 5.0;

/// Tools available on the drawing toolbar and in the full TradingView-parity catalogue.
///
/// The first fourteen variants keep their historical names, order and serialized storage ids so
/// existing workspaces, favourites and CPU goldens stay byte-identical. All other variants cover
/// the P2-01..P2-19 catalogue; cursor modes and the Eraser are non-drawing tools handled by the
/// application, while every other variant is a persisted data-space drawing driven by
/// [`crate::drawing_catalogue::ToolSpec`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum DrawingTool {
    /// Selection / pan tool (creates nothing).
    #[default]
    Select,
    /// Two-click diagonal line segment.
    Trendline,
    /// Two-click ray that starts at the first anchor and extends through the second forever.
    Ray,
    /// One-click horizontal price line spanning the plot.
    HorizontalLine,
    /// One-click vertical time line spanning the plot.
    VerticalLine,
    /// Two-click rectangle between opposite corners.
    Rectangle,
    /// Two-click Fibonacci retracement box with seven levels.
    Fibonacci,
    /// One-click text label anchored at its top-left corner.
    Text,
    /// Two-click price/time measurement box with statistics.
    Measure,
    /// Two-click ellipse/circle inscribed in the rectangle between opposite corners.
    Circle,
    /// Multi-point polyline: click to add vertices, finish with Enter, a double-click or a
    /// click near the first/last vertex.
    Path,
    /// Freehand brush stroke sampled into anchors while dragging.
    Brush,
    /// Two-click long position tool: entry plus target/stop level with reward and risk zones.
    LongPosition,
    /// Two-click short position tool: entry plus target/stop level with reward and risk zones.
    ShortPosition,

    // P2-01 Cursors (non-persisted cursor modes, handled by the app).
    /// Free crosshair cursor mode (no drawing created).
    CrossCursor,
    /// Horizontal-line cursor mode (no drawing created).
    HorizontalCursor,
    /// Vertical-line cursor mode (no drawing created).
    VerticalCursor,
    /// Dot cursor mode (no drawing created).
    DotCursor,
    /// Arrow cursor mode (no drawing created).
    ArrowCursor,
    /// Demonstration/presentation cursor mode (no drawing created).
    Demonstration,
    /// Magic cursor mode (no drawing created).
    Magic,
    /// Eraser tool: removes drawings under the stroke (handled by the app).
    Eraser,

    // P2-02 Trend tools — Lines.
    /// Two-point line plus an inline price/time delta label.
    InfoLine,
    /// Line extended infinitely in both directions through two points.
    ExtendedLine,
    /// Two-point trend angle with 45-degree guide fan and angle label.
    TrendAngle,
    /// Horizontal ray from the first anchor through the second anchor's direction.
    HorizontalRay,
    /// Horizontal and vertical level lines through one anchor.
    Crossline,

    // P2-03 Trend tools — Channels.
    /// Three-anchor parallel channel with midline.
    ParallelChannel,
    /// Regression channel fitted to closes between two time anchors.
    RegressionTrend,
    /// Three-anchor flat top/bottom channel with diagonal connector.
    FlatTopBottom,
    /// Three-anchor disjoint parallel channel.
    DisjointChannel,

    // P2-04 Trend tools — Pitchforks.
    /// Classic three-point pitchfork (Andrews fork).
    Pitchfork,
    /// Schiff three-point pitchfork.
    SchiffPitchfork,
    /// Modified Schiff three-point pitchfork.
    ModifiedSchiffPitchfork,
    /// Inside three-point pitchfork.
    InsidePitchfork,

    // P2-05 Gann and Fibonacci — Fibonacci.
    /// Three-anchor trend-based Fibonacci extension.
    TrendBasedFibExtension,
    /// Two-anchor parallel Fibonacci price channel.
    FibChannel,
    /// Two-anchor Fibonacci time zone vertical lines.
    FibTimeZone,
    /// Two-anchor Fibonacci speed resistance fan.
    FibSpeedResistanceFan,
    /// Three-anchor trend-based Fibonacci time extensions.
    TrendBasedFibTime,
    /// Two-anchor concentric Fibonacci circles.
    FibCircles,
    /// Two-anchor Fibonacci spiral.
    FibSpiral,
    /// Two-anchor Fibonacci speed resistance arcs.
    FibSpeedResistanceArcs,
    /// Two-anchor converging Fibonacci wedge.
    FibWedge,
    /// Three-anchor Fibonacci pitchfan.
    Pitchfan,

    // P2-06 Gann and Fibonacci — Gann.
    /// Two-anchor Gann price/time box grid.
    GannBox,
    /// One-anchor fixed-increment Gann square.
    GannSquareFixed,
    /// Two-anchor Gann square with 45-degree diagonals.
    GannSquare,
    /// One-anchor Gann 1x1/2x1/1x2/4x1/1x4/8x1/1x8 fan.
    GannFan,

    // P2-07 Patterns — Chart patterns.
    /// Five-anchor XABCD harmonic pattern.
    XABCDPattern,
    /// Five-anchor Cypher harmonic pattern.
    CypherPattern,
    /// Five-anchor head and shoulders pattern.
    HeadAndShoulders,
    /// Four-anchor ABCD harmonic pattern.
    ABCDPattern,
    /// Three-anchor triangle pattern.
    TrianglePattern,
    /// Six-anchor three drives pattern.
    ThreeDrivesPattern,

    // P2-08 Patterns — Elliott waves.
    /// Five-anchor Elliott impulse wave (1-2-3-4-5).
    ElliottImpulse,
    /// Three-anchor Elliott correction wave (A-B-C).
    ElliottCorrection,
    /// Five-anchor Elliott triangle wave (A-B-C-D-E).
    ElliottTriangle,
    /// Four-anchor Elliott double combo wave (W-X-Y).
    ElliottDoubleCombo,
    /// Six-anchor Elliott triple combo wave (W-X-Y-X-Z).
    ElliottTripleCombo,

    // P2-09 Patterns — Cycles.
    /// Two-anchor repeating vertical cyclic lines.
    CyclicLines,
    /// One-anchor repeating time-cycle lines.
    TimeCycles,
    /// Two-anchor sine wave line.
    SineLine,

    // P2-10 Forecasting and measurement — Forecasting.
    /// Three-anchor position forecast with reward/risk projections.
    PositionForecast,
    /// Three-anchor bars pattern copied from a source range to a destination time.
    BarsPattern,
    /// Two-anchor ghost feed derived from shifted visible bars.
    GhostFeed,
    /// Two-anchor sector fan projection.
    Sector,

    // P2-11 Forecasting and measurement — Volume-based.
    /// One-anchor anchored VWAP curve.
    AnchoredVwap,
    /// Two-anchor fixed-range volume profile.
    FixedRangeVolumeProfile,
    /// One-anchor anchored volume profile.
    AnchoredVolumeProfile,

    // P2-12 Forecasting and measurement — Measurers.
    /// Two-anchor horizontal price range with delta label.
    PriceRange,
    /// Two-anchor vertical date range with bar count label.
    DateRange,
    /// Two-anchor date-and-price range box with both labels.
    DateAndPriceRange,

    // P2-13 Options strategies.
    /// Long call payoff diagram anchored at strike/entry.
    LongCall,
    /// Short put payoff diagram anchored at strike/entry.
    ShortPut,
    /// Long put payoff diagram anchored at strike/entry.
    LongPut,
    /// Short call payoff diagram anchored at strike/entry.
    ShortCall,

    // P2-14 Geometric shapes — Brushes.
    /// Wide translucent freehand highlighter stroke.
    Highlighter,

    // P2-15 Geometric shapes — Arrows.
    /// One-anchor arrow marker glyph.
    ArrowMarker,
    /// Two-anchor arrow with arrowhead at the second anchor.
    Arrow,
    /// One-anchor upward arrow mark.
    ArrowMarkUp,
    /// One-anchor downward arrow mark.
    ArrowMarkDown,

    // P2-16 Geometric shapes — Shapes.
    /// Three-anchor rotated rectangle.
    RotatedRectangle,
    /// Two-anchor ellipse (alias of the Circle geometry family with its own tool identity).
    Ellipse,
    /// Multi-vertex open polyline.
    Polyline,
    /// Three-anchor triangle polygon.
    Triangle,
    /// Three-anchor arc through start, through-point and end.
    Arc,
    /// Multi-anchor smooth open curve.
    Curve,
    /// Multi-anchor double smooth curve offset around a centreline.
    DoubleCurve,

    // P2-17 Annotation tools — Text and notes.
    /// One-anchor rounded note box.
    Note,
    /// One-anchor price-axis note with connector.
    PriceNote,
    /// One-anchor pin with stem and text bubble.
    Pin,
    /// One-anchor table card with rows and columns from parameters.
    Table,
    /// Two-anchor callout box with leader line.
    Callout,
    /// One-anchor speech-bubble comment.
    Comment,
    /// One-anchor price-axis label.
    PriceLabel,
    /// One-anchor horizontal signpost.
    Signpost,
    /// One-anchor flag marker.
    FlagMark,

    // P2-18 Annotation tools — Content (local equivalents; no community posting).
    /// One-anchor local image frame annotation.
    Image,
    /// One-anchor local post note card.
    Post,
    /// One-anchor local idea note card.
    Idea,

    // P2-19 Icons.
    /// One-anchor OChart-native vector glyph icon.
    Icon,
}

impl DrawingTool {
    /// The thirteen legacy drawing tools (everything except `Select`). Kept stable for the
    /// existing flat rail, saved workspaces and goldens; use [`Self::CATALOGUE`] for the full
    /// P2-01..P2-19 tool list.
    pub const DRAWING_TOOLS: [Self; 13] = [
        Self::Trendline,
        Self::Ray,
        Self::HorizontalLine,
        Self::VerticalLine,
        Self::Rectangle,
        Self::Fibonacci,
        Self::Text,
        Self::Measure,
        Self::Circle,
        Self::Path,
        Self::Brush,
        Self::LongPosition,
        Self::ShortPosition,
    ];

    /// All toolbar tools starting with `Select`. The first nine entries keep their historical
    /// rail indices; the newer tools follow. Full catalogue flyouts use [`Self::CATALOGUE`] and
    /// [`crate::ToolCategory`].
    pub const ALL: [Self; 14] = [
        Self::Select,
        Self::Trendline,
        Self::Ray,
        Self::HorizontalLine,
        Self::VerticalLine,
        Self::Rectangle,
        Self::Fibonacci,
        Self::Text,
        Self::Measure,
        Self::Circle,
        Self::Path,
        Self::Brush,
        Self::LongPosition,
        Self::ShortPosition,
    ];

    /// True for persisted drawing tools; false for `Select`, cursor modes and the Eraser.
    pub const fn is_drawing(self) -> bool {
        self.is_persisted_drawing()
    }

    /// True when creating the drawing needs two clicks (trendline, ray, rectangle, circle,
    /// Fibonacci, measure, long/short position and other two-point catalogue tools).
    pub const fn requires_two_clicks(self) -> bool {
        self.spec().is_two_click()
    }

    /// True when creating the drawing needs a single click (horizontal line, vertical line,
    /// text and other one-point catalogue tools).
    pub const fn is_one_click(self) -> bool {
        matches!(
            self.spec().placement,
            crate::drawing_catalogue::PlacementMode::OneClick
        )
    }

    /// True for the click-to-add-vertices Path tool.
    pub const fn is_path(self) -> bool {
        matches!(
            self.spec().placement,
            crate::drawing_catalogue::PlacementMode::Path
        )
    }

    /// True for the freehand drag Brush tool.
    pub const fn is_brush(self) -> bool {
        matches!(self, Self::Brush)
    }

    /// True for the Long position and Short position tools.
    pub const fn is_position(self) -> bool {
        matches!(self, Self::LongPosition | Self::ShortPosition)
    }

    /// True when the tool stores a variable number of anchors (Path, Brush, Highlighter,
    /// Polyline, Curve and DoubleCurve).
    pub const fn has_variable_anchors(self) -> bool {
        matches!(
            self.spec().placement,
            crate::drawing_catalogue::PlacementMode::Path
                | crate::drawing_catalogue::PlacementMode::Freehand
        )
    }

    /// Number of data anchors a finished drawing of this tool stores (`0` for `Select` and
    /// cursor modes; Path, Brush and other variable tools report their minimum of two anchors
    /// and accept up to [`Self::max_anchors`]).
    pub const fn anchor_count(self) -> usize {
        self.spec().anchor_count
    }

    /// Maximum anchor count accepted by [`Self::valid_anchor_count`].
    pub const fn max_anchors(self) -> usize {
        self.spec().max_anchors
    }

    /// True when `count` anchors are valid for this tool.
    pub const fn valid_anchor_count(self, count: usize) -> bool {
        self.spec().valid_anchor_count(count)
    }

    /// Human-readable tool name.
    pub const fn label(self) -> &'static str {
        self.spec().name
    }
}
/// Stroke pattern of a drawing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum LineStyle {
    /// Continuous line.
    #[default]
    Solid,
    /// Evenly dashed line.
    Dashed,
    /// Dotted line.
    Dotted,
}

impl LineStyle {
    /// All line styles in display order.
    pub const ALL: [Self; 3] = [Self::Solid, Self::Dashed, Self::Dotted];

    /// Human-readable style name.
    pub const fn label(self) -> &'static str {
        match self {
            Self::Solid => "Solid",
            Self::Dashed => "Dashed",
            Self::Dotted => "Dotted",
        }
    }
}

/// Stable identifier of a drawing inside a chart (assigned by [`crate::Chart`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct DrawingId(pub u64);

impl DrawingId {
    /// Creates an id from its raw value.
    pub const fn new(raw: u64) -> Self {
        Self(raw)
    }

    /// Raw numeric value (useful for serialization).
    pub const fn raw(self) -> u64 {
        self.0
    }
}

/// A data-space point: UTC bar open time in milliseconds and a price.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DataAnchor {
    /// UTC epoch milliseconds.
    pub time: i64,
    /// Price value.
    pub price: f64,
}

impl DataAnchor {
    /// Creates a data anchor.
    pub const fn new(time: i64, price: f64) -> Self {
        Self { time, price }
    }

    /// True when the price is finite.
    pub fn is_finite(&self) -> bool {
        self.price.is_finite()
    }
}

/// Visual style of a drawing. Colours are optional so drawings can follow the active theme.
#[derive(Debug, Clone, PartialEq)]
pub struct DrawingStyle {
    /// Stroke/text colour; `None` uses the theme drawing/text colour, or the selection colour
    /// for selection outlines.
    pub color: Option<ochart_render::Color>,
    /// Stroke width in pixels (sanitized to `0.5..=8.0`, default `1.5`).
    pub width: f32,
    /// Fill alpha for closed shapes and label boxes (`0..=255`, default `46`).
    pub fill_alpha: u8,
    /// Font size for text and label boxes in physical pixels (`8..=48`, default `12`).
    pub font_size_px: f32,
    /// Stroke pattern (solid, dashed or dotted; default solid).
    pub line_style: LineStyle,
    /// Stroke/fill/label opacity multiplier (`0..=255`, default `255` = fully opaque). It is
    /// multiplied with the explicit colour alpha and the fill alpha by the renderer.
    pub stroke_alpha: u8,
    /// Whether level/stat labels are drawn (Fibonacci levels, measure and position stats).
    /// Defaults to `true` for new drawings.
    pub show_labels: bool,
}

impl Default for DrawingStyle {
    fn default() -> Self {
        Self {
            color: None,
            width: 1.5,
            fill_alpha: 46,
            font_size_px: 12.0,
            line_style: LineStyle::Solid,
            stroke_alpha: 255,
            show_labels: true,
        }
    }
}

impl DrawingStyle {
    /// Creates the default style (theme colour, 1.5 px solid stroke, alpha 46 fill, 12 px text,
    /// fully opaque, labels shown).
    pub fn new() -> Self {
        Self::default()
    }

    /// Sets an explicit colour.
    pub fn with_color(mut self, color: ochart_render::Color) -> Self {
        self.color = Some(color);
        self
    }

    /// Sets the stroke width.
    pub fn with_width(mut self, width: f32) -> Self {
        self.width = width;
        self
    }

    /// Sets the fill alpha.
    pub fn with_fill_alpha(mut self, fill_alpha: u8) -> Self {
        self.fill_alpha = fill_alpha;
        self
    }

    /// Sets the font size in physical pixels.
    pub fn with_font_size(mut self, font_size_px: f32) -> Self {
        self.font_size_px = font_size_px;
        self
    }

    /// Sets the stroke pattern.
    pub fn with_line_style(mut self, line_style: LineStyle) -> Self {
        self.line_style = line_style;
        self
    }

    /// Sets the stroke/fill/label opacity multiplier (`0..=255`).
    pub fn with_stroke_alpha(mut self, stroke_alpha: u8) -> Self {
        self.stroke_alpha = stroke_alpha;
        self
    }

    /// Sets whether level/stat labels are shown.
    pub fn with_show_labels(mut self, show_labels: bool) -> Self {
        self.show_labels = show_labels;
        self
    }

    /// Sanitized stroke width in pixels.
    pub fn stroke_width(&self) -> f32 {
        if self.width.is_finite() {
            self.width.clamp(0.5, 8.0)
        } else {
            1.5
        }
    }

    /// Sanitized font size in pixels.
    pub fn text_size(&self) -> f32 {
        if self.font_size_px.is_finite() {
            self.font_size_px.clamp(8.0, 48.0)
        } else {
            12.0
        }
    }

    /// Multiplies a base alpha by an opacity factor (`0..=255`), rounding to nearest.
    pub fn scale_alpha(alpha: u8, opacity: u8) -> u8 {
        ((u16::from(alpha) * u16::from(opacity) + 127) / 255) as u8
    }

    /// Applies [`DrawingStyle::stroke_alpha`] to `color` (returns `color` unchanged when the
    /// opacity is 255).
    pub fn apply_opacity(&self, color: ochart_render::Color) -> ochart_render::Color {
        if self.stroke_alpha == 255 {
            color
        } else {
            color.with_alpha(Self::scale_alpha(color.a, self.stroke_alpha))
        }
    }

    /// Effective stroke/text colour: the explicit colour (or `base`) with stroke opacity
    /// applied.
    pub fn stroke_color(&self, base: ochart_render::Color) -> ochart_render::Color {
        self.apply_opacity(self.color.unwrap_or(base))
    }

    /// Effective fill colour: `base` with the fill alpha and stroke opacity applied.
    pub fn fill_color(&self, base: ochart_render::Color) -> ochart_render::Color {
        self.apply_opacity(base.with_alpha(self.fill_alpha))
    }
}

/// One drawing object owned by a chart.
///
/// All fields are public and use plain Rust types so the app and storage layers can map
/// drawings to and from their own serialized DTOs without pulling serde into the engine.
#[derive(Debug, Clone, PartialEq)]
pub struct Drawing {
    /// Identifier assigned by the chart.
    pub id: DrawingId,
    /// Tool that defines the geometry.
    pub tool: DrawingTool,
    /// Data-space anchors (`anchor_count()` entries for valid drawings).
    pub anchors: Vec<DataAnchor>,
    /// Stroke, fill and font style.
    pub style: DrawingStyle,
    /// Text content for the Text tool (other tools ignore it).
    pub text: Option<String>,
    /// Locked drawings are drawn normally but cannot be hit-tested, moved or resized.
    pub locked: bool,
    /// Hidden drawings are not drawn and cannot be hit-tested.
    pub visible: bool,
    /// Optional forward-compatible geometry parameters keyed by snake_case names.
    pub params: DrawingParams,
}

impl Drawing {
    /// Creates a visible, unlocked drawing with the default style.
    pub fn new(id: DrawingId, tool: DrawingTool, anchors: Vec<DataAnchor>) -> Self {
        Self {
            id,
            tool,
            anchors,
            style: DrawingStyle::default(),
            text: None,
            locked: false,
            visible: true,
            params: BTreeMap::new(),
        }
    }

    /// Sets the style.
    pub fn with_style(mut self, style: DrawingStyle) -> Self {
        self.style = style;
        self
    }

    /// Sets the text content.
    pub fn with_text(mut self, text: impl Into<String>) -> Self {
        self.text = Some(text.into());
        self
    }

    /// Sets the locked flag.
    pub fn with_locked(mut self, locked: bool) -> Self {
        self.locked = locked;
        self
    }

    /// Sets the visible flag.
    pub fn with_visible(mut self, visible: bool) -> Self {
        self.visible = visible;
        self
    }

    /// Sets the geometry parameters.
    pub fn with_params(mut self, params: DrawingParams) -> Self {
        self.params = params;
        self
    }

    /// Sets one geometry parameter.
    pub fn with_param(mut self, key: impl Into<String>, value: impl Into<String>) -> Self {
        self.params.insert(key.into(), value.into());
        self
    }

    /// Returns a geometry parameter value by key.
    pub fn param(&self, key: &str) -> Option<&str> {
        self.params.get(key).map(String::as_str)
    }

    /// Parses a numeric geometry parameter (`f64`), falling back to `default` on missing or
    /// non-finite values.
    pub fn param_f64(&self, key: &str, default: f64) -> f64 {
        self.params
            .get(key)
            .and_then(|value| value.parse::<f64>().ok())
            .filter(|value| value.is_finite())
            .unwrap_or(default)
    }

    /// Parses a positive integer geometry parameter, falling back to `default`.
    pub fn param_usize(&self, key: &str, default: usize) -> usize {
        self.params
            .get(key)
            .and_then(|value| value.parse::<usize>().ok())
            .filter(|&value| value > 0)
            .unwrap_or(default)
    }

    /// Returns the anchor at `index`.
    pub fn anchor(&self, index: usize) -> Option<&DataAnchor> {
        self.anchors.get(index)
    }

    /// True when the drawing has a valid number of anchors for its tool (exact for fixed-count
    /// tools, `2..=max_anchors()` for Path and Brush) and all prices are finite.
    pub fn is_valid(&self) -> bool {
        self.tool.is_drawing()
            && self.tool.valid_anchor_count(self.anchors.len())
            && self.anchors.iter().all(DataAnchor::is_finite)
    }
}

/// What was hit by [`hit_test`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DrawingHit {
    /// The anchor handle at this index (resize or move that anchor).
    Handle(usize),
    /// The body of the drawing (move the whole drawing or select it).
    Body,
}

/// Pixel/data transform for the main plot of a pane, used by drawing geometry and interaction.
///
/// `total_bars` is the number of bar slots (closed bars plus an optional forming bar), and
/// `reference_time` / `bar_step_ms` describe the last bar slot so times outside the data range
/// extrapolate linearly using the same bar spacing.
#[derive(Debug, Clone, PartialEq)]
pub struct PlotTransform {
    /// Main plot rectangle in pixels.
    pub plot: Rect,
    /// Time scale of the pane.
    pub time: TimeScale,
    /// Effective price scale of the pane (auto-fitted when the pane scale is automatic).
    pub price: PriceScale,
    /// Number of bar slots in the pane's series.
    pub total_bars: usize,
    /// Open time of the last bar slot (0 when the series is empty).
    pub reference_time: i64,
    /// Positive bar spacing in milliseconds used for time extrapolation.
    pub bar_step_ms: i64,
    /// Actual open time of every bar slot when the series has irregular times (tick bars);
    /// `None` for regular time series, which keep the linear time mapping.
    pub bar_times: Option<Vec<i64>>,
}

impl PlotTransform {
    /// Builds a transform for `series` inside `plot` using the given scales.
    pub fn new(plot: Rect, time: TimeScale, price: PriceScale, series: &SeriesData) -> Self {
        let total_bars = series.total_slots();
        let bar_times = if series.irregular_time {
            let mut times: Vec<i64> = Vec::with_capacity(total_bars);
            let mut strictly_ascending = true;
            for bar_time in series
                .bars
                .iter()
                .map(|bar| bar.time())
                .chain(series.forming.map(|forming| forming.time()))
            {
                if times.last().is_some_and(|last| bar_time <= *last) {
                    strictly_ascending = false;
                    break;
                }
                times.push(bar_time);
            }
            (strictly_ascending && times.len() == total_bars && !times.is_empty()).then_some(times)
        } else {
            None
        };
        Self {
            plot,
            time,
            price,
            total_bars,
            reference_time: series.last_time().unwrap_or(0),
            bar_step_ms: series_bar_step_ms(series),
            bar_times,
        }
    }

    /// Fractional index of the last bar slot (`total_bars - 1`, or `-1` for an empty series).
    pub fn reference_index(&self) -> f32 {
        self.total_bars as f32 - 1.0
    }

    /// Pixel x of the centre of bar slot `index`.
    pub fn index_to_x(&self, index: f32) -> f32 {
        self.time
            .index_to_x(index, self.plot.x, self.plot.w, self.total_bars)
    }

    /// Fractional bar index at pixel `x`.
    pub fn x_to_index(&self, x: f32) -> f32 {
        self.time
            .x_to_index(x, self.plot.x, self.plot.w, self.total_bars)
    }

    /// Fractional bar index for a UTC time, extrapolating beyond the data.
    ///
    /// For irregular-time series (tick bars) the index interpolates between the actual bar
    /// slot times and extrapolates using the first/last adjacent step; regular series keep
    /// the constant bar-step mapping.
    pub fn time_to_index(&self, time: i64) -> f32 {
        if let Some(times) = self.bar_times.as_deref() {
            return irregular_time_to_index(times, time, self.bar_step_ms);
        }
        let base = self.total_bars as f64 - 1.0;
        let delta = (i128::from(time) - i128::from(self.reference_time)) as f64;
        let relative = delta / self.bar_step_ms.max(1) as f64;
        let index = base + relative;
        if index.is_finite() {
            index.clamp(-1.0e9, 1.0e9) as f32
        } else {
            0.0
        }
    }

    /// UTC time at a fractional bar index (rounded to the nearest millisecond).
    pub fn index_to_time(&self, index: f32) -> i64 {
        if !index.is_finite() {
            return self.reference_time;
        }
        if let Some(times) = self.bar_times.as_deref() {
            return irregular_index_to_time(times, index, self.bar_step_ms);
        }
        let base = self.total_bars as f64 - 1.0;
        let offset = (index as f64 - base) * self.bar_step_ms.max(1) as f64;
        self.reference_time.saturating_add(offset.round() as i64)
    }

    /// Pixel x for a UTC time.
    pub fn time_to_x(&self, time: i64) -> f32 {
        self.index_to_x(self.time_to_index(time))
    }

    /// UTC time at pixel `x`.
    pub fn x_to_time(&self, x: f32) -> i64 {
        if !x.is_finite() {
            return self.reference_time;
        }
        self.index_to_time(self.x_to_index(x))
    }

    /// Pixel y for a price.
    pub fn price_to_y(&self, price: f64) -> f32 {
        self.price.price_to_y(price, self.plot.y, self.plot.h)
    }

    /// Price at pixel `y`.
    pub fn y_to_price(&self, y: f32) -> f64 {
        self.price.y_to_price(y, self.plot.y, self.plot.h)
    }

    /// Pixel position of a data anchor.
    pub fn anchor_to_point(&self, anchor: &DataAnchor) -> Point {
        Point::new(self.time_to_x(anchor.time), self.price_to_y(anchor.price))
    }

    /// Data anchor at a pixel position.
    pub fn point_to_anchor(&self, pixel: Point) -> DataAnchor {
        DataAnchor::new(self.x_to_time(pixel.x), self.y_to_price(pixel.y))
    }

    /// Measure statistics for a Measure drawing using this transform's bar spacing.
    pub fn measure_stats(&self, drawing: &Drawing) -> Option<MeasureStats> {
        measure_stats(drawing, self.bar_step_ms)
    }
}

/// Returns the seven Fibonacci retracement levels.
pub fn fibonacci_levels() -> &'static [f64] {
    &FIBONACCI_LEVELS
}

/// Compact label for a Fibonacci level (`"0"`, `"0.236"` … `"1"`).
pub fn fibonacci_level_label(level: f64) -> String {
    if !level.is_finite() {
        return String::from("—");
    }
    let formatted = format!("{level:.3}");
    let trimmed = formatted.trim_end_matches('0').trim_end_matches('.');
    if trimmed.is_empty() || trimmed == "-0" {
        String::from("0")
    } else {
        trimmed.to_owned()
    }
}

/// Price of a Fibonacci level between two anchor prices.
///
/// Level `0.0` sits at `start_price` and level `1.0` at `end_price`.
pub fn fibonacci_price(start_price: f64, end_price: f64, level: f64) -> f64 {
    start_price + (end_price - start_price) * level
}

/// Price of a Fibonacci `level` for a two-anchor drawing.
pub fn fibonacci_level_price(drawing: &Drawing, level: f64) -> Option<f64> {
    let start = drawing.anchors.first()?.price;
    let end = drawing.anchors.get(1)?.price;
    if !start.is_finite() || !end.is_finite() || !level.is_finite() {
        return None;
    }
    Some(fibonacci_price(start, end, level))
}

/// All `(level, price)` pairs for a two-anchor Fibonacci drawing (empty when it lacks anchors).
pub fn fibonacci_prices(drawing: &Drawing) -> Vec<(f64, f64)> {
    if drawing.anchors.len() < 2 {
        return Vec::new();
    }
    FIBONACCI_LEVELS
        .iter()
        .filter_map(|&level| fibonacci_level_price(drawing, level).map(|price| (level, price)))
        .collect()
}

/// Target, stop and risk/reward levels of a Long position or Short position drawing.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PositionLevels {
    /// Entry price (anchor 0).
    pub entry: f64,
    /// Profit target price.
    pub target: f64,
    /// Stop-loss price.
    pub stop: f64,
    /// Absolute reward per unit (`|target - entry|`).
    pub reward: f64,
    /// Absolute risk per unit (`|entry - stop|`).
    pub risk: f64,
    /// True for [`DrawingTool::LongPosition`], false for [`DrawingTool::ShortPosition`].
    pub long: bool,
}

/// Resolves the entry, target and stop prices of a Long/Short position drawing.
///
/// Anchor 0 is the entry. Anchor 1 is the clicked target/stop level: for a Long position a price
/// at or above entry is the target and the stop is mirrored below entry; a price below entry is
/// the stop and the target is mirrored above entry. A Short position mirrors this (a price at or
/// below entry is the target, above entry is the stop). The mirrored level keeps a symmetric 1:1
/// risk/reward box while the second click always defines the boundary the user dragged to.
/// Returns `None` for other tools or missing/non-finite anchors.
pub fn position_levels(drawing: &Drawing) -> Option<PositionLevels> {
    if !drawing.tool.is_position() {
        return None;
    }
    let entry = drawing.anchors.first()?.price;
    let clicked = drawing.anchors.get(1)?.price;
    if !entry.is_finite() || !clicked.is_finite() {
        return None;
    }
    let long = drawing.tool == DrawingTool::LongPosition;
    let distance = (clicked - entry).abs();
    let (target, stop) = if long {
        (entry + distance, entry - distance)
    } else {
        (entry - distance, entry + distance)
    };
    Some(PositionLevels {
        entry,
        target,
        stop,
        reward: distance,
        risk: distance,
        long,
    })
}

/// Price and time statistics of a Measure (or position) drawing.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MeasureStats {
    /// Time of the first anchor.
    pub start_time: i64,
    /// Time of the second anchor.
    pub end_time: i64,
    /// Price of the first anchor.
    pub start_price: f64,
    /// Price of the second anchor.
    pub end_price: f64,
    /// `end_price - start_price`.
    pub price_delta: f64,
    /// Percentage change from the first to the second price (`0.0` when the start price is 0).
    pub percent: f64,
    /// Bar count between anchors (rounded from the time difference and bar spacing).
    pub bars: i64,
    /// `end_time - start_time` in milliseconds.
    pub duration_ms: i64,
    /// True when the price change is non-negative.
    pub rising: bool,
}

/// Computes measure statistics for a Measure, Long position or Short position drawing given the
/// bar spacing in milliseconds.
///
/// Returns `None` unless the tool is `Measure`, `LongPosition` or `ShortPosition`, there are at
/// least two finite anchors and `bar_step_ms > 0`.
pub fn measure_stats(drawing: &Drawing, bar_step_ms: i64) -> Option<MeasureStats> {
    if !matches!(
        drawing.tool,
        DrawingTool::Measure | DrawingTool::LongPosition | DrawingTool::ShortPosition
    ) || bar_step_ms <= 0
    {
        return None;
    }
    let start = drawing.anchors.first().copied()?;
    let end = drawing.anchors.get(1).copied()?;
    if !start.is_finite() || !end.is_finite() {
        return None;
    }
    let price_delta = end.price - start.price;
    let percent = if start.price != 0.0 {
        price_delta / start.price * 100.0
    } else {
        0.0
    };
    let duration_ms = end.time.saturating_sub(start.time);
    let bars = (duration_ms as f64 / bar_step_ms as f64).round() as i64;
    Some(MeasureStats {
        start_time: start.time,
        end_time: end.time,
        start_price: start.price,
        end_price: end.price,
        price_delta,
        percent: if percent.is_finite() { percent } else { 0.0 },
        bars,
        duration_ms,
        rising: price_delta >= 0.0,
    })
}

/// Indices of the anchors that expose editable handles.
///
/// Every anchor for most tools. A Brush stroke exposes only its first and last anchor so a
/// freehand stroke keeps a compact handle set while Path exposes every vertex.
pub fn handle_anchor_indices(drawing: &Drawing) -> Vec<usize> {
    let count = drawing.anchors.len();
    if count == 0 {
        return Vec::new();
    }
    if matches!(
        drawing.tool.spec().placement,
        crate::drawing_catalogue::PlacementMode::Freehand
    ) && count > 2
    {
        vec![0, count - 1]
    } else {
        (0..count).collect()
    }
}

/// Pixel positions of the editable anchor handles of a drawing, in the same order as
/// [`handle_anchor_indices`] (all anchors, or only the first and last for a Brush stroke with
/// more than two sampled anchors).
pub fn handle_positions(drawing: &Drawing, tf: &PlotTransform) -> Vec<Point> {
    handle_anchor_indices(drawing)
        .into_iter()
        .filter_map(|index| drawing.anchors.get(index))
        .map(|anchor| tf.anchor_to_point(anchor))
        .collect()
}

/// Returns the index of the nearest anchor handle within `radius` pixels.
///
/// Hidden and locked drawings never report a handle hit.
pub fn hit_handle(
    drawing: &Drawing,
    tf: &PlotTransform,
    pixel: Point,
    radius: f32,
) -> Option<usize> {
    if !drawing.visible
        || drawing.locked
        || !pixel.is_finite()
        || !radius.is_finite()
        || radius < 0.0
    {
        return None;
    }
    let mut best: Option<(usize, f32)> = None;
    for index in handle_anchor_indices(drawing) {
        let point = tf.anchor_to_point(&drawing.anchors[index]);
        if !point.is_finite() {
            continue;
        }
        let distance = point_distance(pixel, point);
        if distance <= radius && best.is_none_or(|(_, best_distance)| distance < best_distance) {
            best = Some((index, distance));
        }
    }
    best.map(|(index, _)| index)
}

/// Hit-tests a drawing against a pixel position.
///
/// Handles are checked first with a radius of `HANDLE_RADIUS + 2` pixels; if no handle is hit
/// the body geometry is tested with `tolerance` pixels. Hidden and locked drawings return `None`.
/// The outer [`crate::Chart`] hit test iterates drawings from front to back and checks handles of
/// the selected drawing first.
pub fn hit_test(
    drawing: &Drawing,
    tf: &PlotTransform,
    pixel: Point,
    tolerance: f32,
) -> Option<DrawingHit> {
    if !drawing.visible || drawing.locked || !pixel.is_finite() {
        return None;
    }
    let tolerance = if tolerance.is_finite() {
        tolerance.max(0.0)
    } else {
        DEFAULT_HIT_TOLERANCE
    };
    if let Some(handle) = hit_handle(drawing, tf, pixel, HANDLE_HIT_TOLERANCE.max(tolerance)) {
        return Some(DrawingHit::Handle(handle));
    }
    if body_hit(drawing, tf, pixel, tolerance) {
        Some(DrawingHit::Body)
    } else {
        None
    }
}

fn body_hit(drawing: &Drawing, tf: &PlotTransform, pixel: Point, tolerance: f32) -> bool {
    let points: Vec<Point> = drawing
        .anchors
        .iter()
        .map(|anchor| tf.anchor_to_point(anchor))
        .collect();
    if points.is_empty() || points.iter().any(|point| !point.is_finite()) {
        return false;
    }
    let plot = tf.plot;
    match drawing.tool {
        DrawingTool::Select => false,
        DrawingTool::Trendline => {
            points.len() >= 2 && segment_distance(pixel, points[0], points[1]) <= tolerance
        }
        DrawingTool::Ray => {
            if points.len() < 2 {
                return false;
            }
            let far = ray_endpoint(points[0], points[1], plot);
            segment_distance(pixel, points[0], far) <= tolerance
        }
        DrawingTool::HorizontalLine => {
            let y = points[0].y;
            pixel.x >= plot.x - tolerance
                && pixel.x <= plot.right() + tolerance
                && (pixel.y - y).abs() <= tolerance
        }
        DrawingTool::VerticalLine => {
            let x = points[0].x;
            pixel.y >= plot.y - tolerance
                && pixel.y <= plot.bottom() + tolerance
                && (pixel.x - x).abs() <= tolerance
        }
        DrawingTool::Rectangle => {
            if points.len() < 2 {
                return false;
            }
            let rect = rect_from_points(points[0], points[1]);
            if rect.is_finite_non_empty() {
                rect.inset(-tolerance).contains(pixel.x, pixel.y)
            } else {
                point_distance(pixel, points[0]) <= tolerance
            }
        }
        DrawingTool::Fibonacci | DrawingTool::Measure => {
            if points.len() < 2 {
                return false;
            }
            let rect = rect_from_points(points[0], points[1]);
            let inside = rect.inset(-tolerance).contains(pixel.x, pixel.y);
            inside || segment_distance(pixel, points[0], points[1]) <= tolerance
        }
        DrawingTool::Circle => {
            if points.len() < 2 {
                return false;
            }
            let rect = rect_from_points(points[0], points[1]);
            ellipse_contains(rect, pixel, tolerance)
        }
        DrawingTool::Path | DrawingTool::Brush => {
            if points.len() < 2 {
                return point_distance(pixel, points[0]) <= tolerance;
            }
            let extra = if drawing.tool == DrawingTool::Brush {
                drawing.style.stroke_width() * 0.5
            } else {
                0.0
            };
            let hit_tolerance = tolerance + extra;
            points
                .windows(2)
                .any(|segment| segment_distance(pixel, segment[0], segment[1]) <= hit_tolerance)
        }
        DrawingTool::LongPosition | DrawingTool::ShortPosition => {
            let Some(levels) = position_levels(drawing) else {
                return false;
            };
            if points.len() < 2 {
                return false;
            }
            let x = points[0].x.min(points[1].x);
            let x2 = points[0].x.max(points[1].x);
            let entry_y = tf.price_to_y(levels.entry);
            let target_y = tf.price_to_y(levels.target);
            let stop_y = tf.price_to_y(levels.stop);
            if !entry_y.is_finite() || !target_y.is_finite() || !stop_y.is_finite() {
                return false;
            }
            let top = entry_y.min(target_y).min(stop_y);
            let bottom = entry_y.max(target_y).max(stop_y);
            let rect = Rect::new(x, top, (x2 - x).max(0.0), (bottom - top).max(0.0));
            rect.inset(-tolerance).contains(pixel.x, pixel.y)
                || segment_distance(pixel, points[0], points[1]) <= tolerance
        }
        DrawingTool::Text => match text_bounds(drawing, tf) {
            Some(rect) => rect.inset(-tolerance).contains(pixel.x, pixel.y),
            None => false,
        },
        _ => {
            let palette = crate::geometry::GeometryPalette::for_hit_test();
            let primitives = crate::geometry::generate_geometry(drawing, tf, None, &palette);
            crate::geometry::hit_test_geometry(&primitives, pixel, tolerance)
        }
    }
}

/// Approximate pixel bounds of a text drawing's label box (the anchor is its top-left corner).
pub fn text_bounds(drawing: &Drawing, tf: &PlotTransform) -> Option<Rect> {
    let anchor = drawing.anchors.first()?;
    let point = tf.anchor_to_point(anchor);
    if !point.is_finite() {
        return None;
    }
    let font = drawing.style.text_size();
    let text = drawing.text.as_deref().unwrap_or("");
    let mut lines = 0usize;
    let mut max_chars = 1usize;
    for line in text.split('\n') {
        lines += 1;
        max_chars = max_chars.max(line.chars().count());
    }
    let lines = lines.max(1);
    let width = (max_chars as f32 * font * 0.72 + 10.0).max(28.0);
    let height = (lines as f32 * font * 1.35 + 6.0).max(font + 8.0);
    Some(Rect::new(point.x, point.y, width, height))
}

/// Number of polyline segments used to approximate an ellipse/circle outline.
pub const ELLIPSE_SEGMENTS: usize = 48;

/// Points of the ellipse inscribed in the rectangle between opposite corners `a` and `b`.
///
/// Returns an empty vector when the bounding rectangle is not finite or has no area. Used by
/// the Circle tool renderer and hit-testing.
pub fn ellipse_points(a: Point, b: Point, segments: usize) -> Vec<Point> {
    let rect = rect_from_points(a, b);
    if !rect.is_finite_non_empty() {
        return Vec::new();
    }
    let segments = segments.max(8);
    let cx = rect.x + rect.w * 0.5;
    let cy = rect.y + rect.h * 0.5;
    let rx = rect.w * 0.5;
    let ry = rect.h * 0.5;
    let mut points = Vec::with_capacity(segments);
    for index in 0..segments {
        let angle = index as f32 / segments as f32 * std::f32::consts::TAU;
        points.push(Point::new(cx + rx * angle.cos(), cy + ry * angle.sin()));
    }
    points
}

/// True when `pixel` lies inside (or within `tolerance` pixels of) the ellipse inscribed in
/// `rect`. Degenerate zero-area rectangles fall back to a point-distance test.
pub fn ellipse_contains(rect: Rect, pixel: Point, tolerance: f32) -> bool {
    if !rect.is_finite_non_empty() {
        return false;
    }
    let tolerance = if tolerance.is_finite() {
        tolerance.max(0.0)
    } else {
        0.0
    };
    let cx = rect.x + rect.w * 0.5;
    let cy = rect.y + rect.h * 0.5;
    let rx = rect.w * 0.5 + tolerance;
    let ry = rect.h * 0.5 + tolerance;
    if rx <= 0.0 || ry <= 0.0 {
        return (pixel.x - cx).abs() <= tolerance && (pixel.y - cy).abs() <= tolerance;
    }
    let nx = (pixel.x - cx) / rx;
    let ny = (pixel.y - cy) / ry;
    nx * nx + ny * ny <= 1.0
}

/// Far endpoint of a ray from `start` through `through`, extended well past `plot`.
pub fn ray_endpoint(start: Point, through: Point, plot: Rect) -> Point {
    let dx = through.x - start.x;
    let dy = through.y - start.y;
    let length = (dx * dx + dy * dy).sqrt();
    if !length.is_finite() || length < 0.001 {
        return through;
    }
    let span = plot.w.abs() + plot.h.abs() + 200.0;
    let scale = (span * 2.0) / length;
    let far = Point::new(start.x + dx * scale, start.y + dy * scale);
    if far.is_finite() { far } else { through }
}

/// Snaps a target pixel around an origin to the nearest multiple of `step_degrees` while keeping
/// the pixel distance. Used for the Shift angle constraint on trendlines and rays.
pub fn constrain_angle(origin: Point, target: Point, step_degrees: f32) -> Point {
    if !origin.is_finite()
        || !target.is_finite()
        || !step_degrees.is_finite()
        || step_degrees <= 0.0
    {
        return target;
    }
    let dx = target.x - origin.x;
    let dy = target.y - origin.y;
    let length = (dx * dx + dy * dy).sqrt();
    if !length.is_finite() || length <= f32::EPSILON {
        return target;
    }
    let step = step_degrees.to_radians();
    let snapped = (dy.atan2(dx) / step).round() * step;
    let result = Point::new(
        origin.x + length * snapped.cos(),
        origin.y + length * snapped.sin(),
    );
    if result.is_finite() { result } else { target }
}

/// Constrains a drawing creation or handle-resize target when Shift is held (P2-27).
///
/// Lines and channels snap to 45°/horizontal multiples, rectangles/ellipses/circles become
/// squares/circles in screen space, and Gann tools use fixed screen-space increments.
pub fn constrain_tool_target(tool: DrawingTool, origin: Point, target: Point) -> Point {
    if !origin.is_finite() || !target.is_finite() {
        return target;
    }
    let dx = target.x - origin.x;
    let dy = target.y - origin.y;
    let sx = if dx >= 0.0 { 1.0 } else { -1.0 };
    let sy = if dy >= 0.0 { 1.0 } else { -1.0 };
    match tool {
        DrawingTool::Trendline
        | DrawingTool::Ray
        | DrawingTool::InfoLine
        | DrawingTool::ExtendedLine
        | DrawingTool::TrendAngle
        | DrawingTool::ParallelChannel
        | DrawingTool::FlatTopBottom
        | DrawingTool::DisjointChannel
        | DrawingTool::RegressionTrend
        | DrawingTool::FibChannel
        | DrawingTool::FibSpeedResistanceFan
        | DrawingTool::GannFan => constrain_angle(origin, target, ANGLE_SNAP_STEP_DEGREES),
        DrawingTool::Rectangle
        | DrawingTool::RotatedRectangle
        | DrawingTool::Circle
        | DrawingTool::Ellipse
        | DrawingTool::GannSquare
        | DrawingTool::GannBox
        | DrawingTool::Triangle
        | DrawingTool::Arc => {
            let side = dx.abs().max(dy.abs());
            Point::new(origin.x + sx * side, origin.y + sy * side)
        }
        DrawingTool::GannSquareFixed => {
            let step = 32.0_f32;
            let side = (dx.abs().max(dy.abs()) / step).round().max(1.0) * step;
            Point::new(origin.x + sx * side, origin.y + sy * side)
        }
        _ => target,
    }
}

/// Result of resolving a raw pointer pixel through the chart's shared OHLC snapping path.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SnapResult {
    /// Data anchor for the point: the snapped bar-time + nearest-OHLC anchor when
    /// [`SnapResult::snapped_to_ohlc`] is true, otherwise the direct pixel-to-data conversion.
    pub anchor: DataAnchor,
    /// Nearest bar slot under the cursor's x coordinate, if any. Computed whether snapping is
    /// enabled or not so readouts (the crosshair) keep their bar index without snapping.
    pub bar_index: Option<usize>,
    /// True when `anchor` snapped to the nearest open/high/low/close of the bar under the
    /// cursor.
    pub snapped_to_ohlc: bool,
}

/// Magnet sensitivity for OHLC snapping.
///
/// `Off` keeps the cursor free; `Weak` snaps only when the cursor is close to an OHLC level;
/// `Strong` always snaps to the nearest OHLC of the bar under the cursor. Ctrl temporarily
/// engages `Strong` regardless of the persistent mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum MagnetMode {
    /// Free movement, no OHLC snapping.
    #[default]
    Off,
    /// Snap only within [`WEAK_MAGNET_PIXELS`] of an OHLC price.
    Weak,
    /// Always snap to the nearest OHLC price of the hovered bar.
    Strong,
}

impl MagnetMode {
    /// True when persistent snapping is enabled.
    pub const fn is_enabled(self) -> bool {
        !matches!(self, Self::Off)
    }
}

/// Maximum vertical pixel distance to an OHLC level for [`MagnetMode::Weak`].
pub const WEAK_MAGNET_PIXELS: f32 = 8.0;

/// The single snapping path shared by drawing creation, handle resizing, whole-drawing body
/// drags and the crosshair.
///
/// `enabled` is the effective snap state (`magnet || snap modifier held`). When snapping is
/// enabled and a bar slot lies under `pixel.x`, the returned anchor uses that bar's open time
/// and whichever of open, high, low or close is nearest to the pixel's price, and
/// `snapped_to_ohlc` is true. Otherwise the anchor is the direct pixel-to-data conversion and
/// `snapped_to_ohlc` is false. `bar_index` is the nearest bar slot under the cursor
/// regardless of `enabled`. Strong sensitivity is used; see [`snap_pixel_with_mode`] for weak
/// magnet behaviour.
pub fn snap_pixel(
    series: &SeriesData,
    tf: &PlotTransform,
    pixel: Point,
    enabled: bool,
) -> SnapResult {
    snap_pixel_with_mode(
        series,
        tf,
        pixel,
        if enabled {
            MagnetMode::Strong
        } else {
            MagnetMode::Off
        },
    )
}

/// Snapping with explicit magnet sensitivity.
///
/// [`MagnetMode::Strong`] matches [`snap_pixel`]; [`MagnetMode::Weak`] snaps only when the
/// nearest OHLC level is within [`WEAK_MAGNET_PIXELS`] of the cursor y.
pub fn snap_pixel_with_mode(
    series: &SeriesData,
    tf: &PlotTransform,
    pixel: Point,
    mode: MagnetMode,
) -> SnapResult {
    let mut result = SnapResult {
        anchor: tf.point_to_anchor(pixel),
        bar_index: None,
        snapped_to_ohlc: false,
    };
    if tf.total_bars == 0 || !pixel.x.is_finite() || !pixel.y.is_finite() {
        return result;
    }
    let rounded = tf.x_to_index(pixel.x).round();
    if !rounded.is_finite() || rounded < 0.0 || (rounded as usize) >= tf.total_bars {
        return result;
    }
    let index = rounded as usize;
    let Some(bar) = series.sample_at(index) else {
        return result;
    };
    result.bar_index = Some(index);
    if mode == MagnetMode::Off {
        return result;
    }
    let raw_price = tf.y_to_price(pixel.y);
    if !raw_price.is_finite() {
        return result;
    }
    let price = bar.nearest_ohlc(raw_price);
    let within_weak =
        mode == MagnetMode::Weak && (tf.price_to_y(price) - pixel.y).abs() <= WEAK_MAGNET_PIXELS;
    if mode == MagnetMode::Strong || within_weak {
        result.anchor = DataAnchor::new(bar.time, price);
        result.snapped_to_ohlc = true;
    }
    result
}

/// Converts a pixel to a data anchor, optionally snapping to the nearest bar and its OHLC.
///
/// Wrapper around [`snap_pixel`] kept for callers that only need the anchor. With snapping
/// enabled (`magnet = true`) the x coordinate snaps to the centre of the nearest bar slot and
/// the price snaps to whichever of open, high, low or close is nearest to the pointer's price.
/// With `magnet = false` the pixel is converted directly (time rounded to the nearest
/// millisecond).
pub fn snap_anchor(
    series: &SeriesData,
    tf: &PlotTransform,
    pixel: Point,
    magnet: bool,
) -> DataAnchor {
    snap_pixel(series, tf, pixel, magnet).anchor
}

/// Translates anchors by a pixel delta through the plot transform.
fn translate_anchors(anchors: &mut [DataAnchor], tf: &PlotTransform, dx: f32, dy: f32) {
    if !dx.is_finite() || !dy.is_finite() {
        return;
    }
    for anchor in anchors {
        let point = tf.anchor_to_point(anchor);
        if !point.is_finite() {
            continue;
        }
        let moved = Point::new(point.x + dx, point.y + dy);
        if !moved.is_finite() {
            continue;
        }
        let next = tf.point_to_anchor(moved);
        anchor.time = next.time;
        anchor.price = sanitize_price(next.price, anchor.price);
    }
}

/// Translates every anchor of a drawing by a pixel delta (for drag-to-move).
///
/// The conversion goes through the plot transform, so a vertical drag on a logarithmic price
/// scale changes prices proportionally, matching what the user sees on screen.
pub fn translate_drawing(drawing: &mut Drawing, tf: &PlotTransform, dx: f32, dy: f32) {
    translate_anchors(&mut drawing.anchors, tf, dx, dy);
}

/// Computes the anchors of a drawing dragged by its body, starting from its press-time snapshot.
///
/// `press` and `last` are raw pointer pixels (where the drag started and the latest raw
/// pointer position). `grab` is the data-space point under the cursor at `press`. With
/// snapping disabled the drawing moves freely by the raw pixel delta `last - press` (the same
/// screen-space translation as [`translate_drawing`]). With snapping enabled the grabbed point
/// lands on the nearest OHLC of the bar under the cursor at `last` (through [`snap_pixel`])
/// and every anchor is translated by the same data-space delta, preserving the drawing's
/// shape. When snapping is enabled but no bar lies under the cursor the free translation is
/// used.
pub fn drag_move_anchors(
    start_anchors: &[DataAnchor],
    tf: &PlotTransform,
    series: &SeriesData,
    press: Point,
    last: Point,
    grab: DataAnchor,
    snap_enabled: bool,
) -> Vec<DataAnchor> {
    drag_move_anchors_with_mode(
        start_anchors,
        tf,
        series,
        press,
        last,
        grab,
        if snap_enabled {
            MagnetMode::Strong
        } else {
            MagnetMode::Off
        },
    )
}

/// Computes the anchors of a drawing dragged by its body with explicit magnet sensitivity.
///
/// [`MagnetMode::Strong`] always lands the grabbed point on the nearest OHLC of the bar under
/// `last`, [`MagnetMode::Weak`] only does so when within [`WEAK_MAGNET_PIXELS`], and
/// [`MagnetMode::Off`] moves freely by the raw pixel delta. In every case the whole drawing
/// translates by the same data-space delta so its shape is preserved.
pub fn drag_move_anchors_with_mode(
    start_anchors: &[DataAnchor],
    tf: &PlotTransform,
    series: &SeriesData,
    press: Point,
    last: Point,
    grab: DataAnchor,
    mode: MagnetMode,
) -> Vec<DataAnchor> {
    let mut anchors = start_anchors.to_vec();
    if mode.is_enabled() {
        let snapped = snap_pixel_with_mode(series, tf, last, mode);
        if snapped.snapped_to_ohlc && snapped.anchor.is_finite() && grab.is_finite() {
            let time_delta = snapped.anchor.time.saturating_sub(grab.time);
            let price_delta = snapped.anchor.price - grab.price;
            if price_delta.is_finite() {
                for anchor in &mut anchors {
                    let next_price = sanitize_price(anchor.price + price_delta, anchor.price);
                    anchor.time = anchor.time.saturating_add(time_delta);
                    anchor.price = next_price;
                }
                return anchors;
            }
        }
    }
    translate_anchors(&mut anchors, tf, last.x - press.x, last.y - press.y);
    anchors
}

/// Applies a resize target data anchor to the anchor at `handle` according to the tool:
/// horizontal lines only update the price, vertical lines only update the time, and all other
/// drawings replace the full anchor. Returns `true` when the anchor changed.
fn apply_resize_target(drawing: &mut Drawing, handle: usize, target: DataAnchor) -> bool {
    let previous = drawing.anchors[handle];
    let mut next = previous;
    match drawing.tool {
        DrawingTool::HorizontalLine => {
            next.price = sanitize_price(target.price, previous.price);
        }
        DrawingTool::VerticalLine => {
            next.time = target.time;
        }
        _ => {
            next.time = target.time;
            next.price = sanitize_price(target.price, previous.price);
        }
    }
    if next != previous {
        drawing.anchors[handle] = next;
        true
    } else {
        false
    }
}

/// Resizes (or moves) the anchor at `handle` to the given pixel position.
///
/// Horizontal lines only update the price, vertical lines only update the time, and text
/// drawings move their anchor. Trendlines and rays honor `constrain_angle` by snapping the
/// segment direction to multiples of [`ANGLE_SNAP_STEP_DEGREES`] around the other anchor.
/// Returns `true` when the anchor changed.
pub fn resize_drawing_handle(
    drawing: &mut Drawing,
    tf: &PlotTransform,
    handle: usize,
    target_pixel: Point,
    constrain_angle_enabled: bool,
) -> bool {
    if handle >= drawing.anchors.len() || !target_pixel.is_finite() {
        return false;
    }
    let mut target = target_pixel;
    if constrain_angle_enabled && drawing.anchors.len() >= 2 {
        let other = if handle == 0 { 1 } else { 0 };
        let origin = tf.anchor_to_point(&drawing.anchors[other]);
        target = constrain_tool_target(drawing.tool, origin, target);
    }
    apply_resize_target(drawing, handle, tf.point_to_anchor(target))
}

/// Resizes (or moves) the anchor at `handle` to a snapped data anchor.
///
/// Used by the chart's shared snapping path while snapping is active: like
/// [`resize_drawing_handle`], but the target is already a data-space anchor (for example the
/// OHLC anchor from [`snap_pixel`]), so a snapped handle lands exactly on the bar time and OHLC
/// instead of round-tripping through pixel coordinates. Horizontal lines still update only the
/// price and vertical lines only the time. When `constrain_angle_enabled` applies to trendlines
/// and rays, the target is constrained in pixel space around the other anchor. Returns `true`
/// when the anchor changed.
pub fn resize_drawing_handle_to_anchor(
    drawing: &mut Drawing,
    tf: &PlotTransform,
    handle: usize,
    target: DataAnchor,
    constrain_angle_enabled: bool,
) -> bool {
    if handle >= drawing.anchors.len() || !target.is_finite() {
        return false;
    }
    let mut target = target;
    if constrain_angle_enabled
        && matches!(drawing.tool, DrawingTool::Trendline | DrawingTool::Ray)
        && drawing.anchors.len() >= 2
    {
        let other = if handle == 0 { 1 } else { 0 };
        let origin = tf.anchor_to_point(&drawing.anchors[other]);
        if origin.is_finite() {
            let target_pixel = tf.anchor_to_point(&target);
            let constrained = constrain_angle(origin, target_pixel, ANGLE_SNAP_STEP_DEGREES);
            target = tf.point_to_anchor(constrained);
        }
    }
    apply_resize_target(drawing, handle, target)
}

fn sanitize_price(price: f64, fallback: f64) -> f64 {
    if price.is_finite() { price } else { fallback }
}

fn point_distance(a: Point, b: Point) -> f32 {
    let dx = a.x - b.x;
    let dy = a.y - b.y;
    (dx * dx + dy * dy).sqrt()
}

fn segment_distance(point: Point, a: Point, b: Point) -> f32 {
    let abx = b.x - a.x;
    let aby = b.y - a.y;
    let length_squared = abx * abx + aby * aby;
    if !length_squared.is_finite() || length_squared <= f32::EPSILON {
        return point_distance(point, a);
    }
    let t = (((point.x - a.x) * abx + (point.y - a.y) * aby) / length_squared).clamp(0.0, 1.0);
    point_distance(point, Point::new(a.x + abx * t, a.y + aby * t))
}

fn rect_from_points(a: Point, b: Point) -> Rect {
    Rect::new(
        a.x.min(b.x),
        a.y.min(b.y),
        (a.x - b.x).abs(),
        (a.y - b.y).abs(),
    )
}

fn irregular_time_to_index(times: &[i64], time: i64, fallback_step: i64) -> f32 {
    let raw = if times.len() == 1 {
        (i128::from(time) - i128::from(times[0])) as f64 / fallback_step.max(1) as f64
    } else {
        let first = times[0];
        let last = times[times.len() - 1];
        if time <= first {
            let step = (i128::from(times[1]) - i128::from(first)) as f64;
            (i128::from(time) - i128::from(first)) as f64 / step
        } else if time >= last {
            let last_index = times.len() - 1;
            let step = (i128::from(last) - i128::from(times[last_index - 1])) as f64;
            last_index as f64 + (i128::from(time) - i128::from(last)) as f64 / step
        } else {
            let upper = times.partition_point(|&slot| slot <= time);
            if upper > 0 && times[upper - 1] == time {
                (upper - 1) as f64
            } else {
                let left = upper.saturating_sub(1);
                let left_time = i128::from(times[left]);
                let right_time = i128::from(times[(left + 1).min(times.len() - 1)]);
                let fraction =
                    (i128::from(time) - left_time) as f64 / (right_time - left_time).max(1) as f64;
                left as f64 + fraction
            }
        }
    };
    if raw.is_finite() {
        raw.clamp(-1.0e9, 1.0e9) as f32
    } else if time < times[0] {
        -1.0e9
    } else {
        1.0e9
    }
}

fn irregular_index_to_time(times: &[i64], index: f32, fallback_step: i64) -> i64 {
    if times.len() == 1 {
        let offset = (f64::from(index) * fallback_step.max(1) as f64).round();
        return times[0].saturating_add(offset as i64);
    }
    let last_index = (times.len() - 1) as f64;
    let idx = f64::from(index);
    let value = if idx <= 0.0 {
        times[0] as f64 + idx * (i128::from(times[1]) - i128::from(times[0])) as f64
    } else if idx >= last_index {
        let last = times[times.len() - 1];
        let step = (i128::from(last) - i128::from(times[times.len() - 2])) as f64;
        last as f64 + (idx - last_index) * step
    } else {
        let left = idx.floor() as usize;
        let fraction = idx - left as f64;
        let left_time = i128::from(times[left]);
        let right_time = i128::from(times[(left + 1).min(times.len() - 1)]);
        left_time as f64 + fraction * (right_time - left_time) as f64
    };
    if value.is_finite() {
        value.round() as i64
    } else if idx < 0.0 {
        i64::MIN
    } else {
        i64::MAX
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::SeriesKind;
    use ochart_core::{ClosedBar, FormingBar};

    fn sample_series() -> SeriesData {
        let bars: Vec<ClosedBar> = (0..20)
            .map(|index| {
                let base = 100.0 + index as f64 * 2.0;
                ClosedBar::new(
                    index as i64 * 60_000,
                    base,
                    base + 5.0,
                    base - 5.0,
                    base + 1.0,
                    10.0,
                )
                .expect("valid bar")
            })
            .collect();
        SeriesData::new("TEST", SeriesKind::Candles, bars)
    }

    fn transform(series: &SeriesData) -> PlotTransform {
        let plot = Rect::new(10.0, 20.0, 600.0, 400.0);
        let mut price = PriceScale::new();
        price.auto_fit(90.0, 160.0);
        let time = TimeScale::with_bar_width(20.0);
        PlotTransform::new(plot, time, price, series)
    }

    fn anchor(tf: &PlotTransform, x: f32, y: f32) -> DataAnchor {
        tf.point_to_anchor(Point::new(x, y))
    }

    #[test]
    fn transform_round_trips_pixels_times_and_extrapolates() {
        let series = sample_series();
        let tf = transform(&series);
        assert_eq!(tf.total_bars, 20);
        assert_eq!(tf.reference_time, 19 * 60_000);
        assert_eq!(tf.bar_step_ms, 60_000);
        assert_eq!(tf.reference_index(), 19.0);
        let pixel = Point::new(321.0, 123.0);
        let back = tf.anchor_to_point(&tf.point_to_anchor(pixel));
        assert!((back.x - pixel.x).abs() < 0.05);
        assert!((back.y - pixel.y).abs() < 0.05);
        // Time round trip for a bar-aligned time.
        let time = 5 * 60_000;
        let x = tf.time_to_x(time);
        let index = tf.x_to_index(x);
        assert!((index - 5.0).abs() < 1e-3);
        assert_eq!(tf.x_to_time(x), time);
        // Extrapolation before the first bar and beyond the last bar.
        let before = tf.time_to_index(-10 * 60_000);
        assert!((before - (-10.0)).abs() < 1e-3);
        let after = tf.index_to_time(25.0);
        assert_eq!(after, 25 * 60_000);
        let before_time = tf.index_to_time(-5.0);
        assert_eq!(before_time, -5 * 60_000);
        // Extreme anchor times beyond the i64 range of the reference difference stay finite.
        assert_eq!(tf.time_to_index(i64::MIN), -1.0e9);
        assert_eq!(tf.time_to_index(i64::MAX), 1.0e9);
        assert!(tf.time_to_x(i64::MIN).is_finite());
        assert!(tf.time_to_x(i64::MAX).is_finite());
        assert!(
            tf.anchor_to_point(&DataAnchor::new(i64::MIN, 100.0))
                .is_finite()
        );
        assert!(
            tf.anchor_to_point(&DataAnchor::new(i64::MAX, 100.0))
                .is_finite()
        );
        // Degenerate inputs stay finite.
        assert_eq!(tf.x_to_time(f32::NAN), tf.reference_time);
        assert!(
            tf.point_to_anchor(Point::new(f32::NAN, f32::NAN))
                .is_finite()
        );
        assert!(
            tf.anchor_to_point(&DataAnchor::new(0, f64::NAN))
                .is_finite()
        );
    }

    #[test]
    fn tool_metadata_describes_click_requirements() {
        assert_eq!(DrawingTool::ALL.len(), 14);
        assert_eq!(DrawingTool::DRAWING_TOOLS.len(), 13);
        // The first nine rail entries keep their historical order and indices.
        assert_eq!(
            &DrawingTool::ALL[..9],
            &[
                DrawingTool::Select,
                DrawingTool::Trendline,
                DrawingTool::Ray,
                DrawingTool::HorizontalLine,
                DrawingTool::VerticalLine,
                DrawingTool::Rectangle,
                DrawingTool::Fibonacci,
                DrawingTool::Text,
                DrawingTool::Measure,
            ]
        );
        assert_eq!(
            &DrawingTool::ALL[9..],
            &[
                DrawingTool::Circle,
                DrawingTool::Path,
                DrawingTool::Brush,
                DrawingTool::LongPosition,
                DrawingTool::ShortPosition,
            ]
        );
        assert!(!DrawingTool::Select.is_drawing());
        assert_eq!(DrawingTool::Select.anchor_count(), 0);
        for tool in DrawingTool::DRAWING_TOOLS {
            assert!(tool.is_drawing());
            assert!(
                tool.requires_two_clicks()
                    || tool.is_one_click()
                    || tool.is_path()
                    || tool.is_brush(),
                "{tool:?}"
            );
            assert!(!tool.label().is_empty());
            if tool.requires_two_clicks() {
                assert_eq!(tool.anchor_count(), 2, "{tool:?}");
                assert!(!tool.has_variable_anchors());
            } else if tool.is_one_click() {
                assert_eq!(tool.anchor_count(), 1, "{tool:?}");
                assert!(!tool.has_variable_anchors());
            } else {
                // Path and Brush build variable-length anchor lists from 2 up to 64.
                assert_eq!(tool.anchor_count(), 2, "{tool:?}");
                assert!(tool.has_variable_anchors());
                assert_eq!(tool.max_anchors(), 64);
                assert!(tool.valid_anchor_count(2));
                assert!(tool.valid_anchor_count(64));
                assert!(!tool.valid_anchor_count(1));
                assert!(!tool.valid_anchor_count(65));
            }
        }
        assert!(DrawingTool::Trendline.requires_two_clicks());
        assert!(DrawingTool::Measure.requires_two_clicks());
        assert!(DrawingTool::Fibonacci.requires_two_clicks());
        assert!(DrawingTool::Ray.requires_two_clicks());
        assert!(DrawingTool::Rectangle.requires_two_clicks());
        assert!(DrawingTool::Circle.requires_two_clicks());
        assert!(DrawingTool::LongPosition.requires_two_clicks());
        assert!(DrawingTool::ShortPosition.requires_two_clicks());
        assert!(DrawingTool::LongPosition.is_position());
        assert!(DrawingTool::ShortPosition.is_position());
        assert!(!DrawingTool::Trendline.is_position());
        assert!(DrawingTool::HorizontalLine.is_one_click());
        assert!(DrawingTool::VerticalLine.is_one_click());
        assert!(DrawingTool::Text.is_one_click());
        assert!(DrawingTool::Path.is_path());
        assert!(DrawingTool::Brush.is_brush());
        assert!(!DrawingTool::Path.requires_two_clicks());
        assert!(!DrawingTool::Path.is_one_click());
        assert!(!DrawingTool::Brush.requires_two_clicks());
        assert!(!DrawingTool::Brush.is_one_click());
        assert_eq!(LineStyle::ALL.len(), 3);
        assert_eq!(LineStyle::default(), LineStyle::Solid);
        assert_eq!(LineStyle::Solid.label(), "Solid");
        assert_eq!(LineStyle::Dashed.label(), "Dashed");
        assert_eq!(LineStyle::Dotted.label(), "Dotted");
        assert_eq!(DrawingId::new(7).raw(), 7);
        let style = DrawingStyle::new()
            .with_width(50.0)
            .with_font_size(1.0)
            .with_fill_alpha(10);
        assert_eq!(style.stroke_width(), 8.0);
        assert_eq!(style.text_size(), 8.0);
        assert_eq!(DrawingStyle::default().stroke_width(), 1.5);
        assert_eq!(DrawingStyle::default().text_size(), 12.0);
        let defaults = DrawingStyle::default();
        assert_eq!(defaults.line_style, LineStyle::Solid);
        assert_eq!(defaults.stroke_alpha, 255);
        assert_eq!(defaults.fill_alpha, 46);
        assert!(defaults.show_labels);
        let styled = DrawingStyle::new()
            .with_line_style(LineStyle::Dotted)
            .with_stroke_alpha(128)
            .with_show_labels(false);
        assert_eq!(styled.line_style, LineStyle::Dotted);
        assert_eq!(styled.stroke_alpha, 128);
        assert!(!styled.show_labels);
        // Opacity multiplies base alpha, fill alpha and scales to nearest.
        assert_eq!(DrawingStyle::scale_alpha(255, 255), 255);
        assert_eq!(DrawingStyle::scale_alpha(255, 0), 0);
        assert_eq!(DrawingStyle::scale_alpha(255, 128), 128);
        assert_eq!(DrawingStyle::scale_alpha(200, 128), 100);
        let opaque = DrawingStyle::new();
        let colour = ochart_render::Color::rgba(10, 20, 30, 255);
        assert_eq!(opaque.apply_opacity(colour), colour);
        let faded = DrawingStyle::new().with_stroke_alpha(128);
        assert_eq!(faded.apply_opacity(colour).a, 128);
        assert_eq!(faded.stroke_color(colour).a, 128);
        assert_eq!(
            faded.fill_color(colour).a,
            DrawingStyle::scale_alpha(46, 128)
        );
    }

    #[test]
    fn trendline_hit_tests_body_and_handles() {
        let series = sample_series();
        let tf = transform(&series);
        let a = anchor(&tf, 100.0, 100.0);
        let b = anchor(&tf, 300.0, 200.0);
        let mut drawing = Drawing::new(DrawingId(1), DrawingTool::Trendline, vec![a, b]);
        assert!(drawing.is_valid());
        assert_eq!(
            hit_test(&drawing, &tf, Point::new(200.0, 150.0), 6.0),
            Some(DrawingHit::Body)
        );
        assert_eq!(
            hit_test(&drawing, &tf, Point::new(100.0, 100.0), 6.0),
            Some(DrawingHit::Handle(0))
        );
        assert_eq!(
            hit_test(&drawing, &tf, Point::new(303.0, 203.0), 6.0),
            Some(DrawingHit::Handle(1))
        );
        assert_eq!(hit_test(&drawing, &tf, Point::new(200.0, 170.0), 6.0), None);
        // Hidden or locked drawings cannot be hit.
        drawing.visible = false;
        assert_eq!(hit_test(&drawing, &tf, Point::new(200.0, 150.0), 6.0), None);
        drawing.visible = true;
        drawing.locked = true;
        assert_eq!(hit_test(&drawing, &tf, Point::new(100.0, 100.0), 6.0), None);
    }

    #[test]
    fn ray_extends_past_the_second_anchor_and_hits_far_along_the_line() {
        let series = sample_series();
        let tf = transform(&series);
        let a = anchor(&tf, 100.0, 300.0);
        let b = anchor(&tf, 250.0, 200.0);
        let drawing = Drawing::new(DrawingId(2), DrawingTool::Ray, vec![a, b]);
        let far = ray_endpoint(Point::new(100.0, 300.0), Point::new(250.0, 200.0), tf.plot);
        assert!(far.y < 0.0, "ray extends beyond the plot top: {far:?}");
        // Midpoint between the anchors.
        assert_eq!(
            hit_test(&drawing, &tf, Point::new(175.0, 250.0), 5.0),
            Some(DrawingHit::Body)
        );
        // A point on the extension beyond anchor B.
        let t = 500.0 / 150.0;
        let beyond = Point::new(250.0 + 150.0 * t, 200.0 - 100.0 * t);
        assert_eq!(hit_test(&drawing, &tf, beyond, 5.0), Some(DrawingHit::Body));
        // A point on the opposite side of the start is not on the ray.
        let behind = Point::new(100.0 - 75.0, 300.0 + 50.0);
        assert_eq!(hit_test(&drawing, &tf, behind, 5.0), None);
        // Degenerate zero-length ray returns the through point.
        assert_eq!(
            ray_endpoint(Point::new(1.0, 1.0), Point::new(1.0, 1.0), tf.plot),
            Point::new(1.0, 1.0)
        );
    }

    #[test]
    fn horizontal_and_vertical_lines_only_depend_on_one_coordinate() {
        let series = sample_series();
        let tf = transform(&series);
        let price = 123.0;
        let y = tf.price_to_y(price);
        let horizontal = Drawing::new(
            DrawingId(3),
            DrawingTool::HorizontalLine,
            vec![DataAnchor::new(5 * 60_000, price)],
        );
        assert_eq!(
            hit_test(&horizontal, &tf, Point::new(400.0, y + 2.0), 6.0),
            Some(DrawingHit::Body)
        );
        assert_eq!(
            hit_test(&horizontal, &tf, Point::new(400.0, y + 20.0), 6.0),
            None
        );
        let anchor_x = tf.time_to_x(5 * 60_000);
        assert_eq!(
            hit_test(&horizontal, &tf, Point::new(anchor_x, y), 6.0),
            Some(DrawingHit::Handle(0))
        );
        assert_eq!(
            hit_test(&horizontal, &tf, Point::new(anchor_x + 20.0, y), 6.0),
            Some(DrawingHit::Body)
        );

        let time = 8 * 60_000;
        let x = tf.time_to_x(time);
        let vertical = Drawing::new(
            DrawingId(4),
            DrawingTool::VerticalLine,
            vec![DataAnchor::new(time, 100.0)],
        );
        assert_eq!(
            hit_test(&vertical, &tf, Point::new(x - 1.0, 300.0), 6.0),
            Some(DrawingHit::Body)
        );
        assert_eq!(
            hit_test(&vertical, &tf, Point::new(x + 25.0, 300.0), 6.0),
            None
        );
    }

    #[test]
    fn rectangle_and_fibonacci_hit_test_inside_and_near_edges() {
        let series = sample_series();
        let tf = transform(&series);
        let a = anchor(&tf, 120.0, 120.0);
        let b = anchor(&tf, 360.0, 260.0);
        let rectangle = Drawing::new(DrawingId(5), DrawingTool::Rectangle, vec![a, b]);
        assert_eq!(
            hit_test(&rectangle, &tf, Point::new(240.0, 190.0), 6.0),
            Some(DrawingHit::Body)
        );
        assert_eq!(
            hit_test(&rectangle, &tf, Point::new(361.0, 190.0), 6.0),
            Some(DrawingHit::Body)
        );
        assert_eq!(
            hit_test(&rectangle, &tf, Point::new(380.0, 190.0), 6.0),
            None
        );
        assert_eq!(
            hit_test(&rectangle, &tf, Point::new(120.0, 120.0), 6.0),
            Some(DrawingHit::Handle(0))
        );

        let fib = Drawing::new(DrawingId(6), DrawingTool::Fibonacci, vec![a, b]);
        assert_eq!(
            hit_test(&fib, &tf, Point::new(200.0, 200.0), 6.0),
            Some(DrawingHit::Body)
        );
        assert_eq!(hit_test(&fib, &tf, Point::new(400.0, 200.0), 6.0), None);
        assert_eq!(
            hit_test(&fib, &tf, Point::new(360.0, 260.0), 6.0),
            Some(DrawingHit::Handle(1))
        );
    }

    #[test]
    fn text_and_measure_hit_test_their_bounds() {
        let series = sample_series();
        let tf = transform(&series);
        let a = anchor(&tf, 150.0, 140.0);
        let text = Drawing::new(DrawingId(7), DrawingTool::Text, vec![a])
            .with_text("Hello chart")
            .with_style(DrawingStyle::new().with_font_size(14.0));
        let bounds = text_bounds(&text, &tf).expect("text bounds");
        assert_eq!(bounds.x, 150.0);
        assert_eq!(bounds.y, 140.0);
        assert!(bounds.w > 60.0 && bounds.h > 14.0);
        assert_eq!(
            hit_test(&text, &tf, Point::new(170.0, 148.0), 4.0),
            Some(DrawingHit::Body)
        );
        assert_eq!(
            hit_test(&text, &tf, Point::new(150.0, 140.0), 4.0),
            Some(DrawingHit::Handle(0))
        );
        assert_eq!(hit_test(&text, &tf, Point::new(500.0, 300.0), 4.0), None);

        let start = DataAnchor::new(2 * 60_000, 100.0);
        let end = DataAnchor::new(8 * 60_000, 120.0);
        let measure = Drawing::new(DrawingId(8), DrawingTool::Measure, vec![start, end]);
        let a = tf.anchor_to_point(&start);
        let b = tf.anchor_to_point(&end);
        assert_eq!(
            hit_test(
                &measure,
                &tf,
                Point::new((a.x + b.x) * 0.5, (a.y + b.y) * 0.5),
                4.0
            ),
            Some(DrawingHit::Body)
        );
        assert_eq!(
            hit_test(&measure, &tf, Point::new(a.x, a.y), 4.0),
            Some(DrawingHit::Handle(0))
        );
    }

    #[test]
    fn fibonacci_levels_and_labels_are_exact() {
        assert_eq!(fibonacci_levels().len(), 7);
        assert_eq!(fibonacci_levels()[0], 0.0);
        assert_eq!(fibonacci_levels()[6], 1.0);
        let labels: Vec<String> = FIBONACCI_LEVELS
            .iter()
            .map(|&level| fibonacci_level_label(level))
            .collect();
        assert_eq!(
            labels,
            vec!["0", "0.236", "0.382", "0.5", "0.618", "0.786", "1"]
        );
        assert_eq!(fibonacci_level_label(f64::NAN), "—");
        assert_eq!(fibonacci_price(100.0, 200.0, 0.5), 150.0);
        assert_eq!(fibonacci_price(200.0, 100.0, 0.618), 138.2);
        let drawing = Drawing::new(
            DrawingId(9),
            DrawingTool::Fibonacci,
            vec![DataAnchor::new(0, 100.0), DataAnchor::new(0, 200.0)],
        );
        let prices = fibonacci_prices(&drawing);
        assert_eq!(prices.len(), 7);
        assert_eq!(prices[0], (0.0, 100.0));
        assert!((prices[3].1 - 150.0).abs() < 1e-9);
        assert_eq!(prices[6], (1.0, 200.0));
        assert_eq!(fibonacci_level_price(&drawing, 0.382), Some(138.2));
        let short = Drawing::new(
            DrawingId(10),
            DrawingTool::Fibonacci,
            vec![DataAnchor::new(0, 100.0)],
        );
        assert!(fibonacci_prices(&short).is_empty());
        assert_eq!(fibonacci_level_price(&short, 0.5), None);
    }

    #[test]
    fn measure_stats_report_delta_percent_bars_and_duration() {
        let drawing = Drawing::new(
            DrawingId(11),
            DrawingTool::Measure,
            vec![
                DataAnchor::new(60_000, 100.0),
                DataAnchor::new(360_000, 110.0),
            ],
        );
        let stats = measure_stats(&drawing, 60_000).expect("stats");
        assert_eq!(stats.price_delta, 10.0);
        assert!((stats.percent - 10.0).abs() < 1e-9);
        assert_eq!(stats.bars, 5);
        assert_eq!(stats.duration_ms, 300_000);
        assert!(stats.rising);
        assert_eq!(stats.start_time, 60_000);
        assert_eq!(stats.end_time, 360_000);
        // Down move and zero denominator.
        let down = Drawing::new(
            DrawingId(12),
            DrawingTool::Measure,
            vec![DataAnchor::new(0, 0.0), DataAnchor::new(120_000, -5.0)],
        );
        let stats = measure_stats(&down, 60_000).expect("stats");
        assert_eq!(stats.percent, 0.0);
        assert_eq!(stats.bars, 2);
        assert!(!stats.rising);
        // Only Measure drawings produce stats.
        let line = Drawing::new(
            DrawingId(13),
            DrawingTool::Trendline,
            vec![DataAnchor::new(0, 100.0), DataAnchor::new(60_000, 110.0)],
        );
        assert_eq!(measure_stats(&line, 60_000), None);
        assert_eq!(measure_stats(&drawing, 0), None);
        let series = sample_series();
        let tf = transform(&series);
        assert!(tf.measure_stats(&drawing).is_some());
    }

    #[test]
    fn angle_constraint_snaps_to_multiples_of_45_degrees() {
        let origin = Point::new(100.0, 100.0);
        let target = Point::new(200.0, 104.0);
        let snapped = constrain_angle(origin, target, 45.0);
        assert!((snapped.y - 100.0).abs() < 1e-3);
        let target_length = 100.0f32.hypot(4.0);
        assert!(
            (snapped.x - origin.x - target_length).abs() < 1e-2,
            "length preserved: {snapped:?}"
        );
        let diagonal = constrain_angle(origin, Point::new(150.0, 148.0), 45.0);
        let length = 50.0f32.hypot(48.0);
        assert!((diagonal.x - origin.x - length / 2.0f32.sqrt()).abs() < 1e-2);
        assert!((diagonal.y - origin.y - length / 2.0f32.sqrt()).abs() < 1e-2);
        let vertical = constrain_angle(origin, Point::new(104.0, 40.0), 45.0);
        let vertical_length = 4.0f32.hypot(60.0);
        assert!((vertical.x - 100.0).abs() < 1e-3);
        assert!((vertical.y - (100.0 - vertical_length)).abs() < 1e-2);
        // Degenerate input is returned unchanged.
        assert_eq!(constrain_angle(origin, origin, 45.0), origin);
        assert_eq!(constrain_angle(origin, target, 0.0), target);
        let nan_target = Point::new(f32::NAN, 0.0);
        let nan_result = constrain_angle(origin, nan_target, 45.0);
        assert!(nan_result.x.is_nan());
    }

    #[test]
    fn magnet_snapping_uses_bar_time_and_nearest_ohlc() {
        let series = sample_series();
        let tf = transform(&series);
        // Bar 3: base 106, high 111, low 101, close 107. Pointer near bar 3's high.
        let x = tf.index_to_x(3.0);
        let y = tf.price_to_y(110.0);
        let anchor = snap_anchor(&series, &tf, Point::new(x + 3.0, y), true);
        assert_eq!(anchor.time, 3 * 60_000);
        assert_eq!(anchor.price, 111.0);
        // Nearest is the low.
        let anchor = snap_anchor(&series, &tf, Point::new(x, tf.price_to_y(101.5)), true);
        assert_eq!(anchor.price, 101.0);
        // Without magnet the pixel converts directly.
        let free = snap_anchor(&series, &tf, Point::new(x, y), false);
        assert_eq!(free.time, 3 * 60_000);
        assert!((free.price - 110.0).abs() < 0.5);
        // Empty series falls back to a free conversion.
        let empty = SeriesData::new("E", SeriesKind::Line, Vec::new());
        let tf_empty = PlotTransform::new(tf.plot, tf.time, tf.price.clone(), &empty);
        let anchor = snap_anchor(&empty, &tf_empty, Point::new(100.0, 100.0), true);
        assert!(anchor.is_finite());
    }

    #[test]
    fn translate_and_resize_handles_update_anchors_in_data_space() {
        let series = sample_series();
        let tf = transform(&series);
        let a = anchor(&tf, 100.0, 100.0);
        let b = anchor(&tf, 300.0, 200.0);
        let mut drawing = Drawing::new(DrawingId(14), DrawingTool::Trendline, vec![a, b]);
        let before = tf.anchor_to_point(&drawing.anchors[0]);
        translate_drawing(&mut drawing, &tf, 40.0, -20.0);
        let after = tf.anchor_to_point(&drawing.anchors[0]);
        assert!((after.x - before.x - 40.0).abs() < 0.05);
        assert!((after.y - before.y + 20.0).abs() < 0.05);
        let end_before = tf.anchor_to_point(&drawing.anchors[1]);
        assert!((end_before.x - 340.0).abs() < 0.05);
        assert!((end_before.y - 180.0).abs() < 0.05);

        // Resize handle 1 with an angle constraint snaps to horizontal.
        let changed = resize_drawing_handle(&mut drawing, &tf, 1, Point::new(400.0, 181.0), true);
        assert!(changed);
        let start = tf.anchor_to_point(&drawing.anchors[0]);
        let end = tf.anchor_to_point(&drawing.anchors[1]);
        assert!(
            (end.y - start.y).abs() < 0.5,
            "constrained to horizontal: {start:?} {end:?}"
        );
        // Without constraint the target is honoured.
        assert!(resize_drawing_handle(
            &mut drawing,
            &tf,
            1,
            Point::new(250.0, 260.0),
            false
        ));
        let end = tf.anchor_to_point(&drawing.anchors[1]);
        assert!((end.x - 250.0).abs() < 0.05);
        assert!((end.y - 260.0).abs() < 0.05);
        // Out-of-range handle is ignored.
        assert!(!resize_drawing_handle(
            &mut drawing,
            &tf,
            5,
            Point::new(0.0, 0.0),
            false
        ));
        assert!(!resize_drawing_handle(
            &mut drawing,
            &tf,
            0,
            Point::new(f32::NAN, 0.0),
            false
        ));

        // Horizontal line resize updates only the price.
        let mut horizontal = Drawing::new(
            DrawingId(15),
            DrawingTool::HorizontalLine,
            vec![DataAnchor::new(5 * 60_000, 120.0)],
        );
        let target_y = tf.price_to_y(140.0);
        assert!(resize_drawing_handle(
            &mut horizontal,
            &tf,
            0,
            Point::new(500.0, target_y),
            false
        ));
        assert_eq!(horizontal.anchors[0].time, 5 * 60_000);
        assert!((horizontal.anchors[0].price - 140.0).abs() < 0.5);
        // Vertical line resize updates only the time.
        let mut vertical = Drawing::new(
            DrawingId(16),
            DrawingTool::VerticalLine,
            vec![DataAnchor::new(5 * 60_000, 120.0)],
        );
        let target_x = tf.index_to_x(9.0);
        assert!(resize_drawing_handle(
            &mut vertical,
            &tf,
            0,
            Point::new(target_x, 30.0),
            false
        ));
        assert_eq!(vertical.anchors[0].time, 9 * 60_000);
        assert_eq!(vertical.anchors[0].price, 120.0);
    }

    #[test]
    fn snap_pixel_is_the_shared_helper_for_bar_index_and_nearest_ohlc() {
        let series = sample_series();
        let tf = transform(&series);
        // Bar 3: open 106, high 111, low 101, close 107. Pointer near its high.
        let x = tf.index_to_x(3.0) + 3.0;
        let high_y = tf.price_to_y(110.4);
        let pixel = Point::new(x, high_y);
        let free = snap_pixel(&series, &tf, pixel, false);
        assert_eq!(free.bar_index, Some(3));
        assert!(!free.snapped_to_ohlc);
        assert_eq!(free.anchor, tf.point_to_anchor(pixel));
        assert!((free.anchor.price - 110.4).abs() < 0.5);

        let snapped = snap_pixel(&series, &tf, pixel, true);
        assert_eq!(snapped.bar_index, Some(3));
        assert!(snapped.snapped_to_ohlc);
        assert_eq!(snapped.anchor.time, 3 * 60_000);
        assert_eq!(snapped.anchor.price, 111.0);

        // Every OHLC candidate is reachable from its nearest price.
        let cases = [
            (105.8, 106.0), // open
            (111.4, 111.0), // high
            (100.7, 101.0), // low
            (107.3, 107.0), // close
        ];
        for (price, expected) in cases {
            let result = snap_pixel(
                &series,
                &tf,
                Point::new(tf.index_to_x(3.0), tf.price_to_y(price)),
                true,
            );
            assert!(result.snapped_to_ohlc, "price {price}");
            assert_eq!(result.bar_index, Some(3));
            assert_eq!(result.anchor.price, expected, "price {price}");
            assert_eq!(result.anchor.time, 3 * 60_000);
        }

        // No bar slot under the cursor: bar_index is None, snapping falls back to free.
        let beyond = Point::new(tf.index_to_x(40.0), tf.price_to_y(110.0));
        let result = snap_pixel(&series, &tf, beyond, true);
        assert_eq!(result.bar_index, None);
        assert!(!result.snapped_to_ohlc);
        assert_eq!(result.anchor, tf.point_to_anchor(beyond));

        // Empty series and non-finite pixels never claim a snap.
        let empty = SeriesData::new("E", SeriesKind::Line, Vec::new());
        let tf_empty = PlotTransform::new(tf.plot, tf.time, tf.price.clone(), &empty);
        let result = snap_pixel(&empty, &tf_empty, Point::new(100.0, 100.0), true);
        assert_eq!(result.bar_index, None);
        assert!(!result.snapped_to_ohlc);
        assert!(result.anchor.is_finite());
        let result = snap_pixel(&series, &tf, Point::new(f32::NAN, 100.0), true);
        assert_eq!(result.bar_index, None);
        assert!(!result.snapped_to_ohlc);
    }

    #[test]
    fn drag_move_anchors_snaps_grab_to_ohlc_preserves_shape_and_reverts_free() {
        let series = sample_series();
        let tf = transform(&series);
        let start = [
            DataAnchor::new(2 * 60_000, 103.0),
            DataAnchor::new(8 * 60_000, 112.0),
        ];
        let press = Point::new(200.0, 150.0);
        let grab = tf.point_to_anchor(press);
        // Bar 12: base 124, high 129, low 119, close 125. End near its high.
        let bar12 = series.sample_at(12).expect("bar 12");
        let last = Point::new(tf.index_to_x(12.0) + 2.0, tf.price_to_y(128.6));
        let target = snap_pixel(&series, &tf, last, true).anchor;
        assert!(target.time == bar12.time && target.price == bar12.high);

        let snapped = drag_move_anchors(&start, &tf, &series, press, last, grab, true);
        let time_delta = target.time - grab.time;
        let price_delta = target.price - grab.price;
        for (before, after) in start.iter().zip(snapped.iter()) {
            assert_eq!(after.time, before.time + time_delta);
            assert!((after.price - (before.price + price_delta)).abs() < 1e-9);
        }
        // The grabbed point lands on the OHLC anchor and the shape is preserved in data space.
        assert_eq!(grab.time + (snapped[0].time - start[0].time), target.time);
        assert!((grab.price + (snapped[0].price - start[0].price) - target.price).abs() < 1e-9);
        assert_eq!(
            snapped[1].time - snapped[0].time,
            start[1].time - start[0].time
        );
        assert!(
            (snapped[1].price - snapped[0].price - (start[1].price - start[0].price)).abs() < 1e-9
        );

        // Free path matches translate_drawing with the raw pixel delta from the press pixel.
        let free = drag_move_anchors(&start, &tf, &series, press, last, grab, false);
        let mut expected = Drawing::new(DrawingId(30), DrawingTool::Trendline, start.to_vec());
        translate_drawing(&mut expected, &tf, last.x - press.x, last.y - press.y);
        assert_eq!(free, expected.anchors);
        assert_ne!(free, snapped);

        // Snapping enabled with no bar under the cursor falls back to the free translation.
        let beyond = Point::new(tf.index_to_x(40.0), tf.price_to_y(110.0));
        let fallback = drag_move_anchors(&start, &tf, &series, press, beyond, grab, true);
        let mut expected_beyond =
            Drawing::new(DrawingId(31), DrawingTool::Trendline, start.to_vec());
        translate_drawing(
            &mut expected_beyond,
            &tf,
            beyond.x - press.x,
            beyond.y - press.y,
        );
        assert_eq!(fallback, expected_beyond.anchors);
    }

    #[test]
    fn irregular_tick_bar_times_round_trip_and_interpolate() {
        let times = [1_000i64, 1_003, 1_100, 1_101, 5_000];
        let mut bars: Vec<ClosedBar> = times
            .iter()
            .map(|&time| ClosedBar::new(time, 100.0, 101.0, 99.0, 100.5, 1.0).expect("bar"))
            .collect();
        bars.pop();
        let forming = FormingBar::new(5_000, 100.0, 101.0, 99.0, 100.5, 1.0).expect("forming");
        let series = SeriesData::new("TICKS", SeriesKind::Candles, bars)
            .with_irregular_time(true)
            .with_forming(Some(forming));
        let tf = transform(&series);
        assert_eq!(tf.bar_times.as_deref(), Some(times.as_slice()));
        for (slot, &time) in times.iter().enumerate() {
            let index = tf.time_to_index(time);
            assert!((index - slot as f32).abs() < 1e-4, "slot {slot}: {index}");
            assert_eq!(tf.index_to_time(slot as f32), time);
        }
        // Unevenly spaced bars interpolate between their actual times.
        let mid = tf.time_to_index(1_052);
        assert!((mid - (1.0 + 49.0 / 97.0)).abs() < 1e-4, "mid {mid}");
        assert_eq!(tf.index_to_time(1.5), 1_052);
        // Extrapolation uses the first/last adjacent step.
        assert!((tf.time_to_index(994) - (-2.0)).abs() < 1e-4);
        assert_eq!(tf.index_to_time(-2.0), 994);
        assert_eq!(tf.index_to_time(5.0), 8_899);
        // Pixel round trip within a narrow tolerance.
        let x = tf.time_to_x(1_101);
        assert!((tf.x_to_index(x) - 3.0).abs() < 0.02);
        // Regular series keep the linear mapping and carry no bar_times.
        assert!(transform(&sample_series()).bar_times.is_none());
        // A single irregular bar uses the default step for extrapolation.
        let single = SeriesData::new(
            "ONE",
            SeriesKind::Candles,
            vec![ClosedBar::new(10_000, 100.0, 101.0, 99.0, 100.5, 1.0).expect("bar")],
        )
        .with_irregular_time(true);
        let single_tf = transform(&single);
        assert_eq!(single_tf.index_to_time(0.0), 10_000);
        assert_eq!(single_tf.time_to_index(10_000), 0.0);
        // Non-ascending irregular input disables bar_times instead of mis-mapping.
        let bad = SeriesData::new(
            "BAD",
            SeriesKind::Candles,
            vec![
                ClosedBar::new(2_000, 100.0, 101.0, 99.0, 100.5, 1.0).expect("a"),
                ClosedBar::new(1_000, 100.0, 101.0, 99.0, 100.5, 1.0).expect("b"),
            ],
        )
        .with_irregular_time(true);
        assert!(transform(&bad).bar_times.is_none());
    }
}
