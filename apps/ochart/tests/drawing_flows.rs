//! Drawing command system integration tests: all eight tools, magnet snapping, Shift angle
//! constraint, selection/multi-select, move/resize, duplicate/copy/paste/delete, lock/hide,
//! z-order, 100+ undo steps, workspace persistence round trip.

mod common;

use common::{TestApp, TestRoot};
use ochart::commands::*;
use ochart::ids;
use ochart::state::{DEMO_END_TIME_MS, Dialog};
use ochart_core::{ClosedBar, SeriesKey, Timeframe};
use ochart_data::demo_bars;
use ochart_engine::{DataAnchor, Drawing, DrawingTool, fibonacci_prices, measure_stats};
use ochart_platform::{Key, Modifiers};

const BARS: usize = 160;

fn plot_rect(t: &TestApp) -> ochart_render::Rect {
    t.app.pane_chart(0).unwrap().plot_rect(0).expect("plot")
}

fn draw_two_click(t: &mut TestApp, tool_index: usize, p1: (f32, f32), p2: (f32, f32)) {
    t.click_id(ids::rail_tool(tool_index));
    t.click_at(p1.0, p1.1);
    t.click_at(p2.0, p2.1);
}

fn draw_one_click(t: &mut TestApp, tool_index: usize, p: (f32, f32)) {
    t.click_id(ids::rail_tool(tool_index));
    t.click_at(p.0, p.1);
}

fn anchors_close(a: &[DataAnchor], b: &[DataAnchor]) -> bool {
    a.len() == b.len()
        && a.iter()
            .zip(b.iter())
            .all(|(left, right)| left.time == right.time && (left.price - right.price).abs() < 1e-3)
}

#[test]
fn all_eight_tools_create_data_space_geometry_labels_and_stats() {
    let root = TestRoot::new();
    let mut t = TestApp::launch(&root, BARS);
    let plot = plot_rect(&t);
    let p1 = (plot.x + plot.w * 0.28, plot.y + plot.h * 0.30);
    let p2 = (plot.x + plot.w * 0.52, plot.y + plot.h * 0.58);
    let tools: [(usize, DrawingTool, usize); 8] = [
        (1, DrawingTool::Trendline, 2),
        (2, DrawingTool::Ray, 2),
        (3, DrawingTool::HorizontalLine, 1),
        (4, DrawingTool::VerticalLine, 1),
        (5, DrawingTool::Rectangle, 2),
        (6, DrawingTool::Fibonacci, 2),
        (7, DrawingTool::Text, 1),
        (8, DrawingTool::Measure, 2),
    ];
    for (index, (rail_index, tool, anchor_count)) in tools.into_iter().enumerate() {
        let before = t.app.pane_chart(0).unwrap().drawings.len();
        let offset = index as f32 * 6.0;
        let start = (p1.0 + offset, p1.1 + offset);
        let end = (p2.0 + offset, p2.1 + offset);
        if tool.requires_two_clicks() {
            draw_two_click(&mut t, rail_index, start, end);
        } else {
            draw_one_click(&mut t, rail_index, start);
        }
        assert_eq!(
            t.app.pane_chart(0).unwrap().drawing_tool,
            DrawingTool::Select,
            "{tool:?} returns to Select after placing"
        );
        let drawings = &t.app.pane_chart(0).unwrap().drawings;
        assert_eq!(drawings.len(), before + 1, "{tool:?} created");
        let drawing = drawings.last().unwrap().clone();
        assert_eq!(drawing.tool, tool);
        assert_eq!(drawing.anchors.len(), anchor_count, "{tool:?} anchors");
        assert!(drawing.visible && !drawing.locked);
        for anchor in &drawing.anchors {
            assert!(anchor.time > 0, "data-space time anchor");
            assert!(
                anchor.price.is_finite() && anchor.price > 0.0,
                "data-space price anchor"
            );
        }
        assert_eq!(t.app.selected_drawings(), &[drawing.id]);
        match tool {
            DrawingTool::Text => {
                assert_eq!(t.app.dialog(), Some(Dialog::DrawingText));
                t.set_text_input(ids::drawing_text_input(), "Breakout");
                t.click_id(ids::drawing_text_apply());
                assert_eq!(t.app.dialog(), None);
                let drawing = t
                    .app
                    .pane_chart(0)
                    .unwrap()
                    .drawing(drawing.id)
                    .unwrap()
                    .clone();
                assert_eq!(drawing.text.as_deref(), Some("Breakout"));
                t.frame();
                let texts: Vec<String> = t
                    .output()
                    .display_list
                    .items
                    .iter()
                    .filter_map(|item| match item {
                        ochart_render::DisplayItem::Text { text, .. } => Some(text.clone()),
                        _ => None,
                    })
                    .collect();
                assert!(texts.iter().any(|text| text == "Breakout"), "{texts:?}");
            }
            DrawingTool::Measure => {
                let stats = measure_stats(&drawing, 60_000).expect("measure stats");
                assert!(stats.duration_ms.abs() >= 0);
                assert!(stats.price_delta.is_finite());
                assert!(stats.percent.is_finite());
            }
            DrawingTool::Fibonacci => {
                let prices = fibonacci_prices(&drawing);
                assert_eq!(prices.len(), 7, "seven retracement levels");
                t.frame();
                let texts: Vec<String> = t
                    .output()
                    .display_list
                    .items
                    .iter()
                    .filter_map(|item| match item {
                        ochart_render::DisplayItem::Text { text, .. } => Some(text.clone()),
                        _ => None,
                    })
                    .collect();
                assert!(
                    texts.iter().any(|text| text.starts_with("0.618 ")),
                    "fib level label rendered: {texts:?}"
                );
            }
            _ => {}
        }
    }
    assert_eq!(t.app.pane_chart(0).unwrap().drawings.len(), 8);
    // Selection handles are drawn for the selected (last) drawing: display list has the
    // handle fill colour squares.
    t.frame();
    let chart = t.app.pane_chart(0).unwrap();
    let handle_fill = chart.theme.handle_fill;
    let handles = t
        .output()
        .display_list
        .items
        .iter()
        .filter(|item| {
            matches!(
                item,
                ochart_render::DisplayItem::Rect { fill: Some(fill), .. } if *fill == handle_fill
            )
        })
        .count();
    assert!(handles >= 2, "expected selection handles, found {handles}");
}

#[test]
fn magnet_snaps_to_ohlc_and_shift_constrains_trendline_angle() {
    let root = TestRoot::new();
    let mut t = TestApp::launch(&root, BARS);
    let plot = plot_rect(&t);
    // Turn magnet on from the rail.
    t.click_id(ids::rail_magnet());
    assert!(t.app.settings().magnet);
    let click = (plot.x + plot.w * 0.41, plot.y + plot.h * 0.43);
    draw_one_click(&mut t, 3, click); // HorizontalLine: one snapped anchor
    let drawing = t.app.pane_chart(0).unwrap().drawings[0].clone();
    let anchor = drawing.anchors[0];
    let bars: Vec<ClosedBar> = demo_bars(
        &SeriesKey::new("DEMO", "BTCUSD", Timeframe::M1).unwrap(),
        BARS,
        DEMO_END_TIME_MS,
    );
    let bar = bars
        .iter()
        .find(|bar| bar.time() == anchor.time)
        .expect("snapped anchor time matches a bar open time");
    let ohlc = [bar.open(), bar.high(), bar.low(), bar.close()];
    assert!(
        ohlc.iter().any(|price| (price - anchor.price).abs() < 1e-9),
        "magnet anchor price {} must equal an OHLC value {:?}",
        anchor.price,
        ohlc
    );

    // Magnet off for the angle test so free clicks are not snapped to OHLC levels.
    t.click_id(ids::rail_magnet());
    assert!(!t.app.settings().magnet);
    let start = (plot.x + plot.w * 0.30, plot.y + plot.h * 0.40);
    let end = (plot.x + plot.w * 0.48, plot.y + plot.h * 0.52);
    t.click_id(ids::rail_tool(1));
    t.click_at(start.0, start.1);
    let shift = Modifiers::NONE.with_shift();
    t.mouse_move(end.0, end.1);
    t.mouse_down_mods(end.0, end.1, shift);
    t.mouse_up_mods(end.0, end.1, shift);
    t.frame();
    t.frame();
    let trend = t
        .app
        .pane_chart(0)
        .unwrap()
        .drawings
        .last()
        .unwrap()
        .clone();
    assert_eq!(trend.tool, DrawingTool::Trendline);
    assert_eq!(trend.anchors.len(), 2);
    let chart = t.app.pane_chart(0).unwrap();
    let a = chart
        .data_to_pixel(0, trend.anchors[0].time, trend.anchors[0].price)
        .unwrap();
    let b = chart
        .data_to_pixel(0, trend.anchors[1].time, trend.anchors[1].price)
        .unwrap();
    let dx = (b.x - a.x).abs();
    let dy = (b.y - a.y).abs();
    let angle = dy.atan2(dx).to_degrees();
    let off = (angle % 45.0).min(45.0 - (angle % 45.0));
    assert!(
        off < 1.5,
        "Shift must snap to 45 degree steps: dx={dx} dy={dy} angle={angle}"
    );
}

#[test]
fn select_multi_move_resize_duplicate_copy_paste_delete_lock_hide_and_zorder() {
    let root = TestRoot::new();
    let mut t = TestApp::launch(&root, BARS);
    let plot = plot_rect(&t);
    let a_p1 = (plot.x + plot.w * 0.18, plot.y + plot.h * 0.20);
    let a_p2 = (plot.x + plot.w * 0.32, plot.y + plot.h * 0.38);
    let b_p1 = (plot.x + plot.w * 0.58, plot.y + plot.h * 0.58);
    let b_p2 = (plot.x + plot.w * 0.72, plot.y + plot.h * 0.78);
    draw_two_click(&mut t, 5, a_p1, a_p2);
    draw_two_click(&mut t, 5, b_p1, b_p2);
    let (a_id, b_id) = {
        let drawings = &t.app.pane_chart(0).unwrap().drawings;
        (drawings[0].id, drawings[1].id)
    };
    assert_ne!(a_id, b_id);
    let a_center = ((a_p1.0 + a_p2.0) * 0.5, (a_p1.1 + a_p2.1) * 0.5);
    let b_center = ((b_p1.0 + b_p2.0) * 0.5, (b_p1.1 + b_p2.1) * 0.5);
    let empty = (plot.x + plot.w * 0.90, plot.y + plot.h * 0.92);

    // Click empty space clears the selection, click A selects only A.
    t.click_at(empty.0, empty.1);
    assert!(t.app.selected_drawings().is_empty());
    t.click_at(a_center.0, a_center.1);
    assert_eq!(t.app.selected_drawings(), &[a_id]);
    // Ctrl+click B extends the multi-selection; B becomes the primary.
    t.ctrl_click_at(b_center.0, b_center.1);
    assert_eq!(t.app.selected_drawings(), &[a_id, b_id]);
    assert_eq!(t.app.pane_chart(0).unwrap().selection, Some(b_id));
    // Ctrl+click B again removes it from the multi-selection.
    t.ctrl_click_at(b_center.0, b_center.1);
    assert_eq!(t.app.selected_drawings(), &[a_id]);
    assert_eq!(t.app.pane_chart(0).unwrap().selection, Some(a_id));
    t.ctrl_click_at(b_center.0, b_center.1);
    assert_eq!(t.app.selected_drawings(), &[a_id, b_id]);

    // Multi-select drag on B's body moves B and translates A by the same data-space delta.
    let before_a = t.app.pane_chart(0).unwrap().drawings[0].anchors.clone();
    let before_b = t.app.pane_chart(0).unwrap().drawings[1].anchors.clone();
    let depth_before = t.app.undo_depth();
    t.drag(
        b_center,
        (b_center.0 + 34.0, b_center.1 + 18.0),
        Modifiers::NONE,
    );
    let moved_a = t.app.pane_chart(0).unwrap().drawings[0].anchors.clone();
    let moved_b = t.app.pane_chart(0).unwrap().drawings[1].anchors.clone();
    assert_ne!(moved_b, before_b, "dragged drawing moved");
    assert_ne!(moved_a, before_a, "other selected drawing moved too");
    let delta_a_time = moved_a[0].time - before_a[0].time;
    let delta_b_time = moved_b[0].time - before_b[0].time;
    assert_eq!(
        delta_a_time, delta_b_time,
        "same time delta for both drawings"
    );
    assert!(
        (moved_a[0].price - before_a[0].price - (moved_b[0].price - before_b[0].price)).abs()
            < 1e-6
    );
    assert_eq!(
        t.app.undo_depth(),
        depth_before + 1,
        "one undo step for the multi-drag"
    );

    // Undo restores both; redo re-applies both.
    assert!(t.app.undo());
    assert!(anchors_close(
        &t.app.pane_chart(0).unwrap().drawings[0].anchors,
        &before_a
    ));
    assert!(anchors_close(
        &t.app.pane_chart(0).unwrap().drawings[1].anchors,
        &before_b
    ));
    assert!(t.app.redo());
    assert!(anchors_close(
        &t.app.pane_chart(0).unwrap().drawings[1].anchors,
        &moved_b
    ));
    assert!(t.app.undo());
    // Reset selection to only A.
    t.click_at(empty.0, empty.1);
    t.click_at(a_center.0, a_center.1);
    assert_eq!(t.app.selected_drawings(), &[a_id]);

    // Resize via the top-left handle of A.
    let anchor0 = t.app.pane_chart(0).unwrap().drawings[0].anchors[0];
    let handle_px = t
        .app
        .pane_chart(0)
        .unwrap()
        .data_to_pixel(0, anchor0.time, anchor0.price)
        .expect("anchor pixel");
    let depth_before = t.app.undo_depth();
    t.drag(
        (handle_px.x, handle_px.y),
        (handle_px.x + 26.0, handle_px.y + 14.0),
        Modifiers::NONE,
    );
    let resized = t.app.pane_chart(0).unwrap().drawings[0].clone();
    assert_ne!(resized.anchors[0], anchor0, "handle drag resized anchor 0");
    let depth_after_resize = t.app.undo_depth();
    assert_eq!(depth_after_resize, depth_before + 1);
    assert!(t.app.undo());
    assert!(anchors_close(
        &t.app.pane_chart(0).unwrap().drawings[0].anchors,
        &before_a
    ));

    // Duplicate selection: fresh id, shifted one bar, unlocked, selected.
    t.click_at(a_center.0, a_center.1);
    assert!(t.app.run_command(CMD_DRAW_DUPLICATE));
    let drawings = &t.app.pane_chart(0).unwrap().drawings;
    assert_eq!(drawings.len(), 3);
    let dup = drawings[2].clone();
    assert!(!drawings.iter().take(2).any(|drawing| drawing.id == dup.id));
    assert_eq!(t.app.selected_drawings(), &[dup.id]);
    let source = &drawings[0];
    assert_eq!(dup.anchors[0].time, source.anchors[0].time + 60_000);
    assert!(t.app.undo());
    assert_eq!(t.app.pane_chart(0).unwrap().drawings.len(), 2);

    // Copy A, paste into the pane: pasted drawing is a one-bar-shifted copy, selected.
    t.click_at(a_center.0, a_center.1);
    assert_eq!(t.app.selected_drawings(), &[a_id]);
    assert!(t.app.run_command(CMD_DRAW_COPY));
    assert!(t.app.run_command(CMD_DRAW_PASTE));
    let drawings = &t.app.pane_chart(0).unwrap().drawings;
    assert_eq!(drawings.len(), 3);
    let pasted = drawings[2].clone();
    assert_eq!(pasted.tool, DrawingTool::Rectangle);
    assert_eq!(pasted.anchors.len(), 2);
    assert_eq!(pasted.anchors[0].time, before_a[0].time + 60_000);
    assert_eq!(t.app.selected_drawings(), &[pasted.id]);
    // Cut A removes it; paste puts it back.
    assert!(t.app.run_command(CMD_DRAW_CUT));
    assert_eq!(t.app.pane_chart(0).unwrap().drawings.len(), 2);
    assert!(t.app.run_command(CMD_DRAW_PASTE));
    assert_eq!(t.app.pane_chart(0).unwrap().drawings.len(), 3);
    // Undo paste, undo cut, undo paste -> back to 2 drawings.
    assert!(t.app.undo());
    assert!(t.app.undo());
    assert!(t.app.undo());
    assert_eq!(t.app.pane_chart(0).unwrap().drawings.len(), 2);
    assert!(t.app.pane_chart(0).unwrap().drawing(a_id).is_some());

    // Lock: locked drawings ignore hit-testing and cannot be dragged; toggle unlocks.
    t.click_at(a_center.0, a_center.1);
    assert!(t.app.run_command(CMD_DRAW_LOCK));
    assert!(t.app.pane_chart(0).unwrap().drawings[0].locked);
    let locked_before = t.app.pane_chart(0).unwrap().drawings[0].anchors.clone();
    t.drag(
        a_center,
        (a_center.0 + 40.0, a_center.1 + 20.0),
        Modifiers::NONE,
    );
    assert_eq!(
        t.app.pane_chart(0).unwrap().drawings[0].anchors,
        locked_before
    );
    // Locked drawings cannot be hit-tested; unlock all restores editability.
    assert!(t.app.run_command(CMD_DRAW_UNLOCK_ALL));
    assert!(!t.app.pane_chart(0).unwrap().drawings[0].locked);

    // Hide selection makes it invisible and clears selection; Show all restores visibility.
    t.click_at(a_center.0, a_center.1);
    assert_eq!(t.app.selected_drawings(), &[a_id]);
    assert!(t.app.run_command(CMD_DRAW_HIDE));
    assert!(!t.app.pane_chart(0).unwrap().drawings[0].visible);
    assert!(t.app.selected_drawings().is_empty());
    assert!(t.app.run_command(CMD_DRAW_SHOW_ALL));
    assert!(t.app.pane_chart(0).unwrap().drawings[0].visible);

    // Z-order: front/back/raise/lower change vector order.
    t.click_at(a_center.0, a_center.1);
    assert_eq!(t.app.pane_chart(0).unwrap().drawings[0].id, a_id);
    assert!(t.app.run_command(CMD_DRAW_FRONT));
    assert_eq!(
        t.app.pane_chart(0).unwrap().drawings.last().unwrap().id,
        a_id
    );
    assert!(t.app.run_command(CMD_DRAW_BACK));
    assert_eq!(t.app.pane_chart(0).unwrap().drawings[0].id, a_id);
    assert!(t.app.run_command(CMD_DRAW_RAISE));
    assert_eq!(t.app.pane_chart(0).unwrap().drawings[1].id, a_id);
    assert!(t.app.run_command(CMD_DRAW_LOWER));
    assert_eq!(t.app.pane_chart(0).unwrap().drawings[0].id, a_id);

    // Delete via command and Delete shortcut.
    assert!(t.app.run_command(CMD_DRAW_DELETE));
    assert_eq!(t.app.pane_chart(0).unwrap().drawings.len(), 1);
    assert_eq!(t.app.pane_chart(0).unwrap().drawings[0].id, b_id);
    t.click_at(b_center.0, b_center.1);
    assert_eq!(t.app.selected_drawings(), &[b_id]);
    t.key(Key::Delete);
    assert!(t.app.pane_chart(0).unwrap().drawings.is_empty());
    // Undo brings the last deleted drawing back.
    assert!(t.app.undo());
    assert_eq!(t.app.pane_chart(0).unwrap().drawings.len(), 1);
}

#[test]
fn text_edit_cancel_and_f2_edit_are_undoable() {
    let root = TestRoot::new();
    let mut t = TestApp::launch(&root, BARS);
    let plot = plot_rect(&t);
    draw_one_click(&mut t, 7, (plot.x + plot.w * 0.3, plot.y + plot.h * 0.3));
    assert_eq!(t.app.dialog(), Some(Dialog::DrawingText));
    // Cancel leaves the text unset (the engine renders the placeholder).
    t.click_id(ids::drawing_text_cancel());
    assert_eq!(t.app.dialog(), None);
    let id = t.app.pane_chart(0).unwrap().drawings[0].id;
    assert_eq!(t.app.pane_chart(0).unwrap().drawings[0].text, None);
    // F2 opens the editor for the selected text drawing.
    t.key(Key::F2);
    assert_eq!(t.app.dialog(), Some(Dialog::DrawingText));
    t.set_text_input(ids::drawing_text_input(), "Resistance");
    t.key(Key::Enter);
    assert_eq!(t.app.dialog(), None);
    assert_eq!(
        t.app
            .pane_chart(0)
            .unwrap()
            .drawing(id)
            .unwrap()
            .text
            .as_deref(),
        Some("Resistance")
    );
    assert!(t.app.undo());
    assert_eq!(t.app.pane_chart(0).unwrap().drawing(id).unwrap().text, None);
    assert!(t.app.redo());
    assert_eq!(
        t.app
            .pane_chart(0)
            .unwrap()
            .drawing(id)
            .unwrap()
            .text
            .as_deref(),
        Some("Resistance")
    );
}

#[test]
fn drawing_undo_redo_covers_more_than_100_edits() {
    let root = TestRoot::new();
    let mut t = TestApp::launch(&root, 200);
    let plot = plot_rect(&t);
    assert!(t.app.undo_capacity() >= 100);
    for index in 0..105 {
        assert!(
            t.app
                .run_command(&tool_command(DrawingTool::HorizontalLine))
        );
        let y = plot.y + 12.0 + (index % 40) as f32 * 5.0;
        t.click_at(plot.x + plot.w * 0.5, y);
        assert_eq!(t.app.pane_chart(0).unwrap().drawings.len(), index + 1);
    }
    assert!(t.app.undo_depth() >= 105);
    let mut undone = 0;
    while t.app.undo() {
        undone += 1;
    }
    assert!(undone >= 105, "undid {undone} drawing edits");
    assert!(t.app.pane_chart(0).unwrap().drawings.is_empty());
    assert_eq!(t.app.undo_depth(), 0);
    for _ in 0..undone {
        assert!(t.app.redo());
    }
    assert_eq!(t.app.pane_chart(0).unwrap().drawings.len(), 105);
    // Clearing redo by a new edit.
    assert!(t.app.undo());
    assert!(t.app.run_command(&tool_command(DrawingTool::VerticalLine)));
    t.click_at(plot.x + plot.w * 0.4, plot.y + plot.h * 0.4);
    assert_eq!(t.app.redo_depth(), 0);
    assert_eq!(t.app.pane_chart(0).unwrap().drawings.len(), 105);
}

#[test]
fn drawings_persist_in_workspace_and_restore_after_restart() {
    let root = TestRoot::new();
    let mut t = TestApp::launch(&root, BARS);
    let plot = plot_rect(&t);
    let p1 = (plot.x + plot.w * 0.25, plot.y + plot.h * 0.25);
    let p2 = (plot.x + plot.w * 0.50, plot.y + plot.h * 0.50);
    let p3 = (plot.x + plot.w * 0.60, plot.y + plot.h * 0.62);
    let p4 = (plot.x + plot.w * 0.80, plot.y + plot.h * 0.80);
    draw_two_click(&mut t, 1, p1, p2); // Trendline
    draw_two_click(&mut t, 6, p1, (p2.0, p3.1)); // Fibonacci
    draw_one_click(&mut t, 7, (plot.x + plot.w * 0.35, plot.y + plot.h * 0.70)); // Text
    t.set_text_input(ids::drawing_text_input(), "Support");
    t.click_id(ids::drawing_text_apply());
    assert!(t.app.run_command(CMD_DRAW_LOCK)); // lock the text drawing
    draw_two_click(&mut t, 8, p2, p4); // Measure
    assert!(t.app.run_command(CMD_DRAW_HIDE)); // hide the measure drawing
    draw_one_click(&mut t, 3, (plot.x + plot.w * 0.4, plot.y + plot.h * 0.45)); // Horizontal line
    let before: Vec<Drawing> = t.app.pane_chart(0).unwrap().snapshot_drawings();
    assert_eq!(before.len(), 5);
    assert_eq!(before[2].tool, DrawingTool::Text);
    assert!(before[2].locked);
    assert_eq!(before[3].tool, DrawingTool::Measure);
    assert!(!before[3].visible);
    for drawing in &before {
        assert!(drawing.is_valid());
    }
    t.app.save_snapshot().expect("snapshot");
    t.wait_saved();
    // The saved workspace reopens cleanly (no recovery notice, checksum valid).
    {
        let (store_check, report) =
            ochart_storage::WorkspaceStore::open(root.workspace_dir()).expect("reopen store");
        assert!(report.is_clean(), "warnings: {:?}", report.warnings);
        assert_eq!(store_check.document().drawings.len(), 5);
    }
    drop(t);

    let mut t2 = TestApp::launch(&root, BARS);
    t2.frame();
    assert!(t2.app.recovery_notice().is_none(), "clean reopen");
    let after = t2.app.pane_chart(0).unwrap().snapshot_drawings();
    assert_eq!(after.len(), before.len(), "all five drawings restored");
    for (old, new) in before.iter().zip(after.iter()) {
        assert_eq!(new.tool, old.tool, "order and tool preserved");
        assert!(
            anchors_close(&new.anchors, &old.anchors),
            "data-space anchors restored for {:?}",
            old.tool
        );
        assert_eq!(new.text, old.text);
        assert_eq!(new.locked, old.locked);
        assert_eq!(new.visible, old.visible);
        assert_eq!(new.style.width, old.style.width);
        assert!(
            new.style.color.is_some(),
            "stored color maps to explicit engine color"
        );
    }
    // Restored drawings render: the visible Fibonacci levels and locked text appear.
    t2.frame();
    let texts: Vec<String> = t2
        .output()
        .display_list
        .items
        .iter()
        .filter_map(|item| match item {
            ochart_render::DisplayItem::Text { text, .. } => Some(text.clone()),
            _ => None,
        })
        .collect();
    assert!(texts.iter().any(|text| text == "Support"), "{texts:?}");
    assert!(
        texts.iter().any(|text| text.starts_with("0.618 ")),
        "{texts:?}"
    );
    // Restored text is locked: clicking and dragging it must not move it.
    let text_drawing = after[2].clone();
    let anchor_px = t2
        .app
        .pane_chart(0)
        .unwrap()
        .data_to_pixel(
            0,
            text_drawing.anchors[0].time,
            text_drawing.anchors[0].price,
        )
        .unwrap();
    t2.drag(
        (anchor_px.x + 6.0, anchor_px.y + 4.0),
        (anchor_px.x + 50.0, anchor_px.y + 30.0),
        Modifiers::NONE,
    );
    let restored_text = t2.app.pane_chart(0).unwrap().drawings[2].clone();
    assert!(restored_text.locked);
    assert_eq!(restored_text.anchors, text_drawing.anchors);
}
