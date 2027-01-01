//! Headless app tests for the grouped TradingView-style timeframe menu, Edit list favourites,
//! custom interval entry, disabled capability states and number-key / Comma shortcuts
//! (P3-01..P3-08, P3-13).

mod common;

use common::{TestApp, TestRoot};
use ochart::ids;
use ochart::timeframe_menu::SEARCH_PLACEHOLDER;
use ochart_core::Timeframe;
use ochart_platform::Key;
use ochart_ui::StateFlags;

#[test]
fn grouped_dropdown_and_default_favourites() {
    let root = TestRoot::new();
    let mut t = TestApp::launch(&root, 160);
    assert_eq!(t.app.timeframe_favourites(), Timeframe::DEFAULT_FAVORITES);

    t.click_id(ids::top_timeframe());
    assert!(t.app.timeframe_menu_open());
    let text = t.semantics_text();
    assert!(text.contains(SEARCH_PLACEHOLDER), "{text}");
    assert!(text.contains("Edit list"), "{text}");
    for group in [
        "FAVOURITES",
        "SECONDS",
        "MINUTES",
        "HOURS",
        "DAYS",
        "TICKS",
        "RANGES",
    ] {
        assert!(text.contains(group), "missing group {group}: {text}");
    }
    let rows = t.app.timeframe_menu_rows();
    let favourites: Vec<_> = rows
        .iter()
        .filter(|row| row.group == Some("FAVOURITES"))
        .map(|row| row.timeframe)
        .collect();
    assert_eq!(favourites, Timeframe::DEFAULT_FAVORITES);
    for (group, presets) in Timeframe::GROUPS {
        let labels: Vec<_> = rows
            .iter()
            .filter(|row| row.group == Some(group))
            .map(|row| row.timeframe)
            .collect();
        assert_eq!(labels, presets, "group {group}");
    }
    assert!(t.node(ids::tf_search_input()).is_some());
    t.key(Key::Escape);
    assert!(!t.app.timeframe_menu_open());
}

#[test]
fn edit_list_star_and_checkbox_persist_across_restart() {
    let root = TestRoot::new();
    let mut t = TestApp::launch(&root, 160);
    t.click_id(ids::top_timeframe());
    t.frame();
    t.click_id(ids::tf_edit_list_toggle());
    t.frame();
    assert!(t.node(ids::tf_row_check(0)).is_some());
    assert!(t.node(ids::tf_row_star(0)).is_some());

    // Star 2m and unstar 1m from the Edit list.
    let rows = t.app.timeframe_menu_rows();
    let two_m = rows
        .iter()
        .position(|row| row.timeframe == Timeframe::Minutes(2))
        .expect("2m row");
    let one_m = rows
        .iter()
        .position(|row| row.timeframe == Timeframe::M1)
        .expect("1m row");
    t.click_id(ids::tf_row_star(two_m));
    t.click_id(ids::tf_row_star(one_m));
    // Uncheck an enabled preset (3m) so it leaves the compact menu.
    let two_h = rows
        .iter()
        .position(|row| row.timeframe == Timeframe::Minutes(3))
        .expect("2h row");
    t.click_id(ids::tf_row_check(two_h));
    t.frame();
    assert!(
        t.app
            .timeframe_favourites()
            .contains(&Timeframe::Minutes(2))
    );
    assert!(!t.app.timeframe_favourites().contains(&Timeframe::M1));

    t.click_id(ids::tf_edit_list_toggle());
    t.frame();
    let compact = t.app.timeframe_menu_rows();
    assert_eq!(
        compact
            .iter()
            .find(|row| row.timeframe == Timeframe::Minutes(2))
            .map(|row| row.group),
        Some(Some("FAVOURITES"))
    );
    assert!(
        !compact
            .iter()
            .any(|row| row.timeframe == Timeframe::Minutes(3))
    );

    t.key(Key::Escape);
    t.frame();
    t.app.save_snapshot().expect("snapshot with prefs");
    drop(t);

    let t2 = TestApp::launch(&root, 160);
    assert!(
        t2.app
            .timeframe_favourites()
            .contains(&Timeframe::Minutes(2))
    );
    assert!(!t2.app.timeframe_favourites().contains(&Timeframe::M1));
    assert!(
        !t2.app
            .settings()
            .timeframe_menu_intervals
            .contains(&Timeframe::Minutes(3))
    );
    assert!(root.workspace_dir().join("app-prefs.conf").exists());
    let prefs = std::fs::read_to_string(root.workspace_dir().join("app-prefs.conf"))
        .expect("prefs sidecar");
    assert!(prefs.contains("timeframe_favourites="), "{prefs}");
    assert!(prefs.contains("timeframe_menu_intervals="), "{prefs}");
}

#[test]
fn custom_interval_entry_inline_errors_and_applies() {
    let root = TestRoot::new();
    let mut t = TestApp::launch(&root, 160);
    t.click_id(ids::top_timeframe());
    t.frame();
    t.set_text_input(ids::tf_search_input(), "0m");
    t.frame();
    assert!(t.app.timeframe_search_error().is_some());
    assert!(
        t.semantics_text()
            .contains("Interval count must be at least 1")
    );
    assert_eq!(t.app.pane_timeframe(0), Some(Timeframe::M1));

    t.set_text_input(ids::tf_search_input(), "7m");
    t.frame();
    assert!(t.app.timeframe_search_error().is_none());
    t.key(Key::Enter);
    t.frame();
    assert!(!t.app.timeframe_menu_open());
    assert_eq!(t.app.pane_timeframe(0), Some(Timeframe::Minutes(7)));
    t.wait_ready();

    // 1D display alias applies the canonical D1 timeframe.
    t.click_id(ids::top_timeframe());
    t.frame();
    t.set_text_input(ids::tf_search_input(), "1D");
    t.frame();
    t.key(Key::Enter);
    t.frame();
    assert_eq!(t.app.pane_timeframe(0), Some(Timeframe::D1));
    t.wait_ready();
}

#[test]
fn number_key_and_comma_open_interval_entry_per_shortcuts() {
    let root = TestRoot::new();
    let mut t = TestApp::launch(&root, 160);
    t.type_text("5");
    t.frame();
    assert!(t.app.timeframe_menu_open());
    assert_eq!(t.app.timeframe_search_draft(), "5");
    t.key(Key::Enter);
    t.frame();
    assert_eq!(t.app.pane_timeframe(0), Some(Timeframe::M5));
    t.wait_ready();

    // Comma opens the interval picker with an empty draft.
    t.type_text(",");
    t.frame();
    assert!(t.app.timeframe_menu_open());
    assert_eq!(t.app.timeframe_search_draft(), "");
    t.set_text_input(ids::tf_search_input(), "2h");
    t.frame();
    t.key(Key::Enter);
    t.frame();
    assert_eq!(t.app.pane_timeframe(0), Some(Timeframe::Hours(2)));
    t.wait_ready();
}

#[test]
fn disabled_entries_explain_capability_and_refuse_custom_entry() {
    let root = TestRoot::new();
    let mut t = TestApp::launch(&root, 160);
    t.click_id(ids::top_timeframe());
    t.frame();
    let rows = t.app.timeframe_menu_rows();
    for timeframe in [
        Timeframe::Seconds(1),
        Timeframe::Ticks(10),
        Timeframe::Ranges(100),
    ] {
        let index = rows
            .iter()
            .position(|row| row.timeframe == timeframe)
            .expect("row");
        assert!(!rows[index].enabled);
        assert!(!rows[index].note.is_empty());
        let node = t.ensure_node(ids::tf_row(index));
        assert!(node.state.contains(StateFlags::DISABLED));
    }
    t.set_text_input(ids::tf_search_input(), "5s");
    t.frame();
    t.key(Key::Enter);
    t.frame();
    assert!(t.app.timeframe_menu_open());
    assert!(
        t.app
            .timeframe_search_error()
            .is_some_and(|error| error.contains("No venue trade feed"))
    );
    assert_eq!(t.app.pane_timeframe(0), Some(Timeframe::M1));

    // Longer time intervals remain available on demo/dataset sources.
    t.set_text_input(ids::tf_search_input(), "3M");
    t.frame();
    t.key(Key::Enter);
    t.frame();
    assert_eq!(t.app.pane_timeframe(0), Some(Timeframe::Months(3)));
    t.wait_ready();
}

#[test]
fn edit_list_rows_apply_disabled_capability_states() {
    let root = TestRoot::new();
    let mut t = TestApp::launch(&root, 160);
    t.click_id(ids::top_timeframe());
    t.frame();
    t.click_id(ids::tf_edit_list_toggle());
    t.frame();
    let rows = t.app.timeframe_menu_rows();
    for timeframe in [
        Timeframe::Seconds(1),
        Timeframe::Ticks(10),
        Timeframe::Ranges(100),
    ] {
        let index = rows
            .iter()
            .position(|row| row.timeframe == timeframe)
            .expect("edit list row");
        assert!(!rows[index].enabled);
        assert!(
            t.ensure_node(ids::tf_row_check(index))
                .state
                .contains(StateFlags::DISABLED)
        );
        assert!(
            !t.ensure_node(ids::tf_row_star(index))
                .state
                .contains(StateFlags::DISABLED)
        );
    }
    let minute = rows
        .iter()
        .position(|row| row.timeframe == Timeframe::M1)
        .expect("1m row");
    assert!(
        !t.ensure_node(ids::tf_row_check(minute))
            .state
            .contains(StateFlags::DISABLED)
    );
}

#[test]
fn invalid_interval_error_does_not_duplicate_bounds_help() {
    let root = TestRoot::new();
    let mut t = TestApp::launch(&root, 160);
    t.click_id(ids::top_timeframe());
    t.frame();
    t.set_text_input(ids::tf_search_input(), "99x");
    t.frame();
    let error = t.app.timeframe_search_error().expect("inline error");
    assert_eq!(
        error.matches("Expected <N>s").count() + error.matches("expected <N>s").count(),
        1,
        "bounds help must appear at most once: {error}"
    );
}
