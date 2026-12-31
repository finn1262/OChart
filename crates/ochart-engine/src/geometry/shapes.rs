//! Geometry for brushes, arrows, geometric shapes, annotations, content cards and icons
//! (P2-14..P2-19). Icons use OChart's own vector primitives, never TradingView assets.

use ochart_core::format::format_price;
use ochart_render::{Point, Rect, TextAlign};

use crate::drawing::{
    Drawing, DrawingTool, ELLIPSE_SEGMENTS, PlotTransform, ellipse_points, text_bounds,
};

use super::{GeometryPalette, GeometryPrimitive, label_box, line, polyline, rect};

pub(super) fn generate(
    drawing: &Drawing,
    points: &[Point],
    tf: &PlotTransform,
    pal: &GeometryPalette,
    out: &mut Vec<GeometryPrimitive>,
) {
    match drawing.tool {
        // Brushes
        DrawingTool::Highlighter => {
            let color = pal.stroke.with_alpha(pal.stroke_alpha);
            if let Some(mut primitive) =
                polyline(points.to_vec(), pal, pal.width.max(6.0), false, None)
            {
                if let GeometryPrimitive::Polyline { color: c, .. } = &mut primitive {
                    *c = color;
                }
                out.push(primitive);
            }
        }

        // Arrows
        DrawingTool::ArrowMarker | DrawingTool::ArrowMarkUp | DrawingTool::ArrowMarkDown => {
            let up = drawing.tool != DrawingTool::ArrowMarkDown;
            let anchor = points[0];
            let stem = 24.0;
            let tip = Point::new(anchor.x, anchor.y + if up { -stem } else { stem });
            let base = anchor;
            if let Some(primitive) = line(base, tip, pal, pal.width) {
                out.push(primitive);
            }
            let direction = if up { -1.0 } else { 1.0 };
            let head = vec![
                tip,
                Point::new(tip.x - 6.0, tip.y - direction * 9.0),
                Point::new(tip.x + 6.0, tip.y - direction * 9.0),
            ];
            if let Some(primitive) = polyline(head, pal, 1.0, true, Some(pal.stroke)) {
                out.push(primitive);
            }
        }
        DrawingTool::Arrow if points.len() >= 2 => {
            let (start, end) = (points[0], points[1]);
            if let Some(primitive) = line(start, end, pal, pal.width) {
                out.push(primitive);
            }
            let dx = end.x - start.x;
            let dy = end.y - start.y;
            let len = (dx * dx + dy * dy).sqrt();
            if len.is_finite() && len > 0.001 {
                let (ux, uy) = (dx / len, dy / len);
                let (px, py) = (-uy, ux);
                let head = vec![
                    end,
                    Point::new(end.x - ux * 12.0 + px * 6.0, end.y - uy * 12.0 + py * 6.0),
                    Point::new(end.x - ux * 12.0 - px * 6.0, end.y - uy * 12.0 - py * 6.0),
                ];
                if let Some(primitive) = polyline(head, pal, 1.0, true, Some(pal.stroke)) {
                    out.push(primitive);
                }
            }
        }

        // Shapes
        DrawingTool::Ellipse if points.len() >= 2 => {
            let outline = ellipse_points(points[0], points[1], ELLIPSE_SEGMENTS);
            if let Some(primitive) = polyline(outline, pal, pal.width, true, Some(pal.fill)) {
                out.push(primitive);
            }
        }
        DrawingTool::RotatedRectangle if points.len() >= 3 => {
            let (center, corner, target) = (points[0], points[1], points[2]);
            let vx = corner.x - center.x;
            let vy = corner.y - center.y;
            let wx = target.x - center.x;
            let wy = target.y - center.y;
            let polygon = vec![
                Point::new(center.x + vx + wx, center.y + vy + wy),
                Point::new(center.x + vx - wx, center.y + vy - wy),
                Point::new(center.x - vx - wx, center.y - vy - wy),
                Point::new(center.x - vx + wx, center.y - vy + wy),
            ];
            if let Some(primitive) = polyline(polygon, pal, pal.width, true, Some(pal.fill)) {
                out.push(primitive);
            }
        }
        DrawingTool::Polyline | DrawingTool::Curve => {
            let curve = if drawing.tool == DrawingTool::Curve {
                catmull_rom(points)
            } else {
                points.to_vec()
            };
            if let Some(primitive) = polyline(curve, pal, pal.width, false, None) {
                out.push(primitive);
            }
        }
        DrawingTool::DoubleCurve => {
            let centerline = catmull_rom(points);
            if let Some(primitive) = polyline(
                offset_polyline(&centerline, 5.0),
                pal,
                pal.width,
                false,
                None,
            ) {
                out.push(primitive);
            }
            if let Some(primitive) = polyline(
                offset_polyline(&centerline, -5.0),
                pal,
                pal.width,
                false,
                None,
            ) {
                out.push(primitive);
            }
        }
        DrawingTool::Triangle if points.len() >= 3 => {
            if let Some(primitive) =
                polyline(points[..3].to_vec(), pal, pal.width, true, Some(pal.fill))
            {
                out.push(primitive);
            }
        }
        DrawingTool::Arc if points.len() >= 3 => {
            let arc = arc_through(points[0], points[1], points[2], 32);
            if let Some(primitive) = polyline(arc, pal, pal.width, false, None) {
                out.push(primitive);
            }
        }

        // Text and notes
        DrawingTool::Note | DrawingTool::Comment | DrawingTool::Post | DrawingTool::Idea => {
            let anchor = points[0];
            let text = drawing
                .text
                .clone()
                .unwrap_or_else(|| default_note_text(drawing.tool));
            let bounds =
                text_bounds(drawing, tf).unwrap_or(Rect::new(anchor.x, anchor.y, 140.0, 40.0));
            if let Some(primitive) = rect(bounds, pal, Some(pal.axis_background), pal.width, 4.0) {
                out.push(primitive);
            }
            if pal.show_labels {
                push_multiline_text(out, bounds, &text, pal);
            }
        }
        DrawingTool::PriceNote | DrawingTool::PriceLabel => {
            let anchor = points[0];
            let price = drawing.anchors[0].price;
            let label = drawing
                .text
                .clone()
                .unwrap_or_else(|| format_price(price, pal.decimals));
            let tag = Rect::new(
                tf.plot.right() - 96.0,
                snap_f32(anchor.y) - 10.0,
                94.0,
                20.0,
            );
            if let Some(primitive) = rect(tag, pal, Some(pal.axis_background), 1.0, 3.0) {
                out.push(primitive);
            }
            if let Some(primitive) = line(
                Point::new(anchor.x, anchor.y),
                Point::new(tag.x, tag.y + 10.0),
                pal,
                1.0,
            ) {
                out.push(primitive);
            }
            out.push(GeometryPrimitive::Text {
                x: tag.x + 4.0,
                y: tag.y + 2.0,
                max_width: Some(tag.w - 8.0),
                text: label,
                style: pal.label.clone(),
                color: pal.label_color,
                align: TextAlign::Right,
                wrap: false,
                ellipsis: true,
            });
        }
        DrawingTool::Pin => {
            let anchor = points[0];
            let top = Point::new(anchor.x, anchor.y - 30.0);
            if let Some(primitive) = line(anchor, top, pal, pal.width) {
                out.push(primitive);
            }
            let head = Rect::new(top.x - 5.0, top.y - 10.0, 10.0, 10.0);
            if let Some(primitive) = rect(head, pal, Some(pal.stroke), 1.0, 5.0) {
                out.push(primitive);
            }
            if pal.show_labels {
                label_box(
                    out,
                    top.x + 8.0,
                    top.y - 12.0,
                    drawing
                        .text
                        .clone()
                        .unwrap_or_else(|| format_price(drawing.anchors[0].price, pal.decimals)),
                    pal,
                    140.0,
                );
            }
        }
        DrawingTool::Table => {
            let anchor = points[0];
            let rows = drawing.param_usize("rows", 3).clamp(1, 12);
            let cols = drawing.param_usize("cols", 2).clamp(1, 6);
            let cell_w = 60.0;
            let cell_h = 18.0;
            let bounds = Rect::new(
                anchor.x,
                anchor.y,
                cols as f32 * cell_w,
                rows as f32 * cell_h,
            );
            if let Some(primitive) = rect(bounds, pal, Some(pal.axis_background), pal.width, 0.0) {
                out.push(primitive);
            }
            for row in 1..rows {
                if let Some(primitive) = line(
                    Point::new(bounds.x, bounds.y + row as f32 * cell_h),
                    Point::new(bounds.right(), bounds.y + row as f32 * cell_h),
                    pal,
                    1.0,
                ) {
                    out.push(primitive);
                }
            }
            for col in 1..cols {
                if let Some(primitive) = line(
                    Point::new(bounds.x + col as f32 * cell_w, bounds.y),
                    Point::new(bounds.x + col as f32 * cell_w, bounds.bottom()),
                    pal,
                    1.0,
                ) {
                    out.push(primitive);
                }
            }
            let cells: Vec<&str> = drawing.text.as_deref().unwrap_or("").split('|').collect();
            for row in 0..rows {
                for col in 0..cols {
                    let text = cells.get(row * cols + col).copied().unwrap_or("");
                    out.push(GeometryPrimitive::Text {
                        x: bounds.x + col as f32 * cell_w + 3.0,
                        y: bounds.y + row as f32 * cell_h + 2.0,
                        max_width: Some(cell_w - 6.0),
                        text: text.to_owned(),
                        style: pal.label.clone(),
                        color: pal.label_color,
                        align: TextAlign::Left,
                        wrap: false,
                        ellipsis: true,
                    });
                }
            }
        }
        DrawingTool::Callout if points.len() >= 2 => {
            let (anchor, box_anchor) = (points[0], points[1]);
            if let Some(primitive) = line(anchor, box_anchor, pal, pal.width) {
                out.push(primitive);
            }
            let text = drawing.text.clone().unwrap_or_else(|| "Callout".to_owned());
            let bounds = Rect::new(box_anchor.x, box_anchor.y, 130.0, 34.0);
            if let Some(primitive) = rect(bounds, pal, Some(pal.axis_background), pal.width, 4.0) {
                out.push(primitive);
            }
            if pal.show_labels {
                push_multiline_text(out, bounds, &text, pal);
            }
        }
        DrawingTool::Signpost => {
            let anchor = points[0];
            let bar = Rect::new(anchor.x - 40.0, anchor.y - 9.0, 80.0, 18.0);
            if let Some(primitive) = rect(bar, pal, Some(pal.fill), pal.width, 0.0) {
                out.push(primitive);
            }
            if let Some(primitive) = line(
                Point::new(anchor.x, anchor.y),
                Point::new(anchor.x + 28.0, anchor.y - 28.0),
                pal,
                pal.width,
            ) {
                out.push(primitive);
            }
            if pal.show_labels {
                label_box(
                    out,
                    anchor.x + 30.0,
                    anchor.y - 38.0,
                    drawing
                        .text
                        .clone()
                        .unwrap_or_else(|| format_price(drawing.anchors[0].price, pal.decimals)),
                    pal,
                    120.0,
                );
            }
        }
        DrawingTool::FlagMark => {
            let anchor = points[0];
            let top = Point::new(anchor.x, anchor.y - 36.0);
            if let Some(primitive) = line(anchor, top, pal, pal.width) {
                out.push(primitive);
            }
            let flag = vec![top, Point::new(top.x + 28.0, top.y + 7.0), top];
            if let Some(primitive) = polyline(flag, pal, 1.0, true, Some(pal.stroke)) {
                out.push(primitive);
            }
            if pal.show_labels {
                label_box(
                    out,
                    top.x + 30.0,
                    top.y - 6.0,
                    drawing.text.clone().unwrap_or_default(),
                    pal,
                    120.0,
                );
            }
        }

        // Content
        DrawingTool::Image => {
            let bounds = text_bounds(drawing, tf).unwrap_or(Rect::new(
                points[0].x,
                points[0].y,
                180.0,
                120.0,
            ));
            if let Some(primitive) = rect(bounds, pal, Some(pal.axis_background), pal.width, 2.0) {
                out.push(primitive);
            }
            let text = drawing.text.clone().unwrap_or_else(|| "Image".to_owned());
            out.push(GeometryPrimitive::Text {
                x: bounds.x + 6.0,
                y: bounds.y + 6.0,
                max_width: Some((bounds.w - 12.0).max(1.0)),
                text,
                style: pal.label.clone(),
                color: pal.label_color,
                align: TextAlign::Left,
                wrap: true,
                ellipsis: true,
            });
        }

        // Icons (OChart-native vector glyph set).
        DrawingTool::Icon => {
            let glyph = drawing
                .text
                .as_deref()
                .unwrap_or("star")
                .to_ascii_lowercase();
            let center = points[0];
            let radius = drawing.param_f64("size", 10.0).clamp(4.0, 40.0) as f32;
            let outline = match glyph.as_str() {
                "diamond" => vec![
                    Point::new(center.x, center.y - radius),
                    Point::new(center.x + radius, center.y),
                    Point::new(center.x, center.y + radius),
                    Point::new(center.x - radius, center.y),
                ],
                "triangle" => vec![
                    Point::new(center.x, center.y - radius),
                    Point::new(center.x + radius, center.y + radius * 0.8),
                    Point::new(center.x - radius, center.y + radius * 0.8),
                ],
                "square" => vec![
                    Point::new(center.x - radius, center.y - radius),
                    Point::new(center.x + radius, center.y - radius),
                    Point::new(center.x + radius, center.y + radius),
                    Point::new(center.x - radius, center.y + radius),
                ],
                "check" => vec![
                    Point::new(center.x - radius, center.y),
                    Point::new(center.x - radius * 0.2, center.y + radius * 0.7),
                    Point::new(center.x + radius, center.y - radius * 0.7),
                ],
                _ => star_points(center, radius, 5),
            };
            if let Some(primitive) = polyline(outline, pal, pal.width, true, Some(pal.fill)) {
                out.push(primitive);
            }
            if pal.show_labels && glyph != "star" {
                label_box(
                    out,
                    center.x + radius + 4.0,
                    center.y - 8.0,
                    glyph,
                    pal,
                    100.0,
                );
            }
        }
        _ => {}
    }
}

fn default_note_text(tool: DrawingTool) -> String {
    match tool {
        DrawingTool::Post => "Post".to_owned(),
        DrawingTool::Idea => "Idea".to_owned(),
        DrawingTool::Comment => "Comment".to_owned(),
        _ => "Note".to_owned(),
    }
}

fn snap_f32(value: f32) -> f32 {
    if value.is_finite() {
        (value * 2.0).round() * 0.5
    } else {
        0.0
    }
}

fn push_multiline_text(
    out: &mut Vec<GeometryPrimitive>,
    bounds: Rect,
    text: &str,
    pal: &GeometryPalette,
) {
    let max_chars =
        (((bounds.w - 8.0).max(12.0) / (pal.label.size_px * 0.6)).floor() as usize).max(4);
    let lines: Vec<String> = text
        .split('\n')
        .map(|line| {
            let chars: Vec<char> = line.chars().collect();
            if chars.len() > max_chars {
                chars[..max_chars].iter().collect()
            } else {
                line.to_owned()
            }
        })
        .collect();
    for (index, line_text) in lines.into_iter().take(8).enumerate() {
        out.push(GeometryPrimitive::Text {
            x: bounds.x + 4.0,
            y: bounds.y + 3.0 + index as f32 * (pal.label.size_px + 3.0),
            max_width: Some((bounds.w - 8.0).max(1.0)),
            text: line_text,
            style: pal.label.clone(),
            color: pal.label_color,
            align: TextAlign::Left,
            wrap: false,
            ellipsis: true,
        });
    }
}

fn catmull_rom(points: &[Point]) -> Vec<Point> {
    if points.len() < 3 {
        return points.to_vec();
    }
    let mut out = Vec::with_capacity(points.len() * 4);
    for window in points.windows(4) {
        let (p0, p1, p2, p3) = (window[0], window[1], window[2], window[3]);
        for step in 0..4 {
            let t = step as f32 / 4.0;
            let t2 = t * t;
            let t3 = t2 * t;
            let x = 0.5
                * ((2.0 * p1.x)
                    + (-p0.x + p2.x) * t
                    + (2.0 * p0.x - 5.0 * p1.x + 4.0 * p2.x - p3.x) * t2
                    + (-p0.x + 3.0 * p1.x - 3.0 * p2.x + p3.x) * t3);
            let y = 0.5
                * ((2.0 * p1.y)
                    + (-p0.y + p2.y) * t
                    + (2.0 * p0.y - 5.0 * p1.y + 4.0 * p2.y - p3.y) * t2
                    + (-p0.y + 3.0 * p1.y - 3.0 * p2.y + p3.y) * t3);
            out.push(Point::new(x, y));
        }
    }
    out.push(*points.last().unwrap_or(&points[0]));
    out
}

fn offset_polyline(points: &[Point], offset: f32) -> Vec<Point> {
    points
        .iter()
        .enumerate()
        .map(|(index, point)| {
            let prev = points[index.saturating_sub(1)];
            let next = points[(index + 1).min(points.len().saturating_sub(1))];
            let dx = next.x - prev.x;
            let dy = next.y - prev.y;
            let len = (dx * dx + dy * dy).sqrt();
            if len.is_finite() && len > 0.001 {
                Point::new(point.x - dy / len * offset, point.y + dx / len * offset)
            } else {
                Point::new(point.x, point.y + offset)
            }
        })
        .collect()
}

fn arc_through(a: Point, b: Point, c: Point, segments: usize) -> Vec<Point> {
    // Quadratic Bezier through the three anchors (b is the control point).
    (0..=segments)
        .map(|index| {
            let t = index as f32 / segments as f32;
            let u = 1.0 - t;
            Point::new(
                u * u * a.x + 2.0 * u * t * b.x + t * t * c.x,
                u * u * a.y + 2.0 * u * t * b.y + t * t * c.y,
            )
        })
        .collect()
}

fn star_points(center: Point, radius: f32, points: usize) -> Vec<Point> {
    (0..points * 2)
        .map(|index| {
            let angle = index as f32 / (points * 2) as f32 * std::f32::consts::TAU
                - std::f32::consts::FRAC_PI_2;
            let r = if index % 2 == 0 {
                radius
            } else {
                radius * 0.45
            };
            Point::new(center.x + r * angle.cos(), center.y + r * angle.sin())
        })
        .collect()
}
