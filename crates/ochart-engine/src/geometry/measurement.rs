//! Geometry for forecasting, volume-based, measurement and options-strategy tools
//! (P2-10..P2-13). Series-derived overlays read only bars at or before their anchor time
//! so no lookahead is introduced.

use ochart_core::format::format_price;
use ochart_render::{Color, Point, Rect};

use crate::drawing::{Drawing, DrawingTool, PlotTransform};
use crate::model::SeriesData;

use super::{
    GeometryPalette, GeometryPrimitive, data_point, hline, label_box, line, polyline, rect,
    rect_from_points, snap_half, vline,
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
        // Forecasting
        DrawingTool::PositionForecast if points.len() >= 3 => {
            let entry = drawing.anchors[0].price;
            let target = drawing.anchors[1].price;
            let stop = drawing.anchors[2].price;
            let left = points[0].x.min(points[1].x).min(points[2].x);
            let right = points[0]
                .x
                .max(points[1].x)
                .max(points[2].x)
                .max(left + 1.0);
            let reward_top = tf.price_to_y(entry.max(target));
            let reward_bottom = tf.price_to_y(entry.min(target));
            let risk_top = tf.price_to_y(entry.max(stop));
            let risk_bottom = tf.price_to_y(entry.min(stop));
            for (top, bottom, color) in [
                (reward_top, reward_bottom, pal.bullish),
                (risk_top, risk_bottom, pal.bearish),
            ] {
                let r = Rect::new(left, top, right - left, (bottom - top).max(0.0));
                if let Some(primitive) = rect(r, pal, Some(color), 0.0, 0.0) {
                    out.push(primitive);
                }
            }
            for price in [entry, target, stop] {
                let y = snap_half(tf.price_to_y(price));
                if let Some(primitive) = super::styled_line(
                    Point::new(left, y),
                    Point::new(right, y),
                    pal.stroke,
                    pal.width,
                    pal.line_style,
                ) {
                    out.push(primitive);
                }
            }
            if pal.show_labels {
                label_box(
                    out,
                    right + 4.0,
                    tf.price_to_y(target) - 10.0,
                    format!("T {}", format_price(target, pal.decimals)),
                    pal,
                    120.0,
                );
                label_box(
                    out,
                    right + 4.0,
                    tf.price_to_y(stop) - 10.0,
                    format!("S {}", format_price(stop, pal.decimals)),
                    pal,
                    120.0,
                );
            }
        }
        DrawingTool::BarsPattern if points.len() >= 3 && series.is_some() => {
            let s = series.expect("checked above");
            let (t0, t1, dest) = (
                drawing.anchors[0].time.min(drawing.anchors[1].time),
                drawing.anchors[0].time.max(drawing.anchors[1].time),
                drawing.anchors[2].time,
            );
            let src: Vec<&ochart_core::ClosedBar> = s
                .bars
                .iter()
                .filter(|bar| bar.time() >= t0 && bar.time() <= t1)
                .collect();
            let shift = dest - t0;
            for bar in src.iter().take(128) {
                let time = bar.time().saturating_add(shift);
                let x = tf.time_to_x(time);
                let (y_high, y_low, y_open, y_close) = (
                    tf.price_to_y(bar.high()),
                    tf.price_to_y(bar.low()),
                    tf.price_to_y(bar.open()),
                    tf.price_to_y(bar.close()),
                );
                let color = if bar.close() >= bar.open() {
                    pal.bullish
                } else {
                    pal.bearish
                };
                let opaque = color.with_alpha(220);
                if let Some(primitive) = super::styled_line(
                    Point::new(x, y_high),
                    Point::new(x, y_low),
                    opaque,
                    1.0,
                    pal.line_style,
                ) {
                    out.push(primitive);
                }
                let body = Rect::new(
                    x - 2.0,
                    y_open.min(y_close),
                    4.0,
                    (y_close - y_open).abs().max(1.0),
                );
                if let Some(mut primitive) = rect(body, pal, Some(opaque), 0.0, 0.0) {
                    if let GeometryPrimitive::Rect { fill, .. } = &mut primitive {
                        *fill = Some(opaque);
                    }
                    out.push(primitive);
                }
            }
        }
        DrawingTool::GhostFeed if points.len() >= 2 && series.is_some() => {
            let s = series.expect("checked above");
            let shift = drawing.anchors[1].price - drawing.anchors[0].price;
            let first_time = drawing.anchors[0].time.min(drawing.anchors[1].time);
            let ghost: Vec<Point> = s
                .bars
                .iter()
                .filter(|bar| bar.time() >= first_time)
                .take(256)
                .filter_map(|bar| data_point(tf, bar.time(), bar.close() + shift))
                .collect();
            if let Some(primitive) = polyline(ghost, pal, pal.width, false, None) {
                out.push(primitive);
            }
        }
        DrawingTool::Sector if points.len() >= 2 => {
            let origin = points[0];
            let span = tf.plot.h.max(100.0);
            for ratio in [0.5, 1.0, 1.5, 2.0] {
                let end = Point::new(origin.x + span * ratio, origin.y - span * ratio);
                if let Some(primitive) = line(origin, end, pal, pal.width) {
                    out.push(primitive);
                }
            }
        }

        // Volume-based
        DrawingTool::AnchoredVwap => {
            if let Some(s) = series {
                let start_time = drawing.anchors[0].time;
                let mut cumulative_pv = 0.0f64;
                let mut cumulative_v = 0.0f64;
                let curve: Vec<Point> = s
                    .bars
                    .iter()
                    .filter(|bar| bar.time() >= start_time)
                    .filter_map(|bar| {
                        let volume = bar.volume();
                        if !volume.is_finite() || volume <= 0.0 {
                            return None;
                        }
                        let typical = (bar.high() + bar.low() + bar.close()) / 3.0;
                        cumulative_pv += typical * volume;
                        cumulative_v += volume;
                        let vwap = cumulative_pv / cumulative_v;
                        data_point(tf, bar.time(), vwap)
                    })
                    .collect();
                if let Some(primitive) = polyline(curve, pal, pal.width, false, None) {
                    out.push(primitive);
                }
            }
        }
        DrawingTool::FixedRangeVolumeProfile | DrawingTool::AnchoredVolumeProfile => {
            if let Some(s) = series {
                let (start_time, end_time) =
                    if drawing.tool == DrawingTool::FixedRangeVolumeProfile && points.len() >= 2 {
                        (
                            drawing.anchors[0].time.min(drawing.anchors[1].time),
                            drawing.anchors[0].time.max(drawing.anchors[1].time),
                        )
                    } else {
                        (drawing.anchors[0].time, i64::MAX)
                    };
                let buckets = drawing.param_usize("rows", 24).clamp(4, 64);
                volume_profile(out, s, tf, start_time, end_time, buckets, points[0].x, pal);
            }
        }

        // Measurers
        DrawingTool::PriceRange if points.len() >= 2 => {
            let y0 = snap_half(points[0].y);
            let y1 = snap_half(points[1].y);
            let band = Rect::new(tf.plot.x, y0.min(y1), tf.plot.w, (y1 - y0).abs());
            if let Some(primitive) = rect(band, pal, Some(pal.fill), 0.0, 0.0) {
                out.push(primitive);
            }
            for y in [y0, y1] {
                if let Some(primitive) = hline(tf.plot, y, pal, pal.width) {
                    out.push(primitive);
                }
            }
            if pal.show_labels {
                let delta = drawing.anchors[1].price - drawing.anchors[0].price;
                let percent = if drawing.anchors[0].price.abs() > f64::EPSILON {
                    delta / drawing.anchors[0].price * 100.0
                } else {
                    0.0
                };
                label_box(
                    out,
                    tf.plot.right() - 150.0,
                    y0.min(y1) - 18.0,
                    format!("{:+.2} ({:+.2}%)", delta, percent),
                    pal,
                    148.0,
                );
            }
        }
        DrawingTool::DateRange if points.len() >= 2 => {
            let x0 = snap_half(points[0].x);
            let x1 = snap_half(points[1].x);
            let band = Rect::new(x0.min(x1), tf.plot.y, (x1 - x0).abs(), tf.plot.h);
            if let Some(primitive) = rect(band, pal, Some(pal.fill), 0.0, 0.0) {
                out.push(primitive);
            }
            for x in [x0, x1] {
                if let Some(primitive) = vline(tf.plot, x, pal, pal.width) {
                    out.push(primitive);
                }
            }
            if pal.show_labels {
                let bars = ((drawing.anchors[1].time - drawing.anchors[0].time) as f64
                    / tf.bar_step_ms.max(1) as f64)
                    .round()
                    .abs() as i64;
                label_box(
                    out,
                    x0.min(x1) + 4.0,
                    tf.plot.bottom() - 24.0,
                    format!("{bars} bars"),
                    pal,
                    90.0,
                );
            }
        }
        DrawingTool::DateAndPriceRange if points.len() >= 2 => {
            let bounds = rect_from_points(points[0], points[1]);
            if let Some(primitive) = rect(bounds, pal, Some(pal.fill), pal.width, 0.0) {
                out.push(primitive);
            }
            if pal.show_labels {
                let delta = drawing.anchors[1].price - drawing.anchors[0].price;
                let bars = ((drawing.anchors[1].time - drawing.anchors[0].time) as f64
                    / tf.bar_step_ms.max(1) as f64)
                    .round()
                    .abs() as i64;
                label_box(
                    out,
                    bounds.x + 4.0,
                    bounds.y + 4.0,
                    format!("{bars} bars · {:+.2}", delta),
                    pal,
                    150.0,
                );
            }
        }

        // Options strategies (payoff diagrams at expiry, OChart-native geometry).
        DrawingTool::LongCall
        | DrawingTool::ShortPut
        | DrawingTool::LongPut
        | DrawingTool::ShortCall => {
            let strike = drawing.param_f64("strike", drawing.anchors[0].price);
            let premium = drawing.param_f64("premium", (drawing.anchors[0].price * 0.02).max(0.01));
            let long = matches!(drawing.tool, DrawingTool::LongCall | DrawingTool::LongPut);
            let call = matches!(drawing.tool, DrawingTool::LongCall | DrawingTool::ShortCall);
            let center_x = points[0].x;
            let span_x = tf.plot.w.max(120.0) * 0.25;
            let intrinsic = |x: f32| -> f32 {
                let strike_price = tf.y_to_price(tf.price_to_y(strike));
                let underlying = strike_price
                    + ((x - center_x) as f64 / span_x.max(1.0) as f64) * premium.max(0.01) * 2.0;
                let payoff = if call {
                    (underlying - strike).max(0.0)
                } else {
                    (strike - underlying).max(0.0)
                };
                tf.price_to_y(
                    strike
                        + if long {
                            payoff - premium
                        } else {
                            premium - payoff
                        },
                )
            };
            let payoff: Vec<Point> = (0..=32)
                .map(|index| {
                    let x = center_x - span_x + (index as f32 / 32.0) * span_x * 2.0;
                    Point::new(
                        x,
                        intrinsic(x).clamp(tf.plot.y - 10.0, tf.plot.bottom() + 10.0),
                    )
                })
                .filter(|p| p.is_finite())
                .collect();
            let zero_y = snap_half(tf.price_to_y(strike + if long { -premium } else { premium }));
            if let Some(primitive) = hline(tf.plot, zero_y, pal, 1.0) {
                out.push(primitive);
            }
            if let Some(primitive) = vline(tf.plot, center_x, pal, 1.0) {
                out.push(primitive);
            }
            if let Some(primitive) = polyline(payoff, pal, pal.width.max(1.5), false, None) {
                out.push(primitive);
            }
            if pal.show_labels {
                label_box(
                    out,
                    center_x + 6.0,
                    zero_y - 20.0,
                    format!(
                        "{} @ {}",
                        drawing.tool.spec().name,
                        format_price(strike, pal.decimals)
                    ),
                    pal,
                    180.0,
                );
            }
        }
        _ => {}
    }
}

#[allow(clippy::too_many_arguments)]
fn volume_profile(
    out: &mut Vec<GeometryPrimitive>,
    series: &SeriesData,
    tf: &PlotTransform,
    start_time: i64,
    end_time: i64,
    buckets: usize,
    anchor_x: f32,
    pal: &GeometryPalette,
) {
    let bars: Vec<&ochart_core::ClosedBar> = series
        .bars
        .iter()
        .filter(|bar| bar.time() >= start_time && bar.time() <= end_time)
        .take(2048)
        .collect();
    if bars.is_empty() {
        return;
    }
    let min_price = bars.iter().map(|b| b.low()).fold(f64::INFINITY, f64::min);
    let max_price = bars
        .iter()
        .map(|b| b.high())
        .fold(f64::NEG_INFINITY, f64::max);
    if !min_price.is_finite() || !max_price.is_finite() || max_price <= min_price {
        return;
    }
    let step = (max_price - min_price) / buckets as f64;
    let mut volumes = vec![0.0f64; buckets];
    for bar in &bars {
        let mid = (bar.high() + bar.low() + bar.close()) / 3.0;
        let index = ((mid - min_price) / step) as usize;
        if let Some(slot) = volumes.get_mut(index.min(buckets - 1)) {
            *slot += bar.volume();
        }
    }
    let max_volume = volumes.iter().copied().fold(0.0f64, f64::max);
    if !max_volume.is_finite() || max_volume <= 0.0 {
        return;
    }
    let width = tf.plot.w.max(40.0) * 0.18;
    let x = (anchor_x - width * 0.5).clamp(tf.plot.x, (tf.plot.right() - width).max(tf.plot.x));
    let bar_height = (tf.plot.h / buckets as f32).max(1.0);
    for (index, volume) in volumes.iter().enumerate() {
        if *volume <= 0.0 {
            continue;
        }
        let price = min_price + (index as f64 + 0.5) * step;
        let y = tf.price_to_y(price) - bar_height * 0.5;
        let w = width * (*volume / max_volume) as f32;
        let r = Rect::new(x, y, w.max(1.0), bar_height.max(1.0));
        if let Some(mut primitive) = rect(
            r,
            pal,
            Some(pal.bullish.with_alpha(pal.fill_alpha.max(80))),
            0.0,
            0.0,
        ) {
            if let GeometryPrimitive::Rect { fill, .. } = &mut primitive {
                *fill = Some(Color::rgba(80, 180, 255, pal.fill_alpha.max(80)));
            }
            out.push(primitive);
        }
    }
}
