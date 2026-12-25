//! Pure triangle tessellation for display-list primitives.
//!
//! Every function appends solid-color triangle-list vertices to a caller-owned buffer and skips
//! degenerate or non-finite input. Colors never affect geometry, so a zero-alpha color still
//! produces vertices (the rasterizer and GPU discard nothing visually).

use std::f64::consts::PI;

use ochart_gfx::Vertex;

use crate::color::Color;
use crate::display_list::{Border, Stroke};
use crate::geometry::{Point, Rect};

/// Maximum quarter-circle segments used to approximate a rounded corner.
const MAX_ARC_SEGMENTS: usize = 24;
/// Radius scale factor that converts pixels to quarter-circle segment count.
const ARC_SEGMENTS_PER_PIXEL: f32 = 0.75;

fn color_quad(color: Color) -> [f32; 4] {
    color.to_f32()
}

fn solid(x: f32, y: f32, color: [f32; 4]) -> Vertex {
    Vertex {
        x,
        y,
        u: 0.0,
        v: 0.0,
        color,
    }
}

fn push_triangle(out: &mut Vec<Vertex>, a: Point, b: Point, c: Point, color: [f32; 4]) {
    out.push(solid(a.x, a.y, color));
    out.push(solid(b.x, b.y, color));
    out.push(solid(c.x, c.y, color));
}

fn push_quad(out: &mut Vec<Vertex>, a: Point, b: Point, c: Point, d: Point, color: [f32; 4]) {
    push_triangle(out, a, b, c, color);
    push_triangle(out, a, c, d, color);
}

/// Emits an axis-aligned rectangle as two triangles.
pub(crate) fn push_rect(out: &mut Vec<Vertex>, rect: &Rect, color: Color) {
    if !rect.is_finite_non_empty() {
        return;
    }
    let color = color_quad(color);
    let left = rect.x;
    let top = rect.y;
    let right = rect.right();
    let bottom = rect.bottom();
    push_quad(
        out,
        Point::new(left, top),
        Point::new(right, top),
        Point::new(right, bottom),
        Point::new(left, bottom),
        color,
    );
}

fn sanitize_radius(radius: f32, rect: &Rect) -> f32 {
    if !radius.is_finite() || radius <= 0.0 {
        return 0.0;
    }
    radius.min(rect.w.min(rect.h) * 0.5)
}

fn arc_segments(radius: f32) -> usize {
    let segments = (radius * ARC_SEGMENTS_PER_PIXEL).ceil();
    if !segments.is_finite() || segments <= 1.0 {
        2
    } else {
        (segments as usize).clamp(2, MAX_ARC_SEGMENTS)
    }
}

/// Builds the clockwise perimeter of a rounded rectangle, starting with the top-right corner arc.
fn rounded_perimeter(rect: &Rect, radius: f32, segments: usize) -> Vec<Point> {
    let left = rect.x;
    let top = rect.y;
    let right = rect.right();
    let bottom = rect.bottom();
    let mut points = Vec::with_capacity(4 * (segments + 1));
    // Four quarter arcs in clockwise screen order: top-right, bottom-right, bottom-left,
    // top-left. Consecutive arc endpoints are connected by straight edges implicitly.
    let corners = [
        (right - radius, top + radius, -PI * 0.5),
        (right - radius, bottom - radius, 0.0),
        (left + radius, bottom - radius, PI * 0.5),
        (left + radius, top + radius, PI),
    ];
    for (center_x, center_y, start) in corners {
        for step in 0..=segments {
            let fraction = step as f64 / segments as f64;
            let angle = start + PI * 0.5 * fraction;
            points.push(Point::new(
                (center_x as f64 + radius as f64 * angle.cos()) as f32,
                (center_y as f64 + radius as f64 * angle.sin()) as f32,
            ));
        }
    }
    points
}

fn push_convex_fan(out: &mut Vec<Vertex>, perimeter: &[Point], color: [f32; 4]) {
    if perimeter.len() < 3 {
        return;
    }
    let center_x = (perimeter.iter().map(|point| point.x).sum::<f32>()) / perimeter.len() as f32;
    let center_y = (perimeter.iter().map(|point| point.y).sum::<f32>()) / perimeter.len() as f32;
    let center = Point::new(center_x, center_y);
    for index in 0..perimeter.len() {
        let next = (index + 1) % perimeter.len();
        push_triangle(out, center, perimeter[index], perimeter[next], color);
    }
}

fn push_rounded_fill(out: &mut Vec<Vertex>, rect: &Rect, radius: f32, color: Color) {
    let segments = arc_segments(radius);
    let perimeter = rounded_perimeter(rect, radius, segments);
    push_convex_fan(out, &perimeter, color_quad(color));
}

fn push_rounded_border(out: &mut Vec<Vertex>, rect: &Rect, radius: f32, width: f32, color: Color) {
    let inner_radius = radius - width;
    if inner_radius <= 0.0 {
        // The border fills the whole rounded rectangle.
        push_rounded_fill(out, rect, radius, color);
        return;
    }
    let color = color_quad(color);
    let segments = arc_segments(radius);
    let outer = rounded_perimeter(rect, radius, segments);
    let inset = Rect::new(
        rect.x + width,
        rect.y + width,
        rect.w - 2.0 * width,
        rect.h - 2.0 * width,
    );
    let inner = rounded_perimeter(&inset, inner_radius, segments);
    for index in 0..outer.len() {
        let next = (index + 1) % outer.len();
        push_quad(
            out,
            outer[index],
            outer[next],
            inner[next],
            inner[index],
            color,
        );
    }
}

fn push_sharp_border(out: &mut Vec<Vertex>, rect: &Rect, width: f32, color: Color) {
    let half_min = rect.w.min(rect.h) * 0.5;
    let width = width.min(half_min);
    let remaining = rect.h - 2.0 * width;
    if remaining > 0.0 {
        // Top and bottom strips span the full width so corners are covered once.
        push_rect(out, &Rect::new(rect.x, rect.y, rect.w, width), color);
        push_rect(
            out,
            &Rect::new(rect.x, rect.bottom() - width, rect.w, width),
            color,
        );
        // Left and right strips fill the middle band without overlapping the strips above.
        push_rect(
            out,
            &Rect::new(rect.x, rect.y + width, width, remaining),
            color,
        );
        push_rect(
            out,
            &Rect::new(rect.right() - width, rect.y + width, width, remaining),
            color,
        );
    } else {
        push_rect(out, rect, color);
    }
}

/// Tessellates a display-list rectangle (sharp or rounded, fill and/or inset border).
pub(crate) fn push_rect_item(
    out: &mut Vec<Vertex>,
    rect: &Rect,
    radius: f32,
    fill: Option<Color>,
    border: Option<Border>,
) {
    if !rect.is_finite_non_empty() {
        return;
    }
    let radius = sanitize_radius(radius, rect);
    if let Some(fill) = fill {
        if radius > 0.0 {
            push_rounded_fill(out, rect, radius, fill);
        } else {
            push_rect(out, rect, fill);
        }
    }
    if let Some(border) = border
        && border.width.is_finite()
        && border.width > 0.0
    {
        if radius > 0.0 {
            push_rounded_border(out, rect, radius, border.width, border.color);
        } else {
            push_sharp_border(out, rect, border.width, border.color);
        }
    }
}

/// Appends a straight line segment widened into a butt-capped quad.
pub(crate) fn push_line(out: &mut Vec<Vertex>, from: Point, to: Point, color: Color, width: f32) {
    if !from.is_finite() || !to.is_finite() || !width.is_finite() || width <= 0.0 {
        return;
    }
    let dx = f64::from(to.x) - f64::from(from.x);
    let dy = f64::from(to.y) - f64::from(from.y);
    let length = (dx * dx + dy * dy).sqrt();
    if !length.is_finite() || length <= 0.0 {
        return;
    }
    let half = f64::from(width) * 0.5;
    let nx = (-dy / length * half) as f32;
    let ny = (dx / length * half) as f32;
    let color = color_quad(color);
    push_quad(
        out,
        Point::new(from.x + nx, from.y + ny),
        Point::new(from.x - nx, from.y - ny),
        Point::new(to.x - nx, to.y - ny),
        Point::new(to.x + nx, to.y + ny),
        color,
    );
}

/// Appends each segment of a polyline as an independent quad with butt joints.
pub(crate) fn push_polyline(
    out: &mut Vec<Vertex>,
    points: &[Point],
    color: Color,
    width: f32,
    closed: bool,
) {
    if points.len() < 2 || !width.is_finite() || width <= 0.0 {
        return;
    }
    for pair in points.windows(2) {
        push_line(out, pair[0], pair[1], color, width);
    }
    if closed && points.len() > 2 {
        push_line(out, points[points.len() - 1], points[0], color, width);
    }
}

fn edge(a: Point, b: Point, c: Point) -> f64 {
    let ax = f64::from(a.x);
    let ay = f64::from(a.y);
    let bx = f64::from(b.x);
    let by = f64::from(b.y);
    let cx = f64::from(c.x);
    let cy = f64::from(c.y);
    (bx - ax) * (cy - ay) - (by - ay) * (cx - ax)
}

fn point_strictly_inside(a: Point, b: Point, c: Point, p: Point, orientation: f64) -> bool {
    let area = edge(a, b, c);
    if area == 0.0 {
        return false;
    }
    let e0 = edge(a, b, p) * orientation;
    let e1 = edge(b, c, p) * orientation;
    let e2 = edge(c, a, p) * orientation;
    e0 > 0.0 && e1 > 0.0 && e2 > 0.0
}

fn normalize_polygon(points: &[Point]) -> Vec<Point> {
    let mut polygon: Vec<Point> = Vec::with_capacity(points.len());
    for &point in points {
        if !point.is_finite() {
            return Vec::new();
        }
        if polygon.last() != Some(&point) {
            polygon.push(point);
        }
    }
    if polygon.len() > 1 && polygon.first() == polygon.last() {
        polygon.pop();
    }
    polygon
}

fn signed_area2(polygon: &[Point]) -> f64 {
    let count = polygon.len();
    let mut sum = 0.0;
    for index in 0..count {
        let a = polygon[index];
        let b = polygon[(index + 1) % count];
        sum += f64::from(a.x) * f64::from(b.y) - f64::from(b.x) * f64::from(a.y);
    }
    sum
}

/// Triangulates a simple polygon with ear clipping and appends solid fill triangles.
///
/// Degenerate or self-intersecting polygons never loop forever: when no ear can be clipped the
/// remaining vertices are fanned deterministically from the first remaining vertex.
pub(crate) fn push_polygon_fill(out: &mut Vec<Vertex>, points: &[Point], color: Color) {
    let polygon = normalize_polygon(points);
    if polygon.len() < 3 {
        return;
    }
    let area2 = signed_area2(&polygon);
    if !area2.is_finite() || area2 == 0.0 {
        return;
    }
    let orientation = if area2 > 0.0 { 1.0 } else { -1.0 };
    let fill_color = color_quad(color);
    let mut indices: Vec<usize> = (0..polygon.len()).collect();
    let mut guard = 0usize;
    let max_guard = polygon
        .len()
        .saturating_mul(polygon.len())
        .saturating_add(8);

    while indices.len() > 3 && guard < max_guard {
        guard += 1;
        let count = indices.len();
        let mut clipped = false;
        for position in 0..count {
            let prev_index = indices[(position + count - 1) % count];
            let curr_index = indices[position];
            let next_index = indices[(position + 1) % count];
            let prev = polygon[prev_index];
            let curr = polygon[curr_index];
            let next = polygon[next_index];
            let cross = edge(prev, curr, next);
            if cross * orientation < 0.0 {
                continue;
            }
            let mut contains_other = false;
            for &candidate in &indices {
                if candidate == prev_index || candidate == curr_index || candidate == next_index {
                    continue;
                }
                if point_strictly_inside(prev, curr, next, polygon[candidate], orientation) {
                    contains_other = true;
                    break;
                }
            }
            if contains_other {
                continue;
            }
            push_triangle(out, prev, curr, next, fill_color);
            indices.remove(position);
            clipped = true;
            break;
        }
        if !clipped {
            break;
        }
    }

    if indices.len() == 3 {
        push_triangle(
            out,
            polygon[indices[0]],
            polygon[indices[1]],
            polygon[indices[2]],
            fill_color,
        );
    } else if indices.len() > 3 {
        let first = polygon[indices[0]];
        for window in indices[1..].windows(2) {
            push_triangle(
                out,
                first,
                polygon[window[0]],
                polygon[window[1]],
                fill_color,
            );
        }
    }
}

/// Tessellates a display-list polygon (fill and/or closed stroke).
pub(crate) fn push_polygon_item(
    out: &mut Vec<Vertex>,
    points: &[Point],
    fill: Option<Color>,
    stroke: Option<Stroke>,
) {
    if let Some(fill) = fill {
        push_polygon_fill(out, points, fill);
    }
    if let Some(stroke) = stroke
        && stroke.width.is_finite()
        && stroke.width > 0.0
    {
        push_polyline(out, points, stroke.color, stroke.width, true);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn assert_all_finite(vertices: &[Vertex]) {
        assert_eq!(vertices.len() % 3, 0, "triangle list must be complete");
        for vertex in vertices {
            assert!(vertex.x.is_finite() && vertex.y.is_finite());
            assert!(vertex.u == 0.0 && vertex.v == 0.0);
        }
    }

    fn triangle_area_sum(vertices: &[Vertex]) -> f64 {
        vertices
            .as_chunks::<3>()
            .0
            .iter()
            .map(|triangle| {
                edge(
                    Point::new(triangle[0].x, triangle[0].y),
                    Point::new(triangle[1].x, triangle[1].y),
                    Point::new(triangle[2].x, triangle[2].y),
                )
                .abs()
                    * 0.5
            })
            .sum()
    }

    #[test]
    fn solid_rect_is_two_triangles() {
        let mut vertices = Vec::new();
        push_rect(
            &mut vertices,
            &Rect::new(10.0, 20.0, 30.0, 40.0),
            Color::WHITE,
        );
        assert_eq!(vertices.len(), 6);
        assert_all_finite(&vertices);
        assert_eq!(triangle_area_sum(&vertices), 1200.0);
        assert!(
            vertices
                .iter()
                .all(|vertex| vertex.color == [1.0, 1.0, 1.0, 1.0])
        );
    }

    #[test]
    fn degenerate_rects_and_lines_emit_nothing() {
        let mut vertices = Vec::new();
        push_rect(&mut vertices, &Rect::new(0.0, 0.0, 0.0, 10.0), Color::WHITE);
        push_rect(
            &mut vertices,
            &Rect::new(0.0, 0.0, 10.0, -1.0),
            Color::WHITE,
        );
        push_rect(
            &mut vertices,
            &Rect::new(f32::NAN, 0.0, 10.0, 10.0),
            Color::WHITE,
        );
        push_line(
            &mut vertices,
            Point::new(1.0, 1.0),
            Point::new(1.0, 1.0),
            Color::WHITE,
            2.0,
        );
        push_line(
            &mut vertices,
            Point::new(0.0, 0.0),
            Point::new(5.0, 0.0),
            Color::WHITE,
            0.0,
        );
        push_line(
            &mut vertices,
            Point::new(f32::NAN, 0.0),
            Point::new(5.0, 0.0),
            Color::WHITE,
            1.0,
        );
        assert!(vertices.is_empty());
    }

    #[test]
    fn line_widens_to_a_quad_with_requested_width() {
        let mut vertices = Vec::new();
        push_line(
            &mut vertices,
            Point::new(0.0, 0.0),
            Point::new(10.0, 0.0),
            Color::WHITE,
            4.0,
        );
        assert_eq!(vertices.len(), 6);
        assert_all_finite(&vertices);
        // A horizontal 10x4 quad has area 40.
        assert!((triangle_area_sum(&vertices) - 40.0).abs() < 1e-6);
        assert_eq!(vertices[0].y, 2.0);
        assert_eq!(vertices[1].y, -2.0);
    }

    #[test]
    fn rounded_rect_fill_and_border_are_complete_triangles() {
        let rect = Rect::new(0.0, 0.0, 40.0, 30.0);
        let mut fill = Vec::new();
        push_rect_item(&mut fill, &rect, 10.0, Some(Color::WHITE), None);
        assert!(fill.len() >= 6 * 3);
        assert_eq!(fill.len() % 6, 0);
        assert_all_finite(&fill);
        // The fan slightly underestimates the true rounded area but stays close.
        let area = triangle_area_sum(&fill);
        assert!(area > 1050.0 && area < 1200.0, "rounded area {area}");

        let mut border = Vec::new();
        push_rect_item(
            &mut border,
            &rect,
            10.0,
            None,
            Some(Border::new(2.0, Color::WHITE)),
        );
        assert!(!border.is_empty());
        assert!(border.len().is_multiple_of(6));
        assert_all_finite(&border);
        // Ring area is far smaller than the full rectangle: the center is hollow.
        let ring_area = triangle_area_sum(&border);
        assert!(
            ring_area > 100.0 && ring_area < 400.0,
            "ring area {ring_area}"
        );
    }

    #[test]
    fn rounded_border_wider_than_radius_fills_shape() {
        let rect = Rect::new(0.0, 0.0, 20.0, 20.0);
        let mut vertices = Vec::new();
        push_rect_item(
            &mut vertices,
            &rect,
            4.0,
            None,
            Some(Border::new(10.0, Color::WHITE)),
        );
        assert!(triangle_area_sum(&vertices) > 300.0);
        assert_all_finite(&vertices);
    }

    #[test]
    fn sharp_border_emits_four_strips_without_overlap() {
        let rect = Rect::new(0.0, 0.0, 20.0, 10.0);
        let mut vertices = Vec::new();
        push_rect_item(
            &mut vertices,
            &rect,
            -5.0,
            None,
            Some(Border::new(2.0, Color::WHITE)),
        );
        // Four strips, six vertices each.
        assert_eq!(vertices.len(), 24);
        // Top/bottom strips are 20x2 each; left/right are 2x6 each.
        let area = triangle_area_sum(&vertices);
        assert!(
            (area - (2.0 * 40.0 + 2.0 * 12.0)).abs() < 1e-4,
            "area {area}"
        );

        // Very thick border collapses into a full rect fill.
        let mut thick = Vec::new();
        push_rect_item(
            &mut thick,
            &rect,
            0.0,
            None,
            Some(Border::new(50.0, Color::WHITE)),
        );
        assert!((triangle_area_sum(&thick) - 200.0).abs() < 1e-4);
    }

    #[test]
    fn rect_fill_is_drawn_before_border() {
        let rect = Rect::new(0.0, 0.0, 20.0, 20.0);
        let mut vertices = Vec::new();
        push_rect_item(
            &mut vertices,
            &rect,
            0.0,
            Some(Color::rgb(255, 0, 0)),
            Some(Border::new(1.0, Color::rgb(0, 0, 255))),
        );
        assert_eq!(vertices[0].color, Color::rgb(255, 0, 0).to_f32());
        assert_eq!(vertices[6].color, Color::rgb(0, 0, 255).to_f32());
    }

    #[test]
    fn radius_outside_range_is_clamped() {
        let rect = Rect::new(0.0, 0.0, 40.0, 40.0);
        let mut huge = Vec::new();
        push_rect_item(&mut huge, &rect, 1000.0, Some(Color::WHITE), None);
        let mut half = Vec::new();
        push_rect_item(&mut half, &rect, 20.0, Some(Color::WHITE), None);
        assert_eq!(huge, half);
        let mut non_finite = Vec::new();
        push_rect_item(&mut non_finite, &rect, f32::NAN, Some(Color::WHITE), None);
        assert_eq!(non_finite.len(), 6);
    }

    #[test]
    fn polyline_emits_one_quad_per_segment_and_honors_closed() {
        let points = vec![
            Point::new(0.0, 0.0),
            Point::new(10.0, 0.0),
            Point::new(10.0, 10.0),
        ];
        let mut open = Vec::new();
        push_polyline(&mut open, &points, Color::WHITE, 2.0, false);
        assert_eq!(open.len(), 12);
        let mut closed = Vec::new();
        push_polyline(&mut closed, &points, Color::WHITE, 2.0, true);
        assert_eq!(closed.len(), 18);
        let mut two_closed = Vec::new();
        push_polyline(&mut two_closed, &points[..2], Color::WHITE, 2.0, true);
        assert_eq!(
            two_closed.len(),
            6,
            "two-point closed polyline must not double-draw"
        );

        let mut single = Vec::new();
        push_polyline(&mut single, &points[..1], Color::WHITE, 2.0, true);
        assert!(single.is_empty());
    }

    #[test]
    fn convex_polygon_area_matches_triangulation() {
        let square = vec![
            Point::new(0.0, 0.0),
            Point::new(10.0, 0.0),
            Point::new(10.0, 10.0),
            Point::new(0.0, 10.0),
        ];
        let mut vertices = Vec::new();
        push_polygon_fill(&mut vertices, &square, Color::WHITE);
        assert_eq!(vertices.len(), 6);
        assert_all_finite(&vertices);
        assert!((triangle_area_sum(&vertices) - 100.0).abs() < 1e-4);
    }

    #[test]
    fn concave_polygon_preserves_area() {
        // U-shaped polygon (clockwise in screen coordinates).
        let shape = vec![
            Point::new(0.0, 0.0),
            Point::new(30.0, 0.0),
            Point::new(30.0, 30.0),
            Point::new(20.0, 30.0),
            Point::new(20.0, 10.0),
            Point::new(10.0, 10.0),
            Point::new(10.0, 30.0),
            Point::new(0.0, 30.0),
        ];
        // True area: 30*30 minus the 10x20 notch = 700.
        let mut vertices = Vec::new();
        push_polygon_fill(&mut vertices, &shape, Color::WHITE);
        assert!(!vertices.is_empty());
        assert_all_finite(&vertices);
        let area = triangle_area_sum(&vertices);
        assert!((area - 700.0).abs() < 1e-3, "concave area {area}");
    }

    #[test]
    fn concave_polygon_with_reversed_winding_also_works() {
        let mut shape = vec![
            Point::new(0.0, 0.0),
            Point::new(30.0, 0.0),
            Point::new(30.0, 30.0),
            Point::new(20.0, 30.0),
            Point::new(20.0, 10.0),
            Point::new(10.0, 10.0),
            Point::new(10.0, 30.0),
            Point::new(0.0, 30.0),
        ];
        shape.reverse();
        let mut vertices = Vec::new();
        push_polygon_fill(&mut vertices, &shape, Color::WHITE);
        let area = triangle_area_sum(&vertices);
        assert!((area - 700.0).abs() < 1e-3, "reversed area {area}");
    }

    #[test]
    fn degenerate_and_self_intersecting_polygons_terminate_safely() {
        let mut vertices = Vec::new();
        // Collinear points.
        push_polygon_fill(
            &mut vertices,
            &[
                Point::new(0.0, 0.0),
                Point::new(5.0, 0.0),
                Point::new(10.0, 0.0),
            ],
            Color::WHITE,
        );
        assert!(vertices.is_empty());

        // Duplicate closing point is normalized away.
        let mut triangle = Vec::new();
        push_polygon_fill(
            &mut triangle,
            &[
                Point::new(0.0, 0.0),
                Point::new(10.0, 0.0),
                Point::new(0.0, 10.0),
                Point::new(0.0, 0.0),
            ],
            Color::WHITE,
        );
        assert_eq!(triangle.len(), 3);
        assert!((triangle_area_sum(&triangle) - 50.0).abs() < 1e-4);

        // Bow-tie polygon must terminate and emit only finite coordinates.
        let bow_tie = vec![
            Point::new(0.0, 0.0),
            Point::new(10.0, 10.0),
            Point::new(10.0, 0.0),
            Point::new(0.0, 10.0),
        ];
        let mut bow = Vec::new();
        push_polygon_fill(&mut bow, &bow_tie, Color::WHITE);
        assert_all_finite(&bow);

        // Non-finite input is skipped entirely.
        let mut invalid = Vec::new();
        push_polygon_fill(
            &mut invalid,
            &[
                Point::new(0.0, 0.0),
                Point::new(f32::NAN, 1.0),
                Point::new(1.0, 1.0),
            ],
            Color::WHITE,
        );
        assert!(invalid.is_empty());

        // Too few points.
        let mut short = Vec::new();
        push_polygon_fill(
            &mut short,
            &[Point::new(0.0, 0.0), Point::new(1.0, 0.0)],
            Color::WHITE,
        );
        assert!(short.is_empty());
    }

    #[test]
    fn polygon_item_draws_fill_then_closed_stroke() {
        let triangle = vec![
            Point::new(0.0, 0.0),
            Point::new(20.0, 0.0),
            Point::new(0.0, 20.0),
        ];
        let mut fill_only = Vec::new();
        push_polygon_item(&mut fill_only, &triangle, Some(Color::WHITE), None);
        let mut both = Vec::new();
        push_polygon_item(
            &mut both,
            &triangle,
            Some(Color::WHITE),
            Some(Stroke::new(2.0, Color::rgba(255, 0, 0, 255))),
        );
        assert_eq!(both.len(), fill_only.len() + 18);
        assert_eq!(both[fill_only.len()].color, Color::rgb(255, 0, 0).to_f32());
        assert_eq!(both[fill_only.len() - 1].color, Color::WHITE.to_f32());
    }
}
