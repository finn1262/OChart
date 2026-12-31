//! Geometry for chart patterns, Elliott waves and cycle tools (P2-07..P2-09).

use ochart_render::Point;

use crate::drawing::{Drawing, DrawingTool, PlotTransform};

use super::{GeometryPalette, GeometryPrimitive, hline, label_box, line, polyline, vline};

pub(super) fn generate(
    drawing: &Drawing,
    points: &[Point],
    tf: &PlotTransform,
    pal: &GeometryPalette,
    out: &mut Vec<GeometryPrimitive>,
) {
    match drawing.tool {
        DrawingTool::XABCDPattern
        | DrawingTool::CypherPattern
        | DrawingTool::ABCDPattern
        | DrawingTool::ThreeDrivesPattern => harmonic_pattern(drawing, points, tf, pal, out),
        DrawingTool::HeadAndShoulders if points.len() >= 5 => {
            if let Some(primitive) = polyline(points.to_vec(), pal, pal.width, false, None) {
                out.push(primitive);
            }
            let neckline = (drawing.anchors[1].price + drawing.anchors[3].price) * 0.5;
            let y = super::snap_half(tf.price_to_y(neckline));
            if let Some(primitive) = hline(tf.plot, y, pal, pal.width) {
                out.push(primitive);
            }
            if pal.show_labels {
                label_box(
                    out,
                    points[0].x,
                    points[0].y - 20.0,
                    "L shoulder",
                    pal,
                    90.0,
                );
                label_box(out, points[2].x, points[2].y - 20.0, "Head", pal, 60.0);
                label_box(
                    out,
                    points[4].x,
                    points[4].y - 20.0,
                    "R shoulder",
                    pal,
                    90.0,
                );
            }
        }
        DrawingTool::TrianglePattern if points.len() >= 3 => {
            if let Some(primitive) = polyline(points.to_vec(), pal, pal.width, true, Some(pal.fill))
            {
                out.push(primitive);
            }
            let (first, last) = (points[0], points[points.len() - 1]);
            let (start, end) = super::extend_line(first, last, tf.plot, true);
            if let Some(primitive) = line(start, end, pal, pal.width) {
                out.push(primitive);
            }
        }
        DrawingTool::ElliottImpulse
        | DrawingTool::ElliottCorrection
        | DrawingTool::ElliottTriangle
        | DrawingTool::ElliottDoubleCombo
        | DrawingTool::ElliottTripleCombo => {
            if let Some(primitive) = polyline(points.to_vec(), pal, pal.width, false, None) {
                out.push(primitive);
            }
            if pal.show_labels {
                let labels: &[&str] = match drawing.tool {
                    DrawingTool::ElliottImpulse => &["1", "2", "3", "4", "5"],
                    DrawingTool::ElliottCorrection => &["A", "B", "C"],
                    DrawingTool::ElliottTriangle => &["A", "B", "C", "D", "E"],
                    DrawingTool::ElliottDoubleCombo => &["W", "X", "Y"],
                    DrawingTool::ElliottTripleCombo => &["W", "X", "Y", "X", "Z"],
                    _ => &[],
                };
                for (point, label) in points.iter().zip(labels.iter()) {
                    label_box(
                        out,
                        point.x + 5.0,
                        point.y - 16.0,
                        (*label).to_owned(),
                        pal,
                        36.0,
                    );
                }
            }
        }
        DrawingTool::CyclicLines if points.len() >= 2 => {
            let period_bars = ((drawing.anchors[1].time - drawing.anchors[0].time) as f64
                / tf.bar_step_ms.max(1) as f64)
                .round()
                .abs()
                .max(1.0) as i64;
            let start_index = tf.time_to_index(drawing.anchors[0].time);
            let left_index = tf.x_to_index(tf.plot.x).floor();
            let right_index = tf.x_to_index(tf.plot.right()).ceil();
            let first = start_index
                + ((left_index - start_index) / period_bars as f32).ceil() * period_bars as f32;
            let mut index = first;
            let mut guard = 0;
            while index <= right_index && guard < 256 {
                guard += 1;
                let x = super::snap_half(tf.index_to_x(index));
                if let Some(primitive) = vline(tf.plot, x, pal, pal.width) {
                    out.push(primitive);
                }
                index += period_bars as f32;
            }
        }
        DrawingTool::TimeCycles => {
            let periods: Vec<f64> = drawing
                .param("periods")
                .map(|raw| {
                    raw.split(',')
                        .filter_map(|part| part.trim().parse::<f64>().ok())
                        .filter(|v| v.is_finite() && *v >= 1.0)
                        .collect()
                })
                .filter(|v: &Vec<f64>| !v.is_empty())
                .unwrap_or_else(|| vec![13.0, 21.0, 34.0, 55.0]);
            let origin = points[0];
            for period in periods {
                let x = origin.x + period as f32 * tf.time.safe_bar_width();
                if let Some(primitive) = vline(tf.plot, super::snap_half(x), pal, pal.width) {
                    out.push(primitive);
                }
                if pal.show_labels {
                    label_box(
                        out,
                        x + 3.0,
                        tf.plot.y + 4.0,
                        format!("{period:.0}"),
                        pal,
                        44.0,
                    );
                }
            }
        }
        DrawingTool::SineLine if points.len() >= 2 => {
            let (t0, t1) = (drawing.anchors[0].time, drawing.anchors[1].time);
            let amplitude = (drawing.anchors[1].price - drawing.anchors[0].price).abs();
            let cycles = drawing.param_f64("cycles", 2.0).abs().max(0.1);
            let base_price = drawing.anchors[0].price;
            let curve: Vec<Point> = (0..=96)
                .filter_map(|index| {
                    let fraction = index as f64 / 96.0;
                    let time = (t0 as f64 + (t1 - t0) as f64 * fraction).round() as i64;
                    let price =
                        base_price + amplitude * (fraction * cycles * std::f64::consts::TAU).sin();
                    super::data_point(tf, time, price)
                })
                .collect();
            if let Some(primitive) = polyline(curve, pal, pal.width, false, None) {
                out.push(primitive);
            }
        }
        _ => {}
    }
}

fn harmonic_pattern(
    drawing: &Drawing,
    points: &[Point],
    tf: &PlotTransform,
    pal: &GeometryPalette,
    out: &mut Vec<GeometryPrimitive>,
) {
    if points.len() < 4 {
        return;
    }
    let labels: &[&str] = match drawing.tool {
        DrawingTool::ABCDPattern => &["A", "B", "C", "D"],
        DrawingTool::XABCDPattern | DrawingTool::CypherPattern => &["X", "A", "B", "C", "D"],
        DrawingTool::ThreeDrivesPattern => &["1", "2", "3", "4", "5", "6"],
        _ => &[],
    };
    if let Some(primitive) = polyline(points.to_vec(), pal, pal.width, false, None) {
        out.push(primitive);
    }
    if pal.show_labels {
        for (point, label) in points.iter().zip(labels.iter()) {
            label_box(
                out,
                point.x + 4.0,
                point.y - 16.0,
                (*label).to_owned(),
                pal,
                36.0,
            );
        }
    }
    let (x_price, a_price) = (drawing.anchors[0].price, drawing.anchors[1].price);
    let guide_color = pal.stroke.with_alpha(140);
    let guide_levels: &[f64] = match drawing.tool {
        DrawingTool::CypherPattern => &[0.382, 0.618, 0.786, 1.272, 1.414],
        DrawingTool::XABCDPattern => &[0.382, 0.618, 0.786, 1.272, 1.618],
        _ => &[0.382, 0.618, 1.272],
    };
    let left = points[0].x.min(points[points.len() - 1].x);
    let right = points[0].x.max(points[points.len() - 1].x).max(left + 1.0);
    for &level in guide_levels {
        let price = x_price + (a_price - x_price) * level;
        let y = super::snap_half(tf.price_to_y(price));
        if !y.is_finite() {
            continue;
        }
        if let Some(primitive) = super::styled_line(
            Point::new(left, y),
            Point::new(right, y),
            guide_color,
            1.0,
            pal.line_style,
        ) {
            out.push(primitive);
        }
    }
}
