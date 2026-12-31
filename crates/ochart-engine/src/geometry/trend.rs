//! Geometry for trend lines, channels and pitchforks (P2-02..P2-04).

use ochart_render::{Point, Rect};

use crate::drawing::{Drawing, DrawingTool, PlotTransform};
use crate::model::SeriesData;

use super::{
    GeometryPalette, GeometryPrimitive, extend_line, hline, label_box, line, polyline, rect,
    snap_half, vline,
};

pub(super) fn generate(
    drawing: &Drawing,
    points: &[Point],
    tf: &PlotTransform,
    series: Option<&SeriesData>,
    pal: &GeometryPalette,
    out: &mut Vec<GeometryPrimitive>,
) {
    match drawing.tool {
        // Lines
        DrawingTool::InfoLine if points.len() >= 2 => {
            if let Some(primitive) = line(points[0], points[1], pal, pal.width) {
                out.push(primitive);
            }
            if pal.show_labels {
                let delta = drawing.anchors[1].price - drawing.anchors[0].price;
                let percent = if drawing.anchors[0].price.abs() > f64::EPSILON {
                    delta / drawing.anchors[0].price * 100.0
                } else {
                    0.0
                };
                let text = format!(
                    "{:+.2} ({:+.2}%)",
                    delta,
                    if percent.is_finite() { percent } else { 0.0 }
                );
                label_box(
                    out,
                    (points[0].x + points[1].x) * 0.5 + 6.0,
                    (points[0].y + points[1].y) * 0.5 - 18.0,
                    text,
                    pal,
                    160.0,
                );
            }
        }
        DrawingTool::ExtendedLine if points.len() >= 2 => {
            let (start, end) = extend_line(points[0], points[1], tf.plot, true);
            if let Some(primitive) = line(start, end, pal, pal.width) {
                out.push(primitive);
            }
        }
        DrawingTool::TrendAngle if points.len() >= 2 => {
            if let Some(primitive) = line(points[0], points[1], pal, pal.width) {
                out.push(primitive);
            }
            // Light guide fan at 15-degree increments around the origin.
            let origin = points[0];
            let dx = points[1].x - origin.x;
            let dy = points[1].y - origin.y;
            let length = (dx * dx + dy * dy).sqrt();
            let base = dy.atan2(dx);
            if length.is_finite() && length > 0.001 {
                let guide_color = pal.stroke.with_alpha(140);
                for degree in [-45, -30, -15, 15, 30, 45] {
                    let angle = base + (degree as f32).to_radians();
                    let end = Point::new(
                        origin.x + length * angle.cos(),
                        origin.y + length * angle.sin(),
                    );
                    if let Some(primitive) =
                        super::styled_line(origin, end, guide_color, 1.0, pal.line_style)
                    {
                        out.push(primitive);
                    }
                }
                let angle_deg = (-dy.atan2(dx)).to_degrees();
                if pal.show_labels {
                    label_box(
                        out,
                        points[1].x + 6.0,
                        points[1].y + 4.0,
                        format!("{angle_deg:.1}°"),
                        pal,
                        90.0,
                    );
                }
            }
        }
        DrawingTool::HorizontalRay if points.len() >= 2 => {
            let y = snap_half(points[0].y);
            let x_end = if points[1].x >= points[0].x {
                tf.plot.right() + 200.0
            } else {
                tf.plot.x - 200.0
            };
            if let Some(primitive) = line(
                Point::new(points[0].x, y),
                Point::new(x_end, y),
                pal,
                pal.width,
            ) {
                out.push(primitive);
            }
        }
        DrawingTool::Crossline => {
            if let Some(primitive) = hline(tf.plot, points[0].y, pal, pal.width) {
                out.push(primitive);
            }
            if let Some(primitive) = vline(tf.plot, points[0].x, pal, pal.width) {
                out.push(primitive);
            }
        }

        // Channels
        DrawingTool::ParallelChannel if points.len() >= 3 => {
            channel_band(out, points[0], points[1], points[2], tf.plot, pal, true);
        }
        DrawingTool::DisjointChannel if points.len() >= 3 => {
            channel_band(out, points[0], points[1], points[2], tf.plot, pal, false);
        }
        DrawingTool::RegressionTrend if points.len() >= 2 => {
            let (t0, t1) = (drawing.anchors[0].time, drawing.anchors[1].time);
            let (lo, hi) = (t0.min(t1), t0.max(t1));
            let fit = series.and_then(|s| linear_regression(s, tf, lo, hi));
            let (p0, p1) = fit.unwrap_or((points[0], points[1]));
            let spread = (drawing.anchors[1].price - drawing.anchors[0].price)
                .abs()
                .max(0.01);
            let (upper, lower) = offset_prices(tf, p0, p1, spread);
            if let Some(primitive) = line(upper.0, upper.1, pal, pal.width) {
                out.push(primitive);
            }
            if let Some(primitive) = line(lower.0, lower.1, pal, pal.width) {
                out.push(primitive);
            }
            if let Some(primitive) = line(p0, p1, pal, pal.width.max(1.5)) {
                out.push(primitive);
            }
            let band = band_polygon(upper, lower, tf.plot);
            if let Some(primitive) = polyline(band, pal, 1.0, true, Some(pal.fill)) {
                out.push(primitive);
            }
        }
        DrawingTool::FlatTopBottom if points.len() >= 3 => {
            let top = points[0].y.min(points[1].y);
            let bottom = points[0].y.max(points[1].y);
            let left = points[0].x.min(points[2].x);
            let right = points[0].x.max(points[2].x).max(left + 1.0);
            let band = Rect::new(left, top, right - left, (bottom - top).max(0.0));
            if let Some(primitive) = rect(band, pal, Some(pal.fill), pal.width, 0.0) {
                out.push(primitive);
            }
            if let Some(primitive) = line(points[0], points[2], pal, pal.width) {
                out.push(primitive);
            }
            if let Some(primitive) = line(points[1], points[2], pal, pal.width) {
                out.push(primitive);
            }
        }

        // Pitchforks
        DrawingTool::Pitchfork
        | DrawingTool::SchiffPitchfork
        | DrawingTool::ModifiedSchiffPitchfork
        | DrawingTool::InsidePitchfork
            if points.len() >= 3 =>
        {
            pitchfork(out, drawing.tool, points, tf.plot, pal);
        }
        _ => {}
    }
}

fn channel_band(
    out: &mut Vec<GeometryPrimitive>,
    a: Point,
    b: Point,
    c: Point,
    plot: Rect,
    pal: &GeometryPalette,
    with_midline: bool,
) {
    let offset = offset_of(a, b, c);
    let (start, end) = extend_line(a, b, plot, false);
    let parallel_offset = Point::new(offset.x, offset.y);
    let shifted = (
        Point::new(start.x + parallel_offset.x, start.y + parallel_offset.y),
        Point::new(end.x + parallel_offset.x, end.y + parallel_offset.y),
    );
    if let Some(primitive) = line(start, end, pal, pal.width) {
        out.push(primitive);
    }
    if let Some(primitive) = line(shifted.0, shifted.1, pal, pal.width) {
        out.push(primitive);
    }
    let band = band_polygon((start, end), shifted, plot);
    if let Some(primitive) = polyline(band, pal, 1.0, true, Some(pal.fill)) {
        out.push(primitive);
    }
    if with_midline {
        let mid = Point::new(offset.x * 0.5, offset.y * 0.5);
        let p0 = Point::new(start.x + mid.x, start.y + mid.y);
        let p1 = Point::new(end.x + mid.x, end.y + mid.y);
        let mid_color = pal.stroke.with_alpha(150);
        if let Some(primitive) = super::styled_line(p0, p1, mid_color, 1.0, pal.line_style) {
            out.push(primitive);
        }
    }
}

fn offset_of(a: Point, b: Point, c: Point) -> Point {
    // Perpendicular offset from the line a-b to point c.
    let dx = b.x - a.x;
    let dy = b.y - a.y;
    let len2 = dx * dx + dy * dy;
    if !len2.is_finite() || len2 <= f32::EPSILON {
        return Point::new(0.0, c.y - a.y);
    }
    let cross = (c.x - a.x) * dy - (c.y - a.y) * dx;
    Point::new(-dy * cross / len2, dx * cross / len2)
}

fn band_polygon(a: (Point, Point), b: (Point, Point), plot: Rect) -> Vec<Point> {
    let top = plot.y - 20.0;
    let bottom = plot.bottom() + 20.0;
    let x_at_y = |line: (Point, Point), y: f32| -> f32 {
        let dy = line.1.y - line.0.y;
        if dy.abs() < 0.001 {
            return line.0.x;
        }
        line.0.x + (line.1.x - line.0.x) * ((y - line.0.y) / dy)
    };
    let points = vec![
        Point::new(x_at_y(a, top), top),
        Point::new(x_at_y(b, top), top),
        Point::new(x_at_y(b, bottom), bottom),
        Point::new(x_at_y(a, bottom), bottom),
    ];
    if points.iter().all(Point::is_finite) {
        points
    } else {
        Vec::new()
    }
}

fn offset_prices(
    tf: &PlotTransform,
    p0: Point,
    p1: Point,
    spread: f64,
) -> ((Point, Point), (Point, Point)) {
    let price0 = tf.y_to_price(p0.y);
    let price1 = tf.y_to_price(p1.y);
    (
        (
            Point::new(p0.x, tf.price_to_y(price0 + spread)),
            Point::new(p1.x, tf.price_to_y(price1 + spread)),
        ),
        (
            Point::new(p0.x, tf.price_to_y(price0 - spread)),
            Point::new(p1.x, tf.price_to_y(price1 - spread)),
        ),
    )
}

fn linear_regression(
    series: &SeriesData,
    tf: &PlotTransform,
    t0: i64,
    t1: i64,
) -> Option<(Point, Point)> {
    let samples: Vec<(f64, f64)> = series
        .bars
        .iter()
        .filter(|bar| bar.time() >= t0 && bar.time() <= t1)
        .map(|bar| (tf.time_to_x(bar.time()) as f64, bar.close()))
        .collect();
    let n = samples.len();
    if n < 2 {
        return None;
    }
    let mean_x = samples.iter().map(|(x, _)| x).sum::<f64>() / n as f64;
    let mean_y = samples.iter().map(|(_, y)| y).sum::<f64>() / n as f64;
    let numerator: f64 = samples
        .iter()
        .map(|(x, y)| (x - mean_x) * (y - mean_y))
        .sum();
    let denominator: f64 = samples.iter().map(|(x, _)| (x - mean_x).powi(2)).sum();
    if !denominator.is_finite() || denominator <= f64::EPSILON {
        return None;
    }
    let slope = numerator / denominator;
    let x0 = tf.time_to_x(t0) as f64;
    let x1 = tf.time_to_x(t1) as f64;
    let p0 = Point::new(x0 as f32, tf.price_to_y(mean_y + slope * (x0 - mean_x)));
    let p1 = Point::new(x1 as f32, tf.price_to_y(mean_y + slope * (x1 - mean_x)));
    (p0.is_finite() && p1.is_finite()).then_some((p0, p1))
}

fn midpoint(a: Point, b: Point) -> Point {
    Point::new((a.x + b.x) * 0.5, (a.y + b.y) * 0.5)
}

fn pitchfork(
    out: &mut Vec<GeometryPrimitive>,
    tool: DrawingTool,
    points: &[Point],
    plot: Rect,
    pal: &GeometryPalette,
) {
    let [a, b, c] = [points[0], points[1], points[2]];
    let (pivot, rail_a, rail_b) = match tool {
        DrawingTool::Pitchfork => (midpoint(b, c), b, c),
        DrawingTool::SchiffPitchfork => {
            let ab = midpoint(a, b);
            (
                midpoint(ab, c),
                Point::new(ab.x + (c.x - ab.x), ab.y + (c.y - ab.y)),
                c,
            )
        }
        DrawingTool::ModifiedSchiffPitchfork => {
            let ab = midpoint(a, b);
            (midpoint(ab, c), b, c)
        }
        DrawingTool::InsidePitchfork => (midpoint(b, c), midpoint(a, b), midpoint(a, c)),
        _ => (midpoint(b, c), b, c),
    };
    let guide_color = pal.stroke.with_alpha(180);
    if let Some(primitive) = super::styled_line(a, pivot, guide_color, pal.width, pal.line_style) {
        out.push(primitive);
    }
    for through in [rail_a, rail_b] {
        let (start, end) = extend_line(pivot, through, plot, false);
        if let Some(primitive) = line(start, end, pal, pal.width) {
            out.push(primitive);
        }
    }
}
