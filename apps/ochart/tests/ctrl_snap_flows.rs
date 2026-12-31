//! Ctrl-held OHLC snapping flows: creation, handle resize, body move (single and multi),
//! crosshair snapping and immediate revert on modifier release without another mouse move.

mod common;

use common::{TestApp, TestRoot};
use ochart::ids;
use ochart_engine::{
    DataAnchor, Drawing, DrawingId, DrawingTool, PlotTransform, SnapResult, snap_pixel,
    translate_drawing,
};
use ochart_platform::{InputEvent, Modifiers};
use ochart_render::Point;

const BARS: usize = 160;

fn ctrl() -> Modifiers {
    Modifiers::NONE.with_ctrl()
}

fn plot_rect(t: &TestApp) -> ochart_render::Rect {
    t.app.pane_chart(0).unwrap().plot_rect(0).expect("plot")
}

fn chart_transform(t: &TestApp) -> PlotTransform {
    t.app
        .pane_chart(0)
        .unwrap()
        .transform(0)
        .expect("transform")
}

fn snap_at(t: &TestApp, point: Point, enabled: bool) -> SnapResult {
    let chart = t.app.pane_chart(0).unwrap();
    let tf = chart.transform(0).expect("transform");
    snap_pixel(&chart.panes[0].series, &tf, point, enabled)
}

fn draw_two_click(t: &mut TestApp, rail_tool: usize, p1: (f32, f32), p2: (f32, f32)) {
    t.click_id(ids::rail_tool(rail_tool));
    t.click_at(p1.0, p1.1);
    t.click_at(p2.0, p2.1);
}

/// Pixel near the high of a visible bar, offset so the free price differs from the OHLC high.
fn target_near_high(t: &TestApp) -> Point {
    let chart = t.app.pane_chart(0).unwrap();
    let tf = chart.transform(0).expect("transform");
    let plot = tf.plot;
    let bar_index = BARS - 60;
    let bar = chart.panes[0]
        .series
        .sample_at(bar_index)
        .expect("target bar");
    let target = Point::new(
        tf.index_to_x(bar_index as f32) + 2.5,
        tf.price_to_y(bar.high) + 0.25,
    );
    assert!(
        plot.contains(target.x, target.y),
        "target {target:?} in plot {plot:?}"
    );
    let snapped = snap_at(t, target, true);
    assert!(snapped.snapped_to_ohlc, "target must snap");
    assert_eq!(snapped.anchor.price, bar.high);
    assert_eq!(snapped.anchor.time, bar.time);
    let free = snap_at(t, target, false);
    assert_ne!(free.anchor.price, bar.high);
    target
}

fn free_translation(
    anchors: &[DataAnchor],
    tf: &PlotTransform,
    dx: f32,
    dy: f32,
) -> Vec<DataAnchor> {
    let mut drawing = Drawing::new(DrawingId::new(0), DrawingTool::Trendline, anchors.to_vec());
    translate_drawing(&mut drawing, tf, dx, dy);
    drawing.anchors
}

fn assert_anchors_close(actual: &[DataAnchor], expected: &[DataAnchor], context: &str) {
    assert_eq!(actual.len(), expected.len(), "{context}: anchor count");
    for (index, (left, right)) in actual.iter().zip(expected.iter()).enumerate() {
        // Widening the left rail for category flyout arrows shifts plot x by 28 DIP, which can
        // move a free-translation bar-time rounding by 1 ms relative to the integer delta path.
        assert!(
            (left.time - right.time).abs() <= 1,
            "{context}: anchor {index} time {} vs {}",
            left.time,
            right.time
        );
        let tolerance = 1e-8 * right.price.abs().max(1.0);
        assert!(
            (left.price - right.price).abs() <= tolerance,
            "{context}: anchor {index} price {} vs {} (tolerance {tolerance})",
            left.price,
            right.price
        );
    }
}

#[test]
fn ctrl_hold_snaps_trendline_creation_and_release_restores_free_preview() {
    let root = TestRoot::new();
    let mut t = TestApp::launch(&root, BARS);
    let plot = plot_rect(&t);
    let p1 = Point::new(plot.x + plot.w * 0.30 + 2.5, plot.y + plot.h * 0.36 + 1.0);
    let p2 = Point::new(plot.x + plot.w * 0.58 - 2.5, plot.y + plot.h * 0.57 - 1.0);
    let snapped1 = snap_at(&t, p1, true);
    let snapped2 = snap_at(&t, p2, true);
    let free1 = snap_at(&t, p1, false);
    let free2 = snap_at(&t, p2, false);
    assert!(snapped1.snapped_to_ohlc && snapped2.snapped_to_ohlc);
    assert_ne!(free1.anchor, snapped1.anchor);
    assert_ne!(free2.anchor, snapped2.anchor);
    assert_ne!(free1.anchor.price, snapped1.anchor.price);
    // The snapped anchors are real OHLC values of the bars under the cursor.
    for snapped in [snapped1, snapped2] {
        let bar = t.app.pane_chart(0).unwrap().panes[0]
            .series
            .sample_at(snapped.bar_index.expect("bar index"))
            .expect("bar");
        assert_eq!(snapped.anchor.time, bar.time);
        assert!(
            [bar.open, bar.high, bar.low, bar.close].contains(&snapped.anchor.price),
            "{} must be an OHLC value",
            snapped.anchor.price
        );
    }

    // Hold Ctrl via a modifier event and create a trendline with Ctrl held.
    t.click_id(ids::rail_tool(1));
    t.modifiers_changed(ctrl());
    t.mouse_move_frame(p1.x, p1.y);
    t.mouse_down_mods(p1.x, p1.y, ctrl());
    t.frame();
    t.mouse_move(p2.x, p2.y);
    t.frame();
    t.mouse_down_mods(p2.x, p2.y, ctrl());
    t.frame();
    t.mouse_up_mods(p2.x, p2.y, ctrl());
    t.frame();
    let drawing = t.app.pane_chart(0).unwrap().drawings[0].clone();
    assert_eq!(drawing.tool, DrawingTool::Trendline);
    assert_eq!(drawing.anchors[0], snapped1.anchor);
    assert_eq!(drawing.anchors[1], snapped2.anchor);
    t.modifiers_changed(Modifiers::NONE);

    // Pending preview: releasing Ctrl at the same raw pixel frees the preview immediately and
    // the second click commits the free anchor (no pointer move between release and click).
    t.click_id(ids::rail_tool(1));
    t.modifiers_changed(ctrl());
    t.mouse_move_frame(p1.x, p1.y);
    t.mouse_down_mods(p1.x, p1.y, ctrl());
    t.frame();
    t.mouse_move(p2.x, p2.y);
    t.frame();
    assert!(t.app.pane_chart(0).unwrap().snap_modifier());
    t.modifiers_changed(Modifiers::NONE);
    assert!(!t.app.pane_chart(0).unwrap().snap_modifier());
    t.mouse_down(p2.x, p2.y);
    t.frame();
    t.mouse_up(p2.x, p2.y);
    t.frame();
    let second = t.app.pane_chart(0).unwrap().drawings[1].clone();
    assert_eq!(second.tool, DrawingTool::Trendline);
    assert_eq!(
        second.anchors[0], snapped1.anchor,
        "placed start stays snapped"
    );
    assert_eq!(second.anchors[1].time, free2.anchor.time);
    assert!(
        (second.anchors[1].price - free2.anchor.price).abs() < 1e-6,
        "second anchor {} must equal free {}",
        second.anchors[1].price,
        free2.anchor.price
    );
    assert_ne!(second.anchors[1], snapped2.anchor);
}

#[test]
fn ctrl_handle_resize_snaps_and_release_restores_free_without_extra_move() {
    let root = TestRoot::new();
    let mut t = TestApp::launch(&root, BARS);
    let plot = plot_rect(&t);
    let p1 = (plot.x + plot.w * 0.20, plot.y + plot.h * 0.25);
    let p2 = (plot.x + plot.w * 0.36, plot.y + plot.h * 0.40);
    draw_two_click(&mut t, 1, p1, p2);
    let id = t.app.pane_chart(0).unwrap().drawings[0].id;
    let undo_before = t.app.undo_depth();
    let handle1 = {
        let chart = t.app.pane_chart(0).unwrap();
        let anchor = chart.drawing(id).unwrap().anchors[1];
        chart.data_to_pixel(0, anchor.time, anchor.price).unwrap()
    };
    let target = target_near_high(&t);
    let snapped = snap_at(&t, target, true).anchor;
    let free = snap_at(&t, target, false).anchor;

    t.modifiers_changed(ctrl());
    t.mouse_move_frame(handle1.x, handle1.y);
    t.mouse_down_mods(handle1.x, handle1.y, ctrl());
    t.frame();
    t.mouse_move(target.x, target.y);
    t.frame();
    assert_eq!(
        t.app.pane_chart(0).unwrap().drawing(id).unwrap().anchors[1],
        snapped,
        "Ctrl resize snaps the handle to the bar OHLC"
    );
    assert_eq!(t.app.undo_depth(), undo_before, "drag not committed yet");

    // Release Ctrl at the same raw pixel: the handle returns to its free target at once and the
    // drag is still active.
    t.modifiers_changed(Modifiers::NONE);
    let released = t.app.pane_chart(0).unwrap().drawing(id).unwrap().anchors[1];
    assert_eq!(released.time, free.time);
    assert!((released.price - free.price).abs() < 1e-6);
    assert_ne!(released, snapped);
    assert_eq!(t.app.undo_depth(), undo_before, "release does not commit");
    assert_eq!(t.app.pane_chart(0).unwrap().selection, Some(id));

    // Continue the same drag without Ctrl and commit it with one undo step.
    let target2 = Point::new(target.x - 19.0, target.y + 11.0);
    let expected2 = snap_at(&t, target2, false).anchor;
    t.mouse_move(target2.x, target2.y);
    t.frame();
    let moved = t.app.pane_chart(0).unwrap().drawing(id).unwrap().anchors[1];
    assert_eq!(moved.time, expected2.time);
    assert!((moved.price - expected2.price).abs() < 1e-6);
    assert_ne!(moved, released);
    t.mouse_up(target2.x, target2.y);
    t.frame();
    t.frame();
    assert_eq!(t.app.undo_depth(), undo_before + 1);
    assert_eq!(
        t.app.pane_chart(0).unwrap().drawing(id).unwrap().anchors[1],
        moved
    );
}

#[test]
fn ctrl_body_drag_snaps_grabbed_point_and_release_mid_drag_keeps_drag() {
    let root = TestRoot::new();
    let mut t = TestApp::launch(&root, BARS);
    let plot = plot_rect(&t);
    let p1 = (plot.x + plot.w * 0.18, plot.y + plot.h * 0.22);
    let p2 = (plot.x + plot.w * 0.34, plot.y + plot.h * 0.38);
    draw_two_click(&mut t, 1, p1, p2);
    let id = t.app.pane_chart(0).unwrap().drawings[0].id;
    let tf = chart_transform(&t);
    let start = t
        .app
        .pane_chart(0)
        .unwrap()
        .drawing(id)
        .unwrap()
        .anchors
        .clone();
    let a = tf.anchor_to_point(&start[0]);
    let b = tf.anchor_to_point(&start[1]);
    let press = Point::new((a.x + b.x) * 0.5, (a.y + b.y) * 0.5);
    let grab = tf.point_to_anchor(press);
    let target = target_near_high(&t);
    let snapped = snap_at(&t, target, true).anchor;
    let time_delta = snapped.time - grab.time;
    let price_delta = snapped.price - grab.price;
    let expected_snap: Vec<DataAnchor> = start
        .iter()
        .map(|anchor| DataAnchor::new(anchor.time + time_delta, anchor.price + price_delta))
        .collect();
    let expected_free = free_translation(&start, &tf, target.x - press.x, target.y - press.y);
    let undo_before = t.app.undo_depth();

    t.mouse_move_frame(press.x, press.y);
    t.mouse_down(press.x, press.y);
    t.frame();
    // A sub-threshold free move is not committed as an undo step; dragging further and
    // pressing Ctrl mid-drag engages snapping without cloning (P2-29).
    t.mouse_move(press.x + 1.0, press.y);
    t.frame();
    assert_eq!(
        t.app.undo_depth(),
        undo_before,
        "sub-threshold move is not committed"
    );
    // Moving beyond the threshold starts a free drag; pressing Ctrl mid-drag snaps it.
    t.mouse_move(target.x, target.y);
    t.frame();
    t.modifiers_changed(ctrl());
    t.frame();
    let snapped_anchors = t
        .app
        .pane_chart(0)
        .unwrap()
        .drawing(id)
        .unwrap()
        .anchors
        .clone();
    assert_eq!(snapped_anchors, expected_snap);
    assert_eq!(t.app.undo_depth(), undo_before);

    // Release Ctrl at the same raw pixel: free translation from the raw pointer delta from the
    // drag start is restored immediately; the drag is neither committed nor lost.
    t.modifiers_changed(Modifiers::NONE);
    let released = t
        .app
        .pane_chart(0)
        .unwrap()
        .drawing(id)
        .unwrap()
        .anchors
        .clone();
    assert_anchors_close(&released, &expected_free, "released body drag");
    assert_ne!(released, snapped_anchors);
    assert_eq!(t.app.undo_depth(), undo_before);
    assert_eq!(t.app.pane_chart(0).unwrap().selection, Some(id));

    // Continue the same drag free and commit with one undo step.
    let target2 = Point::new(target.x - 23.0, target.y + 14.0);
    let expected_free2 = free_translation(&start, &tf, target2.x - press.x, target2.y - press.y);
    t.mouse_move(target2.x, target2.y);
    t.frame();
    let moved = t
        .app
        .pane_chart(0)
        .unwrap()
        .drawing(id)
        .unwrap()
        .anchors
        .clone();
    assert_anchors_close(&moved, &expected_free2, "continued free body drag");
    t.mouse_up(target2.x, target2.y);
    t.frame();
    t.frame();
    assert_eq!(t.app.undo_depth(), undo_before + 1);
    assert_anchors_close(
        &t.app.pane_chart(0).unwrap().drawing(id).unwrap().anchors,
        &expected_free2,
        "committed free body drag",
    );

    // Pressing Ctrl mid-drag snaps the active point without losing the drag.
    let start2 = moved.clone();
    let a2 = tf.anchor_to_point(&start2[0]);
    let b2 = tf.anchor_to_point(&start2[1]);
    let press2 = Point::new((a2.x + b2.x) * 0.5, (a2.y + b2.y) * 0.5);
    let grab2 = tf.point_to_anchor(press2);
    let mid = Point::new(plot.x + plot.w * 0.48, plot.y + plot.h * 0.50);
    let free_mid = free_translation(&start2, &tf, mid.x - press2.x, mid.y - press2.y);
    let snapped_mid = snap_at(&t, mid, true);
    assert!(snapped_mid.snapped_to_ohlc);
    let mid_time_delta = snapped_mid.anchor.time - grab2.time;
    let mid_price_delta = snapped_mid.anchor.price - grab2.price;
    let expected_mid_snap: Vec<DataAnchor> = start2
        .iter()
        .map(|anchor| DataAnchor::new(anchor.time + mid_time_delta, anchor.price + mid_price_delta))
        .collect();
    let undo_before2 = t.app.undo_depth();
    t.mouse_move_frame(press2.x, press2.y);
    t.mouse_down(press2.x, press2.y);
    t.frame();
    t.mouse_move(mid.x, mid.y);
    t.frame();
    assert_anchors_close(
        &t.app.pane_chart(0).unwrap().drawing(id).unwrap().anchors,
        &free_mid,
        "free drag before pressing Ctrl",
    );
    t.modifiers_changed(ctrl());
    assert_eq!(
        t.app.pane_chart(0).unwrap().drawing(id).unwrap().anchors,
        expected_mid_snap,
        "pressing Ctrl mid-drag snaps the active point"
    );
    t.mouse_up_mods(mid.x, mid.y, ctrl());
    t.frame();
    t.frame();
    assert_eq!(t.app.undo_depth(), undo_before2 + 1);
    assert_eq!(
        t.app.pane_chart(0).unwrap().drawing(id).unwrap().anchors,
        expected_mid_snap
    );
    t.modifiers_changed(Modifiers::NONE);
}

#[test]
fn crosshair_ctrl_snap_and_release_recomputes_without_mouse_move() {
    let root = TestRoot::new();
    let mut t = TestApp::launch(&root, BARS);
    let plot = plot_rect(&t);
    let point = Point::new(plot.x + plot.w * 0.42 + 2.0, plot.y + plot.h * 0.45 + 1.0);
    let snapped = snap_at(&t, point, true);
    let free = snap_at(&t, point, false);
    assert!(snapped.snapped_to_ohlc);
    assert_ne!(free.anchor.price, snapped.anchor.price);
    let bar_index = snapped.bar_index.expect("bar index");

    t.mouse_move_frame(point.x, point.y);
    let info = t
        .app
        .pane_chart(0)
        .unwrap()
        .crosshair_info()
        .expect("crosshair");
    assert!(!info.snapped_to_ohlc);
    assert_eq!(info.bar_index, Some(bar_index));
    assert!((info.price - free.anchor.price).abs() < 1e-6);

    // Ctrl held with no pointer move snaps the crosshair price immediately.
    t.modifiers_changed(ctrl());
    let info = t
        .app
        .pane_chart(0)
        .unwrap()
        .crosshair_info()
        .expect("crosshair");
    assert!(info.snapped_to_ohlc);
    assert_eq!(info.price, snapped.anchor.price);
    assert_eq!(info.bar_index, Some(bar_index));

    // Releasing Ctrl reverts to the free price at the same raw pixel immediately.
    t.modifiers_changed(Modifiers::NONE);
    let info = t
        .app
        .pane_chart(0)
        .unwrap()
        .crosshair_info()
        .expect("crosshair");
    assert!(!info.snapped_to_ohlc);
    assert_eq!(info.bar_index, Some(bar_index));
    assert!((info.price - free.anchor.price).abs() < 1e-6);

    // Losing window focus releases a held Ctrl (the snap modifier) without a key-up event.
    t.modifiers_changed(ctrl());
    assert!(
        t.app
            .pane_chart(0)
            .unwrap()
            .crosshair_info()
            .unwrap()
            .snapped_to_ohlc
    );
    t.events.push(InputEvent::Focused(false));
    t.frame();
    assert!(!t.app.pane_chart(0).unwrap().snap_modifier());
    assert!(t.app.pane_chart(0).unwrap().crosshair_info().is_none());
    t.mouse_move_frame(point.x, point.y);
    let info = t
        .app
        .pane_chart(0)
        .unwrap()
        .crosshair_info()
        .expect("crosshair");
    assert!(
        !info.snapped_to_ohlc,
        "focus loss cleared the snap modifier"
    );
    assert!((info.price - free.anchor.price).abs() < 1e-6);
}

#[test]
fn ctrl_multi_selection_drag_snaps_all_and_release_reverts_all() {
    let root = TestRoot::new();
    let mut t = TestApp::launch(&root, BARS);
    let plot = plot_rect(&t);
    let a_p1 = (plot.x + plot.w * 0.15, plot.y + plot.h * 0.20);
    let a_p2 = (plot.x + plot.w * 0.30, plot.y + plot.h * 0.35);
    let b_p1 = (plot.x + plot.w * 0.56, plot.y + plot.h * 0.55);
    let b_p2 = (plot.x + plot.w * 0.73, plot.y + plot.h * 0.75);
    draw_two_click(&mut t, 5, a_p1, a_p2);
    draw_two_click(&mut t, 5, b_p1, b_p2);
    let (a_id, b_id) = {
        let drawings = &t.app.pane_chart(0).unwrap().drawings;
        (drawings[0].id, drawings[1].id)
    };
    let a_center = ((a_p1.0 + a_p2.0) * 0.5, (a_p1.1 + a_p2.1) * 0.5);
    let b_center = ((b_p1.0 + b_p2.0) * 0.5, (b_p1.1 + b_p2.1) * 0.5);

    // Click A alone, then Ctrl+click B to build the multi-selection with B as primary.
    t.click_at(a_center.0, a_center.1);
    assert_eq!(t.app.selected_drawings(), &[a_id]);
    t.ctrl_click_at(b_center.0, b_center.1);
    assert_eq!(t.app.selected_drawings(), &[a_id, b_id]);
    assert_eq!(t.app.pane_chart(0).unwrap().selection, Some(b_id));

    let tf = chart_transform(&t);
    let before_a = t
        .app
        .pane_chart(0)
        .unwrap()
        .drawing(a_id)
        .unwrap()
        .anchors
        .clone();
    let before_b = t
        .app
        .pane_chart(0)
        .unwrap()
        .drawing(b_id)
        .unwrap()
        .anchors
        .clone();
    let press = Point::new(b_center.0, b_center.1);
    let grab = tf.point_to_anchor(press);
    let target = target_near_high(&t);
    let snapped = snap_at(&t, target, true).anchor;
    let time_delta = snapped.time - grab.time;
    let price_delta = snapped.price - grab.price;
    let expected_b: Vec<DataAnchor> = before_b
        .iter()
        .map(|anchor| DataAnchor::new(anchor.time + time_delta, anchor.price + price_delta))
        .collect();
    let expected_a: Vec<DataAnchor> = before_a
        .iter()
        .map(|anchor| DataAnchor::new(anchor.time + time_delta, anchor.price + price_delta))
        .collect();
    let free_a = free_translation(&before_a, &tf, target.x - press.x, target.y - press.y);
    let free_b = free_translation(&before_b, &tf, target.x - press.x, target.y - press.y);
    let undo_before = t.app.undo_depth();

    // Drag the primary drawing body and press Ctrl mid-drag: both drawings snap by the same
    // data-space delta (Ctrl held at press clones per P2-29).
    t.mouse_move_frame(press.x, press.y);
    t.mouse_down(press.x, press.y);
    t.frame();
    t.mouse_move(target.x, target.y);
    t.frame();
    t.modifiers_changed(ctrl());
    t.frame();
    assert_eq!(
        t.app.pane_chart(0).unwrap().drawing(b_id).unwrap().anchors,
        expected_b
    );
    assert_anchors_close(
        &t.app.pane_chart(0).unwrap().drawing(a_id).unwrap().anchors,
        &expected_a,
        "multi drag snapped",
    );

    // Releasing Ctrl at the same pixel reverts both drawings immediately.
    t.modifiers_changed(Modifiers::NONE);
    assert_anchors_close(
        &t.app.pane_chart(0).unwrap().drawing(b_id).unwrap().anchors,
        &free_b,
        "multi drag released primary",
    );
    assert_anchors_close(
        &t.app.pane_chart(0).unwrap().drawing(a_id).unwrap().anchors,
        &free_a,
        "multi drag released other",
    );
    assert_eq!(t.app.undo_depth(), undo_before);

    // The multi-drag commits as one undo step and the selection stays intact.
    t.mouse_up(target.x, target.y);
    t.frame();
    t.frame();
    assert_eq!(t.app.undo_depth(), undo_before + 1);
    assert_eq!(t.app.selected_drawings(), &[a_id, b_id]);
    assert_anchors_close(
        &t.app.pane_chart(0).unwrap().drawing(a_id).unwrap().anchors,
        &free_a,
        "multi drag committed other",
    );
    assert_anchors_close(
        &t.app.pane_chart(0).unwrap().drawing(b_id).unwrap().anchors,
        &free_b,
        "multi drag committed primary",
    );

    // A Ctrl+click without movement still toggles the primary drawing out of the selection.
    let current_b = t
        .app
        .pane_chart(0)
        .unwrap()
        .drawing(b_id)
        .unwrap()
        .anchors
        .clone();
    let q0 = tf.anchor_to_point(&current_b[0]);
    let q1 = tf.anchor_to_point(&current_b[1]);
    let new_b_center = ((q0.x + q1.x) * 0.5, (q0.y + q1.y) * 0.5);
    t.ctrl_click_at(new_b_center.0, new_b_center.1);
    assert_eq!(t.app.selected_drawings(), &[a_id]);
    assert_eq!(t.app.pane_chart(0).unwrap().selection, Some(a_id));
    t.modifiers_changed(Modifiers::NONE);
}
