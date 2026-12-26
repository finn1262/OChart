//! Behavioural engine tests for the full drawing tool set: Circle, Path, Brush, Long/Short
//! position, restyle properties (line style, opacity, width, labels) and the shared geometry
//! helpers. Synthetic series only; no venue data.

mod common;

use common::synthetic_bars;
use ochart_engine::{
    Chart, ChartEvent, ChartTheme, DataAnchor, Drawing, DrawingId, DrawingStyle, DrawingTool,
    InputModifiers, LineStyle, PlotTransform, SeriesData, SeriesKind, TimeScale, ellipse_contains,
    ellipse_points, handle_anchor_indices, handle_positions, hit_handle, hit_test, measure_stats,
    position_levels, resize_drawing_handle, translate_drawing,
};
use ochart_render::{Color, DisplayItem, Point, Rect};

fn test_chart() -> Chart {
    let bars = synthetic_bars(90, 0, 60_000, 100.0, 0.4);
    let series = SeriesData::new("TEST:DRAW", SeriesKind::Candles, bars).with_volume(false);
    let mut chart =
        Chart::new(Rect::new(0.0, 0.0, 600.0, 360.0), series).with_theme(ChartTheme::dark());
    chart.panes[0].time_scale = TimeScale::with_bar_width(6.0);
    chart.refresh_scales();
    chart
}

fn pixel(tf: &PlotTransform, bar: f32, price: f64) -> Point {
    Point::new(tf.index_to_x(bar), tf.price_to_y(price))
}

fn anchors_for(tf: &PlotTransform, points: &[(f32, f64)]) -> Vec<DataAnchor> {
    points
        .iter()
        .map(|(bar, price)| tf.point_to_anchor(pixel(tf, *bar, *price)))
        .collect()
}

#[test]
fn metadata_and_geometry_helpers_cover_new_tools() {
    assert_eq!(DrawingTool::ALL.len(), 14);
    assert_eq!(DrawingTool::DRAWING_TOOLS.len(), 13);
    // First nine rail indices stay stable; the five new tools follow.
    assert_eq!(DrawingTool::ALL[9], DrawingTool::Circle);
    assert_eq!(DrawingTool::ALL[10], DrawingTool::Path);
    assert_eq!(DrawingTool::ALL[11], DrawingTool::Brush);
    assert_eq!(DrawingTool::ALL[12], DrawingTool::LongPosition);
    assert_eq!(DrawingTool::ALL[13], DrawingTool::ShortPosition);
    for tool in [
        DrawingTool::Circle,
        DrawingTool::LongPosition,
        DrawingTool::ShortPosition,
    ] {
        assert!(tool.requires_two_clicks());
        assert_eq!(tool.anchor_count(), 2);
        assert!(!tool.has_variable_anchors());
    }
    for tool in [DrawingTool::Path, DrawingTool::Brush] {
        assert!(tool.has_variable_anchors());
        assert!(tool.valid_anchor_count(2));
        assert!(tool.valid_anchor_count(64));
        assert!(!tool.valid_anchor_count(1));
        assert!(!tool.valid_anchor_count(65));
    }

    // Ellipse inscribed in a 100x60 rect.
    let a = Point::new(50.0, 40.0);
    let b = Point::new(150.0, 100.0);
    let outline = ellipse_points(a, b, 32);
    assert_eq!(outline.len(), 32);
    let rect = Rect::new(50.0, 40.0, 100.0, 60.0);
    assert!(ellipse_contains(rect, Point::new(100.0, 70.0), 0.0));
    assert!(ellipse_contains(rect, Point::new(149.0, 70.0), 0.0));
    assert!(!ellipse_contains(rect, Point::new(51.0, 41.0), 0.0));
    assert!(ellipse_contains(rect, Point::new(51.0, 41.0), 30.0));
    assert!(!ellipse_contains(
        Rect::new(0.0, 0.0, 0.0, 0.0),
        Point::new(0.0, 0.0),
        0.0
    ));

    // Position levels: symmetric 1:1 reward/risk box around the entry.
    let long = Drawing::new(
        DrawingId::new(1),
        DrawingTool::LongPosition,
        vec![DataAnchor::new(0, 100.0), DataAnchor::new(60_000, 120.0)],
    );
    let levels = position_levels(&long).expect("long levels");
    assert!(levels.long);
    assert_eq!(levels.entry, 100.0);
    assert_eq!(levels.target, 120.0);
    assert_eq!(levels.stop, 80.0);
    assert_eq!(levels.reward, 20.0);
    assert_eq!(levels.risk, 20.0);
    let short = Drawing::new(
        DrawingId::new(2),
        DrawingTool::ShortPosition,
        vec![DataAnchor::new(0, 100.0), DataAnchor::new(60_000, 80.0)],
    );
    let levels = position_levels(&short).expect("short levels");
    assert!(!levels.long);
    assert_eq!(levels.target, 80.0);
    assert_eq!(levels.stop, 120.0);
    // The clicked side only changes which boundary was dragged to; the mirrored level is 1:1.
    let short_up = Drawing::new(
        DrawingId::new(3),
        DrawingTool::ShortPosition,
        vec![DataAnchor::new(0, 100.0), DataAnchor::new(60_000, 130.0)],
    );
    let levels = position_levels(&short_up).expect("short levels up");
    assert_eq!(levels.target, 70.0);
    assert_eq!(levels.stop, 130.0);
    let mut trend = long.clone();
    trend.tool = DrawingTool::Trendline;
    assert!(position_levels(&trend).is_none());
    let stats = measure_stats(&long, 60_000).expect("position stats");
    assert_eq!(stats.bars, 1);
    assert_eq!(stats.price_delta, 20.0);
    assert!(measure_stats(&short, 60_000).is_some());
    assert!(measure_stats(&trend, 60_000).is_none());
    let mut bad = long.clone();
    bad.anchors[0].price = f64::NAN;
    assert!(position_levels(&bad).is_none());

    // Brush exposes only its first and last anchor as editable handles; Path exposes every vertex.
    let brush = Drawing::new(
        DrawingId::new(4),
        DrawingTool::Brush,
        vec![
            DataAnchor::new(0, 100.0),
            DataAnchor::new(60_000, 101.0),
            DataAnchor::new(120_000, 102.0),
            DataAnchor::new(180_000, 103.0),
        ],
    );
    assert_eq!(handle_anchor_indices(&brush), vec![0, 3]);
    let path = Drawing::new(
        DrawingId::new(5),
        DrawingTool::Path,
        vec![
            DataAnchor::new(0, 100.0),
            DataAnchor::new(60_000, 101.0),
            DataAnchor::new(120_000, 102.0),
        ],
    );
    assert_eq!(handle_anchor_indices(&path), vec![0, 1, 2]);
    assert_eq!(handle_anchor_indices(&long), vec![0, 1]);
}

#[test]
fn path_tool_clicks_finish_via_enter_double_click_first_last_and_cancel() {
    let mut chart = test_chart();
    let tf = chart.transform(0).expect("transform");
    let p1 = pixel(&tf, 20.0, 104.0);
    let p2 = pixel(&tf, 28.0, 108.0);
    let p3 = pixel(&tf, 36.0, 103.0);

    // Click points, finish with Enter/finish_pending.
    chart.set_drawing_tool(DrawingTool::Path);
    assert_eq!(chart.pointer_down(p1, InputModifiers::NONE), None);
    assert!(chart.has_pending());
    // One point is not enough to finish a path.
    assert_eq!(chart.finish_pending(), None);
    assert!(chart.has_pending());
    assert_eq!(chart.pointer_down(p2, InputModifiers::NONE), None);
    assert_eq!(chart.pointer_down(p3, InputModifiers::NONE), None);
    let Some(ChartEvent::DrawingCreated(id)) = chart.finish_pending() else {
        panic!("expected DrawingCreated from finish_pending");
    };
    assert!(!chart.has_pending());
    let drawing = chart.drawing(id).expect("path drawing");
    assert_eq!(drawing.tool, DrawingTool::Path);
    assert_eq!(drawing.anchors.len(), 3);
    assert_eq!(
        drawing.anchors[0].price,
        anchors_for(&tf, &[(20.0, 104.0)])[0].price
    );
    // handle_positions mirrors handle_anchor_indices: every Path vertex is exposed.
    let path_handles = handle_positions(drawing, &tf);
    assert_eq!(path_handles.len(), 3);
    for (point, anchor) in path_handles.iter().zip(drawing.anchors.iter()) {
        assert_eq!(*point, tf.anchor_to_point(anchor));
    }

    // Double-click at the second point finishes the path with 2 vertices.
    chart.set_drawing_tool(DrawingTool::Path);
    assert_eq!(chart.pointer_down(p1, InputModifiers::NONE), None);
    assert_eq!(chart.pointer_down(p2, InputModifiers::NONE), None);
    let event = chart.pointer_down(p2, InputModifiers::NONE);
    assert!(matches!(event, Some(ChartEvent::DrawingCreated(_))));
    assert_eq!(chart.drawings.len(), 2);
    assert_eq!(chart.drawings[1].anchors.len(), 2);

    // Clicking near the first vertex also finishes.
    chart.set_drawing_tool(DrawingTool::Path);
    assert_eq!(chart.pointer_down(p1, InputModifiers::NONE), None);
    assert_eq!(chart.pointer_down(p2, InputModifiers::NONE), None);
    assert_eq!(chart.pointer_down(p3, InputModifiers::NONE), None);
    let event = chart.pointer_down(Point::new(p1.x + 2.0, p1.y + 1.0), InputModifiers::NONE);
    assert!(matches!(event, Some(ChartEvent::DrawingCreated(_))));
    assert_eq!(chart.drawings.len(), 3);
    assert_eq!(chart.drawings[2].anchors.len(), 3);

    // Escape/cancel discards an incomplete pending path.
    chart.set_drawing_tool(DrawingTool::Path);
    assert_eq!(chart.pointer_down(p1, InputModifiers::NONE), None);
    assert!(chart.cancel_pending());
    assert!(!chart.has_pending());
    assert_eq!(chart.drawings.len(), 3);
    // Switching tools also cancels the pending preview.
    chart.set_drawing_tool(DrawingTool::Path);
    assert_eq!(chart.pointer_down(p1, InputModifiers::NONE), None);
    chart.set_drawing_tool(DrawingTool::Select);
    assert!(!chart.has_pending());

    // Invalid anchor counts are rejected at the Chart boundary.
    assert!(
        chart
            .create_drawing(
                DrawingTool::Path,
                vec![anchors_for(&tf, &[(10.0, 100.0)])[0]]
            )
            .is_none()
    );
    let too_many: Vec<DataAnchor> = (0..65)
        .map(|i| DataAnchor::new(i * 60_000, 100.0 + i as f64 * 0.1))
        .collect();
    assert!(chart.create_drawing(DrawingTool::Brush, too_many).is_none());
}

#[test]
fn path_max_anchors_auto_finishes_on_the_next_click() {
    let mut chart = test_chart();
    chart.set_drawing_tool(DrawingTool::Path);
    for index in 0..64 {
        let angle = index as f32 / 64.0 * std::f32::consts::TAU;
        let point = Point::new(300.0 + angle.cos() * 120.0, 180.0 + angle.sin() * 90.0);
        let event = chart.pointer_down(point, InputModifiers::NONE);
        assert!(
            event.is_none(),
            "click {index} should not finish before 64 anchors"
        );
    }
    assert!(chart.has_pending());
    let event = chart.pointer_down(Point::new(200.0, 180.0), InputModifiers::NONE);
    assert!(matches!(event, Some(ChartEvent::DrawingCreated(_))));
    assert_eq!(chart.drawings.len(), 1);
    assert_eq!(chart.drawings[0].anchors.len(), 64);
    assert_eq!(chart.drawings[0].tool, DrawingTool::Path);
}

#[test]
fn brush_tool_samples_drag_distance_and_discards_plain_click() {
    let mut chart = test_chart();
    let tf = chart.transform(0).expect("transform");
    let start = pixel(&tf, 20.0, 104.0);
    chart.set_drawing_tool(DrawingTool::Brush);
    // Plain click without a drag samples only one anchor and creates nothing.
    assert_eq!(chart.pointer_down(start, InputModifiers::NONE), None);
    assert!(chart.has_pending());
    assert_eq!(chart.pointer_up(start, InputModifiers::NONE), None);
    assert!(!chart.has_pending());
    assert!(chart.drawings.is_empty());

    // Drag: moves smaller than 5 px are not sampled; farther moves append; release creates.
    assert_eq!(chart.pointer_down(start, InputModifiers::NONE), None);
    assert_eq!(
        chart.pointer_move(Point::new(start.x + 2.0, start.y), InputModifiers::NONE),
        None
    );
    assert_eq!(
        chart.pointer_move(
            Point::new(start.x + 6.0, start.y + 4.0),
            InputModifiers::NONE
        ),
        None
    );
    assert_eq!(
        chart.pointer_move(
            Point::new(start.x + 22.0, start.y + 10.0),
            InputModifiers::NONE
        ),
        None
    );
    assert_eq!(
        chart.pointer_move(
            Point::new(start.x + 38.0, start.y - 4.0),
            InputModifiers::NONE
        ),
        None
    );
    let Some(ChartEvent::DrawingCreated(id)) = chart.pointer_up(
        Point::new(start.x + 50.0, start.y + 2.0),
        InputModifiers::NONE,
    ) else {
        panic!("expected DrawingCreated from brush release");
    };
    assert!(!chart.has_pending());
    let drawing = chart.drawing(id).expect("brush drawing");
    assert_eq!(drawing.tool, DrawingTool::Brush);
    assert!(
        drawing.anchors.len() >= 3,
        "sampled anchors: {}",
        drawing.anchors.len()
    );
    assert!(drawing.anchors.len() <= 64);
    // The stroke is hit-testable along its polyline and exposes only end handles.
    let tf = chart.transform(0).expect("transform");
    let first = tf.anchor_to_point(&drawing.anchors[0]);
    let second = tf.anchor_to_point(&drawing.anchors[1]);
    let mid = Point::new((first.x + second.x) * 0.5, (first.y + second.y) * 0.5);
    assert!(hit_test(drawing, &tf, mid, 6.0).is_some());
    assert_eq!(
        handle_anchor_indices(drawing),
        vec![0, drawing.anchors.len() - 1]
    );
    // handle_positions agrees with handle_anchor_indices: only first/last for a Brush.
    let brush_handles = handle_positions(drawing, &tf);
    assert_eq!(brush_handles.len(), 2);
    assert_eq!(brush_handles[0], tf.anchor_to_point(&drawing.anchors[0]));
    assert_eq!(
        brush_handles[1],
        tf.anchor_to_point(drawing.anchors.last().expect("last brush anchor"))
    );
    assert_eq!(
        hit_handle(drawing, &tf, tf.anchor_to_point(&drawing.anchors[1]), 7.0),
        None,
        "interior brush samples do not expose handles"
    );
}

#[test]
fn set_drawing_anchors_accepts_variable_anchor_tools_for_multi_drag() {
    let mut chart = test_chart();
    let tf = chart.transform(0).expect("transform");
    // Path with four vertices and Brush with five samples both accept translated anchor lists.
    let path_id = chart
        .create_drawing(
            DrawingTool::Path,
            anchors_for(
                &tf,
                &[(10.0, 104.0), (14.0, 106.0), (18.0, 105.0), (22.0, 108.0)],
            ),
        )
        .expect("path");
    let brush_id = chart
        .create_drawing(
            DrawingTool::Brush,
            anchors_for(
                &tf,
                &[
                    (30.0, 104.0),
                    (32.0, 105.0),
                    (34.0, 106.0),
                    (36.0, 105.0),
                    (38.0, 107.0),
                ],
            ),
        )
        .expect("brush");
    let trend_id = chart
        .create_drawing(
            DrawingTool::Trendline,
            anchors_for(&tf, &[(40.0, 104.0), (50.0, 107.0)]),
        )
        .expect("trendline");
    for id in [path_id, brush_id] {
        let original = chart.drawing(id).expect("drawing").clone();
        let mut translated = original.clone();
        translate_drawing(&mut translated, &tf, 32.0, -18.0);
        assert!(chart.set_drawing_anchors(id, translated.anchors.clone()));
        let updated = chart.drawing(id).expect("updated").clone();
        assert_eq!(updated.anchors, translated.anchors, "{:?}", original.tool);
        assert_ne!(updated.anchors, original.anchors);
        assert!(updated.is_valid());
        // Invalid anchor counts are still rejected for variable tools (below 2 or above 64).
        assert!(!chart.set_drawing_anchors(id, vec![updated.anchors[0]]));
        let mut too_many = updated.anchors.clone();
        while too_many.len() < 65 {
            too_many.push(updated.anchors[0]);
        }
        assert!(!chart.set_drawing_anchors(id, too_many));
    }
    // Fixed tools still require their exact anchor count and finite prices.
    let trend = chart.drawing(trend_id).expect("trendline").clone();
    assert!(!chart.set_drawing_anchors(trend_id, vec![trend.anchors[0]]));
    let mut extra = trend.anchors.clone();
    extra.push(trend.anchors[0]);
    assert!(!chart.set_drawing_anchors(trend_id, extra));
    let mut bad = trend.anchors.clone();
    bad[1].price = f64::NAN;
    assert!(!chart.set_drawing_anchors(trend_id, bad));
}

#[test]
fn circle_and_position_tools_hit_move_resize_and_stats() {
    let mut chart = test_chart();
    let tf = chart.transform(0).expect("transform");
    // Circle via the two-click pointer path.
    chart.set_drawing_tool(DrawingTool::Circle);
    let c1 = pixel(&tf, 16.0, 103.0);
    let c2 = pixel(&tf, 30.0, 109.0);
    assert_eq!(chart.pointer_down(c1, InputModifiers::NONE), None);
    let Some(ChartEvent::DrawingCreated(circle_id)) = chart.pointer_down(c2, InputModifiers::NONE)
    else {
        panic!("expected circle created");
    };
    let circle = chart.drawing(circle_id).expect("circle");
    assert_eq!(circle.tool, DrawingTool::Circle);
    let centre = Point::new((c1.x + c2.x) * 0.5, (c1.y + c2.y) * 0.5);
    assert_eq!(
        hit_test(circle, &tf, centre, 6.0),
        Some(ochart_engine::DrawingHit::Body)
    );
    // A point inside the bounding box but outside the inscribed ellipse is not a body hit and
    // is far enough from both corner handles that no handle claims it.
    let width = c2.x - c1.x;
    let outside_ellipse = Point::new(c1.x + width * 0.12, c1.y + 2.0);
    assert_eq!(hit_test(circle, &tf, outside_ellipse, 0.0), None);
    assert!(ellipse_contains(
        Rect::new(
            c1.x.min(c2.x),
            c1.y.min(c2.y),
            (c2.x - c1.x).abs(),
            (c2.y - c1.y).abs()
        ),
        centre,
        0.0
    ));

    // Translate and handle-resize a circle keep valid geometry and move both anchors.
    let mut moved = circle.clone();
    translate_drawing(&mut moved, &tf, 12.0, -8.0);
    assert!(moved.is_valid());
    assert!((tf.anchor_to_point(&moved.anchors[0]).x - (c1.x + 12.0)).abs() < 0.2);
    let mut resized = circle.clone();
    resize_drawing_handle(
        &mut resized,
        &tf,
        1,
        Point::new(c2.x + 15.0, c2.y + 9.0),
        false,
    );
    assert!(resized.is_valid());
    assert!(tf.anchor_to_point(&resized.anchors[1]).x > c2.x + 10.0);

    // Long position via clicks.
    chart.set_drawing_tool(DrawingTool::LongPosition);
    let entry = pixel(&tf, 40.0, 106.0);
    let target = pixel(&tf, 52.0, 112.0);
    assert_eq!(chart.pointer_down(entry, InputModifiers::NONE), None);
    let Some(ChartEvent::DrawingCreated(long_id)) =
        chart.pointer_down(target, InputModifiers::NONE)
    else {
        panic!("expected long position created");
    };
    let long = chart.drawing(long_id).expect("long");
    let levels = position_levels(long).expect("levels");
    assert!(levels.long);
    assert!(levels.target > levels.entry);
    assert!(levels.stop < levels.entry);
    assert_eq!(levels.reward, levels.risk);
    assert_eq!(
        hit_test(long, &tf, pixel(&tf, 46.0, 106.0), 4.0),
        Some(ochart_engine::DrawingHit::Body)
    );
    assert!(measure_stats(long, 60_000).is_some());

    // Short position via clicks (second click above entry -> mirrored stop above, target below).
    chart.set_drawing_tool(DrawingTool::ShortPosition);
    let short_entry = pixel(&tf, 58.0, 111.0);
    let short_click = pixel(&tf, 70.0, 117.0);
    assert_eq!(chart.pointer_down(short_entry, InputModifiers::NONE), None);
    let Some(ChartEvent::DrawingCreated(short_id)) =
        chart.pointer_down(short_click, InputModifiers::NONE)
    else {
        panic!("expected short position created");
    };
    let short = chart.drawing(short_id).expect("short");
    let levels = position_levels(short).expect("short levels");
    assert!(!levels.long);
    assert!(levels.target < levels.entry);
    assert!(levels.stop > levels.entry);
    // Both handles are draggable via hit_test on the anchors.
    let short_px = tf.anchor_to_point(&short.anchors[0]);
    assert_eq!(
        hit_test(short, &tf, short_px, 6.0),
        Some(ochart_engine::DrawingHit::Handle(0))
    );
    // Translating a position keeps its entry/target/stop relationship intact.
    let mut moved_short = short.clone();
    translate_drawing(&mut moved_short, &tf, 20.0, 10.0);
    assert!(moved_short.is_valid());
    let moved_levels = position_levels(&moved_short).expect("moved levels");
    assert!((moved_levels.reward - levels.reward).abs() < 1e-6);
}

fn render_items(chart: &Chart) -> Vec<DisplayItem> {
    chart.build_display_list().items
}

#[test]
fn line_styles_opacity_shapes_and_labels_render_as_expected() {
    let mut chart = test_chart();
    let tf = chart.transform(0).expect("transform");
    let solid_color = Color::rgba(10, 200, 30, 255);
    let dashed_color = Color::rgba(210, 20, 30, 255);
    let id_solid = chart
        .create_drawing(
            DrawingTool::Trendline,
            anchors_for(&tf, &[(10.0, 104.0), (30.0, 106.0)]),
        )
        .expect("solid trendline");
    chart.set_drawing_style(
        id_solid,
        DrawingStyle::new().with_color(solid_color).with_width(2.0),
    );
    let id_dashed = chart
        .create_drawing(
            DrawingTool::Trendline,
            anchors_for(&tf, &[(10.0, 107.0), (30.0, 109.0)]),
        )
        .expect("dashed trendline");
    chart.set_drawing_style(
        id_dashed,
        DrawingStyle::new()
            .with_color(dashed_color)
            .with_line_style(LineStyle::Dashed)
            .with_stroke_alpha(128),
    );
    let id_dotted = chart
        .create_drawing(
            DrawingTool::HorizontalLine,
            anchors_for(&tf, &[(10.0, 110.0)]),
        )
        .expect("dotted horizontal");
    chart.set_drawing_style(
        id_dotted,
        DrawingStyle::new()
            .with_color(Color::rgba(1, 2, 250, 255))
            .with_line_style(LineStyle::Dotted),
    );
    let id_circle = chart
        .create_drawing(
            DrawingTool::Circle,
            anchors_for(&tf, &[(40.0, 103.0), (58.0, 111.0)]),
        )
        .expect("circle");
    let circle_fill = Color::rgba(40, 140, 220, 255);
    chart.set_drawing_style(
        id_circle,
        DrawingStyle::new()
            .with_color(circle_fill)
            .with_fill_alpha(60)
            .with_line_style(LineStyle::Dashed)
            .with_stroke_alpha(128),
    );
    let id_path = chart
        .create_drawing(
            DrawingTool::Path,
            anchors_for(&tf, &[(44.0, 107.0), (50.0, 104.0), (56.0, 108.0)]),
        )
        .expect("path");
    let path_color = Color::rgba(180, 120, 20, 255);
    chart.set_drawing_style(id_path, DrawingStyle::new().with_color(path_color));
    chart
        .create_drawing(
            DrawingTool::LongPosition,
            anchors_for(&tf, &[(64.0, 106.0), (76.0, 111.0)]),
        )
        .expect("long");
    assert_eq!(chart.drawings.len(), 6);

    let items = render_items(&chart);
    let lines: Vec<(Color, f32, Point, Point)> = items
        .iter()
        .filter_map(|item| match item {
            DisplayItem::Line {
                from,
                to,
                color,
                width,
                ..
            } => Some((*color, *width, *from, *to)),
            _ => None,
        })
        .collect();
    let solid_lines: Vec<_> = lines
        .iter()
        .filter(|(color, ..)| *color == solid_color)
        .collect();
    assert_eq!(solid_lines.len(), 1, "solid trendline is one Line item");
    assert_eq!(solid_lines[0].1, 2.0);

    // Opacity multiplies the explicit alpha (255 -> 128) and dashed strokes emit many segments.
    let expected_dashed_alpha = DrawingStyle::scale_alpha(255, 128);
    let dashed_lines: Vec<_> = lines
        .iter()
        .filter(|(color, ..)| {
            color.r == dashed_color.r
                && color.g == dashed_color.g
                && color.b == dashed_color.b
                && color.a == expected_dashed_alpha
        })
        .collect();
    assert!(
        dashed_lines.len() >= 2,
        "dashed trendline splits into segments: {}",
        dashed_lines.len()
    );
    let dotted_lines: Vec<_> = lines
        .iter()
        .filter(|(color, ..)| color.r == 1 && color.g == 2 && color.b == 250)
        .collect();
    assert!(
        dotted_lines.len() >= 5,
        "dotted line emits dot segments: {}",
        dotted_lines.len()
    );
    for (.., from, to) in dashed_lines.iter().chain(dotted_lines.iter()) {
        assert!(from.is_finite() && to.is_finite());
    }

    // Circle: filled polygon (fill alpha scaled by opacity) + closed dashed outline segments.
    let polygons: Vec<&DisplayItem> = items
        .iter()
        .filter(|item| matches!(item, DisplayItem::Polygon { .. }))
        .collect();
    assert_eq!(polygons.len(), 1);
    let Some(DisplayItem::Polygon {
        points,
        fill,
        stroke,
    }) = polygons.first().copied()
    else {
        unreachable!();
    };
    assert_eq!(points.len(), ochart_engine::ELLIPSE_SEGMENTS);
    let fill = fill.expect("circle fill");
    assert_eq!(fill.r, 40);
    assert_eq!(fill.a, DrawingStyle::scale_alpha(60, 128));
    assert!(
        stroke.is_none(),
        "dashed circle outlines are drawn as styled line segments"
    );
    let circle_outline_lines = lines.iter().filter(|(color, ..)| {
        color.r == 40 && color.g == 140 && color.b == 220 && color.a == expected_dashed_alpha
    });
    assert!(circle_outline_lines.count() >= 8);

    // Path renders as a solid polyline in its own colour.
    let path_polyline = items.iter().find_map(|item| match item {
        DisplayItem::Polyline {
            points,
            color,
            closed,
            ..
        } if *color == path_color => Some((points.clone(), *closed)),
        _ => None,
    });
    let (path_points, path_closed) = path_polyline.expect("path polyline");
    assert_eq!(path_points.len(), 3);
    assert!(!path_closed);

    // Long position draws zone labels and a stats box.
    let texts: Vec<&str> = items
        .iter()
        .filter_map(|item| match item {
            DisplayItem::Text { text, .. } => Some(text.as_str()),
            _ => None,
        })
        .collect();
    assert!(
        texts.iter().any(|text| text.contains("REWARD")),
        "texts: {texts:?}"
    );
    assert!(
        texts.iter().any(|text| text.contains("RISK")),
        "texts: {texts:?}"
    );
    assert!(
        texts.iter().any(|text| text.contains("LONG")),
        "texts: {texts:?}"
    );
    // Labels hidden removes every text item for the position drawing.
    let mut hidden_labels_chart = test_chart();
    let tf = hidden_labels_chart.transform(0).expect("transform");
    let id = hidden_labels_chart
        .create_drawing(
            DrawingTool::LongPosition,
            anchors_for(&tf, &[(30.0, 104.0), (42.0, 108.0)]),
        )
        .expect("long");
    let style = DrawingStyle {
        show_labels: false,
        ..DrawingStyle::new()
    };
    hidden_labels_chart.set_drawing_style(id, style);
    let hidden_texts = render_items(&hidden_labels_chart)
        .iter()
        .filter(|item| match item {
            DisplayItem::Text { text, .. } => {
                text.contains("REWARD") || text.contains("RISK") || text.contains("LONG")
            }
            _ => false,
        })
        .count();
    assert_eq!(hidden_texts, 0);

    // Selecting a Brush shows only two handles even with many sampled anchors.
    let mut chart = test_chart();
    let tf = chart.transform(0).expect("transform");
    let brush_id = chart
        .create_drawing(
            DrawingTool::Brush,
            anchors_for(
                &tf,
                &[
                    (10.0, 104.0),
                    (14.0, 106.0),
                    (18.0, 105.0),
                    (22.0, 108.0),
                    (26.0, 105.0),
                ],
            ),
        )
        .expect("brush");
    chart.select_drawing(Some(brush_id));
    let handle_rects = render_items(&chart)
        .iter()
        .filter(|item| {
            matches!(
                item,
                DisplayItem::Rect {
                    border: Some(border),
                    ..
                } if border.width == 1.5
            )
        })
        .count();
    assert_eq!(
        handle_rects, 2,
        "brush selection exposes only first and last handles"
    );
}
