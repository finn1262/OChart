//! Pure geometry generation for the full drawing tool catalogue.
//!
//! Each tool maps its data-space anchors, style and optional parameters plus a [`PlotTransform`]
//! to backend-independent [`GeometryPrimitive`]s. The same primitives drive display-list emission
//! and body hit-testing, so there is one geometry definition per tool and no duplicated lifecycle
//! code. No TradingView assets or code are used.

mod fib_gann;
mod measurement;
mod patterns;
mod shapes;
mod trend;

use ochart_render::{Border, Color, DisplayList, Point, Rect, Stroke, TextAlign, TextStyle};

use crate::drawing::{
    Drawing, DrawingTool, ELLIPSE_SEGMENTS, LineStyle, PlotTransform, ellipse_points, text_bounds,
};
use crate::model::SeriesData;
use crate::theme::ChartTheme;

/// One backend-independent drawing command produced by the geometry generator.
#[derive(Debug, Clone, PartialEq)]
pub enum GeometryPrimitive {
    /// Straight line segment with a stroke pattern.
    Line {
        /// Start point in pixels.
        from: Point,
        /// End point in pixels.
        to: Point,
        /// Stroke colour.
        color: Color,
        /// Stroke width in pixels.
        width: f32,
        /// Stroke pattern.
        line_style: LineStyle,
    },
    /// Connected polyline or closed polygon with optional fill.
    Polyline {
        /// Vertices in pixels.
        points: Vec<Point>,
        /// Stroke colour.
        color: Color,
        /// Stroke width in pixels.
        width: f32,
        /// Stroke pattern.
        line_style: LineStyle,
        /// True when the last vertex connects back to the first.
        closed: bool,
        /// Optional polygon fill colour.
        fill: Option<Color>,
    },
    /// Axis-aligned (or rounded) rectangle with optional fill and stroke pattern.
    Rect {
        /// Bounds in pixels.
        rect: Rect,
        /// Corner radius in pixels.
        radius: f32,
        /// Optional fill colour.
        fill: Option<Color>,
        /// Optional border.
        border: Option<Border>,
        /// Border stroke pattern.
        line_style: LineStyle,
    },
    /// Text label at a pixel position.
    Text {
        /// Left edge of the text block.
        x: f32,
        /// Top edge of the text block.
        y: f32,
        /// Maximum layout width in pixels.
        max_width: Option<f32>,
        /// Text content.
        text: String,
        /// Font selection.
        style: TextStyle,
        /// Text colour.
        color: Color,
        /// Horizontal alignment inside `max_width`.
        align: TextAlign,
        /// Whether paragraphs wrap.
        wrap: bool,
        /// Whether long lines are truncated with an ellipsis.
        ellipsis: bool,
    },
}

impl GeometryPrimitive {
    /// True when every coordinate, width and colour-bearing field is finite.
    pub fn is_finite(&self) -> bool {
        match self {
            Self::Line {
                from, to, width, ..
            } => from.is_finite() && to.is_finite() && width.is_finite() && *width > 0.0,
            Self::Polyline { points, width, .. } => {
                !points.is_empty()
                    && points.iter().all(Point::is_finite)
                    && width.is_finite()
                    && *width > 0.0
                    && true
            }
            Self::Rect {
                rect,
                radius,
                border,
                ..
            } => {
                rect.x.is_finite()
                    && rect.y.is_finite()
                    && rect.w.is_finite()
                    && rect.h.is_finite()
                    && radius.is_finite()
                    && border.is_none_or(|b| b.width.is_finite())
            }
            Self::Text {
                x, y, max_width, ..
            } => {
                x.is_finite()
                    && y.is_finite()
                    && max_width.is_none_or(|w| w.is_finite() && w >= 0.0)
            }
        }
    }

    /// Emits this primitive into a [`DisplayList`].
    pub fn emit(&self, list: &mut DisplayList) {
        if !self.is_finite() {
            return;
        }
        match self {
            Self::Line {
                from,
                to,
                color,
                width,
                line_style,
            } => {
                push_styled_line(list, *from, *to, *color, *width, *line_style);
            }
            Self::Polyline {
                points,
                color,
                width,
                line_style,
                closed,
                fill,
            } => {
                if *closed && fill.is_some() && *line_style == LineStyle::Solid {
                    list.polygon(points.clone(), *fill, Some(Stroke::new(*width, *color)));
                    return;
                }
                if *closed && fill.is_some() {
                    list.polygon(points.clone(), *fill, None);
                }
                push_styled_polyline(list, points, *color, *width, *line_style, *closed);
            }
            Self::Rect {
                rect,
                radius,
                fill,
                border,
                line_style,
            } => {
                if *radius > 0.0 {
                    list.rounded_rect(*rect, *radius, *fill, *border);
                    return;
                }
                if *line_style == LineStyle::Solid {
                    list.rect(*rect, *fill, *border);
                    return;
                }
                list.rect(*rect, *fill, None);
                if let Some(border) = border {
                    let corners = [
                        Point::new(rect.x, rect.y),
                        Point::new(rect.right(), rect.y),
                        Point::new(rect.right(), rect.bottom()),
                        Point::new(rect.x, rect.bottom()),
                    ];
                    for pair in corners
                        .windows(2)
                        .chain(std::iter::once(&[corners[3], corners[0]][..]))
                    {
                        push_styled_line(
                            list,
                            pair[0],
                            pair[1],
                            border.color,
                            border.width,
                            *line_style,
                        );
                    }
                }
            }
            Self::Text {
                x,
                y,
                max_width,
                text,
                style,
                color,
                align,
                wrap,
                ellipsis,
            } => {
                list.text_with(
                    *x,
                    *y,
                    *max_width,
                    text.clone(),
                    style.clone(),
                    *color,
                    *align,
                    *wrap,
                    *ellipsis,
                );
            }
        }
    }
}

/// Colours, typography and style flags passed to the pure geometry generator.
#[derive(Debug, Clone, PartialEq)]
pub struct GeometryPalette {
    /// Stroke colour (selection colour applied when selected).
    pub stroke: Color,
    /// Fill colour derived from the drawing fill alpha and theme.
    pub fill: Color,
    /// Label font and size.
    pub label: TextStyle,
    /// Label text colour.
    pub label_color: Color,
    /// Muted secondary text colour.
    pub muted: Color,
    /// Bullish zone colour.
    pub bullish: Color,
    /// Bearish zone colour.
    pub bearish: Color,
    /// Axis background colour for label boxes.
    pub axis_background: Color,
    /// Price decimals hint.
    pub decimals: u32,
    /// Whether level/stat labels are drawn.
    pub show_labels: bool,
    /// Whether the drawing is selected.
    pub selected: bool,
    /// Stroke opacity multiplier.
    pub stroke_alpha: u8,
    /// Fill alpha.
    pub fill_alpha: u8,
    /// Stroke width in pixels.
    pub width: f32,
    /// Stroke pattern.
    pub line_style: LineStyle,
}

impl GeometryPalette {
    /// Neutral palette used for geometry hit-testing, where colours are irrelevant.
    pub fn for_hit_test() -> Self {
        Self {
            stroke: Color::WHITE,
            fill: Color::WHITE,
            label: TextStyle::new("Segoe UI", 12.0, 400, false),
            label_color: Color::WHITE,
            muted: Color::WHITE,
            bullish: Color::WHITE,
            bearish: Color::WHITE,
            axis_background: Color::WHITE,
            decimals: 2,
            show_labels: true,
            selected: false,
            stroke_alpha: 255,
            fill_alpha: 46,
            width: 1.5,
            line_style: LineStyle::Solid,
        }
    }

    /// Builds a palette from a drawing style and chart theme, matching the existing renderer.
    pub fn from_drawing(
        drawing: &Drawing,
        tf: &PlotTransform,
        theme: &ChartTheme,
        selected: bool,
    ) -> Self {
        let style = &drawing.style;
        let base = style.color.unwrap_or(theme.drawing);
        let stroke = if selected {
            style.apply_opacity(theme.selection)
        } else {
            style.apply_opacity(base)
        };
        let fill = style.fill_color(base);
        Self {
            stroke,
            fill,
            label: theme.text_style(style.text_size()),
            label_color: style.apply_opacity(style.color.unwrap_or(theme.text)),
            muted: style.apply_opacity(theme.text_muted),
            bullish: style.apply_opacity(theme.bullish.with_alpha(style.fill_alpha)),
            bearish: style.apply_opacity(theme.bearish.with_alpha(style.fill_alpha)),
            axis_background: style.apply_opacity(theme.axis_background.with_alpha(230)),
            decimals: tf.price.decimals_hint(),
            show_labels: style.show_labels,
            selected,
            stroke_alpha: style.stroke_alpha,
            fill_alpha: style.fill_alpha,
            width: style
                .stroke_width()
                .max(if theme.high_contrast { 2.0 } else { 0.0 }),
            line_style: style.line_style,
        }
    }
}

/// Generates the geometry primitives of `drawing` in pixel space.
///
/// `series` is optional and used by series-derived tools (regression channel, Bars pattern,
/// ghost feed, anchored VWAP, volume profiles). Degenerate anchors produce an empty list rather
/// than panicking or emitting non-finite coordinates.
pub fn generate_geometry(
    drawing: &Drawing,
    tf: &PlotTransform,
    series: Option<&SeriesData>,
    palette: &GeometryPalette,
) -> Vec<GeometryPrimitive> {
    let mut out = Vec::new();
    if !drawing.visible || !tf.plot.is_finite_non_empty() {
        return out;
    }
    let points: Vec<Point> = drawing
        .anchors
        .iter()
        .map(|anchor| tf.anchor_to_point(anchor))
        .collect();
    if points.is_empty() || points.iter().any(|point| !point.is_finite()) {
        return out;
    }
    match drawing.tool {
        DrawingTool::Select
        | DrawingTool::CrossCursor
        | DrawingTool::HorizontalCursor
        | DrawingTool::VerticalCursor
        | DrawingTool::DotCursor
        | DrawingTool::ArrowCursor
        | DrawingTool::Demonstration
        | DrawingTool::Magic
        | DrawingTool::Eraser => {}
        // Legacy tools are rendered by the existing byte-identical paths in `render.rs`; their
        // geometry is still generated here so shared hit-testing and previews can use it.
        DrawingTool::Trendline
        | DrawingTool::Ray
        | DrawingTool::HorizontalLine
        | DrawingTool::VerticalLine
        | DrawingTool::Rectangle
        | DrawingTool::Fibonacci
        | DrawingTool::Text
        | DrawingTool::Measure
        | DrawingTool::Circle
        | DrawingTool::Path
        | DrawingTool::Brush
        | DrawingTool::LongPosition
        | DrawingTool::ShortPosition => {
            legacy_geometry(drawing, &points, tf, series, palette, &mut out)
        }
        tool if tool.spec().category == crate::ToolCategory::Lines
            || tool.spec().category == crate::ToolCategory::Channels
            || tool.spec().category == crate::ToolCategory::Pitchforks =>
        {
            trend::generate(drawing, &points, tf, series, palette, &mut out)
        }
        tool if tool.spec().category == crate::ToolCategory::Fibonacci
            || tool.spec().category == crate::ToolCategory::Gann =>
        {
            fib_gann::generate(drawing, &points, tf, palette, &mut out)
        }
        tool if tool.spec().category == crate::ToolCategory::ChartPatterns
            || tool.spec().category == crate::ToolCategory::ElliottWaves
            || tool.spec().category == crate::ToolCategory::Cycles =>
        {
            patterns::generate(drawing, &points, tf, palette, &mut out)
        }
        tool if tool.spec().category == crate::ToolCategory::Forecasting
            || tool.spec().category == crate::ToolCategory::VolumeBased
            || tool.spec().category == crate::ToolCategory::Measurers
            || tool.spec().category == crate::ToolCategory::OptionsStrategies =>
        {
            measurement::generate(drawing, &points, tf, series, palette, &mut out)
        }
        _ => shapes::generate(drawing, &points, tf, palette, &mut out),
    }
    out
}

/// True when any primitive of `primitives` lies within `tolerance` pixels of `pixel`.
pub fn hit_test_geometry(primitives: &[GeometryPrimitive], pixel: Point, tolerance: f32) -> bool {
    if !pixel.is_finite() {
        return false;
    }
    let tol = if tolerance.is_finite() {
        tolerance.max(0.0)
    } else {
        6.0
    };
    primitives.iter().any(|primitive| match primitive {
        GeometryPrimitive::Line {
            from, to, width, ..
        } => segment_distance(pixel, *from, *to) <= tol + width.max(1.0) * 0.5,
        GeometryPrimitive::Polyline {
            points,
            width,
            closed,
            fill,
            ..
        } => {
            if points.len() == 1 {
                return point_distance(pixel, points[0]) <= tol;
            }
            let extra = width.max(1.0) * 0.5;
            let mut segments: Vec<[Point; 2]> =
                points.windows(2).map(|pair| [pair[0], pair[1]]).collect();
            if *closed && points.len() > 2 {
                segments.push([*points.last().unwrap_or(&points[0]), points[0]]);
            }
            segments
                .iter()
                .any(|pair| segment_distance(pixel, pair[0], pair[1]) <= tol + extra)
                || (*closed && fill.is_some() && point_in_polygon(pixel, points))
        }
        GeometryPrimitive::Rect { rect, border, .. } => {
            rect.inset(-tol).contains(pixel.x, pixel.y)
                || border.is_some_and(|b| {
                    let corners = [
                        Point::new(rect.x, rect.y),
                        Point::new(rect.right(), rect.y),
                        Point::new(rect.right(), rect.bottom()),
                        Point::new(rect.x, rect.bottom()),
                    ];
                    corners
                        .windows(2)
                        .any(|pair| segment_distance(pixel, pair[0], pair[1]) <= tol + b.width)
                })
        }
        GeometryPrimitive::Text {
            x,
            y,
            max_width,
            style,
            ..
        } => {
            let width = max_width.unwrap_or(120.0).max(20.0);
            let height = (style.size_px * 1.4).max(12.0);
            Rect::new(*x, *y, width, height)
                .inset(-tol)
                .contains(pixel.x, pixel.y)
        }
    })
}

// Shared pure helpers used by all geometry families.

pub(super) fn point_distance(a: Point, b: Point) -> f32 {
    let dx = a.x - b.x;
    let dy = a.y - b.y;
    (dx * dx + dy * dy).sqrt()
}

pub(super) fn segment_distance(point: Point, a: Point, b: Point) -> f32 {
    let abx = b.x - a.x;
    let aby = b.y - a.y;
    let len2 = abx * abx + aby * aby;
    if !len2.is_finite() || len2 <= f32::EPSILON {
        return point_distance(point, a);
    }
    let t = (((point.x - a.x) * abx + (point.y - a.y) * aby) / len2).clamp(0.0, 1.0);
    point_distance(point, Point::new(a.x + abx * t, a.y + aby * t))
}

fn point_in_polygon(pixel: Point, points: &[Point]) -> bool {
    let mut inside = false;
    let mut index = 0usize;
    let mut previous = points.len().saturating_sub(1);
    while index < points.len() {
        let a = points[index];
        let b = points[previous];
        if (a.y > pixel.y) != (b.y > pixel.y)
            && pixel.x < (b.x - a.x) * (pixel.y - a.y) / (b.y - a.y) + a.x
        {
            inside = !inside;
        }
        previous = index;
        index += 1;
    }
    inside
}

pub(super) fn rect_from_points(a: Point, b: Point) -> Rect {
    Rect::new(
        a.x.min(b.x),
        a.y.min(b.y),
        (a.x - b.x).abs(),
        (a.y - b.y).abs(),
    )
}

pub(super) fn snap_half(value: f32) -> f32 {
    if value.is_finite() {
        (value * 2.0).round() * 0.5
    } else {
        0.0
    }
}

pub(super) fn line(
    from: Point,
    to: Point,
    pal: &GeometryPalette,
    width: f32,
) -> Option<GeometryPrimitive> {
    (from.is_finite() && to.is_finite()).then_some(GeometryPrimitive::Line {
        from,
        to,
        color: pal.stroke,
        width,
        line_style: pal.line_style,
    })
}

pub(super) fn styled_line(
    from: Point,
    to: Point,
    color: Color,
    width: f32,
    line_style: LineStyle,
) -> Option<GeometryPrimitive> {
    (from.is_finite() && to.is_finite() && width.is_finite() && width > 0.0).then_some(
        GeometryPrimitive::Line {
            from,
            to,
            color,
            width,
            line_style,
        },
    )
}

pub(super) fn polyline(
    points: Vec<Point>,
    pal: &GeometryPalette,
    width: f32,
    closed: bool,
    fill: Option<Color>,
) -> Option<GeometryPrimitive> {
    (!points.is_empty() && points.iter().all(Point::is_finite)).then_some(
        GeometryPrimitive::Polyline {
            points,
            color: pal.stroke,
            width,
            line_style: pal.line_style,
            closed,
            fill,
        },
    )
}

pub(super) fn rect(
    bounds: Rect,
    pal: &GeometryPalette,
    fill: Option<Color>,
    border_width: f32,
    radius: f32,
) -> Option<GeometryPrimitive> {
    bounds
        .is_finite_non_empty()
        .then_some(GeometryPrimitive::Rect {
            rect: bounds,
            radius,
            fill,
            border: (border_width > 0.0).then(|| Border::new(border_width, pal.stroke)),
            line_style: pal.line_style,
        })
}

pub(super) fn hline(
    plot: Rect,
    y: f32,
    pal: &GeometryPalette,
    width: f32,
) -> Option<GeometryPrimitive> {
    let y = snap_half(y);
    (y.is_finite() && plot.is_finite_non_empty()).then(|| GeometryPrimitive::Line {
        from: Point::new(plot.x, y),
        to: Point::new(plot.right(), y),
        color: pal.stroke,
        width,
        line_style: pal.line_style,
    })
}

pub(super) fn vline(
    plot: Rect,
    x: f32,
    pal: &GeometryPalette,
    width: f32,
) -> Option<GeometryPrimitive> {
    let x = snap_half(x);
    (x.is_finite() && plot.is_finite_non_empty()).then(|| GeometryPrimitive::Line {
        from: Point::new(x, plot.y),
        to: Point::new(x, plot.bottom()),
        color: pal.stroke,
        width,
        line_style: pal.line_style,
    })
}

/// Extends the line through `a` and `b` to the edges of `plot` (or beyond when `both` is true).
pub(super) fn extend_line(a: Point, b: Point, plot: Rect, both: bool) -> (Point, Point) {
    let dx = b.x - a.x;
    let dy = b.y - a.y;
    let len = (dx * dx + dy * dy).sqrt();
    if !len.is_finite() || len < 0.001 {
        return (a, b);
    }
    let ux = dx / len;
    let uy = dy / len;
    let span = plot.w.abs() + plot.h.abs() + 400.0;
    let back = if both { -span * 2.0 } else { 0.0 };
    let forward = span * 2.0;
    (
        Point::new(a.x + ux * back, a.y + uy * back),
        Point::new(a.x + ux * forward, a.y + uy * forward),
    )
}

/// Emits a compact label box with text anchored at `(x, y)`.
pub(super) fn label_box(
    out: &mut Vec<GeometryPrimitive>,
    x: f32,
    y: f32,
    text: impl Into<String>,
    pal: &GeometryPalette,
    max_width: f32,
) {
    let text = text.into();
    if text.is_empty() || !x.is_finite() || !y.is_finite() {
        return;
    }
    let font = pal.label.size_px;
    let width = (text.chars().count() as f32 * font * 0.65 + 12.0).clamp(28.0, max_width.max(28.0));
    let height = font + 6.0;
    let bounds = Rect::new(x, y, width, height);
    if let Some(background) = rect(bounds, pal, Some(pal.axis_background), 1.0, 3.0) {
        out.push(background);
    }
    out.push(GeometryPrimitive::Text {
        x: x + 4.0,
        y: y + 2.0,
        max_width: Some((width - 8.0).max(1.0)),
        text,
        style: pal.label.clone(),
        color: pal.label_color,
        align: TextAlign::Left,
        wrap: false,
        ellipsis: true,
    });
}

/// Parses a comma-separated numeric parameter list, returning `default` when absent or invalid.
pub(super) fn param_levels(drawing: &Drawing, key: &str, default: &[f64]) -> Vec<f64> {
    match drawing.param(key) {
        Some(raw) => {
            let levels: Vec<f64> = raw
                .split(',')
                .filter_map(|part| part.trim().parse::<f64>().ok())
                .filter(|value| value.is_finite())
                .collect();
            if levels.is_empty() {
                default.to_vec()
            } else {
                levels
            }
        }
        None => default.to_vec(),
    }
}

/// Pixel point for a data-space time and price, or `None` for non-finite input.
pub(super) fn data_point(tf: &PlotTransform, time: i64, price: f64) -> Option<Point> {
    if !price.is_finite() {
        return None;
    }
    let point = Point::new(tf.time_to_x(time), tf.price_to_y(price));
    point.is_finite().then_some(point)
}

fn push_styled_line(
    list: &mut DisplayList,
    from: Point,
    to: Point,
    color: Color,
    width: f32,
    line_style: LineStyle,
) {
    if line_style == LineStyle::Solid {
        list.line(from, to, color, width);
        return;
    }
    let (dash, gap) = if line_style == LineStyle::Dashed {
        (8.0, 5.0)
    } else {
        (2.0, 4.0)
    };
    let dx = to.x - from.x;
    let dy = to.y - from.y;
    let length = (dx * dx + dy * dy).sqrt();
    if !length.is_finite() || length <= 0.0 {
        return;
    }
    let (ux, uy) = (dx / length, dy / length);
    let period = dash + gap;
    let mut position = 0.0f32;
    let mut guard = 0;
    while position < length && guard < 2048 {
        guard += 1;
        let end = (position + dash).min(length);
        list.line(
            Point::new(from.x + ux * position, from.y + uy * position),
            Point::new(from.x + ux * end, from.y + uy * end),
            color,
            width,
        );
        position += period;
    }
}

fn push_styled_polyline(
    list: &mut DisplayList,
    points: &[Point],
    color: Color,
    width: f32,
    line_style: LineStyle,
    closed: bool,
) {
    if points.len() < 2 {
        return;
    }
    if line_style == LineStyle::Solid {
        list.polyline(points.to_vec(), color, width, closed);
        return;
    }
    let pairs = points.windows(2);
    for pair in pairs {
        push_styled_line(list, pair[0], pair[1], color, width, line_style);
    }
    if closed && points.len() > 2 {
        push_styled_line(
            list,
            points[points.len() - 1],
            points[0],
            color,
            width,
            line_style,
        );
    }
}

fn legacy_geometry(
    drawing: &Drawing,
    points: &[Point],
    tf: &PlotTransform,
    _series: Option<&SeriesData>,
    pal: &GeometryPalette,
    out: &mut Vec<GeometryPrimitive>,
) {
    let style = pal.line_style;
    let width = pal.width.max(1.0);
    let mut line_color = pal.stroke;
    let stroke_override = |p: Point, q: Point, out: &mut Vec<GeometryPrimitive>| {
        if p.is_finite() && q.is_finite() {
            out.push(GeometryPrimitive::Line {
                from: p,
                to: q,
                color: line_color,
                width,
                line_style: style,
            });
        }
    };
    match drawing.tool {
        DrawingTool::Trendline if points.len() >= 2 => stroke_override(points[0], points[1], out),
        DrawingTool::Ray if points.len() >= 2 => {
            let (_, far) = extend_line(points[0], points[1], tf.plot, false);
            stroke_override(points[0], far, out);
        }
        DrawingTool::HorizontalLine => {
            let y = snap_half(points[0].y);
            stroke_override(
                Point::new(tf.plot.x, y),
                Point::new(tf.plot.right(), y),
                out,
            );
        }
        DrawingTool::VerticalLine => {
            let x = snap_half(points[0].x);
            stroke_override(
                Point::new(x, tf.plot.y),
                Point::new(x, tf.plot.bottom()),
                out,
            );
        }
        DrawingTool::Rectangle | DrawingTool::Circle if points.len() >= 2 => {
            let bounds = rect_from_points(points[0], points[1]);
            if drawing.tool == DrawingTool::Rectangle {
                if let Some(mut primitive) = rect(bounds, pal, Some(pal.fill), width, 0.0) {
                    if let GeometryPrimitive::Rect { line_style, .. } = &mut primitive {
                        *line_style = style;
                    }
                    out.push(primitive);
                }
            } else {
                let outline = ellipse_points(points[0], points[1], ELLIPSE_SEGMENTS);
                if let Some(mut primitive) = polyline(outline, pal, width, true, Some(pal.fill)) {
                    if let GeometryPrimitive::Polyline { line_style, .. } = &mut primitive {
                        *line_style = style;
                    }
                    out.push(primitive);
                }
            }
        }
        DrawingTool::Fibonacci if points.len() >= 2 => {
            let x_left = points[0].x.min(points[1].x);
            let x_right = points[0].x.max(points[1].x);
            for &level in crate::drawing::FIBONACCI_LEVELS.iter() {
                if let Some(price) = crate::drawing::fibonacci_level_price(drawing, level) {
                    let y = snap_half(tf.price_to_y(price));
                    stroke_override(Point::new(x_left, y), Point::new(x_right, y), out);
                }
            }
        }
        DrawingTool::Text => {
            line_color = pal.label_color;
            if let Some(bounds) = text_bounds(drawing, tf) {
                out.push(GeometryPrimitive::Rect {
                    rect: bounds,
                    radius: 0.0,
                    fill: None,
                    border: (pal.selected).then(|| Border::new(1.0, pal.stroke)),
                    line_style: style,
                });
            }
            let text = drawing.text.as_deref().unwrap_or("(text)").to_owned();
            out.push(GeometryPrimitive::Text {
                x: points[0].x + 4.0,
                y: points[0].y + 3.0,
                max_width: Some(120.0),
                text,
                style: pal.label.clone(),
                color: line_color,
                align: TextAlign::Left,
                wrap: true,
                ellipsis: false,
            });
        }
        DrawingTool::Measure | DrawingTool::LongPosition | DrawingTool::ShortPosition
            if points.len() >= 2 =>
        {
            let rect = rect_from_points(points[0], points[1]);
            out.push(GeometryPrimitive::Rect {
                rect,
                radius: 0.0,
                fill: Some(pal.fill),
                border: Some(Border::new(1.0, pal.stroke)),
                line_style: style,
            });
            stroke_override(points[0], points[1], out);
        }
        DrawingTool::Path | DrawingTool::Brush => {
            if let Some(mut primitive) = polyline(points.to_vec(), pal, width, false, None) {
                if let GeometryPrimitive::Polyline { line_style, .. } = &mut primitive {
                    *line_style = style;
                }
                out.push(primitive);
            }
        }
        _ => {}
    }
}
