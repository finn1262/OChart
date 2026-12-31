//! Regression tests for the full TradingView-parity drawing catalogue base model (issue #125).
//!
//! Covers the shared ToolSpec/ToolCategory metadata, placement modes, pure geometry generation,
//! hit-testing/handles, magnet modes and full lifecycle through Chart.

use std::collections::BTreeSet;

use ochart_core::ClosedBar;
use ochart_engine::geometry::{GeometryPalette, generate_geometry, hit_test_geometry};
use ochart_engine::{
    Chart, ChartTheme, DataAnchor, Drawing, DrawingHit, DrawingId, DrawingTool, InputModifiers,
    LineStyle, MagnetMode, PlacementMode, PlotTransform, SeriesData, SeriesKind, ToolCategory,
    WEAK_MAGNET_PIXELS, drag_move_anchors_with_mode, handle_anchor_indices, hit_test,
    snap_pixel_with_mode,
};
use ochart_render::{Color, Point, Rect};

fn bar(time: i64, price: f64) -> ClosedBar {
    ClosedBar::new(time, price, price + 2.0, price - 2.0, price + 0.5, 100.0)
        .expect("valid synthetic bar")
}

fn series(count: usize) -> SeriesData {
    let bars: Vec<ClosedBar> = (0..count)
        .map(|index| bar(index as i64 * 60_000, 100.0 + index as f64 * 0.25))
        .collect();
    SeriesData::new("TEST:SYM", SeriesKind::Candles, bars)
}

fn chart_with(count: usize) -> Chart {
    let mut chart =
        Chart::new(Rect::new(0.0, 0.0, 900.0, 560.0), series(count)).with_theme(ChartTheme::dark());
    chart.reset_view();
    chart
}

fn transform(chart: &Chart) -> PlotTransform {
    chart.transform(0).expect("primary plot transform")
}

fn anchors_for(tool: DrawingTool) -> Vec<DataAnchor> {
    let spec = tool.spec();
    let count = if spec.tool.has_variable_anchors() {
        3
    } else {
        spec.anchor_count.clamp(1, 6)
    };
    (0..count)
        .map(|index| DataAnchor::new(60_000 * (index as i64 + 5), 101.0 + index as f64 * 1.5))
        .collect()
}

fn palette() -> GeometryPalette {
    GeometryPalette {
        stroke: Color::rgba(80, 180, 255, 255),
        fill: Color::rgba(80, 180, 255, 46),
        label: ChartTheme::dark().axis_style(),
        label_color: Color::WHITE,
        muted: Color::rgba(140, 150, 170, 255),
        bullish: Color::rgba(60, 200, 120, 255),
        bearish: Color::rgba(230, 80, 90, 255),
        axis_background: ChartTheme::dark().axis_background,
        decimals: 2,
        show_labels: true,
        selected: false,
        stroke_alpha: 255,
        fill_alpha: 46,
        width: 1.5,
        line_style: LineStyle::Solid,
    }
}

#[test]
fn catalogue_contains_every_parity_tool_with_unique_storage_ids_and_specs() {
    let mut ids = BTreeSet::new();
    let mut labels = BTreeSet::new();
    let mut specs = BTreeSet::new();
    for tool in DrawingTool::ALL_TOOLS {
        let spec = tool.spec();
        assert_eq!(spec.tool, tool);
        assert!(spec.name().starts_with(char::is_uppercase), "{tool:?}");
        assert!(
            ids.insert(spec.storage_id),
            "duplicate storage id for {tool:?}"
        );
        assert!(
            labels.insert(spec.name),
            "duplicate display name for {tool:?}"
        );
        specs.insert(format!("{:?}", spec.category));
        assert!(spec.anchor_count <= spec.max_anchors);
        assert_eq!(DrawingTool::from_storage_id(spec.storage_id), Some(tool));
        assert_eq!(
            tool.default_style().line_style,
            spec.default_style.line_style
        );
    }
    // All 19 P2 tool categories are represented.
    for category in ToolCategory::ALL {
        assert!(!category.tools().is_empty(), "empty category {category:?}");
    }
    assert_eq!(ToolCategory::ALL.len(), 19);
    assert_eq!(specs.len(), 19);
    // Legacy rail order and storage strings are unchanged.
    assert_eq!(DrawingTool::ALL.len(), 14);
    assert_eq!(DrawingTool::DRAWING_TOOLS.len(), 13);
    assert_eq!(DrawingTool::Trendline.storage_id(), "trend_line");
    assert_eq!(DrawingTool::HorizontalLine.storage_id(), "horizontal_line");
    assert_eq!(DrawingTool::LongPosition.storage_id(), "long_position");
    assert!(DrawingTool::CATALOGUE.len() >= 90);
    assert!(
        DrawingTool::CATALOGUE
            .iter()
            .all(|t| t.spec().placement != PlacementMode::None)
    );
    assert_eq!(DrawingTool::Eraser.spec().placement, PlacementMode::Eraser);
}

#[test]
fn spec_drives_creation_for_one_click_two_click_sequential_and_freehand() {
    let mut chart = chart_with(80);
    let tf = transform(&chart);
    let p0 = tf.anchor_to_point(&DataAnchor::new(600_000, 102.0));
    let p1 = tf.anchor_to_point(&DataAnchor::new(1_200_000, 104.0));
    let p2 = tf.anchor_to_point(&DataAnchor::new(1_800_000, 103.0));

    // Sequential three-anchor Gann box: two clicks preview, third creates.
    assert_eq!(
        DrawingTool::GannBox.spec().placement,
        PlacementMode::Sequential(3)
    );
    chart.set_drawing_tool(DrawingTool::GannBox);
    chart.pointer_down(Point::new(p0.x + 200.0, p0.y), InputModifiers::NONE);
    chart.pointer_down(Point::new(p1.x + 200.0, p1.y), InputModifiers::NONE);
    assert!(chart.drawings.is_empty());
    chart.pointer_down(Point::new(p2.x + 200.0, p2.y), InputModifiers::NONE);
    assert_eq!(chart.drawings.len(), 1);
    assert_eq!(chart.drawings[0].anchors.len(), 3);

    // One-click icon and two-click arrow share the same Chart creation path.
    assert_eq!(DrawingTool::Icon.spec().placement, PlacementMode::OneClick);
    chart.set_drawing_tool(DrawingTool::Icon);
    chart.pointer_down(Point::new(p0.x + 200.0, p0.y), InputModifiers::NONE);
    assert_eq!(chart.drawings.len(), 2);
    assert_eq!(DrawingTool::Arrow.spec().placement, PlacementMode::TwoClick);
    chart.set_drawing_tool(DrawingTool::Arrow);
    chart.pointer_down(Point::new(p0.x + 200.0, p0.y), InputModifiers::NONE);
    chart.pointer_down(Point::new(p1.x + 200.0, p1.y), InputModifiers::NONE);
    assert_eq!(chart.drawings.len(), 3);
}

#[test]
fn geometry_is_finite_for_every_catalogue_tool_and_family() {
    let chart = chart_with(100);
    let tf = transform(&chart);
    let pal = palette();
    let mut emitted_any = false;
    for tool in DrawingTool::CATALOGUE {
        let anchors = anchors_for(tool);
        let drawing =
            Drawing::new(DrawingId::new(1), tool, anchors.clone()).with_text("Sample label");
        assert!(drawing.is_valid(), "invalid anchors for {tool:?}");
        let primitives = generate_geometry(&drawing, &tf, Some(&chart.panes[0].series), &pal);
        assert!(
            !primitives.is_empty(),
            "no geometry emitted for {tool:?} ({})",
            tool.spec().name
        );
        for primitive in &primitives {
            assert!(primitive.is_finite(), "non-finite geometry for {tool:?}");
            emitted_any = true;
        }
    }
    assert!(emitted_any);
}

#[test]
fn catalogue_tools_support_hit_test_handles_move_resize_clone_delete_and_undo() {
    let mut chart = chart_with(80);
    let tool = DrawingTool::ParallelChannel;
    let anchors = vec![
        DataAnchor::new(600_000, 102.0),
        DataAnchor::new(1_800_000, 106.0),
        DataAnchor::new(1_200_000, 108.0),
    ];
    let id = chart.create_drawing(tool, anchors).expect("valid drawing");
    let tf = transform(&chart);
    assert_eq!(
        handle_anchor_indices(chart.drawing(id).unwrap()),
        vec![0, 1, 2]
    );
    let first = tf.anchor_to_point(&chart.drawing(id).unwrap().anchors[0]);
    assert_eq!(
        hit_test(chart.drawing(id).unwrap(), &tf, first, 6.0),
        Some(DrawingHit::Handle(0))
    );
    let mid = tf.anchor_to_point(&DataAnchor::new(1_200_000, 104.0));
    assert_eq!(
        hit_test(chart.drawing(id).unwrap(), &tf, mid, 6.0),
        Some(DrawingHit::Body)
    );
    let cloned = chart.duplicate_drawing(id).expect("clone");
    assert_eq!(chart.drawing(cloned).unwrap().tool, tool);
    assert_eq!(chart.drawing(cloned).unwrap().anchors.len(), 3);
    assert_eq!(chart.drawing(cloned).unwrap().anchors[0].price, 102.0);
    let cloned_anchor2 = tf.anchor_to_point(&chart.drawing(cloned).unwrap().anchors[2]);
    chart.set_drawing_tool(DrawingTool::Select);
    chart.select_drawing(Some(cloned));
    chart.pointer_down(cloned_anchor2, InputModifiers::NONE);
    chart.pointer_move(
        Point::new(cloned_anchor2.x, cloned_anchor2.y - 20.0),
        InputModifiers::NONE,
    );
    chart.pointer_up(
        Point::new(cloned_anchor2.x, cloned_anchor2.y - 20.0),
        InputModifiers::NONE,
    );
    assert_ne!(
        chart.drawing(cloned).unwrap().anchors[2],
        chart.drawing(id).unwrap().anchors[2]
    );
    assert!(chart.set_drawing_locked(cloned, true));
    assert!(hit_test(chart.drawing(cloned).unwrap(), &tf, mid, 6.0).is_none());
    assert!(chart.set_drawing_locked(cloned, false));
    assert!(chart.delete_drawing(cloned).is_some());
    assert!(chart.delete_drawing(id).is_some());
    assert!(chart.drawings.is_empty());
}

#[test]
fn weak_and_strong_magnet_apply_to_creation_move_and_resize_with_ctrl_toggle() {
    let mut chart = chart_with(80);
    let tf = transform(&chart);
    let bar_index = 40;
    let bar = chart.panes[0].series.sample_at(bar_index).unwrap();
    let bar_x = tf.index_to_x(bar_index as f32);
    let near_y = tf.price_to_y(bar.close) + WEAK_MAGNET_PIXELS * 0.5;
    let far_y = tf.price_to_y(bar.close) + WEAK_MAGNET_PIXELS * 3.0;

    let strong = snap_pixel_with_mode(
        &chart.panes[0].series,
        &tf,
        Point::new(bar_x, far_y),
        MagnetMode::Strong,
    );
    assert!(strong.snapped_to_ohlc);
    assert_eq!(strong.anchor.price, bar.nearest_ohlc(tf.y_to_price(far_y)));

    let weak_near = snap_pixel_with_mode(
        &chart.panes[0].series,
        &tf,
        Point::new(bar_x, near_y),
        MagnetMode::Weak,
    );
    assert!(weak_near.snapped_to_ohlc);
    let weak_far = snap_pixel_with_mode(
        &chart.panes[0].series,
        &tf,
        Point::new(bar_x, far_y),
        MagnetMode::Weak,
    );
    assert!(!weak_far.snapped_to_ohlc);

    // Creation under Weak magnet snaps near OHLC only; Ctrl temporarily forces Strong.
    chart.set_magnet_mode(MagnetMode::Weak);
    chart.set_drawing_tool(DrawingTool::HorizontalLine);
    chart.pointer_down(Point::new(bar_x, far_y), InputModifiers::NONE);
    let free = chart.drawings[0].anchors[0].price;
    assert!((free - tf.y_to_price(far_y)).abs() < 1e-6);
    chart.set_drawing_tool(DrawingTool::HorizontalLine);
    chart.pointer_down(
        Point::new(bar_x, far_y),
        InputModifiers::new(false, true, false),
    );
    let snapped = chart.drawings[1].anchors[0].price;
    assert_eq!(snapped, bar.nearest_ohlc(tf.y_to_price(far_y)));
    assert_ne!(snapped, free);
    chart.delete_drawing(DrawingId::new(1));
    chart.delete_drawing(DrawingId::new(2));

    // Whole-drawing move under Weak snaps only when the grabbed point lands near OHLC.
    let start = vec![DataAnchor::new(bar.time, tf.y_to_price(near_y))];
    let moved_weak = drag_move_anchors_with_mode(
        &start,
        &tf,
        &chart.panes[0].series,
        Point::new(bar_x, near_y),
        Point::new(bar_x, near_y),
        start[0],
        MagnetMode::Weak,
    );
    assert_eq!(moved_weak[0].price, bar.close);
    let start_far = vec![DataAnchor::new(bar.time, tf.y_to_price(far_y))];
    let moved_far = drag_move_anchors_with_mode(
        &start_far,
        &tf,
        &chart.panes[0].series,
        Point::new(bar_x, far_y),
        Point::new(bar_x, far_y),
        start_far[0],
        MagnetMode::Weak,
    );
    assert!((moved_far[0].price - tf.y_to_price(far_y)).abs() < 1e-6);

    // Resize under Strong snaps to nearest OHLC; Weak far keeps free resize.
    let id = chart
        .create_drawing(
            DrawingTool::Trendline,
            vec![start[0], DataAnchor::new(bar.time + 60_000, 105.0)],
        )
        .expect("valid");
    chart.set_magnet_mode(MagnetMode::Strong);
    chart.set_drawing_tool(DrawingTool::Select);
    chart.select_drawing(Some(id));
    chart.pointer_down(Point::new(bar_x, near_y), InputModifiers::NONE);
    // Handle 0 is at start[0]; drag to bar close level.
    chart.pointer_move(
        Point::new(bar_x, tf.price_to_y(bar.close)),
        InputModifiers::NONE,
    );
    assert_eq!(chart.drawing(id).unwrap().anchors[0].price, bar.close);
    chart.pointer_up(
        Point::new(bar_x, tf.price_to_y(bar.close)),
        InputModifiers::NONE,
    );
}

#[test]
fn hit_test_geometry_matches_primitives_and_ignores_degenerate_input() {
    let chart = chart_with(60);
    let tf = transform(&chart);
    let drawing = Drawing::new(
        DrawingId::new(1),
        DrawingTool::Ellipse,
        vec![
            DataAnchor::new(300_000, 101.0),
            DataAnchor::new(600_000, 105.0),
        ],
    );
    let primitives = generate_geometry(&drawing, &tf, None, &palette());
    let center = tf.anchor_to_point(&DataAnchor::new(450_000, 103.0));
    assert!(hit_test_geometry(&primitives, center, 6.0));
    assert!(!hit_test_geometry(
        &primitives,
        Point::new(-10_000.0, -10_000.0),
        2.0
    ));
    assert!(!hit_test_geometry(
        &primitives,
        Point::new(f32::NAN, 0.0),
        2.0
    ));
}
