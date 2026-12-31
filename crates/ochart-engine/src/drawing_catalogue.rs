//! Shared tool catalogue metadata: categories, placement modes and default styles.
//!
//! One [`ToolSpec`] describes each [`DrawingTool`]. Creation, hit-testing, handles, move,
//! resize, style, lock, hide, clone, delete and undo/redo in [`crate::Chart`] all read the
//! spec; only geometry generation is tool-specific. Cursor modes and the Eraser are
//! non-persisted tools handled by the application.

use std::collections::BTreeMap;

use crate::drawing::{Drawing, DrawingId, DrawingStyle, DrawingTool, LineStyle};

/// Category of a drawing tool, matching the P2-01..P2-19 flyout groups.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum ToolCategory {
    /// Cursors and the Eraser (P2-01); non-persisted tools.
    #[default]
    Cursors,
    /// Trend lines (P2-02).
    Lines,
    /// Parallel and regression channels (P2-03).
    Channels,
    /// Pitchforks (P2-04).
    Pitchforks,
    /// Fibonacci tools (P2-05).
    Fibonacci,
    /// Gann tools (P2-06).
    Gann,
    /// Chart pattern tools (P2-07).
    ChartPatterns,
    /// Elliott wave tools (P2-08).
    ElliottWaves,
    /// Cycle tools (P2-09).
    Cycles,
    /// Forecasting tools (P2-10).
    Forecasting,
    /// Volume-based tools (P2-11).
    VolumeBased,
    /// Measurement tools (P2-12).
    Measurers,
    /// Options payoff strategies (P2-13).
    OptionsStrategies,
    /// Brushes (P2-14).
    Brushes,
    /// Arrow tools (P2-15).
    Arrows,
    /// Geometric shapes (P2-16).
    Shapes,
    /// Text and note annotations (P2-17).
    TextAndNotes,
    /// Local content cards (P2-18).
    Content,
    /// Vector icon picker (P2-19).
    Icons,
}

impl ToolCategory {
    /// All categories in flyout order (19 categories for P2-01..P2-19).
    pub const ALL: [Self; 19] = [
        Self::Cursors,
        Self::Lines,
        Self::Channels,
        Self::Pitchforks,
        Self::Fibonacci,
        Self::Gann,
        Self::ChartPatterns,
        Self::ElliottWaves,
        Self::Cycles,
        Self::Forecasting,
        Self::VolumeBased,
        Self::Measurers,
        Self::OptionsStrategies,
        Self::Brushes,
        Self::Arrows,
        Self::Shapes,
        Self::TextAndNotes,
        Self::Content,
        Self::Icons,
    ];

    /// Display name of the category.
    pub const fn label(self) -> &'static str {
        match self {
            Self::Cursors => "Cursors",
            Self::Lines => "Trend lines",
            Self::Channels => "Channels",
            Self::Pitchforks => "Pitchforks",
            Self::Fibonacci => "Fibonacci",
            Self::Gann => "Gann",
            Self::ChartPatterns => "Chart patterns",
            Self::ElliottWaves => "Elliott waves",
            Self::Cycles => "Cycles",
            Self::Forecasting => "Forecasting",
            Self::VolumeBased => "Volume-based",
            Self::Measurers => "Measurers",
            Self::OptionsStrategies => "Options strategies",
            Self::Brushes => "Brushes",
            Self::Arrows => "Arrows",
            Self::Shapes => "Shapes",
            Self::TextAndNotes => "Text and notes",
            Self::Content => "Content",
            Self::Icons => "Icons",
        }
    }

    /// All tools in this category, in flyout order.
    pub const fn tools(self) -> &'static [DrawingTool] {
        match self {
            Self::Cursors => &CURSOR_TOOLS,
            Self::Lines => &LINE_TOOLS,
            Self::Channels => &CHANNEL_TOOLS,
            Self::Pitchforks => &PITCHFORK_TOOLS,
            Self::Fibonacci => &FIBONACCI_TOOLS,
            Self::Gann => &GANN_TOOLS,
            Self::ChartPatterns => &CHART_PATTERN_TOOLS,
            Self::ElliottWaves => &ELLIOTT_TOOLS,
            Self::Cycles => &CYCLE_TOOLS,
            Self::Forecasting => &FORECASTING_TOOLS,
            Self::VolumeBased => &VOLUME_TOOLS,
            Self::Measurers => &MEASURER_TOOLS,
            Self::OptionsStrategies => &OPTIONS_TOOLS,
            Self::Brushes => &BRUSH_TOOLS,
            Self::Arrows => &ARROW_TOOLS,
            Self::Shapes => &SHAPE_TOOLS,
            Self::TextAndNotes => &TEXT_TOOLS,
            Self::Content => &CONTENT_TOOLS,
            Self::Icons => &ICON_TOOLS,
        }
    }
}

/// How a tool collects anchors during creation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PlacementMode {
    /// No drawing is created (Select, cursor modes).
    None,
    /// Eraser: removes touched drawings; handled by the app.
    Eraser,
    /// A single click creates the drawing.
    OneClick,
    /// Two clicks create the drawing.
    TwoClick,
    /// `N` sequential clicks create the drawing.
    Sequential(usize),
    /// Click to add vertices; Enter, double-click or a click near an endpoint finishes.
    Path,
    /// Drag to sample freehand anchors; release finishes.
    Freehand,
}

impl PlacementMode {
    /// True for two-click placement.
    pub const fn is_two_click(self) -> bool {
        matches!(self, Self::TwoClick)
    }
}

/// Const default visual style of a tool, mapped to [`DrawingStyle`] on creation.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ToolStylePreset {
    /// Stroke pattern.
    pub line_style: LineStyle,
    /// Stroke width in pixels.
    pub width: f32,
    /// Fill alpha (`0..=255`).
    pub fill_alpha: u8,
    /// Stroke/fill opacity (`0..=255`).
    pub stroke_alpha: u8,
    /// Font size in pixels.
    pub font_size_px: f32,
    /// Whether level/stat labels are drawn by default.
    pub show_labels: bool,
}

/// Default 1.5 px solid theme-coloured stroke, no labels.
pub const DEFAULT_STYLE: ToolStylePreset = ToolStylePreset {
    line_style: LineStyle::Solid,
    width: 1.5,
    fill_alpha: 46,
    stroke_alpha: 255,
    font_size_px: 12.0,
    show_labels: true,
};
/// Filled closed shape with a solid outline.
pub const FILLED_STYLE: ToolStylePreset = ToolStylePreset {
    fill_alpha: 46,
    ..DEFAULT_STYLE
};
/// Level/stat labels enabled.
pub const LABELS_STYLE: ToolStylePreset = ToolStylePreset {
    show_labels: true,
    ..DEFAULT_STYLE
};
/// Filled shape with level/stat labels.
pub const FILLED_LABELS_STYLE: ToolStylePreset = ToolStylePreset {
    fill_alpha: 46,
    show_labels: true,
    ..DEFAULT_STYLE
};
/// Dashed outline.
pub const DASHED_STYLE: ToolStylePreset = ToolStylePreset {
    line_style: LineStyle::Dashed,
    ..DEFAULT_STYLE
};
/// Wide translucent freehand highlighter stroke.
pub const HIGHLIGHTER_STYLE: ToolStylePreset = ToolStylePreset {
    width: 6.0,
    fill_alpha: 0,
    stroke_alpha: 110,
    ..DEFAULT_STYLE
};

impl ToolStylePreset {
    /// Creates an engine [`DrawingStyle`] from this preset (theme colour, no explicit colour).
    pub const fn to_drawing_style(self) -> DrawingStyle {
        DrawingStyle {
            color: None,
            width: self.width,
            fill_alpha: self.fill_alpha,
            font_size_px: self.font_size_px,
            line_style: self.line_style,
            stroke_alpha: self.stroke_alpha,
            show_labels: self.show_labels,
        }
    }
}

/// Single shared descriptor for a tool's category, identity, placement and default style.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ToolSpec {
    /// Tool described by this spec.
    pub tool: DrawingTool,
    /// Flyout category.
    pub category: ToolCategory,
    /// Human-readable display name.
    pub name: &'static str,
    /// Stable snake_case identifier used in workspace storage.
    pub storage_id: &'static str,
    /// Anchor collection mode.
    pub placement: PlacementMode,
    /// Fixed anchor count, or minimum for variable-anchor tools (`0` for cursor tools).
    pub anchor_count: usize,
    /// Maximum anchor count for variable-anchor tools (equal to `anchor_count` otherwise).
    pub max_anchors: usize,
    /// Optional shortcut hint shown in flyouts.
    pub shortcut: Option<&'static str>,
    /// Default style applied when creating a drawing.
    pub default_style: ToolStylePreset,
}

impl ToolSpec {
    /// Display name.
    pub const fn name(&self) -> &'static str {
        self.name
    }

    /// True when `count` anchors are valid for this tool.
    pub const fn valid_anchor_count(&self, count: usize) -> bool {
        if self.tool.is_persisted_drawing() && self.tool.has_variable_anchors() {
            count >= self.anchor_count && count <= self.max_anchors
        } else {
            self.tool.is_persisted_drawing() && count == self.anchor_count
        }
    }

    /// True for two-click placement.
    pub const fn is_two_click(&self) -> bool {
        self.placement.is_two_click()
    }
}
impl DrawingTool {
    /// The full P2-01..P2-19 persisted drawing catalogue in flyout order.
    pub const CATALOGUE: [Self; 93] = [
        Self::Trendline,
        Self::Ray,
        Self::InfoLine,
        Self::ExtendedLine,
        Self::TrendAngle,
        Self::HorizontalLine,
        Self::HorizontalRay,
        Self::VerticalLine,
        Self::Crossline,
        Self::ParallelChannel,
        Self::RegressionTrend,
        Self::FlatTopBottom,
        Self::DisjointChannel,
        Self::Pitchfork,
        Self::SchiffPitchfork,
        Self::ModifiedSchiffPitchfork,
        Self::InsidePitchfork,
        Self::Fibonacci,
        Self::TrendBasedFibExtension,
        Self::FibChannel,
        Self::FibTimeZone,
        Self::FibSpeedResistanceFan,
        Self::TrendBasedFibTime,
        Self::FibCircles,
        Self::FibSpiral,
        Self::FibSpeedResistanceArcs,
        Self::FibWedge,
        Self::Pitchfan,
        Self::GannBox,
        Self::GannSquareFixed,
        Self::GannSquare,
        Self::GannFan,
        Self::XABCDPattern,
        Self::CypherPattern,
        Self::HeadAndShoulders,
        Self::ABCDPattern,
        Self::TrianglePattern,
        Self::ThreeDrivesPattern,
        Self::ElliottImpulse,
        Self::ElliottCorrection,
        Self::ElliottTriangle,
        Self::ElliottDoubleCombo,
        Self::ElliottTripleCombo,
        Self::CyclicLines,
        Self::TimeCycles,
        Self::SineLine,
        Self::LongPosition,
        Self::ShortPosition,
        Self::PositionForecast,
        Self::BarsPattern,
        Self::GhostFeed,
        Self::Sector,
        Self::AnchoredVwap,
        Self::FixedRangeVolumeProfile,
        Self::AnchoredVolumeProfile,
        Self::Measure,
        Self::PriceRange,
        Self::DateRange,
        Self::DateAndPriceRange,
        Self::LongCall,
        Self::ShortPut,
        Self::LongPut,
        Self::ShortCall,
        Self::Brush,
        Self::Highlighter,
        Self::ArrowMarker,
        Self::Arrow,
        Self::ArrowMarkUp,
        Self::ArrowMarkDown,
        Self::Rectangle,
        Self::RotatedRectangle,
        Self::Path,
        Self::Circle,
        Self::Ellipse,
        Self::Polyline,
        Self::Triangle,
        Self::Arc,
        Self::Curve,
        Self::DoubleCurve,
        Self::Text,
        Self::Note,
        Self::PriceNote,
        Self::Pin,
        Self::Table,
        Self::Callout,
        Self::Comment,
        Self::PriceLabel,
        Self::Signpost,
        Self::FlagMark,
        Self::Image,
        Self::Post,
        Self::Idea,
        Self::Icon,
    ];

    /// Every tool variant, including Select, cursor modes and the Eraser.
    pub const ALL_TOOLS: [Self; 102] = [
        Self::Select,
        Self::CrossCursor,
        Self::HorizontalCursor,
        Self::VerticalCursor,
        Self::DotCursor,
        Self::ArrowCursor,
        Self::Demonstration,
        Self::Magic,
        Self::Eraser,
        Self::Trendline,
        Self::Ray,
        Self::InfoLine,
        Self::ExtendedLine,
        Self::TrendAngle,
        Self::HorizontalLine,
        Self::HorizontalRay,
        Self::VerticalLine,
        Self::Crossline,
        Self::ParallelChannel,
        Self::RegressionTrend,
        Self::FlatTopBottom,
        Self::DisjointChannel,
        Self::Pitchfork,
        Self::SchiffPitchfork,
        Self::ModifiedSchiffPitchfork,
        Self::InsidePitchfork,
        Self::Fibonacci,
        Self::TrendBasedFibExtension,
        Self::FibChannel,
        Self::FibTimeZone,
        Self::FibSpeedResistanceFan,
        Self::TrendBasedFibTime,
        Self::FibCircles,
        Self::FibSpiral,
        Self::FibSpeedResistanceArcs,
        Self::FibWedge,
        Self::Pitchfan,
        Self::GannBox,
        Self::GannSquareFixed,
        Self::GannSquare,
        Self::GannFan,
        Self::XABCDPattern,
        Self::CypherPattern,
        Self::HeadAndShoulders,
        Self::ABCDPattern,
        Self::TrianglePattern,
        Self::ThreeDrivesPattern,
        Self::ElliottImpulse,
        Self::ElliottCorrection,
        Self::ElliottTriangle,
        Self::ElliottDoubleCombo,
        Self::ElliottTripleCombo,
        Self::CyclicLines,
        Self::TimeCycles,
        Self::SineLine,
        Self::LongPosition,
        Self::ShortPosition,
        Self::PositionForecast,
        Self::BarsPattern,
        Self::GhostFeed,
        Self::Sector,
        Self::AnchoredVwap,
        Self::FixedRangeVolumeProfile,
        Self::AnchoredVolumeProfile,
        Self::Measure,
        Self::PriceRange,
        Self::DateRange,
        Self::DateAndPriceRange,
        Self::LongCall,
        Self::ShortPut,
        Self::LongPut,
        Self::ShortCall,
        Self::Brush,
        Self::Highlighter,
        Self::ArrowMarker,
        Self::Arrow,
        Self::ArrowMarkUp,
        Self::ArrowMarkDown,
        Self::Rectangle,
        Self::RotatedRectangle,
        Self::Path,
        Self::Circle,
        Self::Ellipse,
        Self::Polyline,
        Self::Triangle,
        Self::Arc,
        Self::Curve,
        Self::DoubleCurve,
        Self::Text,
        Self::Note,
        Self::PriceNote,
        Self::Pin,
        Self::Table,
        Self::Callout,
        Self::Comment,
        Self::PriceLabel,
        Self::Signpost,
        Self::FlagMark,
        Self::Image,
        Self::Post,
        Self::Idea,
        Self::Icon,
    ];
}

const CURSOR_TOOLS: [DrawingTool; 9] = [
    DrawingTool::Select,
    DrawingTool::CrossCursor,
    DrawingTool::HorizontalCursor,
    DrawingTool::VerticalCursor,
    DrawingTool::DotCursor,
    DrawingTool::ArrowCursor,
    DrawingTool::Demonstration,
    DrawingTool::Magic,
    DrawingTool::Eraser,
];

const LINE_TOOLS: [DrawingTool; 9] = [
    DrawingTool::Trendline,
    DrawingTool::Ray,
    DrawingTool::InfoLine,
    DrawingTool::ExtendedLine,
    DrawingTool::TrendAngle,
    DrawingTool::HorizontalLine,
    DrawingTool::HorizontalRay,
    DrawingTool::VerticalLine,
    DrawingTool::Crossline,
];

const CHANNEL_TOOLS: [DrawingTool; 4] = [
    DrawingTool::ParallelChannel,
    DrawingTool::RegressionTrend,
    DrawingTool::FlatTopBottom,
    DrawingTool::DisjointChannel,
];

const PITCHFORK_TOOLS: [DrawingTool; 4] = [
    DrawingTool::Pitchfork,
    DrawingTool::SchiffPitchfork,
    DrawingTool::ModifiedSchiffPitchfork,
    DrawingTool::InsidePitchfork,
];

const FIBONACCI_TOOLS: [DrawingTool; 11] = [
    DrawingTool::Fibonacci,
    DrawingTool::TrendBasedFibExtension,
    DrawingTool::FibChannel,
    DrawingTool::FibTimeZone,
    DrawingTool::FibSpeedResistanceFan,
    DrawingTool::TrendBasedFibTime,
    DrawingTool::FibCircles,
    DrawingTool::FibSpiral,
    DrawingTool::FibSpeedResistanceArcs,
    DrawingTool::FibWedge,
    DrawingTool::Pitchfan,
];

const GANN_TOOLS: [DrawingTool; 4] = [
    DrawingTool::GannBox,
    DrawingTool::GannSquareFixed,
    DrawingTool::GannSquare,
    DrawingTool::GannFan,
];

const CHART_PATTERN_TOOLS: [DrawingTool; 6] = [
    DrawingTool::XABCDPattern,
    DrawingTool::CypherPattern,
    DrawingTool::HeadAndShoulders,
    DrawingTool::ABCDPattern,
    DrawingTool::TrianglePattern,
    DrawingTool::ThreeDrivesPattern,
];

const ELLIOTT_TOOLS: [DrawingTool; 5] = [
    DrawingTool::ElliottImpulse,
    DrawingTool::ElliottCorrection,
    DrawingTool::ElliottTriangle,
    DrawingTool::ElliottDoubleCombo,
    DrawingTool::ElliottTripleCombo,
];

const CYCLE_TOOLS: [DrawingTool; 3] = [
    DrawingTool::CyclicLines,
    DrawingTool::TimeCycles,
    DrawingTool::SineLine,
];

const FORECASTING_TOOLS: [DrawingTool; 6] = [
    DrawingTool::LongPosition,
    DrawingTool::ShortPosition,
    DrawingTool::PositionForecast,
    DrawingTool::BarsPattern,
    DrawingTool::GhostFeed,
    DrawingTool::Sector,
];

const VOLUME_TOOLS: [DrawingTool; 3] = [
    DrawingTool::AnchoredVwap,
    DrawingTool::FixedRangeVolumeProfile,
    DrawingTool::AnchoredVolumeProfile,
];

const MEASURER_TOOLS: [DrawingTool; 4] = [
    DrawingTool::Measure,
    DrawingTool::PriceRange,
    DrawingTool::DateRange,
    DrawingTool::DateAndPriceRange,
];

const OPTIONS_TOOLS: [DrawingTool; 4] = [
    DrawingTool::LongCall,
    DrawingTool::ShortPut,
    DrawingTool::LongPut,
    DrawingTool::ShortCall,
];

const BRUSH_TOOLS: [DrawingTool; 2] = [DrawingTool::Brush, DrawingTool::Highlighter];

const ARROW_TOOLS: [DrawingTool; 4] = [
    DrawingTool::ArrowMarker,
    DrawingTool::Arrow,
    DrawingTool::ArrowMarkUp,
    DrawingTool::ArrowMarkDown,
];

const SHAPE_TOOLS: [DrawingTool; 10] = [
    DrawingTool::Rectangle,
    DrawingTool::RotatedRectangle,
    DrawingTool::Path,
    DrawingTool::Circle,
    DrawingTool::Ellipse,
    DrawingTool::Polyline,
    DrawingTool::Triangle,
    DrawingTool::Arc,
    DrawingTool::Curve,
    DrawingTool::DoubleCurve,
];

const TEXT_TOOLS: [DrawingTool; 10] = [
    DrawingTool::Text,
    DrawingTool::Note,
    DrawingTool::PriceNote,
    DrawingTool::Pin,
    DrawingTool::Table,
    DrawingTool::Callout,
    DrawingTool::Comment,
    DrawingTool::PriceLabel,
    DrawingTool::Signpost,
    DrawingTool::FlagMark,
];

const CONTENT_TOOLS: [DrawingTool; 3] = [DrawingTool::Image, DrawingTool::Post, DrawingTool::Idea];

const ICON_TOOLS: [DrawingTool; 1] = [DrawingTool::Icon];

/// Shared descriptor and storage identity for every tool.
impl DrawingTool {
    /// Shared descriptor for this tool.
    pub const fn spec(self) -> ToolSpec {
        let (category, name, storage_id, placement, anchor_count, shortcut, default_style) =
            match self {
                Self::Select => (
                    ToolCategory::Cursors,
                    "Select",
                    "select",
                    PlacementMode::None,
                    0,
                    None,
                    DEFAULT_STYLE,
                ),
                Self::CrossCursor => (
                    ToolCategory::Cursors,
                    "Cross",
                    "cross_cursor",
                    PlacementMode::None,
                    0,
                    None,
                    DEFAULT_STYLE,
                ),
                Self::HorizontalCursor => (
                    ToolCategory::Cursors,
                    "Horizontal cursor",
                    "horizontal_cursor",
                    PlacementMode::None,
                    0,
                    None,
                    DEFAULT_STYLE,
                ),
                Self::VerticalCursor => (
                    ToolCategory::Cursors,
                    "Vertical cursor",
                    "vertical_cursor",
                    PlacementMode::None,
                    0,
                    None,
                    DEFAULT_STYLE,
                ),
                Self::DotCursor => (
                    ToolCategory::Cursors,
                    "Dot",
                    "dot_cursor",
                    PlacementMode::None,
                    0,
                    None,
                    DEFAULT_STYLE,
                ),
                Self::ArrowCursor => (
                    ToolCategory::Cursors,
                    "Arrow cursor",
                    "arrow_cursor",
                    PlacementMode::None,
                    0,
                    None,
                    DEFAULT_STYLE,
                ),
                Self::Demonstration => (
                    ToolCategory::Cursors,
                    "Demonstration",
                    "demonstration",
                    PlacementMode::None,
                    0,
                    None,
                    DEFAULT_STYLE,
                ),
                Self::Magic => (
                    ToolCategory::Cursors,
                    "Magic",
                    "magic",
                    PlacementMode::None,
                    0,
                    None,
                    DEFAULT_STYLE,
                ),
                Self::Eraser => (
                    ToolCategory::Cursors,
                    "Eraser",
                    "eraser",
                    PlacementMode::Eraser,
                    0,
                    None,
                    DEFAULT_STYLE,
                ),
                Self::Trendline => (
                    ToolCategory::Lines,
                    "Trendline",
                    "trend_line",
                    PlacementMode::TwoClick,
                    2,
                    Some("Alt+T"),
                    DEFAULT_STYLE,
                ),
                Self::Ray => (
                    ToolCategory::Lines,
                    "Ray",
                    "ray",
                    PlacementMode::TwoClick,
                    2,
                    None,
                    DEFAULT_STYLE,
                ),
                Self::InfoLine => (
                    ToolCategory::Lines,
                    "Info line",
                    "info_line",
                    PlacementMode::TwoClick,
                    2,
                    None,
                    LABELS_STYLE,
                ),
                Self::ExtendedLine => (
                    ToolCategory::Lines,
                    "Extended line",
                    "extended_line",
                    PlacementMode::TwoClick,
                    2,
                    None,
                    DEFAULT_STYLE,
                ),
                Self::TrendAngle => (
                    ToolCategory::Lines,
                    "Trend angle",
                    "trend_angle",
                    PlacementMode::TwoClick,
                    2,
                    None,
                    LABELS_STYLE,
                ),
                Self::HorizontalLine => (
                    ToolCategory::Lines,
                    "Horizontal line",
                    "horizontal_line",
                    PlacementMode::OneClick,
                    1,
                    Some("Alt+H"),
                    DEFAULT_STYLE,
                ),
                Self::HorizontalRay => (
                    ToolCategory::Lines,
                    "Horizontal ray",
                    "horizontal_ray",
                    PlacementMode::TwoClick,
                    2,
                    Some("Alt+J"),
                    DEFAULT_STYLE,
                ),
                Self::VerticalLine => (
                    ToolCategory::Lines,
                    "Vertical line",
                    "vertical_line",
                    PlacementMode::OneClick,
                    1,
                    Some("Alt+V"),
                    DEFAULT_STYLE,
                ),
                Self::Crossline => (
                    ToolCategory::Lines,
                    "Crossline",
                    "crossline",
                    PlacementMode::OneClick,
                    1,
                    Some("Alt+C"),
                    DEFAULT_STYLE,
                ),
                Self::ParallelChannel => (
                    ToolCategory::Channels,
                    "Parallel channel",
                    "parallel_channel",
                    PlacementMode::Sequential(3),
                    3,
                    None,
                    FILLED_STYLE,
                ),
                Self::RegressionTrend => (
                    ToolCategory::Channels,
                    "Regression trend",
                    "regression_trend",
                    PlacementMode::TwoClick,
                    2,
                    None,
                    FILLED_STYLE,
                ),
                Self::FlatTopBottom => (
                    ToolCategory::Channels,
                    "Flat top/bottom",
                    "flat_top_bottom",
                    PlacementMode::Sequential(3),
                    3,
                    None,
                    FILLED_STYLE,
                ),
                Self::DisjointChannel => (
                    ToolCategory::Channels,
                    "Disjoint channel",
                    "disjoint_channel",
                    PlacementMode::Sequential(3),
                    3,
                    None,
                    FILLED_STYLE,
                ),
                Self::Pitchfork => (
                    ToolCategory::Pitchforks,
                    "Pitchfork",
                    "pitchfork",
                    PlacementMode::Sequential(3),
                    3,
                    None,
                    DEFAULT_STYLE,
                ),
                Self::SchiffPitchfork => (
                    ToolCategory::Pitchforks,
                    "Schiff pitchfork",
                    "schiff_pitchfork",
                    PlacementMode::Sequential(3),
                    3,
                    None,
                    DEFAULT_STYLE,
                ),
                Self::ModifiedSchiffPitchfork => (
                    ToolCategory::Pitchforks,
                    "Modified Schiff pitchfork",
                    "modified_schiff_pitchfork",
                    PlacementMode::Sequential(3),
                    3,
                    None,
                    DEFAULT_STYLE,
                ),
                Self::InsidePitchfork => (
                    ToolCategory::Pitchforks,
                    "Inside pitchfork",
                    "inside_pitchfork",
                    PlacementMode::Sequential(3),
                    3,
                    None,
                    DEFAULT_STYLE,
                ),
                Self::Fibonacci => (
                    ToolCategory::Fibonacci,
                    "Fib retracement",
                    "fibonacci",
                    PlacementMode::TwoClick,
                    2,
                    Some("Alt+F"),
                    FILLED_LABELS_STYLE,
                ),
                Self::TrendBasedFibExtension => (
                    ToolCategory::Fibonacci,
                    "Trend-based fib extension",
                    "trend_based_fib_extension",
                    PlacementMode::Sequential(3),
                    3,
                    None,
                    LABELS_STYLE,
                ),
                Self::FibChannel => (
                    ToolCategory::Fibonacci,
                    "Fib channel",
                    "fib_channel",
                    PlacementMode::TwoClick,
                    2,
                    None,
                    LABELS_STYLE,
                ),
                Self::FibTimeZone => (
                    ToolCategory::Fibonacci,
                    "Fib time zone",
                    "fib_time_zone",
                    PlacementMode::TwoClick,
                    2,
                    None,
                    LABELS_STYLE,
                ),
                Self::FibSpeedResistanceFan => (
                    ToolCategory::Fibonacci,
                    "Fib speed resistance fan",
                    "fib_speed_resistance_fan",
                    PlacementMode::TwoClick,
                    2,
                    None,
                    LABELS_STYLE,
                ),
                Self::TrendBasedFibTime => (
                    ToolCategory::Fibonacci,
                    "Trend-based fib time",
                    "trend_based_fib_time",
                    PlacementMode::Sequential(3),
                    3,
                    None,
                    LABELS_STYLE,
                ),
                Self::FibCircles => (
                    ToolCategory::Fibonacci,
                    "Fib circles",
                    "fib_circles",
                    PlacementMode::TwoClick,
                    2,
                    None,
                    LABELS_STYLE,
                ),
                Self::FibSpiral => (
                    ToolCategory::Fibonacci,
                    "Fib spiral",
                    "fib_spiral",
                    PlacementMode::TwoClick,
                    2,
                    None,
                    DEFAULT_STYLE,
                ),
                Self::FibSpeedResistanceArcs => (
                    ToolCategory::Fibonacci,
                    "Fib speed resistance arcs",
                    "fib_speed_resistance_arcs",
                    PlacementMode::TwoClick,
                    2,
                    None,
                    LABELS_STYLE,
                ),
                Self::FibWedge => (
                    ToolCategory::Fibonacci,
                    "Fib wedge",
                    "fib_wedge",
                    PlacementMode::TwoClick,
                    2,
                    None,
                    LABELS_STYLE,
                ),
                Self::Pitchfan => (
                    ToolCategory::Fibonacci,
                    "Pitchfan",
                    "pitchfan",
                    PlacementMode::Sequential(3),
                    3,
                    None,
                    DEFAULT_STYLE,
                ),
                Self::GannBox => (
                    ToolCategory::Gann,
                    "Gann box",
                    "gann_box",
                    PlacementMode::Sequential(3),
                    3,
                    None,
                    DEFAULT_STYLE,
                ),
                Self::GannSquareFixed => (
                    ToolCategory::Gann,
                    "Gann square fixed",
                    "gann_square_fixed",
                    PlacementMode::OneClick,
                    1,
                    None,
                    DEFAULT_STYLE,
                ),
                Self::GannSquare => (
                    ToolCategory::Gann,
                    "Gann square",
                    "gann_square",
                    PlacementMode::TwoClick,
                    2,
                    None,
                    DEFAULT_STYLE,
                ),
                Self::GannFan => (
                    ToolCategory::Gann,
                    "Gann fan",
                    "gann_fan",
                    PlacementMode::OneClick,
                    1,
                    None,
                    DEFAULT_STYLE,
                ),
                Self::XABCDPattern => (
                    ToolCategory::ChartPatterns,
                    "XABCD pattern",
                    "xabcd_pattern",
                    PlacementMode::Sequential(5),
                    5,
                    None,
                    LABELS_STYLE,
                ),
                Self::CypherPattern => (
                    ToolCategory::ChartPatterns,
                    "Cypher pattern",
                    "cypher_pattern",
                    PlacementMode::Sequential(5),
                    5,
                    None,
                    LABELS_STYLE,
                ),
                Self::HeadAndShoulders => (
                    ToolCategory::ChartPatterns,
                    "Head and shoulders",
                    "head_and_shoulders",
                    PlacementMode::Sequential(5),
                    5,
                    None,
                    DEFAULT_STYLE,
                ),
                Self::ABCDPattern => (
                    ToolCategory::ChartPatterns,
                    "ABCD pattern",
                    "abcd_pattern",
                    PlacementMode::Sequential(4),
                    4,
                    None,
                    LABELS_STYLE,
                ),
                Self::TrianglePattern => (
                    ToolCategory::ChartPatterns,
                    "Triangle pattern",
                    "triangle_pattern",
                    PlacementMode::Sequential(3),
                    3,
                    None,
                    FILLED_STYLE,
                ),
                Self::ThreeDrivesPattern => (
                    ToolCategory::ChartPatterns,
                    "Three drives pattern",
                    "three_drives_pattern",
                    PlacementMode::Sequential(6),
                    6,
                    None,
                    LABELS_STYLE,
                ),
                Self::ElliottImpulse => (
                    ToolCategory::ElliottWaves,
                    "Elliott impulse wave",
                    "elliott_impulse",
                    PlacementMode::Sequential(5),
                    5,
                    None,
                    LABELS_STYLE,
                ),
                Self::ElliottCorrection => (
                    ToolCategory::ElliottWaves,
                    "Elliott correction wave",
                    "elliott_correction",
                    PlacementMode::Sequential(3),
                    3,
                    None,
                    LABELS_STYLE,
                ),
                Self::ElliottTriangle => (
                    ToolCategory::ElliottWaves,
                    "Elliott triangle wave",
                    "elliott_triangle",
                    PlacementMode::Sequential(5),
                    5,
                    None,
                    LABELS_STYLE,
                ),
                Self::ElliottDoubleCombo => (
                    ToolCategory::ElliottWaves,
                    "Elliott double combo wave",
                    "elliott_double_combo",
                    PlacementMode::Sequential(4),
                    4,
                    None,
                    LABELS_STYLE,
                ),
                Self::ElliottTripleCombo => (
                    ToolCategory::ElliottWaves,
                    "Elliott triple combo wave",
                    "elliott_triple_combo",
                    PlacementMode::Sequential(6),
                    6,
                    None,
                    LABELS_STYLE,
                ),
                Self::CyclicLines => (
                    ToolCategory::Cycles,
                    "Cyclic lines",
                    "cyclic_lines",
                    PlacementMode::TwoClick,
                    2,
                    None,
                    DEFAULT_STYLE,
                ),
                Self::TimeCycles => (
                    ToolCategory::Cycles,
                    "Time cycles",
                    "time_cycles",
                    PlacementMode::OneClick,
                    1,
                    None,
                    DEFAULT_STYLE,
                ),
                Self::SineLine => (
                    ToolCategory::Cycles,
                    "Sine line",
                    "sine_line",
                    PlacementMode::TwoClick,
                    2,
                    None,
                    DEFAULT_STYLE,
                ),
                Self::LongPosition => (
                    ToolCategory::Forecasting,
                    "Long position",
                    "long_position",
                    PlacementMode::TwoClick,
                    2,
                    None,
                    FILLED_LABELS_STYLE,
                ),
                Self::ShortPosition => (
                    ToolCategory::Forecasting,
                    "Short position",
                    "short_position",
                    PlacementMode::TwoClick,
                    2,
                    None,
                    FILLED_LABELS_STYLE,
                ),
                Self::PositionForecast => (
                    ToolCategory::Forecasting,
                    "Position forecast",
                    "position_forecast",
                    PlacementMode::Sequential(3),
                    3,
                    None,
                    FILLED_LABELS_STYLE,
                ),
                Self::BarsPattern => (
                    ToolCategory::Forecasting,
                    "Bars pattern",
                    "bars_pattern",
                    PlacementMode::Sequential(3),
                    3,
                    None,
                    DEFAULT_STYLE,
                ),
                Self::GhostFeed => (
                    ToolCategory::Forecasting,
                    "Ghost feed",
                    "ghost_feed",
                    PlacementMode::TwoClick,
                    2,
                    None,
                    DASHED_STYLE,
                ),
                Self::Sector => (
                    ToolCategory::Forecasting,
                    "Sector",
                    "sector",
                    PlacementMode::TwoClick,
                    2,
                    None,
                    FILLED_STYLE,
                ),
                Self::AnchoredVwap => (
                    ToolCategory::VolumeBased,
                    "Anchored VWAP",
                    "anchored_vwap",
                    PlacementMode::OneClick,
                    1,
                    None,
                    DEFAULT_STYLE,
                ),
                Self::FixedRangeVolumeProfile => (
                    ToolCategory::VolumeBased,
                    "Fixed range volume profile",
                    "fixed_range_volume_profile",
                    PlacementMode::TwoClick,
                    2,
                    None,
                    FILLED_STYLE,
                ),
                Self::AnchoredVolumeProfile => (
                    ToolCategory::VolumeBased,
                    "Anchored volume profile",
                    "anchored_volume_profile",
                    PlacementMode::OneClick,
                    1,
                    None,
                    FILLED_STYLE,
                ),
                Self::Measure => (
                    ToolCategory::Measurers,
                    "Measure",
                    "measure",
                    PlacementMode::TwoClick,
                    2,
                    None,
                    FILLED_LABELS_STYLE,
                ),
                Self::PriceRange => (
                    ToolCategory::Measurers,
                    "Price range",
                    "price_range",
                    PlacementMode::TwoClick,
                    2,
                    None,
                    FILLED_LABELS_STYLE,
                ),
                Self::DateRange => (
                    ToolCategory::Measurers,
                    "Date range",
                    "date_range",
                    PlacementMode::TwoClick,
                    2,
                    None,
                    FILLED_LABELS_STYLE,
                ),
                Self::DateAndPriceRange => (
                    ToolCategory::Measurers,
                    "Date and price range",
                    "date_and_price_range",
                    PlacementMode::TwoClick,
                    2,
                    None,
                    FILLED_LABELS_STYLE,
                ),
                Self::LongCall => (
                    ToolCategory::OptionsStrategies,
                    "Long call",
                    "long_call",
                    PlacementMode::OneClick,
                    1,
                    None,
                    LABELS_STYLE,
                ),
                Self::ShortPut => (
                    ToolCategory::OptionsStrategies,
                    "Short put",
                    "short_put",
                    PlacementMode::OneClick,
                    1,
                    None,
                    LABELS_STYLE,
                ),
                Self::LongPut => (
                    ToolCategory::OptionsStrategies,
                    "Long put",
                    "long_put",
                    PlacementMode::OneClick,
                    1,
                    None,
                    LABELS_STYLE,
                ),
                Self::ShortCall => (
                    ToolCategory::OptionsStrategies,
                    "Short call",
                    "short_call",
                    PlacementMode::OneClick,
                    1,
                    None,
                    LABELS_STYLE,
                ),
                Self::Brush => (
                    ToolCategory::Brushes,
                    "Brush",
                    "brush",
                    PlacementMode::Freehand,
                    2,
                    None,
                    DEFAULT_STYLE,
                ),
                Self::Highlighter => (
                    ToolCategory::Brushes,
                    "Highlighter",
                    "highlighter",
                    PlacementMode::Freehand,
                    2,
                    None,
                    HIGHLIGHTER_STYLE,
                ),
                Self::ArrowMarker => (
                    ToolCategory::Arrows,
                    "Arrow marker",
                    "arrow_marker",
                    PlacementMode::OneClick,
                    1,
                    None,
                    FILLED_STYLE,
                ),
                Self::Arrow => (
                    ToolCategory::Arrows,
                    "Arrow",
                    "arrow",
                    PlacementMode::TwoClick,
                    2,
                    None,
                    FILLED_STYLE,
                ),
                Self::ArrowMarkUp => (
                    ToolCategory::Arrows,
                    "Arrow mark up",
                    "arrow_mark_up",
                    PlacementMode::OneClick,
                    1,
                    None,
                    FILLED_STYLE,
                ),
                Self::ArrowMarkDown => (
                    ToolCategory::Arrows,
                    "Arrow mark down",
                    "arrow_mark_down",
                    PlacementMode::OneClick,
                    1,
                    None,
                    FILLED_STYLE,
                ),
                Self::Rectangle => (
                    ToolCategory::Shapes,
                    "Rectangle",
                    "rectangle",
                    PlacementMode::TwoClick,
                    2,
                    Some("Alt+Shift+R"),
                    FILLED_STYLE,
                ),
                Self::RotatedRectangle => (
                    ToolCategory::Shapes,
                    "Rotated rectangle",
                    "rotated_rectangle",
                    PlacementMode::Sequential(3),
                    3,
                    None,
                    FILLED_STYLE,
                ),
                Self::Path => (
                    ToolCategory::Shapes,
                    "Path",
                    "path",
                    PlacementMode::Path,
                    2,
                    None,
                    DEFAULT_STYLE,
                ),
                Self::Circle => (
                    ToolCategory::Shapes,
                    "Circle",
                    "circle",
                    PlacementMode::TwoClick,
                    2,
                    None,
                    FILLED_STYLE,
                ),
                Self::Ellipse => (
                    ToolCategory::Shapes,
                    "Ellipse",
                    "ellipse",
                    PlacementMode::TwoClick,
                    2,
                    None,
                    FILLED_STYLE,
                ),
                Self::Polyline => (
                    ToolCategory::Shapes,
                    "Polyline",
                    "polyline",
                    PlacementMode::Path,
                    2,
                    None,
                    DEFAULT_STYLE,
                ),
                Self::Triangle => (
                    ToolCategory::Shapes,
                    "Triangle",
                    "triangle",
                    PlacementMode::Sequential(3),
                    3,
                    None,
                    FILLED_STYLE,
                ),
                Self::Arc => (
                    ToolCategory::Shapes,
                    "Arc",
                    "arc",
                    PlacementMode::Sequential(3),
                    3,
                    None,
                    DEFAULT_STYLE,
                ),
                Self::Curve => (
                    ToolCategory::Shapes,
                    "Curve",
                    "curve",
                    PlacementMode::Path,
                    2,
                    None,
                    DEFAULT_STYLE,
                ),
                Self::DoubleCurve => (
                    ToolCategory::Shapes,
                    "Double curve",
                    "double_curve",
                    PlacementMode::Path,
                    3,
                    None,
                    FILLED_STYLE,
                ),
                Self::Text => (
                    ToolCategory::TextAndNotes,
                    "Text",
                    "text",
                    PlacementMode::OneClick,
                    1,
                    Some("Alt+N"),
                    LABELS_STYLE,
                ),
                Self::Note => (
                    ToolCategory::TextAndNotes,
                    "Note",
                    "note",
                    PlacementMode::OneClick,
                    1,
                    None,
                    FILLED_LABELS_STYLE,
                ),
                Self::PriceNote => (
                    ToolCategory::TextAndNotes,
                    "Price note",
                    "price_note",
                    PlacementMode::OneClick,
                    1,
                    None,
                    FILLED_LABELS_STYLE,
                ),
                Self::Pin => (
                    ToolCategory::TextAndNotes,
                    "Pin",
                    "pin",
                    PlacementMode::OneClick,
                    1,
                    None,
                    FILLED_LABELS_STYLE,
                ),
                Self::Table => (
                    ToolCategory::TextAndNotes,
                    "Table",
                    "table",
                    PlacementMode::OneClick,
                    1,
                    None,
                    FILLED_LABELS_STYLE,
                ),
                Self::Callout => (
                    ToolCategory::TextAndNotes,
                    "Callout",
                    "callout",
                    PlacementMode::TwoClick,
                    2,
                    None,
                    FILLED_LABELS_STYLE,
                ),
                Self::Comment => (
                    ToolCategory::TextAndNotes,
                    "Comment",
                    "comment",
                    PlacementMode::OneClick,
                    1,
                    None,
                    FILLED_LABELS_STYLE,
                ),
                Self::PriceLabel => (
                    ToolCategory::TextAndNotes,
                    "Price label",
                    "price_label",
                    PlacementMode::OneClick,
                    1,
                    None,
                    FILLED_LABELS_STYLE,
                ),
                Self::Signpost => (
                    ToolCategory::TextAndNotes,
                    "Signpost",
                    "signpost",
                    PlacementMode::OneClick,
                    1,
                    None,
                    FILLED_LABELS_STYLE,
                ),
                Self::FlagMark => (
                    ToolCategory::TextAndNotes,
                    "Flag mark",
                    "flag_mark",
                    PlacementMode::OneClick,
                    1,
                    None,
                    FILLED_LABELS_STYLE,
                ),
                Self::Image => (
                    ToolCategory::Content,
                    "Image",
                    "image",
                    PlacementMode::OneClick,
                    1,
                    None,
                    FILLED_LABELS_STYLE,
                ),
                Self::Post => (
                    ToolCategory::Content,
                    "Post",
                    "post",
                    PlacementMode::OneClick,
                    1,
                    None,
                    FILLED_LABELS_STYLE,
                ),
                Self::Idea => (
                    ToolCategory::Content,
                    "Idea",
                    "idea",
                    PlacementMode::OneClick,
                    1,
                    None,
                    FILLED_LABELS_STYLE,
                ),
                Self::Icon => (
                    ToolCategory::Icons,
                    "Icon",
                    "icon",
                    PlacementMode::OneClick,
                    1,
                    None,
                    FILLED_STYLE,
                ),
            };
        ToolSpec {
            tool: self,
            category,
            name,
            storage_id,
            placement,
            max_anchors: match placement {
                PlacementMode::Path => crate::drawing::PATH_MAX_ANCHORS,
                PlacementMode::Freehand => crate::drawing::BRUSH_MAX_ANCHORS,
                _ => anchor_count,
            },
            anchor_count,
            shortcut,
            default_style,
        }
    }

    /// Stable snake_case identifier used in workspace storage.
    pub const fn storage_id(self) -> &'static str {
        self.spec().storage_id
    }

    /// Parses a stored tool id, including the legacy alias for Fibonacci retracement.
    pub fn from_storage_id(id: &str) -> Option<Self> {
        match id {
            "select" => Some(Self::Select),
            "cross_cursor" => Some(Self::CrossCursor),
            "horizontal_cursor" => Some(Self::HorizontalCursor),
            "vertical_cursor" => Some(Self::VerticalCursor),
            "dot_cursor" => Some(Self::DotCursor),
            "arrow_cursor" => Some(Self::ArrowCursor),
            "demonstration" => Some(Self::Demonstration),
            "magic" => Some(Self::Magic),
            "eraser" => Some(Self::Eraser),
            "trend_line" => Some(Self::Trendline),
            "ray" => Some(Self::Ray),
            "info_line" => Some(Self::InfoLine),
            "extended_line" => Some(Self::ExtendedLine),
            "trend_angle" => Some(Self::TrendAngle),
            "horizontal_line" => Some(Self::HorizontalLine),
            "horizontal_ray" => Some(Self::HorizontalRay),
            "vertical_line" => Some(Self::VerticalLine),
            "crossline" => Some(Self::Crossline),
            "parallel_channel" => Some(Self::ParallelChannel),
            "regression_trend" => Some(Self::RegressionTrend),
            "flat_top_bottom" => Some(Self::FlatTopBottom),
            "disjoint_channel" => Some(Self::DisjointChannel),
            "pitchfork" => Some(Self::Pitchfork),
            "schiff_pitchfork" => Some(Self::SchiffPitchfork),
            "modified_schiff_pitchfork" => Some(Self::ModifiedSchiffPitchfork),
            "inside_pitchfork" => Some(Self::InsidePitchfork),
            "fibonacci" => Some(Self::Fibonacci),
            "trend_based_fib_extension" => Some(Self::TrendBasedFibExtension),
            "fib_channel" => Some(Self::FibChannel),
            "fib_time_zone" => Some(Self::FibTimeZone),
            "fib_speed_resistance_fan" => Some(Self::FibSpeedResistanceFan),
            "trend_based_fib_time" => Some(Self::TrendBasedFibTime),
            "fib_circles" => Some(Self::FibCircles),
            "fib_spiral" => Some(Self::FibSpiral),
            "fib_speed_resistance_arcs" => Some(Self::FibSpeedResistanceArcs),
            "fib_wedge" => Some(Self::FibWedge),
            "pitchfan" => Some(Self::Pitchfan),
            "gann_box" => Some(Self::GannBox),
            "gann_square_fixed" => Some(Self::GannSquareFixed),
            "gann_square" => Some(Self::GannSquare),
            "gann_fan" => Some(Self::GannFan),
            "xabcd_pattern" => Some(Self::XABCDPattern),
            "cypher_pattern" => Some(Self::CypherPattern),
            "head_and_shoulders" => Some(Self::HeadAndShoulders),
            "abcd_pattern" => Some(Self::ABCDPattern),
            "triangle_pattern" => Some(Self::TrianglePattern),
            "three_drives_pattern" => Some(Self::ThreeDrivesPattern),
            "elliott_impulse" => Some(Self::ElliottImpulse),
            "elliott_correction" => Some(Self::ElliottCorrection),
            "elliott_triangle" => Some(Self::ElliottTriangle),
            "elliott_double_combo" => Some(Self::ElliottDoubleCombo),
            "elliott_triple_combo" => Some(Self::ElliottTripleCombo),
            "cyclic_lines" => Some(Self::CyclicLines),
            "time_cycles" => Some(Self::TimeCycles),
            "sine_line" => Some(Self::SineLine),
            "long_position" => Some(Self::LongPosition),
            "short_position" => Some(Self::ShortPosition),
            "position_forecast" => Some(Self::PositionForecast),
            "bars_pattern" => Some(Self::BarsPattern),
            "ghost_feed" => Some(Self::GhostFeed),
            "sector" => Some(Self::Sector),
            "anchored_vwap" => Some(Self::AnchoredVwap),
            "fixed_range_volume_profile" => Some(Self::FixedRangeVolumeProfile),
            "anchored_volume_profile" => Some(Self::AnchoredVolumeProfile),
            "measure" => Some(Self::Measure),
            "price_range" => Some(Self::PriceRange),
            "date_range" => Some(Self::DateRange),
            "date_and_price_range" => Some(Self::DateAndPriceRange),
            "long_call" => Some(Self::LongCall),
            "short_put" => Some(Self::ShortPut),
            "long_put" => Some(Self::LongPut),
            "short_call" => Some(Self::ShortCall),
            "brush" => Some(Self::Brush),
            "highlighter" => Some(Self::Highlighter),
            "arrow_marker" => Some(Self::ArrowMarker),
            "arrow" => Some(Self::Arrow),
            "arrow_mark_up" => Some(Self::ArrowMarkUp),
            "arrow_mark_down" => Some(Self::ArrowMarkDown),
            "rectangle" => Some(Self::Rectangle),
            "rotated_rectangle" => Some(Self::RotatedRectangle),
            "path" => Some(Self::Path),
            "circle" => Some(Self::Circle),
            "ellipse" => Some(Self::Ellipse),
            "polyline" => Some(Self::Polyline),
            "triangle" => Some(Self::Triangle),
            "arc" => Some(Self::Arc),
            "curve" => Some(Self::Curve),
            "double_curve" => Some(Self::DoubleCurve),
            "text" => Some(Self::Text),
            "note" => Some(Self::Note),
            "price_note" => Some(Self::PriceNote),
            "pin" => Some(Self::Pin),
            "table" => Some(Self::Table),
            "callout" => Some(Self::Callout),
            "comment" => Some(Self::Comment),
            "price_label" => Some(Self::PriceLabel),
            "signpost" => Some(Self::Signpost),
            "flag_mark" => Some(Self::FlagMark),
            "image" => Some(Self::Image),
            "post" => Some(Self::Post),
            "idea" => Some(Self::Idea),
            "icon" => Some(Self::Icon),
            "fib_retracement" => Some(Self::Fibonacci),
            _ => None,
        }
    }

    /// True when the tool creates a filled closed region or label box.
    pub const fn uses_fill(self) -> bool {
        matches!(
            self,
            Self::Rectangle
                | Self::Circle
                | Self::Ellipse
                | Self::Fibonacci
                | Self::Measure
                | Self::LongPosition
                | Self::ShortPosition
                | Self::ParallelChannel
                | Self::RegressionTrend
                | Self::FlatTopBottom
                | Self::DisjointChannel
                | Self::Triangle
                | Self::TrianglePattern
                | Self::RotatedRectangle
                | Self::PriceRange
                | Self::DateRange
                | Self::DateAndPriceRange
                | Self::PositionForecast
                | Self::Sector
                | Self::FixedRangeVolumeProfile
                | Self::AnchoredVolumeProfile
                | Self::Arrow
                | Self::ArrowMarker
                | Self::ArrowMarkUp
                | Self::ArrowMarkDown
                | Self::Note
                | Self::PriceNote
                | Self::Pin
                | Self::Table
                | Self::Callout
                | Self::Comment
                | Self::PriceLabel
                | Self::Signpost
                | Self::FlagMark
                | Self::Image
                | Self::Post
                | Self::Idea
                | Self::Icon
        )
    }

    /// Creates the default style for this tool from its [`ToolSpec`].
    pub const fn default_style(self) -> DrawingStyle {
        self.spec().default_style.to_drawing_style()
    }

    /// True for persisted drawing tools (false for Select, cursor modes and Eraser).
    pub const fn is_persisted_drawing(self) -> bool {
        !matches!(self.spec().category, ToolCategory::Cursors)
    }
}

/// Optional forward-compatible geometry parameters of a drawing (for example Fibonacci levels,
/// Gann price increment, option strike or icon glyph). Keys are snake_case ASCII identifiers;
/// values are plain strings so numeric parameters parse without adding structured fields.
pub type DrawingParams = BTreeMap<String, String>;

/// Creates an engine drawing with the tool's default style and optional geometry parameters.
pub fn drawing_with_style(
    id: DrawingId,
    tool: DrawingTool,
    anchors: Vec<crate::drawing::DataAnchor>,
    params: DrawingParams,
) -> Drawing {
    let mut drawing = Drawing::new(id, tool, anchors).with_style(tool.default_style());
    drawing.params = params;
    drawing
}
