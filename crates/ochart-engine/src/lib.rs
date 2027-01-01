//! OChart chart engine: multi-pane chart model, linear/log price scales, time scale and
//! calendar-aware ticks, series renderers, study overlays and own-pane plots, crosshair,
//! interaction, data-space drawing geometry and deterministic display-list emission.
//!
//! The engine depends only on `ochart-core` (bars, civil time, formatting) and `ochart-render`
//! (display-list vocabulary and geometry). It performs no IO, rendering, windowing or
//! persistence: the app owns window events, undo history and storage. See `docs/engine.md` for
//! the full guide to coordinates, data-space semantics, interaction, drawing tools and replay.
//!
//! ```
//! use ochart_core::ClosedBar;
//! use ochart_engine::{Chart, ChartTheme, DrawingTool, InputModifiers, SeriesData, SeriesKind};
//! use ochart_render::{Point, Rect};
//!
//! let bars: Vec<ClosedBar> = (0..120)
//!     .map(|index| {
//!         let base = 100.0 + (index as f64 * 0.1).sin() * 3.0 + index as f64 * 0.05;
//!         ClosedBar::new(index * 60_000, base, base + 1.0, base - 1.0, base + 0.2, 10.0)
//!             .expect("valid bar")
//!     })
//!     .collect();
//! let mut chart = Chart::new(
//!     Rect::new(0.0, 0.0, 960.0, 540.0),
//!     SeriesData::new("DEMO:BTCUSD", SeriesKind::Candles, bars),
//! )
//! .with_theme(ChartTheme::dark());
//! chart.reset_view();
//!
//! // Hover to update the crosshair and read OHLC values.
//! chart.pointer_move(Point::new(400.0, 200.0), InputModifiers::NONE);
//! if let Some(info) = chart.crosshair_info() {
//!     assert!(info.price.is_finite());
//! }
//!
//! // Arm a drawing tool and click twice to create a trendline.
//! chart.set_drawing_tool(DrawingTool::Trendline);
//! chart.pointer_down(Point::new(120.0, 220.0), InputModifiers::NONE);
//! chart.pointer_down(Point::new(320.0, 160.0), InputModifiers::NONE);
//! assert_eq!(chart.drawings.len(), 1);
//!
//! // Emit backend-independent display-list items for ochart-render.
//! let list = chart.build_display_list();
//! assert!(!list.is_empty());
//! ```

#![forbid(unsafe_code)]

pub mod chart;
pub mod countdown;
pub mod drawing;
pub mod drawing_catalogue;
pub mod geometry;
pub mod layout;
pub mod model;
mod render;
pub mod scale;
pub mod theme;
pub mod ticks;
pub mod watermark;

pub use chart::{
    Chart, ChartEvent, CrosshairInfo, HistoryStart, InputModifiers, LegendInfo, LegendPlot,
    PriceAxisControl, TimeAxisControl,
};
pub use countdown::format_countdown;
pub use drawing::{
    ANGLE_SNAP_STEP_DEGREES, BRUSH_MAX_ANCHORS, BRUSH_SAMPLE_DISTANCE, DEFAULT_HIT_TOLERANCE,
    DataAnchor, Drawing, DrawingHit, DrawingId, DrawingStyle, DrawingTool, ELLIPSE_SEGMENTS,
    FIBONACCI_LEVELS, HANDLE_HIT_TOLERANCE, HANDLE_RADIUS, LineStyle, MagnetMode, MeasureStats,
    PATH_MAX_ANCHORS, PlotTransform, PositionLevels, SnapResult, WEAK_MAGNET_PIXELS,
    constrain_angle, drag_move_anchors, drag_move_anchors_with_mode, ellipse_contains,
    ellipse_points, fibonacci_level_label, fibonacci_level_price, fibonacci_levels,
    fibonacci_price, fibonacci_prices, handle_anchor_indices, handle_positions, hit_handle,
    hit_test, measure_stats, position_levels, ray_endpoint, resize_drawing_handle,
    resize_drawing_handle_to_anchor, snap_anchor, snap_pixel, snap_pixel_with_mode, text_bounds,
    translate_drawing,
};
pub use drawing_catalogue::{
    DEFAULT_STYLE, DrawingParams, FILLED_LABELS_STYLE, FILLED_STYLE, HIGHLIGHTER_STYLE,
    LABELS_STYLE, PlacementMode, ToolCategory, ToolSpec, ToolStylePreset, drawing_with_style,
};
pub use geometry::{GeometryPalette, GeometryPrimitive, generate_geometry, hit_test_geometry};
pub use layout::{ChartLayout, MIN_PANE_HEIGHT, PaneLayout, StudyPaneLayout, compute_layout};
pub use model::{
    BarData, PaneId, PaneModel, PlotKind, PlotPlacement, SeriesData, SeriesKind, StudyPlot,
};
pub use scale::{PriceScale, PriceScaleMode, TimeScale};
pub use theme::{CandlePartVisibility, ChartTheme, ThemeKind};
pub use ticks::{PriceTick, TimeGranularity, TimeTick, nice_step, price_ticks, time_ticks};
pub use watermark::{WATERMARK_MAX_CHARS, Watermark, sanitize_watermark_text};
