//! Drawing deletion flows: Delete/Backspace, text-field and modal suppression, chart
//! right-click context menu (delete / remove all / Esc / click-away / disabled items / DPI),
//! command-palette remove-all with toast Undo, multi-pane scope, undo/redo and reload persistence.

mod common;

use common::{TestApp, TestRoot, no_live_venues};
use ochart::commands::{
    CMD_ALERT_NEW, CMD_DRAW_DELETE_ALL, CMD_DRAW_HIDE, CMD_DRAW_LOCK, CMD_IMPORT,
    CMD_LAYOUT_VERTICAL, CMD_SETTINGS,
};
use ochart::ids;
use ochart::state::{AppOptions, Dialog};
use ochart_engine::{DataAnchor, DrawingId, DrawingTool};
use ochart_platform::{InputEvent, Key, Modifiers, MouseButton};
use ochart_ui::{Role, StateFlags};

const BARS: usize = 160;

fn plot_rect(t: &TestApp) -> ochart_render::Rect {
    t.app.pane_chart(0).unwrap().plot_rect(0).expect("plot")
}

fn draw_rect(t: &mut TestApp, p1: (f32, f32), p2: (f32, f32)) -> DrawingId {
    t.click_id(ids::rail_tool(5));
    t.click_at(p1.0, p1.1);
    t.click_at(p2.0, p2.1);
    t.app
        .pane_chart(0)
        .unwrap()
        .drawings
        .last()
        .expect("rectangle created")
        .id
}

fn draw_rect_on(t: &mut TestApp, pane: usize, p1: (f32, f32), p2: (f32, f32)) -> DrawingId {
    t.click_id(ids::rail_tool(5));
    t.click_at(p1.0, p1.1);
    t.click_at(p2.0, p2.1);
    assert_eq!(t.app.active_pane_index(), pane, "clicking placed on pane");
    t.app
        .pane_chart(pane)
        .expect("pane chart")
        .drawings
        .last()
        .expect("rectangle created")
        .id
}

fn drawing_center(t: &TestApp, pane: usize, id: DrawingId) -> (f32, f32) {
    let chart = t.app.pane_chart(pane).expect("pane chart");
    let drawing = chart.drawing(id).expect("drawing exists");
    let first = chart
        .data_to_pixel(0, drawing.anchors[0].time, drawing.anchors[0].price)
        .expect("anchor pixel");
    let second = chart
        .data_to_pixel(0, drawing.anchors[1].time, drawing.anchors[1].price)
        .expect("anchor pixel");
    ((first.x + second.x) * 0.5, (first.y + second.y) * 0.5)
}

fn right_click_at(t: &mut TestApp, x: f32, y: f32) {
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

fn handle_count(t: &TestApp) -> usize {
    let handle_fill = t.app.pane_chart(0).unwrap().theme.handle_fill;
    t.output()
        .display_list
        .items
        .iter()
        .filter(|item| {
            matches!(
                item,
                ochart_render::DisplayItem::Rect { rect, fill: Some(fill), border: Some(_), .. }
                    if *fill == handle_fill
                        && (rect.w - 8.0).abs() < 0.01
                        && (rect.h - 8.0).abs() < 0.01
            )
        })
        .count()
}

fn context_popup(t: &TestApp) -> Option<ochart_ui::SemanticsNode> {
    t.node(ids::chart_context_menu().child("popup"))
}

fn anchors_close(a: &[DataAnchor], b: &[DataAnchor]) -> bool {
    a.len() == b.len()
        && a.iter()
            .zip(b.iter())
            .all(|(left, right)| left.time == right.time && (left.price - right.price).abs() < 1e-3)
}

fn assert_all_anchors_close(left: &[ochart_engine::Drawing], right: &[ochart_engine::Drawing]) {
    assert_eq!(left.len(), right.len());
    for (old, new) in left.iter().zip(right.iter()) {
        assert_eq!(new.tool, old.tool, "tool preserved");
        assert!(
            anchors_close(&new.anchors, &old.anchors),
            "anchors restored for {:?}",
            old.tool
        );
        assert_eq!(new.text, old.text);
        assert_eq!(new.locked, old.locked);
        assert_eq!(new.visible, old.visible);
    }
}

#[test]
fn click_select_shows_handles_and_delete_backspace_remove_with_undo_redo() {
    let root = TestRoot::new();
    let mut t = TestApp::launch(&root, BARS);
    let plot = plot_rect(&t);
    let a = draw_rect(
        &mut t,
        (plot.x + plot.w * 0.18, plot.y + plot.h * 0.22),
        (plot.x + plot.w * 0.34, plot.y + plot.h * 0.42),
    );
    let b = draw_rect(
        &mut t,
        (plot.x + plot.w * 0.58, plot.y + plot.h * 0.58),
        (plot.x + plot.w * 0.74, plot.y + plot.h * 0.78),
    );
    let empty = (plot.x + plot.w * 0.90, plot.y + plot.h * 0.10);
    let a_center = drawing_center(&t, 0, a);
    let b_center = drawing_center(&t, 0, b);

    // Clicking empty canvas clears the selection and its handles.
    t.click_at(empty.0, empty.1);
    assert!(t.app.selected_drawings().is_empty());
    assert_eq!(handle_count(&t), 0, "no handles without a selection");

    // Clicking a drawing selects it and draws its anchor handles.
    t.click_at(a_center.0, a_center.1);
    assert_eq!(t.app.selected_drawings(), &[a]);
    assert_eq!(t.app.pane_chart(0).unwrap().selection, Some(a));
    assert_eq!(t.app.focused_widget(), None);
    assert!(
        handle_count(&t) >= 2,
        "selection handles must be rendered after a click-select"
    );
    assert!(t.app.undo_capacity() >= 100);

    // Delete removes the selected drawing; undo and redo work.
    t.key(Key::Delete);
    assert_eq!(t.app.pane_chart(0).unwrap().drawings.len(), 1);
    assert!(t.app.pane_chart(0).unwrap().drawing(a).is_none());
    assert!(t.app.pane_chart(0).unwrap().drawing(b).is_some());
    assert!(t.app.selected_drawings().is_empty());
    assert!(t.app.undo());
    assert_eq!(t.app.pane_chart(0).unwrap().drawings.len(), 2);
    assert!(t.app.pane_chart(0).unwrap().drawing(a).is_some());
    assert!(t.app.redo());
    assert_eq!(t.app.pane_chart(0).unwrap().drawings.len(), 1);
    assert!(t.app.undo());
    assert_eq!(t.app.pane_chart(0).unwrap().drawings.len(), 2);

    // Backspace removes the selected drawing too.
    t.click_at(a_center.0, a_center.1);
    assert_eq!(t.app.selected_drawings(), &[a]);
    t.key(Key::Backspace);
    assert!(t.app.pane_chart(0).unwrap().drawing(a).is_none());
    assert_eq!(t.app.pane_chart(0).unwrap().drawings.len(), 1);
    assert!(t.app.undo());
    assert_eq!(t.app.pane_chart(0).unwrap().drawings.len(), 2);

    // Ctrl+click builds a multi-selection; Backspace deletes every selected drawing in one edit.
    t.click_at(a_center.0, a_center.1);
    t.ctrl_click_at(b_center.0, b_center.1);
    assert_eq!(t.app.selected_drawings(), &[a, b]);
    let depth_before = t.app.undo_depth();
    t.key(Key::Backspace);
    assert!(t.app.pane_chart(0).unwrap().drawings.is_empty());
    assert_eq!(t.app.undo_depth(), depth_before + 1);
    assert!(t.app.undo());
    assert_eq!(t.app.pane_chart(0).unwrap().drawings.len(), 2);
    assert_eq!(t.app.redo_depth(), 1);
}

#[test]
fn delete_and_backspace_are_suppressed_in_text_numeric_fields_modals_and_palette() {
    let root = TestRoot::new();
    let mut t = TestApp::launch(&root, BARS);
    let plot = plot_rect(&t);
    let a = draw_rect(
        &mut t,
        (plot.x + plot.w * 0.25, plot.y + plot.h * 0.30),
        (plot.x + plot.w * 0.45, plot.y + plot.h * 0.50),
    );
    let a_center = drawing_center(&t, 0, a);

    // Symbol search popup input: Delete/Backspace edit the field and keep the drawing.
    t.open_ticker_search();
    t.type_text("btc");
    assert_eq!(t.app.symbol_search_query(), "btc");
    assert_eq!(t.app.focused_widget(), Some(ids::symbol_search_input()));
    t.key(Key::Delete);
    assert_eq!(t.app.pane_chart(0).unwrap().drawings.len(), 1);
    assert_eq!(t.app.symbol_search_query(), "btc");
    t.key(Key::Backspace);
    assert_eq!(t.app.pane_chart(0).unwrap().drawings.len(), 1);
    assert_eq!(t.app.symbol_search_query(), "bt");
    // Closing the popup and clicking the chart moves focus off the field, so Backspace now
    // deletes the drawing.
    t.key(Key::Escape);
    assert!(!t.app.symbol_search_open());
    t.click_at(a_center.0, a_center.1);
    assert_eq!(t.app.focused_widget(), None);
    assert_eq!(t.app.selected_drawings(), &[a]);
    t.key(Key::Backspace);
    assert!(t.app.pane_chart(0).unwrap().drawings.is_empty());
    assert!(t.app.undo());
    assert_eq!(t.app.pane_chart(0).unwrap().drawings.len(), 1);

    // Drawing text dialog: keys edit the modal's text field and keep every drawing.
    t.click_id(ids::rail_tool(7));
    t.click_at(plot.x + plot.w * 0.65, plot.y + plot.h * 0.25);
    assert_eq!(t.app.dialog(), Some(Dialog::DrawingText));
    assert_eq!(t.app.pane_chart(0).unwrap().drawings.len(), 2);
    t.set_text_input(ids::drawing_text_input(), "abcd");
    t.key(Key::Delete);
    assert_eq!(t.app.dialog(), Some(Dialog::DrawingText));
    assert_eq!(t.app.pane_chart(0).unwrap().drawings.len(), 2);
    assert_eq!(
        t.node(ids::drawing_text_input())
            .expect("text field")
            .value
            .as_deref(),
        Some("abcd")
    );
    t.key(Key::Backspace);
    assert_eq!(t.app.pane_chart(0).unwrap().drawings.len(), 2);
    assert_eq!(
        t.node(ids::drawing_text_input())
            .expect("text field")
            .value
            .as_deref(),
        Some("abc")
    );
    t.click_id(ids::drawing_text_apply());
    assert_eq!(t.app.dialog(), None);
    assert_eq!(t.app.pane_chart(0).unwrap().drawings.len(), 2);

    // Alert rule editor text field.
    assert!(t.app.run_command(CMD_ALERT_NEW));
    assert_eq!(t.app.dialog(), Some(Dialog::AlertEditor));
    t.set_text_input(ids::alert_editor_level(), "50000");
    t.key(Key::Delete);
    t.key(Key::Backspace);
    assert_eq!(t.app.dialog(), Some(Dialog::AlertEditor));
    assert_eq!(t.app.pane_chart(0).unwrap().drawings.len(), 2);
    assert_eq!(
        t.node(ids::alert_editor_level())
            .expect("level field")
            .value
            .as_deref(),
        Some("5000")
    );
    t.click_id(ids::alert_editor_cancel());
    assert_eq!(t.app.dialog(), Some(Dialog::Alerts));
    t.click_id(ids::alerts_close());
    assert_eq!(t.app.dialog(), None);

    // Import dialog path field.
    assert!(t.app.run_command(CMD_IMPORT));
    assert_eq!(t.app.dialog(), Some(Dialog::Import));
    t.set_text_input(ids::import_path(), "data.csv");
    t.key(Key::Delete);
    t.key(Key::Backspace);
    assert_eq!(t.app.dialog(), Some(Dialog::Import));
    assert_eq!(t.app.pane_chart(0).unwrap().drawings.len(), 2);
    assert_eq!(
        t.node(ids::import_path())
            .expect("path field")
            .value
            .as_deref(),
        Some("data.cs")
    );
    t.click_id(ids::import_close());
    assert_eq!(t.app.dialog(), None);

    // Settings numeric input.
    assert!(t.app.run_command(CMD_SETTINGS));
    assert_eq!(t.app.dialog(), Some(Dialog::Settings));
    t.set_text_input(ids::settings_swarm_workers(), "12");
    t.key(Key::Delete);
    t.key(Key::Backspace);
    assert_eq!(t.app.dialog(), Some(Dialog::Settings));
    assert_eq!(t.app.pane_chart(0).unwrap().drawings.len(), 2);
    t.click_id(ids::settings_done());
    assert_eq!(t.app.dialog(), None);

    // Any open modal suppresses the drawing shortcuts even without a focused field.
    assert!(t.app.run_command(CMD_SETTINGS));
    t.key(Key::Delete);
    t.key(Key::Backspace);
    assert_eq!(t.app.pane_chart(0).unwrap().drawings.len(), 2);
    t.click_id(ids::settings_done());

    // Open command palette suppresses drawing shortcuts as well.
    t.key_mods(Key::Char('k'), Modifiers::NONE.with_ctrl());
    assert!(t.output().palette_open);
    t.key(Key::Delete);
    t.key(Key::Backspace);
    assert!(t.output().palette_open);
    assert_eq!(t.app.pane_chart(0).unwrap().drawings.len(), 2);
    t.key(Key::Escape);
    assert!(!t.output().palette_open);

    // After closing every overlay, selecting a drawing and pressing Delete works again.
    let rect_center = drawing_center(&t, 0, a);
    t.click_at(rect_center.0, rect_center.1);
    assert_eq!(t.app.selected_drawings(), &[a]);
    t.key(Key::Delete);
    assert_eq!(t.app.pane_chart(0).unwrap().drawings.len(), 1);
    assert!(t.app.pane_chart(0).unwrap().drawing(a).is_none());
}

#[test]
fn right_click_context_menu_deletes_target_and_remove_all_with_undo_redo() {
    let root = TestRoot::new();
    let mut t = TestApp::launch(&root, BARS);
    let plot = plot_rect(&t);
    let a = draw_rect(
        &mut t,
        (plot.x + plot.w * 0.20, plot.y + plot.h * 0.28),
        (plot.x + plot.w * 0.38, plot.y + plot.h * 0.48),
    );
    let b = draw_rect(
        &mut t,
        (plot.x + plot.w * 0.56, plot.y + plot.h * 0.52),
        (plot.x + plot.w * 0.74, plot.y + plot.h * 0.72),
    );
    let before = t.app.pane_chart(0).unwrap().snapshot_drawings();
    let a_center = drawing_center(&t, 0, a);
    let b_center = drawing_center(&t, 0, b);

    // Right-click on drawing A: selects it, leaves B unselected, does not move anything.
    right_click_at(&mut t, a_center.0, a_center.1);
    assert_eq!(t.app.selected_drawings(), &[a]);
    assert_eq!(t.app.pane_chart(0).unwrap().selection, Some(a));
    assert_eq!(t.app.focused_widget(), None);
    assert_eq!(t.app.pane_chart(0).unwrap().snapshot_drawings(), before);
    let popup = context_popup(&t).expect("context menu popup");
    assert_eq!(popup.role, Role::Menu);
    let labels: Vec<&str> = popup
        .children
        .iter()
        .map(|child| child.name.as_str())
        .collect();
    assert_eq!(
        labels,
        vec![
            "Properties...",
            "Lock drawing",
            "Hide drawing",
            "Delete drawing",
            "Remove all drawings"
        ]
    );
    for (index, child) in popup.children.iter().enumerate() {
        assert!(
            !child.state.contains(StateFlags::DISABLED),
            "menu item {index} should be enabled for a targeted visible unlocked drawing"
        );
    }

    // Delete drawing removes only the targeted drawing; the popup closes; undo/redo work.
    t.click_id(ids::ctx_delete_drawing());
    assert!(context_popup(&t).is_none(), "menu closes after item click");
    assert_eq!(t.app.pane_chart(0).unwrap().drawings.len(), 1);
    assert!(t.app.pane_chart(0).unwrap().drawing(b).is_some());
    assert!(t.app.pane_chart(0).unwrap().drawing(a).is_none());
    assert!(t.app.undo());
    assert_all_anchors_close(&before, &t.app.pane_chart(0).unwrap().snapshot_drawings());
    assert!(t.app.redo());
    assert_eq!(t.app.pane_chart(0).unwrap().drawings.len(), 1);
    assert!(t.app.undo());
    assert_eq!(t.app.pane_chart(0).unwrap().drawings.len(), 2);

    // Right-click on B then Remove all drawings clears the pane; undo restores, redo clears.
    right_click_at(&mut t, b_center.0, b_center.1);
    assert_eq!(t.app.selected_drawings(), &[b]);
    assert!(context_popup(&t).is_some());
    t.click_id(ids::ctx_remove_all_drawings());
    assert!(context_popup(&t).is_none());
    assert!(t.app.pane_chart(0).unwrap().drawings.is_empty());
    assert!(t.app.selected_drawings().is_empty());
    assert!(t.semantics_text().contains("All drawings removed"));
    assert!(t.app.undo());
    assert_all_anchors_close(&before, &t.app.pane_chart(0).unwrap().snapshot_drawings());
    assert!(t.app.redo());
    assert!(t.app.pane_chart(0).unwrap().drawings.is_empty());
    assert!(t.app.undo());
    assert_eq!(t.app.pane_chart(0).unwrap().drawings.len(), 2);
}

#[test]
fn context_menu_esc_click_away_disabled_item_keyboard_and_chart_still_works() {
    let root = TestRoot::new();
    let mut t = TestApp::launch(&root, BARS);
    let plot = plot_rect(&t);
    let empty = (plot.x + plot.w * 0.88, plot.y + plot.h * 0.12);

    // Right-click with no drawings on the pane does nothing.
    right_click_at(&mut t, empty.0, empty.1);
    assert!(context_popup(&t).is_none());
    assert!(t.app.pane_chart(0).unwrap().drawings.is_empty());

    let a = draw_rect(
        &mut t,
        (plot.x + plot.w * 0.20, plot.y + plot.h * 0.30),
        (plot.x + plot.w * 0.36, plot.y + plot.h * 0.50),
    );
    let b = draw_rect(
        &mut t,
        (plot.x + plot.w * 0.55, plot.y + plot.h * 0.55),
        (plot.x + plot.w * 0.70, plot.y + plot.h * 0.75),
    );
    let a_center = drawing_center(&t, 0, a);
    let b_center = drawing_center(&t, 0, b);
    t.click_at(empty.0, empty.1);
    assert!(t.app.selected_drawings().is_empty());

    // Right-click empty canvas with drawings: Remove all available, Delete disabled.
    right_click_at(&mut t, empty.0, empty.1);
    assert!(t.app.selected_drawings().is_empty());
    let popup = context_popup(&t).expect("empty-canvas context menu");
    assert_eq!(popup.children.len(), 5);
    for (index, child) in popup.children.iter().enumerate().take(4) {
        assert!(
            child.state.contains(StateFlags::DISABLED),
            "per-drawing item {index} must be disabled without a target"
        );
    }
    assert!(!popup.children[4].state.contains(StateFlags::DISABLED));
    // Clicking the disabled item does nothing and leaves the menu open.
    t.click_id(ids::ctx_delete_drawing());
    assert_eq!(t.app.pane_chart(0).unwrap().drawings.len(), 2);
    assert!(context_popup(&t).is_some());
    // Esc closes the menu without deleting or changing the tool.
    t.key(Key::Escape);
    assert!(context_popup(&t).is_none());
    assert_eq!(t.app.pane_chart(0).unwrap().drawings.len(), 2);

    // Right-click a drawing: Delete/Backspace keys are consumed by the open popup.
    right_click_at(&mut t, a_center.0, a_center.1);
    let popup = context_popup(&t).expect("drawing context menu");
    assert!(!popup.children[0].state.contains(StateFlags::DISABLED));
    assert!(!popup.children[3].state.contains(StateFlags::DISABLED));
    assert_eq!(t.app.selected_drawings(), &[a]);
    t.key(Key::Delete);
    t.key(Key::Backspace);
    assert!(
        context_popup(&t).is_some(),
        "popup stays open on other keys"
    );
    assert_eq!(t.app.pane_chart(0).unwrap().drawings.len(), 2);
    // Esc closes it without deleting the drawing or arming/resetting a tool.
    t.key(Key::Escape);
    assert!(context_popup(&t).is_none());
    assert_eq!(t.app.pane_chart(0).unwrap().drawings.len(), 2);
    assert_eq!(
        t.app.pane_chart(0).unwrap().drawing_tool,
        DrawingTool::Select
    );
    assert_eq!(t.app.selected_drawings(), &[a]);

    // Left click-away closes the menu and is consumed by the popup (no chart selection change).
    right_click_at(&mut t, a_center.0, a_center.1);
    assert!(context_popup(&t).is_some());
    t.click_at(empty.0, empty.1);
    assert!(context_popup(&t).is_none());
    assert_eq!(t.app.pane_chart(0).unwrap().drawings.len(), 2);
    assert_eq!(t.app.selected_drawings(), &[a]);

    // Chart interaction still works after the menu: drag moves A, undo restores it.
    let anchors_before = t
        .app
        .pane_chart(0)
        .unwrap()
        .drawing(a)
        .unwrap()
        .anchors
        .clone();
    t.click_at(a_center.0, a_center.1);
    assert_eq!(t.app.selected_drawings(), &[a]);
    t.drag(
        a_center,
        (a_center.0 + 24.0, a_center.1 + 12.0),
        Modifiers::NONE,
    );
    let anchors_after = t
        .app
        .pane_chart(0)
        .unwrap()
        .drawing(a)
        .unwrap()
        .anchors
        .clone();
    assert_ne!(
        anchors_after, anchors_before,
        "left drag still moves drawings"
    );
    assert!(t.app.undo());
    assert!(anchors_close(
        &t.app.pane_chart(0).unwrap().drawing(a).unwrap().anchors,
        &anchors_before
    ));

    // Keyboard activation: right-click B then Enter runs the first highlighted item
    // (Properties...), which opens the properties dialog for B and closes the menu.
    right_click_at(&mut t, b_center.0, b_center.1);
    assert_eq!(t.app.selected_drawings(), &[b]);
    t.key(Key::Enter);
    assert!(context_popup(&t).is_none());
    assert_eq!(t.app.dialog(), Some(Dialog::DrawingProperties));
    t.key(Key::Escape);
    assert_eq!(t.app.dialog(), None);
    assert_eq!(t.app.pane_chart(0).unwrap().drawings.len(), 2);
    // Deleting B from the context menu item still removes only B, and undo restores it.
    right_click_at(&mut t, b_center.0, b_center.1);
    t.click_id(ids::ctx_delete_drawing());
    assert!(context_popup(&t).is_none());
    assert!(t.app.pane_chart(0).unwrap().drawing(b).is_none());
    assert_eq!(t.app.pane_chart(0).unwrap().drawings.len(), 1);
    assert!(t.app.undo());
    assert_eq!(t.app.pane_chart(0).unwrap().drawings.len(), 2);

    // Right-click blurs a previously focused text field so Backspace acts on the chart again.
    t.open_ticker_search();
    t.type_text("eth");
    assert_eq!(t.app.focused_widget(), Some(ids::symbol_search_input()));
    t.key(Key::Escape);
    right_click_at(&mut t, a_center.0, a_center.1);
    assert_eq!(t.app.focused_widget(), None);
    assert_eq!(t.app.selected_drawings(), &[a]);
    t.key(Key::Escape);
    assert!(context_popup(&t).is_none());
    t.key(Key::Backspace);
    assert!(t.app.pane_chart(0).unwrap().drawing(a).is_none());
    assert_eq!(t.app.pane_chart(0).unwrap().drawings.len(), 1);
    assert!(t.app.undo());
    assert_eq!(t.app.pane_chart(0).unwrap().drawings.len(), 2);
}

#[test]
fn remove_all_palette_toast_undo_and_active_pane_scope() {
    let root = TestRoot::new();
    let mut t = TestApp::launch(&root, BARS);
    let plot = plot_rect(&t);
    let a = draw_rect(
        &mut t,
        (plot.x + plot.w * 0.15, plot.y + plot.h * 0.20),
        (plot.x + plot.w * 0.28, plot.y + plot.h * 0.38),
    );
    let b = draw_rect(
        &mut t,
        (plot.x + plot.w * 0.38, plot.y + plot.h * 0.42),
        (plot.x + plot.w * 0.50, plot.y + plot.h * 0.58),
    );
    let c = draw_rect(
        &mut t,
        (plot.x + plot.w * 0.62, plot.y + plot.h * 0.62),
        (plot.x + plot.w * 0.78, plot.y + plot.h * 0.80),
    );
    // Lock A, hide B: remove-all must clear locked and hidden drawings too.
    t.click_at(drawing_center(&t, 0, a).0, drawing_center(&t, 0, a).1);
    assert!(t.app.run_command(CMD_DRAW_LOCK));
    t.click_at(drawing_center(&t, 0, b).0, drawing_center(&t, 0, b).1);
    assert!(t.app.run_command(CMD_DRAW_HIDE));
    let before = t.app.pane_chart(0).unwrap().snapshot_drawings();
    assert_eq!(before.len(), 3);
    assert!(before[0].locked);
    assert!(!before[1].visible);
    assert_eq!(t.app.undo_capacity(), 200);

    let depth_before = t.app.undo_depth();
    assert!(depth_before >= 3, "creates, lock and hide are undoable");
    // Command palette: filter and run "Drawing: remove all on pane".
    t.key_mods(Key::Char('k'), Modifiers::NONE.with_ctrl());
    assert!(t.output().palette_open);
    t.type_text("remove all");
    t.key(Key::Enter);
    assert!(!t.output().palette_open);
    assert!(t.app.pane_chart(0).unwrap().drawings.is_empty());
    assert_eq!(
        t.app.undo_depth(),
        depth_before + 1,
        "remove all is one undo step"
    );
    let text = t.semantics_text();
    assert!(text.contains("All drawings removed"), "{text}");
    assert!(text.contains("Undo"), "{text}");

    // Toast Undo restores the whole set including locked/hidden flags and z-order.
    t.click_id(ids::toast_action_undo());
    assert_eq!(t.app.pane_chart(0).unwrap().snapshot_drawings(), before);
    assert!(t.app.pane_chart(0).unwrap().drawing(c).is_some());

    // Palette/command remove-all + undo/redo.
    assert!(t.app.run_command(CMD_DRAW_DELETE_ALL));
    assert!(t.app.pane_chart(0).unwrap().drawings.is_empty());
    assert!(t.app.undo());
    assert_eq!(t.app.pane_chart(0).unwrap().snapshot_drawings(), before);
    assert!(t.app.redo());
    assert!(t.app.pane_chart(0).unwrap().drawings.is_empty());
    assert!(t.app.undo());
    assert_eq!(t.app.pane_chart(0).unwrap().snapshot_drawings(), before);

    // Multi-pane: remove-all only clears the active pane and undo restores only that pane.
    assert!(t.app.run_command(CMD_LAYOUT_VERTICAL));
    t.wait_ready();
    let plot0 = plot_rect(&t);
    let d = draw_rect(
        &mut t,
        (plot0.x + plot0.w * 0.80, plot0.y + plot0.h * 0.15),
        (plot0.x + plot0.w * 0.92, plot0.y + plot0.h * 0.30),
    );
    assert_eq!(t.app.pane_chart(0).unwrap().drawings.len(), 4);
    assert!(d.raw() > 0);
    t.app.set_active_pane(1);
    t.wait_ready();
    let plot1 = t
        .app
        .pane_chart(1)
        .unwrap()
        .plot_rect(0)
        .expect("pane 1 plot");
    let e = draw_rect_on(
        &mut t,
        1,
        (plot1.x + plot1.w * 0.25, plot1.y + plot1.h * 0.30),
        (plot1.x + plot1.w * 0.45, plot1.y + plot1.h * 0.50),
    );
    assert_eq!(t.app.pane_chart(0).unwrap().drawings.len(), 4);
    assert_eq!(t.app.pane_chart(1).unwrap().drawings.len(), 1);
    let pane0_before = t.app.pane_chart(0).unwrap().snapshot_drawings();
    assert!(t.app.run_command(CMD_DRAW_DELETE_ALL));
    assert_eq!(t.app.pane_chart(1).unwrap().drawings.len(), 0);
    assert_eq!(t.app.pane_chart(0).unwrap().drawings.len(), 4);
    assert!(t.app.undo());
    assert_eq!(t.app.pane_chart(1).unwrap().drawings.len(), 1);
    assert!(t.app.pane_chart(1).unwrap().drawing(e).is_some());
    assert_eq!(
        t.app.pane_chart(0).unwrap().snapshot_drawings(),
        pane0_before
    );
    assert!(t.app.redo());
    assert!(t.app.pane_chart(1).unwrap().drawings.is_empty());
}

#[test]
fn deleted_and_removed_all_drawings_stay_deleted_after_reload() {
    let root = TestRoot::new();
    let mut t = TestApp::launch(&root, BARS);
    let plot = plot_rect(&t);
    let a = draw_rect(
        &mut t,
        (plot.x + plot.w * 0.18, plot.y + plot.h * 0.22),
        (plot.x + plot.w * 0.32, plot.y + plot.h * 0.40),
    );
    let b = draw_rect(
        &mut t,
        (plot.x + plot.w * 0.42, plot.y + plot.h * 0.48),
        (plot.x + plot.w * 0.56, plot.y + plot.h * 0.64),
    );
    let c = draw_rect(
        &mut t,
        (plot.x + plot.w * 0.66, plot.y + plot.h * 0.70),
        (plot.x + plot.w * 0.80, plot.y + plot.h * 0.86),
    );
    let before = t.app.pane_chart(0).unwrap().snapshot_drawings();
    assert_eq!(before.len(), 3);

    // Delete A with Backspace, wait for the autosave worker, then close.
    let a_center = drawing_center(&t, 0, a);
    t.click_at(a_center.0, a_center.1);
    assert_eq!(t.app.selected_drawings(), &[a]);
    t.key(Key::Backspace);
    assert_eq!(t.app.pane_chart(0).unwrap().drawings.len(), 2);
    assert!(t.app.pane_chart(0).unwrap().drawing(b).is_some());
    assert!(t.app.pane_chart(0).unwrap().drawing(c).is_some());
    t.advance_ms(400);
    t.frame();
    t.wait_saved();
    drop(t);

    // Relaunch: deleted drawing stays gone; history is empty so undo cannot resurrect it.
    let mut t2 = TestApp::launch(&root, BARS);
    t2.frame();
    assert!(t2.app.recovery_notice().is_none(), "clean reopen");
    let restored = t2.app.pane_chart(0).unwrap().snapshot_drawings();
    assert_eq!(restored.len(), 2, "only the surviving drawings reload");
    for (old, new) in [&before[1], &before[2]].iter().zip(restored.iter()) {
        assert_eq!(new.tool, DrawingTool::Rectangle);
        assert!(anchors_close(&new.anchors, &old.anchors));
    }
    assert_eq!(t2.app.undo_depth(), 0);
    assert!(!t2.app.undo());
    assert!(!t2.app.redo());

    // Remove all on the reloaded workspace and close without waiting for autosave: the
    // shutdown flush must persist the empty drawing set.
    assert!(t2.app.run_command(CMD_DRAW_DELETE_ALL));
    assert!(t2.app.pane_chart(0).unwrap().drawings.is_empty());
    drop(t2);
    let mut t3 = TestApp::launch(&root, BARS);
    t3.frame();
    assert!(t3.app.recovery_notice().is_none());
    assert!(t3.app.pane_chart(0).unwrap().drawings.is_empty());
    assert_eq!(t3.app.undo_depth(), 0);
    assert!(!t3.app.undo());
    assert!(!t3.app.redo());

    // Create a drawing, delete it through the context menu, and rely on the shutdown flush.
    let plot3 = plot_rect(&t3);
    let d = draw_rect(
        &mut t3,
        (plot3.x + plot3.w * 0.30, plot3.y + plot3.h * 0.32),
        (plot3.x + plot3.w * 0.46, plot3.y + plot3.h * 0.50),
    );
    let d_center = drawing_center(&t3, 0, d);
    right_click_at(&mut t3, d_center.0, d_center.1);
    t3.click_id(ids::ctx_delete_drawing());
    assert!(t3.app.pane_chart(0).unwrap().drawings.is_empty());
    drop(t3);
    let mut t4 = TestApp::launch(&root, BARS);
    t4.frame();
    assert!(t4.app.recovery_notice().is_none());
    assert!(t4.app.pane_chart(0).unwrap().drawings.is_empty());
    assert_eq!(t4.app.undo_depth(), 0);
    assert!(!t4.app.undo());
}

#[test]
fn context_menu_opens_at_logical_pointer_position_on_scaled_display() {
    let root = TestRoot::new();
    let options = no_live_venues(AppOptions::headless(root.path()).with_demo_bars(BARS));
    let app = ochart::app::App::open(options).expect("open headless app");
    let mut t = TestApp::from_app(app, 1600, 1000, 1.25);
    t.wait_ready();
    let plot = plot_rect(&t);
    let a = draw_rect(
        &mut t,
        (plot.x + plot.w * 0.18, plot.y + plot.h * 0.22),
        (plot.x + plot.w * 0.36, plot.y + plot.h * 0.42),
    );
    let center = drawing_center(&t, 0, a);
    right_click_at(&mut t, center.0, center.1);
    let popup = context_popup(&t).expect("context popup");
    assert!(
        (popup.bounds.x - center.0).abs() <= 2.0,
        "popup x {} should match physical click x {} (logical position scaled by DPI)",
        popup.bounds.x,
        center.0
    );
    assert!(
        (popup.bounds.y - center.1).abs() <= 2.0,
        "popup y {} should match physical click y {}",
        popup.bounds.y,
        center.1
    );
    assert_eq!(t.app.selected_drawings(), &[a]);
    t.click_id(ids::ctx_delete_drawing());
    assert!(t.app.pane_chart(0).unwrap().drawings.is_empty());
}
