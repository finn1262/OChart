//! Issue #68 integration tests: the complete drawing tool set (Circle, Path, Brush, Long/Short
//! Position), restyle properties with undo/redo, per-drawing lock/hide, per-symbol persistence
//! across symbol/timeframe switches and restarts, and the draggable favourites toolbar.

mod common;

use common::{TestApp, TestRoot};
use ochart::commands::*;
use ochart::drawings_ui;
use ochart::ids;
use ochart::state::{
    AutosaveState, DEFAULT_FAVOURITE_TOOLS, DRAWING_COLOR_PRESETS, Dialog, DrawingPropertiesForm,
    LayoutMode,
};
use ochart_core::Timeframe;
use ochart_engine::{
    DataAnchor, Drawing, DrawingId, DrawingStyle, DrawingTool, LineStyle, position_levels,
};
use ochart_platform::{InputEvent, Key, Modifiers};
use ochart_render::{Color, DisplayItem, Rect};
use ochart_storage::{
    Drawing as StoredDrawing, DrawingAnchor, DrawingStyle as StoredStyle,
    LineStyle as StoredLineStyle,
};

const BARS: usize = 160;

fn plot_rect(t: &TestApp) -> Rect {
    t.app.pane_chart(0).unwrap().plot_rect(0).expect("plot")
}

fn chart_rect(t: &TestApp) -> Rect {
    t.app.pane_chart_rect(0).expect("chart rect")
}

fn pt(plot: Rect, fx: f32, fy: f32) -> (f32, f32) {
    (plot.x + plot.w * fx, plot.y + plot.h * fy)
}

fn drawing_count(t: &TestApp) -> usize {
    t.app.pane_chart(0).unwrap().drawings.len()
}

fn last_id(t: &TestApp) -> ochart_engine::DrawingId {
    t.app.pane_chart(0).unwrap().drawings.last().unwrap().id
}

fn anchors_close(a: &[ochart_engine::DataAnchor], b: &[ochart_engine::DataAnchor]) -> bool {
    a.len() == b.len()
        && a.iter()
            .zip(b.iter())
            .all(|(left, right)| left.time == right.time && (left.price - right.price).abs() < 1e-3)
}

fn right_click_at(t: &mut TestApp, x: f32, y: f32) {
    use ochart_platform::{InputEvent, MouseButton};
    t.mouse_move(x, y);
    t.events.push(InputEvent::MouseDown {
        button: MouseButton::Right,
        x,
        y,
        modifiers: Modifiers::NONE,
    });
    t.events.push(InputEvent::MouseUp {
        button: MouseButton::Right,
        x,
        y,
        modifiers: Modifiers::NONE,
    });
    t.frame();
    t.frame();
}

fn draw_trendline(t: &mut TestApp, plot: Rect) -> ochart_engine::DrawingId {
    t.click_id(ids::rail_tool(1));
    let p1 = pt(plot, 0.30, 0.30);
    let p2 = pt(plot, 0.55, 0.46);
    t.click_at(p1.0, p1.1);
    t.click_at(p2.0, p2.1);
    last_id(t)
}

#[test]
fn new_tools_path_brush_positions_creation_selection_move_resize_and_undo() {
    let root = TestRoot::new();
    let mut t = TestApp::launch(&root, BARS);
    let plot = plot_rect(&t);

    // --- Circle: two clicks create an ellipse; select, move, handle-resize, undo/redo. ---
    t.click_id(ids::rail_tool(9));
    let c1 = pt(plot, 0.30, 0.26);
    let c2 = pt(plot, 0.42, 0.42);
    t.click_at(c1.0, c1.1);
    t.click_at(c2.0, c2.1);
    assert_eq!(drawing_count(&t), 1);
    let circle_id = last_id(&t);
    let circle = t
        .app
        .pane_chart(0)
        .unwrap()
        .drawing(circle_id)
        .unwrap()
        .clone();
    assert_eq!(circle.tool, DrawingTool::Circle);
    assert_eq!(circle.anchors.len(), 2);
    assert_eq!(t.app.selected_drawings(), &[circle_id]);
    assert_eq!(
        t.app.pane_chart(0).unwrap().drawing_tool,
        DrawingTool::Select,
        "Circle returns to Select after placement"
    );
    // Move by dragging the ellipse body.
    let centre = ((c1.0 + c2.0) * 0.5, (c1.1 + c2.1) * 0.5);
    t.drag(centre, (centre.0 + 36.0, centre.1 + 24.0), Modifiers::NONE);
    let moved = t
        .app
        .pane_chart(0)
        .unwrap()
        .drawing(circle_id)
        .unwrap()
        .clone();
    assert!(
        !anchors_close(&moved.anchors, &circle.anchors),
        "circle moved"
    );
    let tf = t.app.pane_chart(0).unwrap().transform(0).unwrap();
    let px0 = tf.anchor_to_point(&moved.anchors[0]);
    let px1 = tf.anchor_to_point(&moved.anchors[1]);
    // The moved ellipse still hits on its centre and misses the bounding-box corner outside it.
    let moved_centre = ((px0.x + px1.x) * 0.5, (px0.y + px1.y) * 0.5);
    let empty = pt(plot, 0.92, 0.90);
    t.click_at(empty.0, empty.1);
    assert!(t.app.selected_drawings().is_empty());
    t.click_at(moved_centre.0, moved_centre.1);
    assert_eq!(t.app.selected_drawings(), &[circle_id]);
    // Resize via handle 1.
    t.drag(
        (px1.x, px1.y),
        (px1.x + 24.0, px1.y + 16.0),
        Modifiers::NONE,
    );
    let resized = t
        .app
        .pane_chart(0)
        .unwrap()
        .drawing(circle_id)
        .unwrap()
        .clone();
    assert!(
        !anchors_close(&resized.anchors, &moved.anchors),
        "circle resized"
    );
    assert!(resized.is_valid());
    // Undo restores the pre-resize geometry; redo re-applies it.
    assert!(t.app.undo());
    let undone = t
        .app
        .pane_chart(0)
        .unwrap()
        .drawing(circle_id)
        .unwrap()
        .clone();
    assert!(
        anchors_close(&undone.anchors, &moved.anchors),
        "undo resize"
    );
    assert!(t.app.redo());
    let redone = t
        .app
        .pane_chart(0)
        .unwrap()
        .drawing(circle_id)
        .unwrap()
        .clone();
    assert!(
        anchors_close(&redone.anchors, &resized.anchors),
        "redo resize"
    );

    // --- Path: vertices added by clicks, finished with Enter. ---
    t.click_id(ids::rail_tool(10));
    let p1 = pt(plot, 0.55, 0.28);
    let p2 = pt(plot, 0.62, 0.38);
    let p3 = pt(plot, 0.70, 0.30);
    t.click_at(p1.0, p1.1);
    t.click_at(p2.0, p2.1);
    t.click_at(p3.0, p3.1);
    assert_eq!(drawing_count(&t), 1, "still pending before Enter");
    assert!(t.app.pane_chart(0).unwrap().has_pending());
    t.key(Key::Enter);
    assert_eq!(drawing_count(&t), 2, "Enter finishes the path");
    let path_id = last_id(&t);
    let path = t
        .app
        .pane_chart(0)
        .unwrap()
        .drawing(path_id)
        .unwrap()
        .clone();
    assert_eq!(path.tool, DrawingTool::Path);
    assert_eq!(path.anchors.len(), 3);
    assert_eq!(
        t.app.pane_chart(0).unwrap().drawing_tool,
        DrawingTool::Select
    );
    assert_eq!(t.app.selected_drawings(), &[path_id]);
    // Path is selectable, movable and reshapeable like every other drawing.
    let before_resize = path.anchors.clone();
    t.drag((p2.0, p2.1), (p2.0 - 14.0, p2.1 + 12.0), Modifiers::NONE);
    let resized_path = t
        .app
        .pane_chart(0)
        .unwrap()
        .drawing(path_id)
        .unwrap()
        .clone();
    assert!(resized_path.is_valid());
    assert_ne!(
        resized_path.anchors, before_resize,
        "dragging vertex 1 resizes the Path"
    );
    assert_eq!(
        resized_path.anchors[0], before_resize[0],
        "vertex 0 stays put when vertex 1 is resized"
    );
    assert_eq!(
        resized_path.anchors[2], before_resize[2],
        "vertex 2 stays put when vertex 1 is resized"
    );
    assert_ne!(
        resized_path.anchors[1], before_resize[1],
        "the dragged Path vertex moves"
    );
    assert!(matches!(t.app.selected_drawings(), [id] if *id == path_id));
    // Dragging a segment midpoint away from every vertex handle moves the whole Path.
    let tf = t.app.pane_chart(0).unwrap().transform(0).unwrap();
    let h0 = tf.anchor_to_point(&resized_path.anchors[0]);
    let h1 = tf.anchor_to_point(&resized_path.anchors[1]);
    let body_mid = ((h0.x + h1.x) * 0.5, (h0.y + h1.y) * 0.5);
    t.drag(
        body_mid,
        (body_mid.0 + 24.0, body_mid.1 + 16.0),
        Modifiers::NONE,
    );
    let moved_path = t
        .app
        .pane_chart(0)
        .unwrap()
        .drawing(path_id)
        .unwrap()
        .clone();
    assert!(moved_path.is_valid());
    assert_ne!(
        moved_path.anchors, resized_path.anchors,
        "body drag moves the Path"
    );
    for (before, after) in resized_path.anchors.iter().zip(moved_path.anchors.iter()) {
        assert!(
            after.time > before.time,
            "body drag shifts time right: {before:?} -> {after:?}"
        );
        assert!(
            after.price < before.price,
            "body drag shifts price with the pixel delta: {before:?} -> {after:?}"
        );
    }
    assert!(matches!(t.app.selected_drawings(), [id] if *id == path_id));
    // Double-click adds a vertex then finishes near the last vertex.
    t.click_id(ids::rail_tool(10));
    let q1 = pt(plot, 0.74, 0.62);
    let q2 = pt(plot, 0.80, 0.70);
    let q3 = pt(plot, 0.86, 0.62);
    t.click_at(q1.0, q1.1);
    t.click_at(q2.0, q2.1);
    t.click_at(q3.0, q3.1);
    t.click_at(q3.0, q3.1);
    assert_eq!(drawing_count(&t), 3, "double-click finishes the path");
    assert_eq!(
        t.app
            .pane_chart(0)
            .unwrap()
            .drawings
            .last()
            .unwrap()
            .anchors
            .len(),
        3
    );
    // Clicking near the first vertex also finishes once two vertices exist.
    t.click_id(ids::rail_tool(10));
    t.click_at(q1.0, q1.1);
    t.click_at(q2.0, q2.1);
    t.click_at(q1.0 + 2.0, q1.1 + 1.0);
    assert_eq!(
        drawing_count(&t),
        4,
        "clicking near the first vertex finishes"
    );
    // Esc cancels an incomplete path without creating a drawing and returns to Select.
    t.click_id(ids::rail_tool(10));
    t.click_at(p1.0, p1.1);
    t.click_at(p2.0, p2.1);
    t.key(Key::Escape);
    assert_eq!(drawing_count(&t), 4);
    assert!(!t.app.pane_chart(0).unwrap().has_pending());
    assert_eq!(
        t.app.pane_chart(0).unwrap().drawing_tool,
        DrawingTool::Select
    );

    // --- Brush: pressing and dragging samples anchors and creates on release. ---
    t.click_id(ids::rail_tool(11));
    let b1 = pt(plot, 0.40, 0.72);
    let b2 = pt(plot, 0.54, 0.82);
    t.drag(b1, b2, Modifiers::NONE);
    assert_eq!(drawing_count(&t), 5, "brush drag creates a drawing");
    let brush_id = last_id(&t);
    let brush = t
        .app
        .pane_chart(0)
        .unwrap()
        .drawing(brush_id)
        .unwrap()
        .clone();
    assert_eq!(brush.tool, DrawingTool::Brush);
    assert!(
        brush.anchors.len() >= 3,
        "drag sampled multiple anchors: {}",
        brush.anchors.len()
    );
    assert_eq!(
        t.app.pane_chart(0).unwrap().drawing_tool,
        DrawingTool::Select
    );
    assert_eq!(t.app.selected_drawings(), &[brush_id]);
    // Brush selection exposes exactly two handles (first and last anchor).
    t.frame();
    let handle_fill = t.app.pane_chart(0).unwrap().theme.handle_fill;
    let handles = t
        .output()
        .display_list
        .items
        .iter()
        .filter(|item| {
            matches!(
                item,
                DisplayItem::Rect {
                    fill: Some(fill),
                    border: Some(border),
                    ..
                } if *fill == handle_fill && border.width == 1.5
            )
        })
        .count();
    assert_eq!(handles, 2, "brush exposes only first/last handles");

    // --- Long and Short positions: two clicks each, labels and stats rendered. ---
    t.click_id(ids::rail_tool(12));
    let le = pt(plot, 0.30, 0.56);
    let lt = pt(plot, 0.44, 0.68);
    t.click_at(le.0, le.1);
    t.click_at(lt.0, lt.1);
    let long_id = last_id(&t);
    let long = t
        .app
        .pane_chart(0)
        .unwrap()
        .drawing(long_id)
        .unwrap()
        .clone();
    assert_eq!(long.tool, DrawingTool::LongPosition);
    let levels = position_levels(&long).expect("long levels");
    assert!(levels.long && levels.target > levels.entry && levels.stop < levels.entry);

    t.click_id(ids::rail_tool(13));
    let se = pt(plot, 0.60, 0.56);
    let st = pt(plot, 0.74, 0.46);
    t.click_at(se.0, se.1);
    t.click_at(st.0, st.1);
    let short_id = last_id(&t);
    let short = t
        .app
        .pane_chart(0)
        .unwrap()
        .drawing(short_id)
        .unwrap()
        .clone();
    assert_eq!(short.tool, DrawingTool::ShortPosition);
    let levels = position_levels(&short).expect("short levels");
    assert!(!levels.long && levels.target < levels.entry && levels.stop > levels.entry);
    t.frame();
    let texts: Vec<String> = t
        .output()
        .display_list
        .items
        .iter()
        .filter_map(|item| match item {
            DisplayItem::Text { text, .. } => Some(text.clone()),
            _ => None,
        })
        .collect();
    for needle in ["REWARD", "RISK", "LONG", "SHORT"] {
        assert!(
            texts.iter().any(|text| text.contains(needle)),
            "missing {needle} label in {texts:?}"
        );
    }
    assert_eq!(drawing_count(&t), 7);
}

#[test]
fn drawing_properties_dialog_restyles_locks_hides_text_validates_and_undos() {
    let root = TestRoot::new();
    let mut t = TestApp::launch(&root, BARS);
    let plot = plot_rect(&t);
    // Brush stroke (selected) used as the restyle target.
    t.click_id(ids::rail_tool(11));
    let b1 = pt(plot, 0.30, 0.30);
    let b2 = pt(plot, 0.60, 0.42);
    t.drag(b1, b2, Modifiers::NONE);
    let brush_id = last_id(&t);
    assert_eq!(t.app.selected_drawings(), &[brush_id]);
    let original = t
        .app
        .pane_chart(0)
        .unwrap()
        .drawing(brush_id)
        .unwrap()
        .clone();

    // F3 opens the properties dialog with the current style loaded.
    t.key(Key::F3);
    assert_eq!(t.app.dialog(), Some(Dialog::DrawingProperties));
    t.set_text_input(ids::drawing_prop_color(), "#FF0000");
    t.set_text_input(ids::drawing_prop_opacity(), "50");
    t.set_text_input(ids::drawing_prop_width(), "3.5");
    t.choose_dropdown(ids::drawing_prop_line_style(), 2);
    // Toggle buttons start in the drawing's current state; no lock/hide change yet.
    t.click_id(ids::drawing_prop_apply());
    assert_eq!(t.app.dialog(), None);
    let styled = t
        .app
        .pane_chart(0)
        .unwrap()
        .drawing(brush_id)
        .unwrap()
        .clone();
    assert_eq!(styled.style.color, Some(Color::rgba(255, 0, 0, 255)));
    assert_eq!(
        styled.style.stroke_alpha,
        DrawingStyle::scale_alpha(255, 128)
    );
    assert_eq!(styled.style.width, 3.5);
    assert_eq!(styled.style.line_style, LineStyle::Dotted);
    // Dotted styling renders as many red alpha-scaled segments once deselected (a selected
    // drawing is painted in the selection colour).
    let empty = pt(plot, 0.92, 0.90);
    t.click_at(empty.0, empty.1);
    assert!(t.app.selected_drawings().is_empty());
    t.frame();
    let dotted_segments = t
        .output()
        .display_list
        .items
        .iter()
        .filter(|item| {
            matches!(
                item,
                DisplayItem::Line { color, .. }
                    if color.r == 255 && color.g == 0 && color.b == 0
                        && color.a == DrawingStyle::scale_alpha(255, 128)
            )
        })
        .count();
    assert!(
        dotted_segments >= 2,
        "expected dotted red segments, found {dotted_segments}"
    );
    // Reselect the brush for the remaining dialog operations.
    let tf = t.app.pane_chart(0).unwrap().transform(0).unwrap();
    let a0 = tf.anchor_to_point(
        &t.app
            .pane_chart(0)
            .unwrap()
            .drawing(brush_id)
            .unwrap()
            .anchors[0],
    );
    let a1 = tf.anchor_to_point(
        &t.app
            .pane_chart(0)
            .unwrap()
            .drawing(brush_id)
            .unwrap()
            .anchors[1],
    );
    let mid = ((a0.x + a1.x) * 0.5, (a0.y + a1.y) * 0.5);
    t.click_at(mid.0, mid.1);
    assert_eq!(t.app.selected_drawings(), &[brush_id]);
    // Undo/redo cover the whole style change as one edit.
    assert!(t.app.undo());
    let undone = t
        .app
        .pane_chart(0)
        .unwrap()
        .drawing(brush_id)
        .unwrap()
        .clone();
    assert_eq!(undone.style.color, original.style.color);
    assert_eq!(undone.style.line_style, original.style.line_style);
    assert_eq!(undone.style.stroke_alpha, original.style.stroke_alpha);
    assert_eq!(undone.style.width, original.style.width);
    assert!(t.app.redo());
    let redone = t
        .app
        .pane_chart(0)
        .unwrap()
        .drawing(brush_id)
        .unwrap()
        .clone();
    assert_eq!(redone.style.line_style, LineStyle::Dotted);
    assert_eq!(redone.style.color, Some(Color::rgba(255, 0, 0, 255)));

    // Colour preset button updates the draft; Apply commits it.
    t.app.run_command(CMD_DRAW_PROPERTIES);
    t.frame();
    t.click_id(ids::drawing_prop_color_preset(0));
    t.click_id(ids::drawing_prop_apply());
    let preset = t
        .app
        .pane_chart(0)
        .unwrap()
        .drawing(brush_id)
        .unwrap()
        .clone();
    let expected = DRAWING_COLOR_PRESETS[0];
    assert_eq!(
        preset.style.color,
        Some(Color::rgba(expected.r, expected.g, expected.b, 255))
    );

    // Invalid hex keeps the dialog open with a visible error and leaves the drawing untouched.
    t.app.run_command(CMD_DRAW_PROPERTIES);
    t.frame();
    t.set_text_input(ids::drawing_prop_color(), "not-a-colour");
    t.click_id(ids::drawing_prop_apply());
    assert_eq!(t.app.dialog(), Some(Dialog::DrawingProperties));
    assert!(t.semantics_text().contains("Invalid colour"));
    let unchanged = t
        .app
        .pane_chart(0)
        .unwrap()
        .drawing(brush_id)
        .unwrap()
        .clone();
    assert_eq!(unchanged.style.color, preset.style.color);
    t.click_id(ids::drawing_prop_cancel());
    assert_eq!(t.app.dialog(), None);

    // Per-drawing lock and hide flags apply from the dialog and undo/redo.
    t.app.run_command(CMD_DRAW_PROPERTIES);
    t.frame();
    t.click_id(ids::drawing_prop_lock());
    t.click_id(ids::drawing_prop_apply());
    let locked = t
        .app
        .pane_chart(0)
        .unwrap()
        .drawing(brush_id)
        .unwrap()
        .clone();
    assert!(locked.locked);
    assert!(t.app.undo());
    assert!(
        !t.app
            .pane_chart(0)
            .unwrap()
            .drawing(brush_id)
            .unwrap()
            .locked
    );
    assert!(t.app.redo());
    assert!(
        t.app
            .pane_chart(0)
            .unwrap()
            .drawing(brush_id)
            .unwrap()
            .locked
    );
    // Unlock via the dialog again before hide tests.
    t.app.run_command(CMD_DRAW_PROPERTIES);
    t.frame();
    t.click_id(ids::drawing_prop_lock());
    t.click_id(ids::drawing_prop_apply());
    assert!(
        !t.app
            .pane_chart(0)
            .unwrap()
            .drawing(brush_id)
            .unwrap()
            .locked
    );
    // Hide via dialog: drawing invisible, selection cleared; undo restores.
    t.app.run_command(CMD_DRAW_PROPERTIES);
    t.frame();
    t.click_id(ids::drawing_prop_visible());
    t.click_id(ids::drawing_prop_apply());
    assert!(
        !t.app
            .pane_chart(0)
            .unwrap()
            .drawing(brush_id)
            .unwrap()
            .visible
    );
    assert!(t.app.undo());
    assert!(
        t.app
            .pane_chart(0)
            .unwrap()
            .drawing(brush_id)
            .unwrap()
            .visible
    );

    // Delete from the dialog removes the drawing; undo restores it with its style.
    // Select the brush by clicking its body, then delete through the properties dialog.
    let tf = t.app.pane_chart(0).unwrap().transform(0).unwrap();
    let a0 = tf.anchor_to_point(
        &t.app
            .pane_chart(0)
            .unwrap()
            .drawing(brush_id)
            .unwrap()
            .anchors[0],
    );
    let a1 = tf.anchor_to_point(
        &t.app
            .pane_chart(0)
            .unwrap()
            .drawing(brush_id)
            .unwrap()
            .anchors[1],
    );
    let mid = ((a0.x + a1.x) * 0.5, (a0.y + a1.y) * 0.5);
    t.click_at(mid.0, mid.1);
    assert_eq!(t.app.selected_drawings(), &[brush_id]);
    t.app.run_command(CMD_DRAW_PROPERTIES);
    t.frame();
    t.click_id(ids::drawing_prop_delete());
    assert_eq!(t.app.dialog(), None);
    assert_eq!(drawing_count(&t), 0);
    assert!(t.app.undo());
    assert_eq!(drawing_count(&t), 1);
    assert_eq!(
        t.app.pane_chart(0).unwrap().drawings[0].style.line_style,
        LineStyle::Dotted
    );

    // Text drawing content can be renamed from the properties dialog too.
    t.click_id(ids::rail_tool(7));
    let tp = pt(plot, 0.72, 0.72);
    t.click_at(tp.0, tp.1);
    assert_eq!(t.app.dialog(), Some(Dialog::DrawingText));
    t.set_text_input(ids::drawing_text_input(), "First");
    t.click_id(ids::drawing_text_apply());
    let text_id = last_id(&t);
    t.app.run_command(CMD_DRAW_PROPERTIES);
    t.frame();
    t.set_text_input(ids::drawing_prop_text(), "Renamed");
    t.click_id(ids::drawing_prop_apply());
    assert_eq!(
        t.app
            .pane_chart(0)
            .unwrap()
            .drawing(text_id)
            .unwrap()
            .text
            .as_deref(),
        Some("Renamed")
    );
    assert!(t.app.undo());
    assert_eq!(
        t.app
            .pane_chart(0)
            .unwrap()
            .drawing(text_id)
            .unwrap()
            .text
            .as_deref(),
        Some("First")
    );
}

#[test]
fn per_drawing_lock_hide_rail_context_menu_and_toggles() {
    let root = TestRoot::new();
    let mut t = TestApp::launch(&root, BARS);
    let plot = plot_rect(&t);
    let first = draw_trendline(&mut t, plot);
    t.click_id(ids::rail_tool(3));
    let hp = pt(plot, 0.30, 0.62);
    t.click_at(hp.0, hp.1);
    let second = last_id(&t);
    assert_eq!(drawing_count(&t), 2);
    assert_eq!(t.app.selected_drawings(), &[second]);

    // Rail LOCK applies to the selected drawing only; a second click unlocks it.
    t.click_id(ids::rail_lock());
    let chart = t.app.pane_chart(0).unwrap();
    assert!(
        chart.drawing(second).unwrap().locked,
        "selected drawing locked"
    );
    assert!(
        !chart.drawing(first).unwrap().locked,
        "unselected drawing untouched"
    );
    t.click_id(ids::rail_lock());
    assert!(!t.app.pane_chart(0).unwrap().drawing(second).unwrap().locked);
    assert!(!t.app.pane_chart(0).unwrap().drawing(first).unwrap().locked);

    // Rail HIDE hides the selected drawing, keeps it selected in the app so a second click
    // restores the same drawing.
    t.click_id(ids::rail_hide());
    assert!(
        !t.app
            .pane_chart(0)
            .unwrap()
            .drawing(second)
            .unwrap()
            .visible
    );
    assert!(t.app.pane_chart(0).unwrap().drawing(first).unwrap().visible);
    assert_eq!(t.app.selected_drawings(), &[second]);
    t.click_id(ids::rail_hide());
    assert!(
        t.app
            .pane_chart(0)
            .unwrap()
            .drawing(second)
            .unwrap()
            .visible
    );
    assert_eq!(t.app.pane_chart(0).unwrap().selection, Some(second));

    // With nothing selected the rail toggles apply to every drawing on the pane.
    let empty = pt(plot, 0.92, 0.90);
    t.click_at(empty.0, empty.1);
    assert!(t.app.selected_drawings().is_empty());
    t.click_id(ids::rail_lock());
    let chart = t.app.pane_chart(0).unwrap();
    assert!(chart.drawing(first).unwrap().locked && chart.drawing(second).unwrap().locked);
    assert!(t.app.undo(), "rail lock edit is undoable");
    let chart = t.app.pane_chart(0).unwrap();
    assert!(!chart.drawing(first).unwrap().locked && !chart.drawing(second).unwrap().locked);

    // Context menu: Properties opens the dialog for the targeted drawing.
    let tf = t.app.pane_chart(0).unwrap().transform(0).unwrap();
    let a = tf.anchor_to_point(&t.app.pane_chart(0).unwrap().drawing(first).unwrap().anchors[0]);
    let b = tf.anchor_to_point(&t.app.pane_chart(0).unwrap().drawing(first).unwrap().anchors[1]);
    let mid = ((a.x + b.x) * 0.5, (a.y + b.y) * 0.5);
    right_click_at(&mut t, mid.0, mid.1);
    assert!(t.node(ids::chart_context_menu().child("popup")).is_some());
    t.click_id(ids::ctx_drawing_properties());
    assert_eq!(t.app.dialog(), Some(Dialog::DrawingProperties));
    t.key(Key::Escape);
    assert_eq!(t.app.dialog(), None);

    // Context menu Lock and Hide act on the targeted drawing and are undoable.
    right_click_at(&mut t, mid.0, mid.1);
    t.click_id(ids::ctx_toggle_lock_drawing());
    assert!(t.app.pane_chart(0).unwrap().drawing(first).unwrap().locked);
    assert!(t.app.undo());
    assert!(!t.app.pane_chart(0).unwrap().drawing(first).unwrap().locked);
    right_click_at(&mut t, mid.0, mid.1);
    t.click_id(ids::ctx_hide_drawing());
    assert!(!t.app.pane_chart(0).unwrap().drawing(first).unwrap().visible);
    assert!(t.app.undo());
    assert!(t.app.pane_chart(0).unwrap().drawing(first).unwrap().visible);
}

#[test]
fn drawings_are_persisted_per_symbol_and_survive_timeframe_switch_and_restart() {
    let root = TestRoot::new();
    let mut t = TestApp::launch(&root, BARS);
    let plot = plot_rect(&t);
    // BTCUSD: trendline + circle, circle restyled and locked.
    let trend_id = draw_trendline(&mut t, plot);
    let trend_anchors = t
        .app
        .pane_chart(0)
        .unwrap()
        .drawing(trend_id)
        .unwrap()
        .anchors
        .clone();
    t.click_id(ids::rail_tool(9));
    let c1 = pt(plot, 0.55, 0.55);
    let c2 = pt(plot, 0.68, 0.72);
    t.click_at(c1.0, c1.1);
    t.click_at(c2.0, c2.1);
    let circle_id = last_id(&t);
    t.app.run_command(CMD_DRAW_PROPERTIES);
    t.frame();
    t.set_text_input(ids::drawing_prop_color(), "#00FF00");
    t.set_text_input(ids::drawing_prop_opacity(), "40");
    t.set_text_input(ids::drawing_prop_width(), "3");
    t.choose_dropdown(ids::drawing_prop_line_style(), 1);
    t.click_id(ids::drawing_prop_lock());
    t.click_id(ids::drawing_prop_apply());
    let circle = t
        .app
        .pane_chart(0)
        .unwrap()
        .drawing(circle_id)
        .unwrap()
        .clone();
    assert_eq!(circle.style.color, Some(Color::rgba(0, 255, 0, 255)));
    assert_eq!(circle.style.line_style, LineStyle::Dashed);
    assert!(circle.locked);
    let circle_anchors = circle.anchors.clone();

    // Timeframe switch keeps the same symbol's drawings.
    assert!(t.app.set_active_pane_timeframe(Timeframe::M5));
    t.wait_ready();
    assert_eq!(drawing_count(&t), 2, "timeframe switch keeps drawings");
    assert!(anchors_close(
        &t.app
            .pane_chart(0)
            .unwrap()
            .drawing(trend_id)
            .unwrap()
            .anchors,
        &trend_anchors
    ));
    assert!(t.app.set_active_pane_timeframe(Timeframe::M1));
    t.wait_ready();
    assert_eq!(drawing_count(&t), 2);
    assert!(
        t.app
            .pane_chart(0)
            .unwrap()
            .drawing(circle_id)
            .unwrap()
            .locked
    );

    // Switching to ETHUSD shows a clean pane; its drawings are isolated from BTCUSD.
    assert!(t.app.set_active_pane_symbol("ETHUSD"));
    t.wait_ready();
    assert_eq!(t.app.pane_symbol(0), Some("ETHUSD"));
    assert_eq!(
        drawing_count(&t),
        0,
        "ETHUSD starts without BTCUSD drawings"
    );
    t.click_id(ids::rail_tool(5));
    let r1 = pt(plot, 0.30, 0.28);
    let r2 = pt(plot, 0.44, 0.40);
    t.click_at(r1.0, r1.1);
    t.click_at(r2.0, r2.1);
    assert_eq!(drawing_count(&t), 1);
    let eth_rect = t.app.pane_chart(0).unwrap().drawings[0].clone();
    assert_eq!(eth_rect.tool, DrawingTool::Rectangle);

    // Back to BTCUSD restores its two drawings with styles, flags and anchors.
    assert!(t.app.set_active_pane_symbol("BTCUSD"));
    t.wait_ready();
    assert_eq!(drawing_count(&t), 2, "BTCUSD drawings restored");
    let restored_chart = t.app.pane_chart(0).unwrap();
    let restored_trend = restored_chart
        .drawings
        .iter()
        .find(|d| d.tool == DrawingTool::Trendline)
        .expect("trendline restored");
    let restored_circle = restored_chart
        .drawings
        .iter()
        .find(|d| d.tool == DrawingTool::Circle)
        .expect("circle restored");
    assert!(anchors_close(&restored_trend.anchors, &trend_anchors));
    assert!(anchors_close(&restored_circle.anchors, &circle_anchors));
    assert_eq!(restored_circle.style.line_style, LineStyle::Dashed);
    assert_eq!(
        restored_circle.style.color,
        Some(Color::rgba(0, 255, 0, 255))
    );
    assert_eq!(
        restored_circle.style.stroke_alpha,
        DrawingStyle::scale_alpha(255, 102)
    );
    assert!(restored_circle.locked);
    assert!(!restored_trend.locked);

    // Back to ETHUSD still has its rectangle.
    assert!(t.app.set_active_pane_symbol("ETHUSD"));
    t.wait_ready();
    assert_eq!(drawing_count(&t), 1);
    assert_eq!(
        t.app.pane_chart(0).unwrap().drawings[0].tool,
        DrawingTool::Rectangle
    );

    // Save and reopen: the last active symbol (ETHUSD) restores, and BTCUSD is still stored.
    t.app.save_snapshot().expect("snapshot");
    t.wait_saved();
    drop(t);

    let mut t2 = TestApp::launch(&root, BARS);
    t2.frame();
    assert!(t2.app.recovery_notice().is_none(), "clean reopen");
    assert_eq!(t2.app.pane_symbol(0), Some("ETHUSD"));
    assert_eq!(drawing_count(&t2), 1);
    assert_eq!(
        t2.app.pane_chart(0).unwrap().drawings[0].tool,
        DrawingTool::Rectangle
    );
    assert!(t2.app.set_active_pane_symbol("BTCUSD"));
    t2.wait_ready();
    assert_eq!(drawing_count(&t2), 2, "BTCUSD restored after restart");
    let chart = t2.app.pane_chart(0).unwrap();
    let circle = chart
        .drawings
        .iter()
        .find(|d| d.tool == DrawingTool::Circle)
        .expect("circle after restart");
    assert!(anchors_close(&circle.anchors, &circle_anchors));
    assert_eq!(circle.style.line_style, LineStyle::Dashed);
    assert_eq!(circle.style.color, Some(Color::rgba(0, 255, 0, 255)));
    assert_eq!(circle.style.width, 3.0);
    assert_eq!(
        circle.style.stroke_alpha,
        DrawingStyle::scale_alpha(255, 102)
    );
    assert!(circle.locked);
    // Rendering after restore includes the dashed green circle (alpha-scaled by opacity).
    t2.frame();
    let green_dashed = t2
        .output()
        .display_list
        .items
        .iter()
        .filter(|item| {
            matches!(
                item,
                DisplayItem::Line { color, .. }
                    if color.r == 0 && color.g == 255 && color.b == 0
                        && color.a == DrawingStyle::scale_alpha(255, 102)
            )
        })
        .count();
    assert!(
        green_dashed >= 2,
        "restored styled circle renders dashed segments: {green_dashed}"
    );
}

#[test]
fn storage_mapping_round_trips_new_tools_styles_bindings_and_legacy_records() {
    // Storage round trip of every new tool with style, opacity, line style, lock/hide and bindings.
    let style = StoredStyle {
        color: [12, 34, 56, 255],
        fill: Some([12, 34, 56, 40]),
        line_width: 2.5,
        line_style: StoredLineStyle::Dotted,
        show_labels: true,
        stroke_alpha: 160,
        fill_alpha: 40,
        font_size_px: 14.0,
    };
    let anchors = vec![
        DrawingAnchor {
            time_ms: 60_000,
            price: 100.0,
        },
        DrawingAnchor {
            time_ms: 120_000,
            price: 105.0,
        },
        DrawingAnchor {
            time_ms: 180_000,
            price: 102.0,
        },
    ];
    for (tool, anchor_list) in [
        (DrawingTool::Circle, anchors[..2].to_vec()),
        (DrawingTool::Path, anchors.clone()),
        (DrawingTool::Brush, anchors.clone()),
        (DrawingTool::LongPosition, anchors[..2].to_vec()),
        (DrawingTool::ShortPosition, anchors[..2].to_vec()),
    ] {
        let tool_id = drawings_ui::tool_storage_id(tool).expect("storage id");
        assert_eq!(drawings_ui::tool_from_storage_id(tool_id), Some(tool));
        let record = StoredDrawing {
            id: String::from("p0-s0000000000000000-d1"),
            tool: tool_id.to_owned(),
            layout_id: Some(String::from("single")),
            pane_id: Some(String::from("pane0")),
            venue: Some(String::from("DEMO")),
            symbol: Some(String::from("BTCUSD")),
            anchors: anchor_list,
            style: style.clone(),
            text: None,
            visible: true,
            locked: false,
            created_at_ms: 0,
            ..StoredDrawing::default()
        };
        let engine_drawing = drawings_ui::storage_to_drawing(&record).expect("valid record");
        assert_eq!(engine_drawing.tool, tool);
        assert_eq!(engine_drawing.style.line_style, LineStyle::Dotted);
        assert_eq!(engine_drawing.style.stroke_alpha, 160);
        assert_eq!(engine_drawing.style.fill_alpha, 40);
        assert_eq!(engine_drawing.style.width, 2.5);
        assert!(engine_drawing.style.show_labels);
        let back = drawings_ui::drawing_to_storage(0, "single", "DEMO", "BTCUSD", &engine_drawing)
            .expect("mapped back");
        assert_eq!(back.tool, tool_id);
        assert_eq!(back.venue.as_deref(), Some("DEMO"));
        assert_eq!(back.symbol.as_deref(), Some("BTCUSD"));
        assert_eq!(back.style.line_style, StoredLineStyle::Dotted);
        assert_eq!(back.style.stroke_alpha, 160);
        assert_eq!(back.style.fill_alpha, 40);
        assert_eq!(back.style.font_size_px, 14.0);
        assert_eq!(engine_drawing.style.text_size(), 14.0);
        assert_eq!(back.anchors.len(), engine_drawing.anchors.len());
    }
    // Invalid anchor counts for variable tools are rejected.
    let mut bad = StoredDrawing {
        id: String::from("p0-s0-d1"),
        tool: String::from("path"),
        layout_id: None,
        pane_id: Some(String::from("pane0")),
        venue: None,
        symbol: None,
        anchors: vec![DrawingAnchor {
            time_ms: 0,
            price: 100.0,
        }],
        style: StoredStyle::default(),
        text: None,
        visible: true,
        locked: false,
        created_at_ms: 0,
        ..StoredDrawing::default()
    };
    assert!(drawings_ui::storage_to_drawing(&bad).is_err());
    bad.tool = String::from("brush");
    assert!(drawings_ui::storage_to_drawing(&bad).is_err());
    bad.tool = String::from("circle");
    assert!(drawings_ui::storage_to_drawing(&bad).is_err());
    // Legacy records without venue/symbol match any series; bound records only their series.
    let mut legacy = bad.clone();
    legacy.tool = String::from("circle");
    legacy.anchors.push(DrawingAnchor {
        time_ms: 60_000,
        price: 101.0,
    });
    assert!(drawings_ui::drawing_matches_series(
        &legacy, "DEMO", "BTCUSD"
    ));
    assert!(drawings_ui::drawing_matches_series(
        &legacy, "BINANCE", "PEPEUSDT"
    ));
    // Unbound legacy records keep the pre-#68 labels-on rendering even though older workspace
    // JSON stored show_labels=false; bound records round-trip show_labels faithfully.
    assert!(
        drawings_ui::storage_to_drawing(&legacy)
            .expect("legacy circle")
            .style
            .show_labels
    );
    let bound_legacy = StoredDrawing {
        venue: Some(String::from("DEMO")),
        symbol: Some(String::from("BTCUSD")),
        ..legacy.clone()
    };
    assert!(
        !drawings_ui::storage_to_drawing(&bound_legacy)
            .expect("bound circle")
            .style
            .show_labels
    );
    legacy.venue = Some(String::from("DEMO"));
    legacy.symbol = Some(String::from("ETHUSD"));
    assert!(drawings_ui::drawing_matches_series(
        &legacy, "DEMO", "ETHUSD"
    ));
    assert!(!drawings_ui::drawing_matches_series(
        &legacy, "DEMO", "BTCUSD"
    ));
    // Partitioning: active series restored, other symbols kept inactive, legacy accepted.
    let mut active_record = legacy.clone();
    active_record.venue = Some(String::from("DEMO"));
    active_record.symbol = Some(String::from("BTCUSD"));
    active_record.layout_id = Some(String::from("single"));
    let mut other_record = active_record.clone();
    other_record.id = String::from("p0-other");
    other_record.symbol = Some(String::from("ETHUSD"));
    let mut legacy_record = legacy.clone();
    legacy_record.id = String::from("p0-legacy");
    legacy_record.venue = None;
    legacy_record.symbol = None;
    legacy_record.layout_id = None;
    let mut warnings = Vec::new();
    let (restored, inactive) = drawings_ui::partition_stored_drawings(
        &[active_record, other_record, legacy_record],
        &["single"],
        &[(String::from("DEMO"), String::from("BTCUSD"))],
        &mut warnings,
    );
    assert_eq!(restored[0].len(), 2, "active + legacy records restored");
    assert_eq!(inactive.len(), 1, "other symbol kept inactive");
    assert_eq!(inactive[0].symbol.as_deref(), Some("ETHUSD"));
    assert!(warnings.is_empty());
}

#[test]
fn favourites_toolbar_click_drag_clamp_add_remove_and_persist() {
    let root = TestRoot::new();
    let mut t = TestApp::launch(&root, BARS);
    let plot = plot_rect(&t);
    let c_rect = chart_rect(&t);
    // Defaults: seven favourite tools persisted in settings.
    assert_eq!(
        t.app.settings().drawing_favourites,
        DEFAULT_FAVOURITE_TOOLS.to_vec()
    );
    t.frame();
    let bar_node = t.ensure_node(ids::drawing_toolbar());
    assert!(bar_node.bounds.w > 100.0 && bar_node.bounds.h > 20.0);
    assert!(t.node(ids::drawing_toolbar_handle()).is_some());
    for index in 0..DEFAULT_FAVOURITE_TOOLS.len() {
        assert!(
            t.node(ids::drawing_toolbar_tool(index)).is_some(),
            "favourite tool {index} rendered"
        );
    }

    // Place a drawing so we can prove toolbar clicks never reach the chart.
    let drawn = draw_trendline(&mut t, plot);
    assert_eq!(t.app.selected_drawings(), &[drawn]);
    // Favourite slot 0 is the Trendline; clicking it arms the tool, leaves the chart untouched.
    t.click_id(ids::drawing_toolbar_tool(0));
    assert_eq!(
        t.app.pane_chart(0).unwrap().drawing_tool,
        DrawingTool::Trendline
    );
    assert_eq!(
        drawing_count(&t),
        1,
        "toolbar click must not create on the chart"
    );
    assert_eq!(
        t.app.selected_drawings(),
        &[drawn],
        "toolbar click keeps selection"
    );
    // Clicking the chart outside the toolbar still reaches the chart: the armed Trendline
    // starts a pending preview there without creating yet. Esc cancels and returns to Select.
    let empty = pt(plot, 0.92, 0.90);
    t.click_at(empty.0, empty.1);
    assert!(t.app.pane_chart(0).unwrap().has_pending());
    assert_eq!(drawing_count(&t), 1);
    t.key(Key::Escape);
    assert!(!t.app.pane_chart(0).unwrap().has_pending());
    assert_eq!(
        t.app.pane_chart(0).unwrap().drawing_tool,
        DrawingTool::Select
    );
    // With Select armed, clicking empty chart space clears the selection as usual.
    t.click_at(empty.0, empty.1);
    assert!(t.app.selected_drawings().is_empty());
    assert_eq!(
        t.app.pane_chart(0).unwrap().drawing_tool,
        DrawingTool::Select
    );

    // Add/remove favourite via command (F4): arm Circle, press F4 -> added as slot 7.
    t.click_id(ids::rail_tool(9));
    assert_eq!(
        t.app.pane_chart(0).unwrap().drawing_tool,
        DrawingTool::Circle
    );
    t.key(Key::F4);
    assert!(
        t.app
            .settings()
            .drawing_favourites
            .contains(&DrawingTool::Circle)
    );
    assert_eq!(t.app.settings().drawing_favourites.len(), 8);
    t.frame();
    assert!(t.node(ids::drawing_toolbar_tool(7)).is_some());
    // Arm Circle from the toolbar slot just added, then toggle it off with the command.
    t.click_id(ids::drawing_toolbar_tool(7));
    assert_eq!(
        t.app.pane_chart(0).unwrap().drawing_tool,
        DrawingTool::Circle
    );
    assert!(t.app.run_command(CMD_DRAW_FAVOURITE));
    t.frame();
    assert!(
        !t.app
            .settings()
            .drawing_favourites
            .contains(&DrawingTool::Circle)
    );
    assert_eq!(t.app.settings().drawing_favourites.len(), 7);
    assert!(t.node(ids::drawing_toolbar_tool(7)).is_none());
    // Add it back so the persistence check below covers a changed favourite list + position.
    t.app.run_command(CMD_DRAW_FAVOURITE);
    t.frame();
    assert_eq!(t.app.settings().drawing_favourites.len(), 8);

    // Drag by the grip handle moves the toolbar; the offset persists.
    let before = t.app.settings().drawing_toolbar_offset;
    let handle = t.ensure_node(ids::drawing_toolbar_handle()).bounds;
    let hx = handle.x + handle.w * 0.5;
    let hy = handle.y + handle.h * 0.5;
    t.drag((hx, hy), (hx + 180.0, hy + 110.0), Modifiers::NONE);
    let moved = t.app.settings().drawing_toolbar_offset;
    assert!(
        (moved.0 - (before.0 + 180.0)).abs() < 2.0,
        "dx offset: {moved:?}"
    );
    assert!(
        (moved.1 - (before.1 + 110.0)).abs() < 2.0,
        "dy offset: {moved:?}"
    );
    let moved_bounds = t.ensure_node(ids::drawing_toolbar()).bounds;
    assert!((moved_bounds.x - (c_rect.x + moved.0)).abs() < 2.0);
    assert!((moved_bounds.y - (c_rect.y + moved.1)).abs() < 2.0);
    assert_eq!(
        drawing_count(&t),
        1,
        "dragging toolbar does not touch drawings"
    );
    // Drag far beyond the bottom-right: clamped so the whole bar stays inside the chart rect.
    let handle = t.ensure_node(ids::drawing_toolbar_handle()).bounds;
    t.drag(
        (handle.x + handle.w * 0.5, handle.y + handle.h * 0.5),
        (c_rect.right() + 400.0, c_rect.bottom() + 300.0),
        Modifiers::NONE,
    );
    let clamped_bounds = t.ensure_node(ids::drawing_toolbar()).bounds;
    assert!(clamped_bounds.x >= c_rect.x - 0.5);
    assert!(clamped_bounds.y >= c_rect.y - 0.5);
    assert!(
        clamped_bounds.x + clamped_bounds.w <= c_rect.right() + 1.0,
        "toolbar right edge {} inside chart {}",
        clamped_bounds.x + clamped_bounds.w,
        c_rect.right()
    );
    assert!(
        clamped_bounds.y + clamped_bounds.h <= c_rect.bottom() + 1.0,
        "toolbar bottom edge {} inside chart {}",
        clamped_bounds.y + clamped_bounds.h,
        c_rect.bottom()
    );
    // Drag far beyond the top-left: clamped to the chart's top-left corner.
    let handle = t.ensure_node(ids::drawing_toolbar_handle()).bounds;
    t.drag(
        (handle.x + handle.w * 0.5, handle.y + handle.h * 0.5),
        (c_rect.x - 500.0, c_rect.y - 500.0),
        Modifiers::NONE,
    );
    let corner_bounds = t.ensure_node(ids::drawing_toolbar()).bounds;
    assert!(
        (corner_bounds.x - c_rect.x).abs() < 1.0,
        "clamped left: {corner_bounds:?}"
    );
    assert!(
        (corner_bounds.y - c_rect.y).abs() < 1.0,
        "clamped top: {corner_bounds:?}"
    );
    assert_eq!(t.app.settings().drawing_toolbar_offset.0, 0.0);
    assert_eq!(t.app.settings().drawing_toolbar_offset.1, 0.0);
    // Move to a custom in-bounds spot before saving.
    let handle = t.ensure_node(ids::drawing_toolbar_handle()).bounds;
    t.drag(
        (handle.x + handle.w * 0.5, handle.y + handle.h * 0.5),
        (
            handle.x + handle.w * 0.5 + 140.0,
            handle.y + handle.h * 0.5 + 70.0,
        ),
        Modifiers::NONE,
    );
    let saved_offset = t.app.settings().drawing_toolbar_offset;
    assert!(
        saved_offset.0 > 20.0 && saved_offset.1 > 20.0,
        "{saved_offset:?}"
    );
    let saved_favourites = t.app.settings().drawing_favourites.clone();
    t.app.save_snapshot().expect("snapshot");
    t.wait_saved();
    drop(t);

    let mut t2 = TestApp::launch(&root, BARS);
    t2.frame();
    assert_eq!(t2.app.settings().drawing_favourites, saved_favourites);
    let restored_offset = t2.app.settings().drawing_toolbar_offset;
    assert!(
        (restored_offset.0 - saved_offset.0).abs() < 0.5,
        "{restored_offset:?} vs {saved_offset:?}"
    );
    assert!(
        (restored_offset.1 - saved_offset.1).abs() < 0.5,
        "{restored_offset:?} vs {saved_offset:?}"
    );
    let bounds = t2.ensure_node(ids::drawing_toolbar()).bounds;
    let c_rect2 = chart_rect(&t2);
    assert!((bounds.x - (c_rect2.x + restored_offset.0)).abs() < 2.0);
    assert!((bounds.y - (c_rect2.y + restored_offset.1)).abs() < 2.0);
    assert!(t2.node(ids::drawing_toolbar_tool(7)).is_some());

    // Losing focus while dragging the grip cancels the toolbar drag (no stuck drag).
    let handle = t2.ensure_node(ids::drawing_toolbar_handle()).bounds;
    let hx = handle.x + handle.w * 0.5;
    let hy = handle.y + handle.h * 0.5;
    t2.mouse_move(hx, hy);
    t2.mouse_down(hx, hy);
    t2.frame();
    t2.events.push(InputEvent::Focused(false));
    t2.frame();
    t2.mouse_move_frame(hx + 90.0, hy + 60.0);
    t2.mouse_up(hx + 90.0, hy + 60.0);
    t2.frame();
    t2.frame();
    assert_eq!(t2.app.settings().drawing_toolbar_offset, restored_offset);
}

#[test]
fn releasing_chart_drag_over_favourites_toolbar_still_delivers_pointer_up() {
    let root = TestRoot::new();
    let mut t = TestApp::launch(&root, BARS);
    let plot = plot_rect(&t);
    let id = draw_trendline(&mut t, plot);
    t.frame();
    let bar = t.ensure_node(ids::drawing_toolbar()).bounds;
    let release = (bar.x + bar.w * 0.5, bar.y + bar.h * 0.5);
    let original = t.app.pane_chart(0).unwrap().drawing(id).unwrap().clone();
    let tf = t.app.pane_chart(0).unwrap().transform(0).unwrap();
    let h0 = tf.anchor_to_point(&original.anchors[0]);
    let h1 = tf.anchor_to_point(&original.anchors[1]);
    let body = ((h0.x + h1.x) * 0.5, (h0.y + h1.y) * 0.5);

    // Body move: press on the drawing, drag and release over the floating toolbar.
    t.drag(body, release, Modifiers::NONE);
    let moved = t.app.pane_chart(0).unwrap().drawing(id).unwrap().clone();
    assert_ne!(
        moved.anchors, original.anchors,
        "drawing moved before release over toolbar"
    );
    // A later button-less move must not keep dragging (engine drag state and app drag cleared).
    t.mouse_move_frame(release.0 + 50.0, release.1 + 35.0);
    let after_idle_move = t.app.pane_chart(0).unwrap().drawing(id).unwrap().clone();
    assert_eq!(
        after_idle_move.anchors, moved.anchors,
        "drag ended on release over the toolbar"
    );
    // The edit was recorded at release and undo restores the original geometry.
    assert!(t.app.undo(), "release over toolbar recorded the move edit");
    let after_undo = t.app.pane_chart(0).unwrap().drawing(id).unwrap().clone();
    assert!(anchors_close(&after_undo.anchors, &original.anchors));

    // Handle resize: drag vertex 0 and release over the toolbar.
    t.click_at(body.0, body.1);
    assert_eq!(t.app.selected_drawings(), &[id]);
    t.drag((h0.x, h0.y), release, Modifiers::NONE);
    let resized = t.app.pane_chart(0).unwrap().drawing(id).unwrap().clone();
    assert_ne!(
        resized.anchors[0], original.anchors[0],
        "handle resize reached release"
    );
    assert_eq!(resized.anchors[1], original.anchors[1]);
    t.mouse_move_frame(release.0 + 40.0, release.1 + 20.0);
    assert_eq!(
        t.app.pane_chart(0).unwrap().drawing(id).unwrap().anchors,
        resized.anchors,
        "resize ended on release over the toolbar"
    );
    assert!(
        t.app.undo(),
        "release over toolbar recorded the resize edit"
    );
    assert!(anchors_close(
        &t.app.pane_chart(0).unwrap().drawing(id).unwrap().anchors,
        &original.anchors
    ));

    // Pressing Ctrl mid-drag (snapped move, no clone) and releasing over the toolbar also
    // finishes cleanly and records one edit.
    t.click_at(body.0, body.1);
    t.mouse_move_frame(body.0, body.1);
    t.mouse_down(body.0, body.1);
    t.frame();
    t.mouse_move((body.0 + release.0) * 0.5, (body.1 + release.1) * 0.5);
    t.frame();
    t.modifiers_changed(Modifiers::NONE.with_ctrl());
    t.mouse_move(release.0, release.1);
    t.frame();
    t.mouse_up_mods(release.0, release.1, Modifiers::NONE.with_ctrl());
    t.frame();
    t.frame();
    t.modifiers_changed(Modifiers::NONE);
    let ctrl_moved = t.app.pane_chart(0).unwrap().drawing(id).unwrap().clone();
    assert_ne!(
        ctrl_moved.anchors, original.anchors,
        "Ctrl+drag moved the drawing"
    );
    t.mouse_move_frame(release.0 + 45.0, release.1 + 25.0);
    assert_eq!(
        t.app.pane_chart(0).unwrap().drawing(id).unwrap().anchors,
        ctrl_moved.anchors,
        "Ctrl+drag ended on release over the toolbar"
    );
    assert!(
        t.app.undo(),
        "release over toolbar recorded the Ctrl+drag edit"
    );
    assert!(anchors_close(
        &t.app.pane_chart(0).unwrap().drawing(id).unwrap().anchors,
        &original.anchors
    ));
}

#[test]
fn undo_layout_switch_after_symbol_switch_restores_drawings_and_saves_valid() {
    let root = TestRoot::new();
    let mut t = TestApp::launch(&root, BARS);
    let plot = plot_rect(&t);
    let trend_id = draw_trendline(&mut t, plot);
    let trend_anchors = t
        .app
        .pane_chart(0)
        .unwrap()
        .drawing(trend_id)
        .unwrap()
        .anchors
        .clone();
    // Switch symbol so the BTCUSD drawing is stashed inactive, then draw on ETHUSD.
    assert!(t.app.set_active_pane_symbol("ETHUSD"));
    t.wait_ready();
    assert_eq!(drawing_count(&t), 0);
    t.click_id(ids::rail_tool(5));
    let r1 = pt(plot, 0.30, 0.28);
    let r2 = pt(plot, 0.44, 0.40);
    t.click_at(r1.0, r1.1);
    t.click_at(r2.0, r2.1);
    assert_eq!(drawing_count(&t), 1);
    let rect_anchors = t.app.pane_chart(0).unwrap().drawings[0].anchors.clone();

    // Switch to a 4-pane layout (relabels inactive BTCUSD drawings), then undo and redo it.
    t.app.set_layout_mode(LayoutMode::FourGrid);
    assert_eq!(t.app.layout_mode(), LayoutMode::FourGrid);
    t.wait_ready();
    assert!(t.app.undo(), "undo layout switch");
    t.wait_ready();
    assert_eq!(t.app.layout_mode(), LayoutMode::Single);
    assert!(t.app.redo(), "redo layout switch");
    t.wait_ready();
    assert_eq!(t.app.layout_mode(), LayoutMode::FourGrid);
    assert!(t.app.undo(), "undo layout switch again");
    t.wait_ready();
    assert_eq!(t.app.layout_mode(), LayoutMode::Single);

    // Switching to BTCUSD now finds the stashed drawings (layout id was relabelled by undo).
    assert!(t.app.set_active_pane_symbol("BTCUSD"));
    t.wait_ready();
    assert_eq!(
        drawing_count(&t),
        1,
        "BTCUSD drawings restored after layout undo"
    );
    let restored = t.app.pane_chart(0).unwrap().drawings[0].clone();
    assert_eq!(restored.tool, DrawingTool::Trendline);
    assert!(anchors_close(&restored.anchors, &trend_anchors));

    // Autosave/snapshot validates the document: no record references an unknown layout.
    t.app.save_snapshot().expect("snapshot");
    t.wait_saved();
    assert_eq!(t.app.autosave_state(), &AutosaveState::Saved);
    {
        let (store, report) =
            ochart_storage::WorkspaceStore::open(root.workspace_dir()).expect("reopen store");
        assert!(report.is_clean(), "clean reopen: {:?}", report.warnings);
        let doc = store.document().clone();
        assert!(
            doc.validate().is_ok(),
            "saved document validates: {:?}",
            doc.validate()
        );
        let layout_ids: Vec<&str> = doc
            .layouts
            .iter()
            .map(|layout| layout.id.as_str())
            .collect();
        assert_eq!(layout_ids, vec!["main.single"]);
        assert!(
            doc.drawings
                .iter()
                .any(|d| d.symbol.as_deref() == Some("BTCUSD"))
        );
        for drawing in &doc.drawings {
            if let Some(layout_id) = drawing.layout_id.as_deref() {
                assert!(
                    layout_ids.contains(&layout_id),
                    "drawing {} references unknown layout {layout_id}",
                    drawing.id
                );
            }
        }
    }

    // The ETHUSD drawing is still stored under the relabelled layout and restores on switch.
    assert!(t.app.set_active_pane_symbol("ETHUSD"));
    t.wait_ready();
    assert_eq!(drawing_count(&t), 1);
    let restored_eth = t.app.pane_chart(0).unwrap().drawings[0].clone();
    assert_eq!(restored_eth.tool, DrawingTool::Rectangle);
    assert!(anchors_close(&restored_eth.anchors, &rect_anchors));
}

#[test]
fn hydrate_multi_layout_document_rebinds_inactive_drawings_and_saves_valid() {
    let root = TestRoot::new();
    let trend_anchors;
    let rect_anchors;
    {
        let mut t = TestApp::launch(&root, BARS);
        let plot = plot_rect(&t);
        let trend_id = draw_trendline(&mut t, plot);
        trend_anchors = t
            .app
            .pane_chart(0)
            .unwrap()
            .drawing(trend_id)
            .unwrap()
            .anchors
            .clone();
        assert!(t.app.set_active_pane_symbol("ETHUSD"));
        t.wait_ready();
        t.click_id(ids::rail_tool(5));
        let r1 = pt(plot, 0.30, 0.28);
        let r2 = pt(plot, 0.44, 0.40);
        t.click_at(r1.0, r1.1);
        t.click_at(r2.0, r2.1);
        rect_anchors = t.app.pane_chart(0).unwrap().drawings[0].anchors.clone();
        t.app.save_snapshot().expect("snapshot");
        t.wait_saved();
    }
    // Rewrite the stored workspace as a valid multi-layout document whose BTCUSD drawing is
    // bound to a second layout id (allowed by the schema; the app saves only the active layout).
    {
        let (mut store, report) =
            ochart_storage::WorkspaceStore::open(root.workspace_dir()).expect("open store");
        assert!(report.is_clean(), "clean store: {:?}", report.warnings);
        let mut doc = store.document().clone();
        let mut extra = doc.layouts[0].clone();
        extra.id = String::from("extra.layout");
        doc.layouts.push(extra);
        let btc = doc
            .drawings
            .iter_mut()
            .find(|drawing| drawing.symbol.as_deref() == Some("BTCUSD"))
            .expect("BTCUSD stored drawing");
        btc.layout_id = Some(String::from("extra.layout"));
        doc.validate().expect("multi-layout document is valid");
        store
            .save_document(&doc)
            .expect("save multi-layout document");
    }

    let mut t2 = TestApp::launch(&root, BARS);
    t2.frame();
    assert!(t2.app.recovery_notice().is_none(), "clean reopen");
    assert_eq!(t2.app.pane_symbol(0), Some("ETHUSD"));
    assert_eq!(drawing_count(&t2), 1);
    assert!(anchors_close(
        &t2.app.pane_chart(0).unwrap().drawings[0].anchors,
        &rect_anchors
    ));
    // The other-layout BTCUSD drawing survived hydrate rebound to the active layout.
    assert!(t2.app.set_active_pane_symbol("BTCUSD"));
    t2.wait_ready();
    assert_eq!(drawing_count(&t2), 1, "other-layout drawing restored");
    let restored = t2.app.pane_chart(0).unwrap().drawings[0].clone();
    assert_eq!(restored.tool, DrawingTool::Trendline);
    assert!(anchors_close(&restored.anchors, &trend_anchors));

    // Saving succeeds and emits only records bound to layouts present in the document.
    t2.app.save_snapshot().expect("snapshot");
    t2.wait_saved();
    assert_eq!(t2.app.autosave_state(), &AutosaveState::Saved);
    let (store, report) =
        ochart_storage::WorkspaceStore::open(root.workspace_dir()).expect("reopen store");
    assert!(report.is_clean(), "clean reopen: {:?}", report.warnings);
    let doc = store.document().clone();
    assert!(
        doc.validate().is_ok(),
        "saved document validates: {:?}",
        doc.validate()
    );
    let layout_ids: Vec<&str> = doc
        .layouts
        .iter()
        .map(|layout| layout.id.as_str())
        .collect();
    assert_eq!(layout_ids, vec!["main.single"]);
    for drawing in &doc.drawings {
        if let Some(layout_id) = drawing.layout_id.as_deref() {
            assert!(
                layout_ids.contains(&layout_id),
                "drawing {} references unknown layout {layout_id}",
                drawing.id
            );
        }
    }
    // Both the active BTCUSD drawing and the inactive ETHUSD drawing are persisted.
    assert!(
        doc.drawings
            .iter()
            .any(|d| d.symbol.as_deref() == Some("BTCUSD"))
    );
    assert!(
        doc.drawings
            .iter()
            .any(|d| d.symbol.as_deref() == Some("ETHUSD"))
    );
}

#[test]
fn ctrl_multi_drag_moves_path_and_brush_members_with_primary() {
    let root = TestRoot::new();
    let mut t = TestApp::launch(&root, BARS);
    let plot = plot_rect(&t);
    // Path with three vertices.
    t.click_id(ids::rail_tool(10));
    for (fx, fy) in [(0.28, 0.48), (0.40, 0.56), (0.52, 0.46)] {
        let point = pt(plot, fx, fy);
        t.click_at(point.0, point.1);
    }
    t.key(Key::Enter);
    let path_id = last_id(&t);
    let path_before = t
        .app
        .pane_chart(0)
        .unwrap()
        .drawing(path_id)
        .unwrap()
        .clone();
    // Brush stroke with several samples.
    t.click_id(ids::rail_tool(11));
    t.drag(pt(plot, 0.30, 0.72), pt(plot, 0.48, 0.80), Modifiers::NONE);
    let brush_id = last_id(&t);
    let brush_before = t
        .app
        .pane_chart(0)
        .unwrap()
        .drawing(brush_id)
        .unwrap()
        .clone();
    assert!(brush_before.anchors.len() >= 3);
    // Trendline primary.
    t.click_id(ids::rail_tool(1));
    let ta = pt(plot, 0.62, 0.42);
    let tb = pt(plot, 0.82, 0.56);
    t.click_at(ta.0, ta.1);
    t.click_at(tb.0, tb.1);
    let trend_id = last_id(&t);
    let trend_before = t
        .app
        .pane_chart(0)
        .unwrap()
        .drawing(trend_id)
        .unwrap()
        .clone();

    let tf = t.app.pane_chart(0).unwrap().transform(0).unwrap();
    let trend_a = tf.anchor_to_point(&trend_before.anchors[0]);
    let trend_b = tf.anchor_to_point(&trend_before.anchors[1]);
    let trend_body = ((trend_a.x + trend_b.x) * 0.5, (trend_a.y + trend_b.y) * 0.5);
    let path_a = tf.anchor_to_point(&path_before.anchors[0]);
    let path_b = tf.anchor_to_point(&path_before.anchors[1]);
    let path_body = ((path_a.x + path_b.x) * 0.5, (path_a.y + path_b.y) * 0.5);
    let brush_mid = brush_before.anchors.len() / 2;
    let brush_a = tf.anchor_to_point(&brush_before.anchors[brush_mid]);
    let brush_b = tf.anchor_to_point(&brush_before.anchors[brush_mid + 1]);
    let brush_body = ((brush_a.x + brush_b.x) * 0.5, (brush_a.y + brush_b.y) * 0.5);

    // Select brush, Ctrl+click Path, Ctrl+click Trendline last so the Trendline is primary.
    let empty = pt(plot, 0.92, 0.90);
    t.click_at(empty.0, empty.1);
    assert!(t.app.selected_drawings().is_empty());
    t.click_at(brush_body.0, brush_body.1);
    assert_eq!(t.app.selected_drawings(), &[brush_id]);
    t.ctrl_click_at(path_body.0, path_body.1);
    assert_eq!(t.app.selected_drawings(), &[brush_id, path_id]);
    t.ctrl_click_at(trend_body.0, trend_body.1);
    assert_eq!(t.app.selected_drawings(), &[brush_id, path_id, trend_id]);
    assert_eq!(t.app.pane_chart(0).unwrap().selection, Some(trend_id));

    // Drag the primary Trendline and press Ctrl mid-drag (snapped, no clone), then release Ctrl
    // so the multi-selection re-evaluates to free translation, then release over the chart.
    let ctrl = Modifiers::NONE.with_ctrl();
    let mid = (trend_body.0 + 18.0, trend_body.1 + 12.0);
    let end = (trend_body.0 + 36.0, trend_body.1 + 24.0);
    t.mouse_move(trend_body.0, trend_body.1);
    t.frame();
    t.mouse_down(trend_body.0, trend_body.1);
    t.frame();
    t.mouse_move_frame(mid.0, mid.1);
    t.modifiers_changed(ctrl);
    t.frame();
    let snapped_path = t
        .app
        .pane_chart(0)
        .unwrap()
        .drawing(path_id)
        .unwrap()
        .clone();
    let snapped_brush = t
        .app
        .pane_chart(0)
        .unwrap()
        .drawing(brush_id)
        .unwrap()
        .clone();
    let snapped_trend = t
        .app
        .pane_chart(0)
        .unwrap()
        .drawing(trend_id)
        .unwrap()
        .clone();
    assert_ne!(
        snapped_trend.anchors, trend_before.anchors,
        "primary moved while Ctrl held"
    );
    assert_ne!(
        snapped_path.anchors, path_before.anchors,
        "Path follows snapped primary"
    );
    assert_ne!(
        snapped_brush.anchors, brush_before.anchors,
        "Brush follows snapped primary"
    );
    // Releasing Ctrl mid-drag re-applies free translation to every selected member.
    t.modifiers_changed(Modifiers::NONE);
    let freed_path = t
        .app
        .pane_chart(0)
        .unwrap()
        .drawing(path_id)
        .unwrap()
        .clone();
    let freed_brush = t
        .app
        .pane_chart(0)
        .unwrap()
        .drawing(brush_id)
        .unwrap()
        .clone();
    let freed_trend = t
        .app
        .pane_chart(0)
        .unwrap()
        .drawing(trend_id)
        .unwrap()
        .clone();
    assert_ne!(freed_path.anchors, snapped_path.anchors);
    assert_ne!(freed_brush.anchors, snapped_brush.anchors);
    assert_ne!(freed_trend.anchors, snapped_trend.anchors);
    let path_mid_delta = freed_path.anchors[0].time - path_before.anchors[0].time;
    let trend_mid_delta = freed_trend.anchors[0].time - trend_before.anchors[0].time;
    assert!(path_mid_delta > 0);
    assert_eq!(path_mid_delta, trend_mid_delta);
    // Finish the drag at the free end position.
    t.mouse_move_frame(end.0, end.1);
    t.mouse_up_mods(end.0, end.1, Modifiers::NONE);
    t.frame();
    t.frame();
    let path_after = t
        .app
        .pane_chart(0)
        .unwrap()
        .drawing(path_id)
        .unwrap()
        .clone();
    let brush_after = t
        .app
        .pane_chart(0)
        .unwrap()
        .drawing(brush_id)
        .unwrap()
        .clone();
    let trend_after = t
        .app
        .pane_chart(0)
        .unwrap()
        .drawing(trend_id)
        .unwrap()
        .clone();
    assert!(path_after.is_valid() && brush_after.is_valid() && trend_after.is_valid());
    let trend_time_delta = trend_after.anchors[0].time - trend_before.anchors[0].time;
    let trend_price_delta = trend_after.anchors[0].price - trend_before.anchors[0].price;
    assert!(trend_time_delta > 0);
    assert!(trend_price_delta < 0.0);
    for (before, after) in path_before.anchors.iter().zip(path_after.anchors.iter()) {
        assert!(
            ((after.time - before.time) - trend_time_delta).abs() <= 1,
            "Path anchor time delta: {} vs {}",
            after.time - before.time,
            trend_time_delta
        );
        assert!(
            ((after.price - before.price) - trend_price_delta).abs() < 1e-2,
            "Path anchor price delta: {} vs {}",
            after.price - before.price,
            trend_price_delta
        );
    }
    for (before, after) in brush_before.anchors.iter().zip(brush_after.anchors.iter()) {
        assert!(
            ((after.time - before.time) - trend_time_delta).abs() <= 1,
            "Brush anchor time delta: {} vs {}",
            after.time - before.time,
            trend_time_delta
        );
        assert!(
            ((after.price - before.price) - trend_price_delta).abs() < 1e-2,
            "Brush anchor price delta: {} vs {}",
            after.price - before.price,
            trend_price_delta
        );
    }
    // One undoable edit restores all three drawings.
    assert!(t.app.undo());
    let chart = t.app.pane_chart(0).unwrap();
    assert_eq!(chart.drawing(path_id).unwrap().anchors, path_before.anchors);
    assert_eq!(
        chart.drawing(brush_id).unwrap().anchors,
        brush_before.anchors
    );
    assert_eq!(
        chart.drawing(trend_id).unwrap().anchors,
        trend_before.anchors
    );
}

#[test]
fn opacity_percent_round_trips_every_alpha_and_f3_targets_primary() {
    // Unchanged Apply must reproduce every stroke_alpha byte exactly.
    for alpha in 0..=255u8 {
        let drawing = Drawing::new(
            DrawingId::new(1),
            DrawingTool::Trendline,
            vec![DataAnchor::new(0, 100.0), DataAnchor::new(60_000, 101.0)],
        )
        .with_style(DrawingStyle::new().with_stroke_alpha(alpha));
        let form = DrawingPropertiesForm::from_drawing(0, &drawing);
        let (_, parsed_alpha, _, _) = form
            .parse_style()
            .unwrap_or_else(|error| panic!("alpha {alpha} (opacity {:?}): {error}", form.opacity));
        assert_eq!(parsed_alpha, alpha, "opacity {:?}", form.opacity);
    }

    // F3 opens the properties of the primary selection (last selected), not the first id.
    let root = TestRoot::new();
    let mut t = TestApp::launch(&root, BARS);
    let plot = plot_rect(&t);
    // Rectangle first.
    t.click_id(ids::rail_tool(5));
    let r1 = pt(plot, 0.26, 0.30);
    let r2 = pt(plot, 0.38, 0.42);
    t.click_at(r1.0, r1.1);
    t.click_at(r2.0, r2.1);
    let rect_id = last_id(&t);
    // Trendline second.
    let a = pt(plot, 0.56, 0.34);
    let b = pt(plot, 0.74, 0.46);
    t.click_id(ids::rail_tool(1));
    t.click_at(a.0, a.1);
    t.click_at(b.0, b.1);
    let trend_id = last_id(&t);
    let trend = t
        .app
        .pane_chart(0)
        .unwrap()
        .drawing(trend_id)
        .unwrap()
        .clone();
    let tf = t.app.pane_chart(0).unwrap().transform(0).unwrap();
    let t0 = tf.anchor_to_point(&trend.anchors[0]);
    let t1 = tf.anchor_to_point(&trend.anchors[1]);
    let trend_body = ((t0.x + t1.x) * 0.5, (t0.y + t1.y) * 0.5);
    let rect_centre = ((r1.0 + r2.0) * 0.5, (r1.1 + r2.1) * 0.5);
    // Select rectangle, then Ctrl+click trendline so it becomes the primary (second) selection.
    t.click_at(rect_centre.0, rect_centre.1);
    assert_eq!(t.app.selected_drawings(), &[rect_id]);
    t.ctrl_click_at(trend_body.0, trend_body.1);
    assert_eq!(t.app.selected_drawings(), &[rect_id, trend_id]);
    assert_eq!(t.app.pane_chart(0).unwrap().selection, Some(trend_id));
    t.key(Key::F3);
    assert_eq!(t.app.dialog(), Some(Dialog::DrawingProperties));
    t.set_text_input(ids::drawing_prop_color(), "#FF0000");
    t.click_id(ids::drawing_prop_apply());
    let chart = t.app.pane_chart(0).unwrap();
    assert_eq!(
        chart.drawing(trend_id).unwrap().style.color,
        Some(Color::rgba(255, 0, 0, 255)),
        "F3 edited the primary selection"
    );
    assert_eq!(
        chart.drawing(rect_id).unwrap().style.color,
        None,
        "the other selected drawing is untouched"
    );
}
