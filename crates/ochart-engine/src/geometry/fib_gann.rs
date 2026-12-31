//! Geometry for Fibonacci and Gann tools (P2-05..P2-06).

use ochart_render::Point;

use crate::drawing::{
    Drawing, DrawingTool, FIBONACCI_LEVELS, PlotTransform, fibonacci_level_label,
};

use super::{
    GeometryPalette, GeometryPrimitive, data_point, hline, label_box, line, polyline,
    rect_from_points, snap_half, vline,
};

const EXTENSION_LEVELS: [f64; 7] = [-0.618, 0.0, 0.382, 0.618, 1.0, 1.618, 2.618];
const TIME_LEVELS: [f64; 7] = [0.382, 0.5, 0.618, 1.0, 1.382, 1.618, 2.0];
const FAN_RATIOS: [f64; 5] = [1.0, 0.75, 0.5, 0.333, 0.25];

pub(super) fn generate(
    drawing: &Drawing,
    points: &[Point],
    tf: &PlotTransform,
    pal: &GeometryPalette,
    out: &mut Vec<GeometryPrimitive>,
) {
    match drawing.tool {
        // Fibonacci
        DrawingTool::TrendBasedFibExtension if points.len() >= 3 => {
            let (p0, p1, p2) = (
                drawing.anchors[0].price,
                drawing.anchors[1].price,
                drawing.anchors[2].price,
            );
            let left = points[0].x.min(points[2].x);
            let right = points[0].x.max(points[2].x).max(left + 1.0);
            for level in param_levels(drawing, "levels", &EXTENSION_LEVELS) {
                let price = p1 + (p2 - p0) * level;
                let Some(y) = finite_y(tf, price) else {
                    continue;
                };
                if let Some(primitive) = super::styled_line(
                    Point::new(left, y),
                    Point::new(right, y),
                    pal.stroke,
                    pal.width,
                    pal.line_style,
                ) {
                    out.push(primitive);
                }
                if pal.show_labels {
                    label_box(
                        out,
                        right + 4.0,
                        y - 10.0,
                        fibonacci_level_label(level),
                        pal,
                        70.0,
                    );
                }
            }
        }
        DrawingTool::FibChannel if points.len() >= 2 => {
            for &level in &FIBONACCI_LEVELS {
                let price = drawing.anchors[0].price
                    + (drawing.anchors[1].price - drawing.anchors[0].price) * level;
                let Some(y) = finite_y(tf, price) else {
                    continue;
                };
                if let Some(primitive) = hline(tf.plot, y, pal, pal.width) {
                    out.push(primitive);
                }
                if pal.show_labels {
                    label_box(
                        out,
                        tf.plot.right() - 76.0,
                        y - 10.0,
                        fibonacci_level_label(level),
                        pal,
                        72.0,
                    );
                }
            }
        }
        DrawingTool::FibTimeZone | DrawingTool::TrendBasedFibTime if points.len() >= 2 => {
            let (t0, t1) = (drawing.anchors[0].time, drawing.anchors[1].time);
            for &level in &TIME_LEVELS {
                let time = (t0 as f64 + (t1 - t0) as f64 * level).round() as i64;
                let x = snap_half(tf.time_to_x(time));
                if let Some(primitive) = vline(tf.plot, x, pal, pal.width) {
                    out.push(primitive);
                }
                if pal.show_labels {
                    label_box(
                        out,
                        x + 3.0,
                        tf.plot.y + 4.0,
                        fibonacci_level_label(level),
                        pal,
                        68.0,
                    );
                }
            }
        }
        DrawingTool::FibSpeedResistanceFan | DrawingTool::FibWedge if points.len() >= 2 => {
            let origin = points[0];
            let dx = points[1].x - origin.x;
            let dy = points[1].y - origin.y;
            let (start_x, end_x) = (tf.plot.x - 20.0, tf.plot.right() + 20.0);
            for &ratio in &FAN_RATIOS {
                let slope = if dx.abs() > 0.001 {
                    dy / dx * ratio as f32
                } else {
                    ratio as f32
                };
                let span = end_x - start_x;
                let p0 = Point::new(start_x, origin.y + slope * (start_x - origin.x));
                let p1 = Point::new(end_x, origin.y + slope * (end_x - origin.x));
                if drawing.tool == DrawingTool::FibWedge {
                    let _ = (span, dx);
                }
                if let Some(primitive) = line(p0, p1, pal, pal.width) {
                    out.push(primitive);
                }
            }
            if pal.show_labels {
                for &ratio in &[0.333, 0.5, 0.618] {
                    let y = origin.y + dy * ratio as f32;
                    label_box(
                        out,
                        points[1].x + 5.0,
                        y - 10.0,
                        fibonacci_level_label(ratio),
                        pal,
                        66.0,
                    );
                }
            }
        }
        DrawingTool::FibCircles if points.len() >= 2 => {
            let rect = rect_from_points(points[0], points[1]);
            let center = Point::new(rect.x + rect.w * 0.5, rect.y + rect.h * 0.5);
            let max_rx = rect.w * 0.5;
            let max_ry = rect.h * 0.5;
            for &level in &[0.236, 0.382, 0.5, 0.618, 0.786, 1.0] {
                let outline =
                    ellipse_outline(center, max_rx * level as f32, max_ry * level as f32, 48);
                if let Some(primitive) = polyline(outline, pal, pal.width, true, None) {
                    out.push(primitive);
                }
                if pal.show_labels {
                    label_box(
                        out,
                        center.x + max_rx * level as f32 + 4.0,
                        center.y - 9.0,
                        fibonacci_level_label(level),
                        pal,
                        64.0,
                    );
                }
            }
        }
        DrawingTool::FibSpiral if points.len() >= 2 => {
            let rect = rect_from_points(points[0], points[1]);
            let center = Point::new(rect.x + rect.w * 0.5, rect.y + rect.h * 0.5);
            let rx = (rect.w * 0.5).max(1.0);
            let ry = (rect.h * 0.5).max(1.0);
            let turns = drawing.param_f64("turns", 3.0).clamp(0.5, 12.0);
            let segments = 128usize;
            let spiral: Vec<Point> = (0..=segments)
                .map(|index| {
                    let fraction = index as f64 / segments as f64;
                    let angle = fraction * turns * std::f64::consts::TAU;
                    let radius = fraction;
                    Point::new(
                        center.x + rx * radius as f32 * angle.cos() as f32,
                        center.y + ry * radius as f32 * angle.sin() as f32,
                    )
                })
                .collect();
            if let Some(primitive) = polyline(spiral, pal, pal.width, false, None) {
                out.push(primitive);
            }
        }
        DrawingTool::FibSpeedResistanceArcs if points.len() >= 2 => {
            let origin = points[0];
            let radius_x = (points[1].x - origin.x).abs().max(1.0);
            let radius_y = (points[1].y - origin.y).abs().max(1.0);
            for &level in &[0.382, 0.5, 0.618, 1.0, 1.618] {
                let arc: Vec<Point> = (0..=32)
                    .map(|index| {
                        let angle = index as f32 / 32.0 * std::f32::consts::FRAC_PI_2;
                        Point::new(
                            origin.x + radius_x * level as f32 * angle.cos(),
                            origin.y + radius_y * level as f32 * angle.sin(),
                        )
                    })
                    .collect();
                if let Some(primitive) = polyline(arc, pal, pal.width, false, None) {
                    out.push(primitive);
                }
                if pal.show_labels {
                    label_box(
                        out,
                        origin.x + radius_x * level as f32,
                        origin.y + radius_y * level as f32,
                        fibonacci_level_label(level),
                        pal,
                        64.0,
                    );
                }
            }
        }
        DrawingTool::Pitchfan if points.len() >= 3 => {
            let [a, b, c] = [points[0], points[1], points[2]];
            let pivot = Point::new((a.x + b.x) * 0.5, (a.y + b.y) * 0.5);
            let (start, end) = super::extend_line(pivot, c, tf.plot, false);
            if let Some(primitive) = line(start, end, pal, pal.width) {
                out.push(primitive);
            }
            for &level in &[0.382, 0.5, 0.618, 0.786] {
                let target = Point::new(
                    a.x + (c.x - a.x) * level as f32,
                    a.y + (c.y - a.y) * level as f32,
                );
                let (s, e) = super::extend_line(pivot, target, tf.plot, false);
                if let Some(primitive) =
                    super::styled_line(s, e, pal.stroke.with_alpha(160), 1.0, pal.line_style)
                {
                    out.push(primitive);
                }
            }
        }

        // Gann
        DrawingTool::GannBox | DrawingTool::GannSquare if points.len() >= 2 => {
            let rect = rect_from_points(points[0], points[1]);
            if drawing.tool == DrawingTool::GannBox && points.len() >= 3 {
                let third = points[2];
                let box_rect = rect_from_points(
                    Point::new(points[0].x.min(third.x), points[0].y.min(third.y)),
                    Point::new(points[0].x.max(third.x), points[0].y.max(third.y)),
                );
                draw_gann_grid(out, box_rect, drawing.param_usize("divisions", 8), pal);
            } else {
                let divisions = drawing.param_usize("divisions", 8);
                draw_gann_grid(out, rect, divisions, pal);
                let diagonal_color = pal.stroke.with_alpha(140);
                for (p, q) in [
                    (
                        Point::new(rect.x, rect.y),
                        Point::new(rect.right(), rect.bottom()),
                    ),
                    (
                        Point::new(rect.right(), rect.y),
                        Point::new(rect.x, rect.bottom()),
                    ),
                ] {
                    if let Some(primitive) =
                        super::styled_line(p, q, diagonal_color, 1.0, pal.line_style)
                    {
                        out.push(primitive);
                    }
                }
            }
        }
        DrawingTool::GannSquareFixed => {
            let origin = points[0];
            let increment = drawing.param_f64("increment", 10.0).abs().max(0.01);
            let side = drawing.param_usize("squares", 5).clamp(1, 24);
            for index in 1..=side {
                let delta = index as f32 * increment as f32;
                let p0 = data_point(
                    tf,
                    drawing.anchors[0].time,
                    drawing.anchors[0].price + delta as f64,
                );
                let p1 = data_point(
                    tf,
                    drawing.anchors[0].time,
                    drawing.anchors[0].price - delta as f64,
                );
                let (Some(p0), Some(p1)) = (p0, p1) else {
                    continue;
                };
                let half_w = (p0.x - origin.x).abs().max(delta);
                let box_rect = rect_from_points(
                    Point::new(origin.x - half_w, p0.y),
                    Point::new(origin.x + half_w, p1.y),
                );
                if let Some(primitive) = super::rect(box_rect, pal, None, 1.0, 0.0) {
                    out.push(primitive);
                }
            }
        }
        DrawingTool::GannFan => {
            let origin = points[0];
            let ratios = [
                (1.0, 1.0),
                (2.0, 1.0),
                (1.0, 2.0),
                (4.0, 1.0),
                (1.0, 4.0),
                (8.0, 1.0),
                (1.0, 8.0),
            ];
            let span = tf.plot.h.max(120.0);
            for (price_part, time_part) in ratios {
                let dx = span * 0.5 * (price_part as f32 / time_part as f32).clamp(0.05, 8.0);
                let dy = span * 0.5 * (time_part as f32 / price_part as f32).clamp(0.05, 8.0);
                for sign in [-1.0f32, 1.0] {
                    let p0 = Point::new(origin.x - dx * sign, origin.y + dy * sign);
                    let p1 = Point::new(origin.x + dx * sign, origin.y - dy * sign);
                    if let Some(primitive) = line(p0, p1, pal, pal.width) {
                        out.push(primitive);
                    }
                    if pal.show_labels {
                        label_box(
                            out,
                            p1.x + 3.0,
                            p1.y - 8.0,
                            format!("{price_part}x{time_part}"),
                            pal,
                            52.0,
                        );
                    }
                }
            }
        }
        _ => {}
    }
}

fn draw_gann_grid(
    out: &mut Vec<GeometryPrimitive>,
    rect: ochart_render::Rect,
    divisions: usize,
    pal: &GeometryPalette,
) {
    if !rect.is_finite_non_empty() {
        return;
    }
    if let Some(primitive) = super::rect(rect, pal, None, pal.width, 0.0) {
        out.push(primitive);
    }
    let divisions = divisions.clamp(2, 32) as f32;
    for index in 1..divisions as usize {
        let fraction = index as f32 / divisions;
        let x = rect.x + rect.w * fraction;
        let y = rect.y + rect.h * fraction;
        if let Some(primitive) = vline(rect, x, pal, 1.0) {
            out.push(primitive);
        }
        if let Some(primitive) = hline(rect, y, pal, 1.0) {
            out.push(primitive);
        }
    }
}

fn ellipse_outline(center: Point, rx: f32, ry: f32, segments: usize) -> Vec<Point> {
    if !center.is_finite() || !rx.is_finite() || !ry.is_finite() || rx <= 0.0 || ry <= 0.0 {
        return Vec::new();
    }
    (0..segments)
        .map(|index| {
            let angle = index as f32 / segments as f32 * std::f32::consts::TAU;
            Point::new(center.x + rx * angle.cos(), center.y + ry * angle.sin())
        })
        .collect()
}

fn finite_y(tf: &PlotTransform, price: f64) -> Option<f32> {
    let y = snap_half(tf.price_to_y(price));
    y.is_finite().then_some(y)
}

fn param_levels(drawing: &Drawing, key: &str, default: &[f64]) -> Vec<f64> {
    super::param_levels(drawing, key, default)
}
