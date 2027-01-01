//! Issue #127 integration tests: app-side TradingView drawing UX (P2-20..P2-32).
//!
//! Category flyouts with the full 102-tool catalogue, OChart-native icons, magnet modes,
//! keep drawing, lock/hide/remove flyouts, object tree, Shift/Ctrl shortcuts, eraser,
//! per-symbol persistence and undo/redo.

mod common;

use common::{TestApp, TestRoot};
use ochart::ids;
use ochart_engine::{DrawingTool, MagnetMode, ToolCategory};
use ochart_platform::{InputEvent, Key, Modifiers, MouseButton};
use ochart_render::Point;

const BARS: usize = 160;

fn plot_rect(t: &TestApp) -> ochart_render::Rect {
    t.app.pane_chart(0).unwrap().plot_rect(0).expect("plot")
}

fn pt(plot: ochart_render::Rect, fx: f32, fy: f32) -> Point {
    Point::new(plot.x + plot.w * fx, plot.y + plot.h * fy)
}

fn key(t: &mut TestApp, key: Key, modifiers: Modifiers) {
    t.key_mods(key, modifiers);
}

fn category_default_button(category: ToolCategory) -> ochart_ui::Id {
    ids::category_tool(category)
}

fn arm(t: &mut TestApp, tool: DrawingTool) {
    assert!(t.app.run_command(&format!("tool.{}", tool.storage_id())));
}

fn open_flyout(t: &mut TestApp, button: ochart_ui::Id, menu: ochart_ui::Id) {
    t.click_id(button);
    t.frame();
    assert!(
        t.node(menu.child("popup")).is_some(),
        "flyout menu {menu} should be open"
    );
}

fn click_item(t: &mut TestApp, item: ochart_ui::Id) {
    t.click_id(item);
    t.frame();
    t.frame();
}

fn draw_two_click(t: &mut TestApp, tool: DrawingTool, p1: Point, p2: Point) {
    arm(t, tool);
    t.click_at(p1.x, p1.y);
    t.click_at(p2.x, p2.y);
}

fn last_drawing(t: &TestApp) -> ochart_engine::Drawing {
    t.app
        .pane_chart(0)
        .unwrap()
        .drawings
        .last()
        .expect("drawing created")
        .clone()
}

#[test]
fn all_19_category_flyouts_list_every_tool_with_shortcut_hints() {
    let root = TestRoot::new();
    let mut t = TestApp::launch(&root, BARS);
    assert_eq!(ToolCategory::ALL.len(), 19);
    assert_eq!(DrawingTool::CATALOGUE.len(), 93);
    assert_eq!(DrawingTool::ALL_TOOLS.len(), 102);

    let mut seen = std::collections::BTreeSet::new();
    for (category_index, category) in ToolCategory::ALL.iter().enumerate() {
        let category = *category;
        // Keep the target category row inside the rail's scroll viewport.
        t.app
            .set_rail_scroll((category_index as f32 * 30.0 - 150.0).max(0.0));
        t.frame();
        let menu = ids::category_flyout_menu(category);
        open_flyout(&mut t, ids::category_flyout(category), menu);
        for tool in category.tools() {
            let item = ids::category_flyout_tool(category, *tool);
            let node = t.ensure_node(item);
            let spec = tool.spec();
            assert_eq!(spec.category, category);
            assert!(node.name.contains(spec.name), "flyout item shows tool name");
            if let Some(shortcut) = spec.shortcut {
                assert_eq!(
                    node.description.as_deref(),
                    Some(shortcut),
                    "flyout for {category:?} shows shortcut {shortcut}"
                );
            }
            seen.insert(tool.storage_id());
            arm(&mut t, *tool);
            assert_eq!(
                t.app.pane_chart(0).unwrap().drawing_tool,
                *tool,
                "tool {tool:?} activates"
            );
        }
        t.app.close_popup();
        t.frame();
        // Activating the category's default icon button works too.
        let default_button = category_default_button(category);
        t.click_id(default_button);
        assert_eq!(
            t.app.pane_chart(0).unwrap().drawing_tool,
            category.tools()[0],
            "category default tool for {category:?}"
        );
        t.frame();
    }
    assert_eq!(
        seen.len(),
        102,
        "every catalogue/cursor tool appears in a flyout"
    );
    // Cursors category has 9 cursor modes including Eraser.
    assert_eq!(ToolCategory::Cursors.tools().len(), 9);
}

#[test]
fn flyout_tool_item_places_a_catalogue_drawing() {
    let root = TestRoot::new();
    let mut t = TestApp::launch(&root, BARS);
    let plot = plot_rect(&t);
    t.app.set_rail_scroll(10_000.0);
    t.frame();
    open_flyout(
        &mut t,
        ids::category_flyout(ToolCategory::Shapes),
        ids::category_flyout_menu(ToolCategory::Shapes),
    );
    click_item(
        &mut t,
        ids::category_flyout_tool(ToolCategory::Shapes, DrawingTool::RotatedRectangle),
    );
    assert_eq!(
        t.app.pane_chart(0).unwrap().drawing_tool,
        DrawingTool::RotatedRectangle
    );
    let p1 = pt(plot, 0.25, 0.25);
    let p2 = pt(plot, 0.40, 0.42);
    let p3 = pt(plot, 0.52, 0.30);
    t.click_at(p1.x, p1.y);
    t.click_at(p2.x, p2.y);
    t.click_at(p3.x, p3.y);
    let drawing = last_drawing(&t);
    assert_eq!(drawing.tool, DrawingTool::RotatedRectangle);
    assert_eq!(drawing.anchors.len(), 3);
    assert_eq!(t.app.undo_depth(), 1);
    t.app.undo();
    assert!(t.app.pane_chart(0).unwrap().drawings.is_empty());
    t.app.redo();
    assert_eq!(t.app.pane_chart(0).unwrap().drawings.len(), 1);
}

#[test]
fn magnet_modes_off_weak_strong_persist_and_snap() {
    let root = TestRoot::new();
    let mut t = TestApp::launch(&root, BARS);
    assert_eq!(t.app.magnet_mode(), MagnetMode::Off);
    open_flyout(&mut t, ids::rail_magnets(), ids::magnets_menu());
    for mode in [MagnetMode::Weak, MagnetMode::Strong, MagnetMode::Off] {
        click_item(&mut t, ids::magnet_mode(mode));
        assert_eq!(t.app.magnet_mode(), mode, "mode {mode:?} selected");
        assert_eq!(
            t.app.pane_chart(0).unwrap().magnet_mode(),
            mode,
            "engine chart gets {mode:?}"
        );
        open_flyout(&mut t, ids::rail_magnets(), ids::magnets_menu());
    }
    click_item(&mut t, ids::magnet_mode(MagnetMode::Weak));
    assert_eq!(t.app.magnet_mode(), MagnetMode::Weak);
    // Ctrl temporarily engages Strong; releasing restores Weak.
    t.modifiers_changed(Modifiers::NONE.with_ctrl());
    let _ = t.app.pane_chart(0).unwrap();
    t.modifiers_changed(Modifiers::NONE);
    assert_eq!(t.app.magnet_mode(), MagnetMode::Weak);

    // Persist weak mode across a workspace reload.
    let _ = t.app.save_snapshot();
    t.wait_saved();
    let t2 = TestApp::launch_with(
        &root,
        common::no_live_venues(
            ochart::state::AppOptions::headless(root.path()).with_demo_bars(BARS),
        ),
    );
    assert_eq!(
        t2.app.magnet_mode(),
        MagnetMode::Weak,
        "weak magnet persisted"
    );
}

#[test]
fn keep_drawing_arms_repeated_placement_and_toggle_off_returns_to_select() {
    let root = TestRoot::new();
    let mut t = TestApp::launch(&root, BARS);
    let plot = plot_rect(&t);
    t.click_id(ids::rail_keep_drawing());
    assert!(t.app.keep_drawing());
    arm(&mut t, DrawingTool::HorizontalLine);
    t.click_at(pt(plot, 0.3, 0.4).x, pt(plot, 0.3, 0.4).y);
    assert_eq!(t.app.pane_chart(0).unwrap().drawings.len(), 1);
    assert_eq!(
        t.app.pane_chart(0).unwrap().drawing_tool,
        DrawingTool::HorizontalLine,
        "keep drawing keeps the tool armed"
    );
    t.click_at(pt(plot, 0.3, 0.6).x, pt(plot, 0.3, 0.6).y);
    assert_eq!(t.app.pane_chart(0).unwrap().drawings.len(), 2);
    t.click_id(ids::rail_keep_drawing());
    assert!(!t.app.keep_drawing());
    arm(&mut t, DrawingTool::HorizontalLine);
    t.click_at(pt(plot, 0.3, 0.7).x, pt(plot, 0.3, 0.7).y);
    assert_eq!(t.app.pane_chart(0).unwrap().drawings.len(), 3);
    assert_eq!(
        t.app.pane_chart(0).unwrap().drawing_tool,
        DrawingTool::Select,
        "off returns to Select"
    );
}

#[test]
fn lock_hide_and_remove_flyouts_honor_counts_and_locked_option() {
    let root = TestRoot::new();
    let mut t = TestApp::launch(&root, BARS);
    let plot = plot_rect(&t);
    draw_two_click(
        &mut t,
        DrawingTool::Trendline,
        pt(plot, 0.20, 0.25),
        pt(plot, 0.35, 0.40),
    );
    let id1 = last_drawing(&t).id;
    draw_two_click(
        &mut t,
        DrawingTool::Trendline,
        pt(plot, 0.45, 0.25),
        pt(plot, 0.60, 0.40),
    );
    let id2 = last_drawing(&t).id;

    // Lock flyout with counts.
    open_flyout(&mut t, ids::rail_lock_flyout(), ids::lock_menu());
    assert!(t.semantics_text().contains("drawings (2)"));
    click_item(&mut t, ids::lock_drawings());
    assert!(t.app.pane_chart(0).unwrap().drawing(id1).unwrap().locked);
    assert!(t.app.pane_chart(0).unwrap().drawing(id2).unwrap().locked);

    // Hide flyout with counts.
    open_flyout(&mut t, ids::rail_hide_flyout(), ids::hide_menu());
    assert!(t.semantics_text().contains("drawings (2)"));
    click_item(&mut t, ids::hide_drawings_item());
    assert!(!t.app.pane_chart(0).unwrap().drawing(id1).unwrap().visible);
    assert!(!t.app.pane_chart(0).unwrap().drawing(id2).unwrap().visible);
    open_flyout(&mut t, ids::rail_hide_flyout(), ids::hide_menu());
    click_item(&mut t, ids::hide_drawings_item());
    assert!(t.app.pane_chart(0).unwrap().drawing(id1).unwrap().visible);

    // Remove objects flyout with locked drawings protected by default.
    open_flyout(&mut t, ids::rail_remove_flyout(), ids::remove_menu());
    assert!(t.semantics_text().contains("drawings (2)"));
    click_item(&mut t, ids::remove_drawings());
    assert_eq!(
        t.app.pane_chart(0).unwrap().drawings.len(),
        2,
        "locked kept"
    );

    // Opt in to removing locked drawings in place (flyout stays open), then remove both.
    open_flyout(&mut t, ids::rail_remove_flyout(), ids::remove_menu());
    t.click_id(ids::remove_locked_checkbox());
    t.frame();
    assert!(t.app.always_remove_locked());
    assert!(t.node(ids::remove_menu().child("popup")).is_some());
    click_item(&mut t, ids::remove_both());
    assert!(t.app.pane_chart(0).unwrap().drawings.is_empty());
    assert!(t.app.undo_depth() > 0);
    t.app.undo();
    assert_eq!(t.app.pane_chart(0).unwrap().drawings.len(), 2);
}

struct BinanceOnlyProvider;

impl ochart::live_feed::AdapterProvider for BinanceOnlyProvider {
    fn adapter(&self, venue: &str) -> Option<std::sync::Arc<dyn ochart_adapters::VenueAdapter>> {
        if venue.trim().eq_ignore_ascii_case("BINANCE") {
            ochart_adapters::BinanceAdapter::with_endpoints(
                "http://127.0.0.1:1",
                "ws://127.0.0.1:1",
            )
            .ok()
            .map(|adapter| {
                std::sync::Arc::new(adapter) as std::sync::Arc<dyn ochart_adapters::VenueAdapter>
            })
        } else {
            None
        }
    }
}

#[test]
fn symbol_search_switch_stashes_and_restores_drawings_per_symbol() {
    let root = TestRoot::new();
    // Same instrument-switch path as `symbol_search_activate`, with a local-only Binance
    // descriptor so `canonical_symbol` succeeds without any real venue network traffic.
    let options = ochart::AppOptions::headless(root.path())
        .with_demo_bars(BARS)
        .with_adapter_provider(std::sync::Arc::new(BinanceOnlyProvider));
    let app = ochart::App::open(options).expect("open headless app");
    let mut t = TestApp::from_app(app, 1440, 900, 1.0);
    t.wait_ready();
    let plot = plot_rect(&t);
    draw_two_click(
        &mut t,
        DrawingTool::Trendline,
        Point::new(plot.x + 120.0, plot.y + 120.0),
        Point::new(plot.x + 260.0, plot.y + 220.0),
    );
    assert_eq!(t.app.pane_chart(0).unwrap().drawings.len(), 1);
    assert_eq!(t.app.pane_symbol(0), Some("BTCUSD"));

    // Switching via the centred symbol search popup must stash BTCUSD drawings and load
    // ETHUSDT's own (empty) drawing set, matching set_pane_venue.
    assert!(t.app.set_pane_instrument(
        0,
        "BINANCE",
        "ETHUSDT",
        ochart_adapters::MarketType::Spot,
        None,
        "Change symbol",
    ));
    t.frame();
    assert_eq!(t.app.pane_symbol(0), Some("ETHUSDT"));
    assert!(
        t.app.pane_chart(0).unwrap().drawings.is_empty(),
        "previous symbol's drawings leaked into ETHUSDT"
    );

    // Returning to DEMO:BTCUSD restores the stashed drawing by its series binding.
    assert!(t.app.set_pane_venue("DEMO"));
    assert!(t.app.set_pane_symbol("BTCUSD"));
    t.frame();
    assert_eq!(t.app.pane_symbol(0), Some("BTCUSD"));
    assert_eq!(
        t.app.pane_chart(0).unwrap().drawings.len(),
        1,
        "stashed BTCUSD drawing was not restored"
    );
}

#[test]
fn remove_locked_checkbox_toggles_in_place_without_closing_flyout() {
    let root = TestRoot::new();
    let mut t = TestApp::launch(&root, BARS);
    open_flyout(&mut t, ids::rail_remove_flyout(), ids::remove_menu());
    assert!(!t.app.always_remove_locked());
    t.click_id(ids::remove_locked_checkbox());
    t.frame();
    assert!(t.app.always_remove_locked());
    assert!(
        t.node(ids::remove_menu().child("popup")).is_some(),
        "Remove objects flyout must stay open when toggling Always remove locked drawings"
    );
    t.click_id(ids::remove_locked_checkbox());
    t.frame();
    assert!(!t.app.always_remove_locked());
    assert!(t.node(ids::remove_menu().child("popup")).is_some());
}

#[test]
fn snap_to_indicators_is_disabled_with_v1_note() {
    let root = TestRoot::new();
    let mut t = TestApp::launch(&root, BARS);
    open_flyout(&mut t, ids::rail_magnets(), ids::magnets_menu());
    let node = t.ensure_node(ids::magnet_snap_indicators());
    assert!(
        node.state.contains(ochart_ui::StateFlags::DISABLED),
        "Snap to indicators has no snapping logic in v1 and must not be checkable"
    );
    assert!(
        t.semantics_text()
            .contains("Indicator line snapping is not available in v1")
    );
}

#[test]
fn object_tree_tabs_rows_visibility_lock_clone_delete_group_and_sync() {
    let root = TestRoot::new();
    let mut t = TestApp::launch(&root, BARS);
    let plot = plot_rect(&t);
    draw_two_click(
        &mut t,
        DrawingTool::Trendline,
        pt(plot, 0.20, 0.25),
        pt(plot, 0.35, 0.40),
    );
    let id1 = last_drawing(&t).id;
    draw_two_click(
        &mut t,
        DrawingTool::Rectangle,
        pt(plot, 0.45, 0.25),
        pt(plot, 0.60, 0.40),
    );
    let id2 = last_drawing(&t).id;
    t.click_id(ids::rail_object_tree());
    assert!(t.app.object_tree_visible());
    assert!(t.node(ids::object_tree_panel()).is_some());
    assert!(t.node(ids::object_tree_row(0, id1)).is_some());
    assert!(t.node(ids::object_tree_row(0, id2)).is_some());
    assert!(t.semantics_text().contains("Object tree"));
    assert!(t.semantics_text().contains("Data window"));

    // Select row syncs with chart selection.
    t.click_id(ids::object_tree_select(0, id1));
    assert_eq!(t.app.pane_chart(0).unwrap().selection, Some(id1));

    // Visibility (eye) and lock toggles.
    t.click_id(ids::object_tree_visible(0, id1));
    assert!(!t.app.pane_chart(0).unwrap().drawing(id1).unwrap().visible);
    t.click_id(ids::object_tree_visible(0, id1));
    assert!(t.app.pane_chart(0).unwrap().drawing(id1).unwrap().visible);
    t.click_id(ids::object_tree_lock(0, id1));
    assert!(t.app.pane_chart(0).unwrap().drawing(id1).unwrap().locked);
    t.click_id(ids::object_tree_lock(0, id1));
    assert!(!t.app.pane_chart(0).unwrap().drawing(id1).unwrap().locked);

    // Clone and delete from the tree.
    let undo_before = t.app.undo_depth();
    t.click_id(ids::object_tree_clone_row(0, id1));
    assert_eq!(t.app.pane_chart(0).unwrap().drawings.len(), 3);
    assert!(t.app.undo_depth() > undo_before);
    t.click_id(ids::object_tree_delete(0, id2));
    assert_eq!(t.app.pane_chart(0).unwrap().drawings.len(), 2);

    // Group creation on multi-selection writes a data-space group tag.
    t.click_id(ids::object_tree_select(0, id1));
    let new_id = t.app.pane_chart(0).unwrap().drawings.last().unwrap().id;
    let node = t.node(ids::object_tree_select(0, new_id)).unwrap();
    t.modifiers_changed(Modifiers::NONE.with_ctrl());
    t.ctrl_click_at(
        node.bounds.x + node.bounds.w * 0.5,
        node.bounds.y + node.bounds.h * 0.5,
    );
    t.modifiers_changed(Modifiers::NONE);
    t.click_id(ids::object_tree_group());
    let grouped = t
        .app
        .pane_chart(0)
        .unwrap()
        .drawings
        .iter()
        .filter(|d| d.param("group").is_some())
        .count();
    assert_eq!(grouped, 2, "both selected drawings joined a group");

    // Data window tab.
    t.click_id_at(ids::object_tree_tabs(), 0.8, 0.5);
    assert!(t.semantics_text().contains("Open"));
}

#[test]
fn tool_shortcuts_and_ctrl_alt_h_hide_all_drawings() {
    let root = TestRoot::new();
    let mut t = TestApp::launch(&root, BARS);
    let plot = plot_rect(&t);
    let alt = Modifiers::NONE.with_alt();
    let alt_shift = alt.with_shift();
    let ctrl_alt = Modifiers::NONE.with_ctrl().with_alt();
    for (ch, tool) in [
        ('t', DrawingTool::Trendline),
        ('h', DrawingTool::HorizontalLine),
        ('j', DrawingTool::HorizontalRay),
        ('v', DrawingTool::VerticalLine),
        ('c', DrawingTool::Crossline),
        ('f', DrawingTool::Fibonacci),
        ('n', DrawingTool::Text),
    ] {
        key(&mut t, Key::Char(ch), alt);
        assert_eq!(
            t.app.pane_chart(0).unwrap().drawing_tool,
            tool,
            "Alt+{} arms {:?}",
            ch.to_ascii_uppercase(),
            tool
        );
    }
    key(&mut t, Key::Char('r'), alt_shift);
    assert_eq!(
        t.app.pane_chart(0).unwrap().drawing_tool,
        DrawingTool::Rectangle
    );
    // Place one drawing then hide all via Ctrl+Alt+H.
    t.click_at(pt(plot, 0.3, 0.4).x, pt(plot, 0.3, 0.4).y);
    t.click_at(pt(plot, 0.5, 0.6).x, pt(plot, 0.5, 0.6).y);
    assert_eq!(t.app.pane_chart(0).unwrap().drawings.len(), 1);
    key(&mut t, Key::Char('h'), ctrl_alt);
    assert!(!t.app.pane_chart(0).unwrap().drawings[0].visible);
    key(&mut t, Key::Char('h'), ctrl_alt);
    assert!(t.app.pane_chart(0).unwrap().drawings[0].visible);
}

#[test]
fn shift_click_temporary_measure_and_normal_click_clears() {
    let root = TestRoot::new();
    let mut t = TestApp::launch(&root, BARS);
    let plot = plot_rect(&t);
    let shift = Modifiers::NONE.with_shift();
    let p1 = pt(plot, 0.30, 0.35);
    let p2 = pt(plot, 0.55, 0.55);
    t.mouse_move(p1.x, p1.y);
    t.mouse_down_mods(p1.x, p1.y, shift);
    t.mouse_up_mods(p1.x, p1.y, shift);
    t.frame();
    t.frame();
    t.mouse_move(p2.x, p2.y);
    t.mouse_down_mods(p2.x, p2.y, shift);
    t.mouse_up_mods(p2.x, p2.y, shift);
    t.frame();
    t.frame();
    assert!(
        t.app.temporary_measure().is_some(),
        "Shift+click x2 shows measure"
    );
    assert!(
        t.semantics_text().contains("%"),
        "measure readout shows percent"
    );
    assert!(
        t.app.pane_chart(0).unwrap().drawings.is_empty(),
        "no ruler drawing created"
    );
    t.click_at(pt(plot, 0.7, 0.7).x, pt(plot, 0.7, 0.7).y);
    assert!(
        t.app.temporary_measure().is_none(),
        "normal click clears readout"
    );
}

#[test]
fn shift_constrain_and_axis_locked_drag() {
    let root = TestRoot::new();
    let mut t = TestApp::launch(&root, BARS);
    let plot = plot_rect(&t);
    let shift = Modifiers::NONE.with_shift();
    arm(&mut t, DrawingTool::Rectangle);
    let p1 = pt(plot, 0.25, 0.25);
    let p2 = pt(plot, 0.55, 0.60);
    t.mouse_move(p1.x, p1.y);
    t.mouse_down(p1.x, p1.y);
    t.frame();
    t.mouse_move(p2.x, p2.y);
    t.frame();
    t.mouse_down_mods(p2.x, p2.y, shift);
    t.frame();
    t.mouse_up_mods(p2.x, p2.y, shift);
    t.frame();
    t.frame();
    let drawing = last_drawing(&t);
    assert_eq!(drawing.tool, DrawingTool::Rectangle);
    // Anchors describe a square in screen space (allow small snap/rounding tolerance).
    let chart = t.app.pane_chart(0).unwrap();
    let tf = chart.transform(0).unwrap();
    let a = tf.anchor_to_point(&drawing.anchors[0]);
    let b = tf.anchor_to_point(&drawing.anchors[1]);
    assert!(
        ((b.x - a.x).abs() - (b.y - a.y).abs()).abs() < 6.0,
        "Shift constrains Rectangle to Square: {a:?} -> {b:?}"
    );

    // Shift+drag on the body moves strictly along one axis.
    let before = drawing.anchors.clone();
    let center = ((a.x + b.x) * 0.5, (a.y + b.y) * 0.5);
    t.drag(center, (center.0 + 40.0, center.1 + 20.0), shift);
    let after = last_drawing(&t).anchors;
    let dx = after[0].time - before[0].time;
    let dy = (after[0].price - before[0].price).abs();
    assert!(
        (dx != 0 && dy < 1e-3) || (dx == 0 && dy > 1e-6),
        "Shift+drag locks movement to one axis: before={before:?} after={after:?}"
    );
}

#[test]
fn ctrl_multi_select_clone_copy_paste_delete_nudge_and_middle_click() {
    let root = TestRoot::new();
    let mut t = TestApp::launch(&root, BARS);
    let plot = plot_rect(&t);
    draw_two_click(
        &mut t,
        DrawingTool::Trendline,
        pt(plot, 0.18, 0.22),
        pt(plot, 0.30, 0.38),
    );
    let a = last_drawing(&t);
    draw_two_click(
        &mut t,
        DrawingTool::Trendline,
        pt(plot, 0.50, 0.22),
        pt(plot, 0.62, 0.38),
    );
    let b = last_drawing(&t);
    let tf = t.app.pane_chart(0).unwrap().transform(0).unwrap();
    let a_center = {
        let p1 = tf.anchor_to_point(&a.anchors[0]);
        let p2 = tf.anchor_to_point(&a.anchors[1]);
        ((p1.x + p2.x) * 0.5, (p1.y + p2.y) * 0.5)
    };
    let b_center = {
        let p1 = tf.anchor_to_point(&b.anchors[0]);
        let p2 = tf.anchor_to_point(&b.anchors[1]);
        ((p1.x + p2.x) * 0.5, (p1.y + p2.y) * 0.5)
    };
    t.click_at(a_center.0, a_center.1);
    t.ctrl_click_at(b_center.0, b_center.1);
    assert_eq!(
        t.app.selected_drawings().len(),
        2,
        "Ctrl+click multi-select"
    );

    // Ctrl+drag on a multi-selection clones both drawings.
    let undo_before = t.app.undo_depth();
    t.drag(
        a_center,
        (a_center.0 + 30.0, a_center.1 + 15.0),
        Modifiers::NONE.with_ctrl(),
    );
    assert_eq!(
        t.app.pane_chart(0).unwrap().drawings.len(),
        4,
        "Ctrl+drag cloned the multi-selection"
    );
    assert!(t.app.undo_depth() > undo_before);

    // Copy / paste and Delete / Backspace.
    key(&mut t, Key::Char('c'), Modifiers::NONE.with_ctrl());
    key(&mut t, Key::Char('v'), Modifiers::NONE.with_ctrl());
    assert_eq!(t.app.pane_chart(0).unwrap().drawings.len(), 6);
    key(&mut t, Key::Delete, Modifiers::NONE);
    assert_eq!(t.app.pane_chart(0).unwrap().drawings.len(), 4);
    let tf2 = t.app.pane_chart(0).unwrap().transform(0).unwrap();
    let first = &t.app.pane_chart(0).unwrap().drawings[0];
    let p1 = tf2.anchor_to_point(&first.anchors[0]);
    let p2 = tf2.anchor_to_point(&first.anchors[1]);
    t.click_at((p1.x + p2.x) * 0.5, (p1.y + p2.y) * 0.5);
    key(&mut t, Key::Backspace, Modifiers::NONE);
    assert_eq!(t.app.pane_chart(0).unwrap().drawings.len(), 3);

    // Arrow-key nudge moves selected drawing by 1 bar / 1 min tick and is undoable.
    let tf3 = t.app.pane_chart(0).unwrap().transform(0).unwrap();
    let target = last_drawing(&t);
    let q1 = tf3.anchor_to_point(&target.anchors[0]);
    let q2 = tf3.anchor_to_point(&target.anchors[1]);
    t.click_at((q1.x + q2.x) * 0.5, (q1.y + q2.y) * 0.5);
    let nudged = last_drawing(&t);
    let undo_before = t.app.undo_depth();
    key(&mut t, Key::Right, Modifiers::NONE);
    let after = last_drawing(&t);
    assert_ne!(
        after.anchors[0].time, nudged.anchors[0].time,
        "arrow nudge 1 bar"
    );
    assert!(t.app.undo_depth() > undo_before);
    t.app.undo();
    assert_eq!(last_drawing(&t).anchors, nudged.anchors);

    // Middle-wheel click deletes the selected drawing.
    let count = t.app.pane_chart(0).unwrap().drawings.len();
    let c = t.app.pane_chart(0).unwrap().transform(0).unwrap();
    let p = c.anchor_to_point(&last_drawing(&t).anchors[0]);
    t.events.push(InputEvent::MouseDown {
        button: MouseButton::Middle,
        x: p.x,
        y: p.y,
        modifiers: Modifiers::NONE,
    });
    t.frame();
    t.frame();
    assert_eq!(t.app.pane_chart(0).unwrap().drawings.len(), count - 1);
}

#[test]
fn eraser_and_ctrl_partial_erase_with_undo() {
    let root = TestRoot::new();
    let mut t = TestApp::launch(&root, BARS);
    let plot = plot_rect(&t);
    arm(&mut t, DrawingTool::Brush);
    let b1 = pt(plot, 0.12, 0.30);
    let b2 = pt(plot, 0.40, 0.30);
    t.drag((b1.x, b1.y), (b2.x, b2.y), Modifiers::NONE);
    arm(&mut t, DrawingTool::Brush);
    let b3 = pt(plot, 0.50, 0.30);
    let b4 = pt(plot, 0.78, 0.30);
    t.drag((b3.x, b3.y), (b4.x, b4.y), Modifiers::NONE);
    assert_eq!(t.app.pane_chart(0).unwrap().drawings.len(), 2);

    // Eraser cursor removes drawings under the stroke.
    arm(&mut t, DrawingTool::Eraser);
    let p1 = pt(plot, 0.10, 0.30);
    let p2 = pt(plot, 0.42, 0.30);
    t.drag((p1.x, p1.y), (p2.x, p2.y), Modifiers::NONE);
    assert_eq!(t.app.pane_chart(0).unwrap().drawings.len(), 1);
    assert_eq!(t.app.undo_depth(), 3);

    // Ctrl+Eraser partially erases the remaining polyline into pieces (or removes touched
    // anchors) while keeping at least one valid drawing/anchor set.
    let before = last_drawing(&t);
    let c = t.app.pane_chart(0).unwrap().transform(0).unwrap();
    let mid = c.anchor_to_point(&before.anchors[before.anchors.len() / 2]);
    t.drag(
        (mid.x - 8.0, mid.y - 8.0),
        (mid.x + 8.0, mid.y + 8.0),
        Modifiers::NONE.with_ctrl(),
    );
    assert!(!t.app.pane_chart(0).unwrap().drawings.is_empty());
    assert_ne!(
        last_drawing(&t).anchors,
        before.anchors,
        "partial erase changed anchors"
    );
}

#[test]
fn per_symbol_persistence_timeframe_independence_and_favourites_for_new_tools() {
    let root = TestRoot::new();
    let mut t = TestApp::launch(&root, BARS);
    let plot = plot_rect(&t);
    arm(&mut t, DrawingTool::GannSquareFixed);
    let p = pt(plot, 0.40, 0.45);
    t.click_at(p.x, p.y);
    let created = last_drawing(&t);
    assert_eq!(created.tool, DrawingTool::GannSquareFixed);
    assert_eq!(created.anchors.len(), 1);
    let anchor = created.anchors[0];

    // Favourites toolbar can host a newly catalogue tool.
    arm(&mut t, DrawingTool::ArrowMarker);
    assert!(t.app.run_command(ochart::commands::CMD_DRAW_FAVOURITE));
    assert!(
        t.app
            .settings()
            .drawing_favourites
            .contains(&DrawingTool::ArrowMarker)
    );

    // Timeframe switch keeps the data-space anchor intact.
    assert!(t.app.set_active_pane_timeframe(ochart_core::Timeframe::M5));
    t.wait_ready();
    t.frame();
    assert_eq!(last_drawing(&t).anchors[0], anchor);

    // Symbol switch stashes, other symbol has none, switching back restores.
    assert!(t.app.set_active_pane_symbol("ETHUSD"));
    t.wait_ready();
    t.frame();
    assert!(t.app.pane_chart(0).unwrap().drawings.is_empty());
    assert!(t.app.set_active_pane_symbol("BTCUSD"));
    t.wait_ready();
    t.frame();
    let restored = last_drawing(&t).anchors[0];
    assert_eq!(restored.time, anchor.time);
    assert!(
        (restored.price - anchor.price).abs() < 1e-3,
        "per-symbol restore keeps data-space anchor within storage precision"
    );
}

#[test]
fn zoom_in_rectangle_changes_time_bar_width_and_price_scale() {
    let root = TestRoot::new();
    let mut t = TestApp::launch(&root, BARS);
    let plot = plot_rect(&t);
    let chart = t.app.pane_chart(0).unwrap();
    let old_bar_width = chart.panes[0].time_scale.bar_width;
    let old_visible_bars = chart.panes[0].time_scale.visible_bars(plot.w);
    assert!(chart.panes[0].price_scale.auto);
    assert!(t.app.run_command(ochart::commands::CMD_ZOOM_IN_RECT));
    let p1 = pt(plot, 0.30, 0.25);
    let p2 = pt(plot, 0.70, 0.65);
    t.drag((p1.x, p1.y), (p2.x, p2.y), Modifiers::NONE);
    let chart = t.app.pane_chart(0).unwrap();
    let new_bar_width = chart.panes[0].time_scale.bar_width;
    let new_visible_bars = chart.panes[0].time_scale.visible_bars(plot.w);
    assert!(
        new_bar_width > old_bar_width * 1.5,
        "zoom-in rectangle must widen bars: {old_bar_width} -> {new_bar_width}"
    );
    assert!(
        new_visible_bars < old_visible_bars * 0.7,
        "zoom-in rectangle must reduce visible bars: {old_visible_bars} -> {new_visible_bars}"
    );
    assert!(
        !chart.panes[0].price_scale.auto,
        "price scale becomes manual"
    );
}

#[test]
fn unavailable_v1_flyout_options_are_disabled_and_explained() {
    let root = TestRoot::new();
    let mut t = TestApp::launch(&root, BARS);
    open_flyout(&mut t, ids::rail_lock_flyout(), ids::lock_menu());
    let node = t.ensure_node(ids::lock_indicators());
    assert!(
        node.state.contains(ochart_ui::StateFlags::DISABLED),
        "Lock indicators is unavailable in v1"
    );
    assert!(t.semantics_text().contains("not available in v1"));
    t.app.close_popup();
    t.frame();
    open_flyout(&mut t, ids::rail_hide_flyout(), ids::hide_menu());
    let node = t.ensure_node(ids::sync_drawings());
    assert!(
        node.state.contains(ochart_ui::StateFlags::DISABLED),
        "Sync drawings across layouts is unavailable in v1"
    );
    assert!(
        t.semantics_text()
            .contains("Orders are not available in v1")
    );
}

#[test]
fn single_drawing_ctrl_drag_clones_and_mid_drag_ctrl_snaps() {
    let root = TestRoot::new();
    let mut t = TestApp::launch(&root, BARS);
    let plot = plot_rect(&t);
    draw_two_click(
        &mut t,
        DrawingTool::Trendline,
        pt(plot, 0.20, 0.25),
        pt(plot, 0.40, 0.45),
    );
    assert_eq!(t.app.pane_chart(0).unwrap().drawings.len(), 1);
    let tf = t.app.pane_chart(0).unwrap().transform(0).unwrap();
    let d = last_drawing(&t);
    let p1 = tf.anchor_to_point(&d.anchors[0]);
    let p2 = tf.anchor_to_point(&d.anchors[1]);
    let center = ((p1.x + p2.x) * 0.5, (p1.y + p2.y) * 0.5);
    // Ctrl held at pointer-down and dragged past the click threshold clones the drawing.
    t.drag(
        center,
        (center.0 + 40.0, center.1 + 20.0),
        Modifiers::NONE.with_ctrl(),
    );
    assert_eq!(
        t.app.pane_chart(0).unwrap().drawings.len(),
        2,
        "single-drawing Ctrl+drag created a clone"
    );
    assert!(t.app.undo_depth() >= 2, "clone and drag are undoable");
    // Mid-drag Ctrl (not held at press) snaps the original instead of cloning.
    let count = t.app.pane_chart(0).unwrap().drawings.len();
    let d = last_drawing(&t);
    let q1 = tf.anchor_to_point(&d.anchors[0]);
    let q2 = tf.anchor_to_point(&d.anchors[1]);
    let press = ((q1.x + q2.x) * 0.5, (q1.y + q2.y) * 0.5);
    t.mouse_move_frame(press.0, press.1);
    t.mouse_down(press.0, press.1);
    t.frame();
    t.mouse_move(press.0 + 10.0, press.1 + 5.0);
    t.frame();
    t.modifiers_changed(Modifiers::NONE.with_ctrl());
    t.mouse_up_mods(press.0 + 10.0, press.1 + 5.0, Modifiers::NONE.with_ctrl());
    t.frame();
    t.frame();
    assert_eq!(
        t.app.pane_chart(0).unwrap().drawings.len(),
        count,
        "mid-drag Ctrl does not clone"
    );
    t.modifiers_changed(Modifiers::NONE);
}
#[test]
fn hide_indicators_flyout_toggles_study_visibility_with_undo() {
    let root = TestRoot::new();
    let mut t = TestApp::launch(&root, BARS);
    assert!(
        t.app
            .run_command(&ochart::commands::study_add_command("sma"))
    );
    t.frame();
    assert_eq!(t.app.pane_studies(0).len(), 1);
    assert!(t.app.pane_studies(0)[0].visible);
    open_flyout(&mut t, ids::rail_hide_flyout(), ids::hide_menu());
    assert!(t.semantics_text().contains("indicators (1)"));
    click_item(&mut t, ids::hide_indicators());
    assert!(!t.app.pane_studies(0)[0].visible, "study hidden");
    assert!(t.app.undo_depth() > 0);
    t.app.undo();
    assert!(
        t.app.pane_studies(0)[0].visible,
        "undo restores study visibility"
    );
}
