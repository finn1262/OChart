//! Headless integration tests driving the App with synthetic input and CPU rendering.

mod common;

use std::fs;
use std::sync::Arc;
use std::time::Duration;

use common::{START_TIME_MS, TestApp, TestRoot, no_live_venues};
use ochart::ids;
use ochart::probe::BlockingProbe;
use ochart::state::{
    APP_VERSION, AppOptions, AppThemeKind, Dialog, FeedState, ImportFormatChoice, ImportPhase,
    LayoutMode, PlatformHooks,
};
use ochart_core::TimeZone;
use ochart_core::Timeframe;
use ochart_platform::{InputEvent, Key, Modifiers};

const BARS: usize = 300;

fn ctrl() -> Modifiers {
    Modifiers::NONE.with_ctrl()
}

fn ctrl_shift() -> Modifiers {
    Modifiers::NONE.with_ctrl().with_shift()
}

fn demo_rect(t: &TestApp) -> (f32, f32, f32, f32) {
    let rect = t.app.pane_chart_rect(0).expect("chart rect");
    (rect.x, rect.y, rect.w, rect.h)
}

#[test]
fn startup_loads_demo_chart_and_shell() {
    let root = TestRoot::new();
    let t = TestApp::launch(&root, BARS);
    assert!(t.app.is_ready());
    assert_eq!(
        t.app.pane_load_state(0),
        Some(&ochart::state::PaneLoadState::Loaded)
    );
    assert_eq!(t.app.pane_bar_count(0), BARS);
    let (x, y, w, h) = demo_rect(&t);
    assert!(w > 600.0 && h > 500.0, "chart rect {x},{y} {w}x{h}");
    assert_eq!(t.app.active_pane_index(), 0);
    assert_eq!(t.app.layout_mode(), LayoutMode::Single);
    assert!(t.app.quote("BTCUSD").is_some());

    let text = t.semantics_text();
    assert!(text.contains("OChart"));
    assert!(text.contains("Watchlist"));
    assert!(text.contains("BTCUSD"));
    assert!(text.contains("LIVE"));
    assert!(text.contains("Autosave: Saved"));

    let output = t.output();
    assert!(
        output.display_list.len() > 500,
        "display items {}",
        output.display_list.len()
    );
    assert!(output.size == (1440, 900));
    let image = t.render();
    assert_eq!((image.width, image.height), (1440, 900));
    // Not a blank frame: chart candles and panels produce many distinct colours.
    let mut colors = std::collections::BTreeSet::new();
    let mut has_up = false;
    let mut has_down = false;
    for pixel in image.pixels.as_chunks::<4>().0 {
        colors.insert([pixel[0], pixel[1], pixel[2], pixel[3]]);
        let (r, g, b) = (
            i32::from(pixel[0]),
            i32::from(pixel[1]),
            i32::from(pixel[2]),
        );
        if g > r + 30 && g > b + 10 {
            has_up = true;
        }
        if r > g + 30 && r > b {
            has_down = true;
        }
    }
    assert!(colors.len() > 40, "rendered only {} colours", colors.len());
    assert!(
        has_up && has_down,
        "expected bullish and bearish candles in the demo chart"
    );
}

#[test]
fn tick_pumps_background_results_without_rendering() {
    let root = TestRoot::new();
    let app = ochart::app::App::open(no_live_venues(
        AppOptions::headless(root.path()).with_demo_bars(80),
    ))
    .expect("open app");
    let mut t = TestApp::from_app(app, 1024, 640, 1.0);
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    loop {
        t.app.tick(START_TIME_MS);
        if t.app.is_ready() {
            break;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "worker did not finish"
        );
        std::thread::sleep(Duration::from_millis(2));
    }
    assert_eq!(
        t.app.pane_load_state(0),
        Some(&ochart::state::PaneLoadState::Loaded)
    );
    assert_eq!(t.app.pane_bar_count(0), 80);
    t.frame();
    assert_eq!(t.output().size, (1024, 640));
    assert!(t.semantics_text().contains("BTCUSD"));
}

#[test]
fn symbol_search_timeframe_switch_regenerates_demo_data() {
    let root = TestRoot::new();
    let mut t = TestApp::launch(&root, BARS);

    // The single ticker button shows the active venue and symbol.
    assert_eq!(t.ensure_node(ids::top_ticker()).name, "DEMO: BTCUSD");
    assert!(t.app.set_pane_symbol("ETHUSD"));
    t.wait_ready();
    assert_eq!(t.app.pane_symbol(0), Some("ETHUSD"));
    assert_eq!(t.app.pane_bar_count(0), BARS);
    assert!(t.semantics_text().contains("ETHUSD"));
    assert_eq!(t.ensure_node(ids::top_ticker()).name, "DEMO: ETHUSD");

    // The ticker button opens the centred symbol search popup; Escape closes it.
    t.open_ticker_search();
    t.key(Key::Escape);
    assert!(!t.app.symbol_search_open());
    assert!(t.output().find(ids::top_ticker()).is_some());

    // Timeframe dropdown: index 4 is 1h.
    t.choose_timeframe(Timeframe::H1);
    t.wait_ready();
    assert_eq!(t.app.pane_timeframe(0), Some(Timeframe::H1));
    assert_eq!(t.app.pane_bar_count(0), BARS);
    assert!(t.semantics_text().contains("1h"));

    // Another demo symbol switch keeps the timeframe and regenerates demo bars.
    assert!(t.app.set_pane_symbol("XRPUSD"));
    t.wait_ready();
    assert_eq!(t.app.pane_symbol(0), Some("XRPUSD"));
    assert_eq!(t.ensure_node(ids::top_ticker()).name, "DEMO: XRPUSD");
}

#[test]
fn layouts_pane_activation_and_grid() {
    let root = TestRoot::new();
    let mut t = TestApp::launch(&root, BARS);

    t.key_mods(Key::Char('4'), ctrl_shift());
    t.wait_ready();
    assert_eq!(t.app.layout_mode(), LayoutMode::FourGrid);
    assert_eq!(t.app.visible_pane_count(), 4);
    for index in 0..4 {
        assert_eq!(t.app.pane_bar_count(index), BARS, "pane {index}");
    }
    let rects: Vec<_> = (0..4)
        .map(|index| t.app.pane_chart_rect(index).expect("rect"))
        .collect();
    for (index, rect) in rects.iter().enumerate() {
        assert!(rect.w > 300.0 && rect.h > 200.0, "pane {index}: {rect:?}");
        for other in &rects[index + 1..] {
            let disjoint = rect.right() <= other.x + 1.0
                || other.right() <= rect.x + 1.0
                || rect.bottom() <= other.y + 1.0
                || other.bottom() <= rect.y + 1.0;
            assert!(disjoint, "panes overlap: {rect:?} vs {other:?}");
        }
    }

    // Click pane 2 body -> active pane 2.
    let pane2 = rects[2];
    t.click_at(pane2.x + pane2.w * 0.4, pane2.y + pane2.h * 0.4);
    assert_eq!(t.app.active_pane_index(), 2);
    assert_eq!(t.app.pane_symbol(2), Some("SOLUSD"));

    // Click pane 3 header (right of the clickable symbol button) -> active pane 3 without
    // drawing/pan side effects.
    let pane3 = rects[3];
    t.click_at(pane3.x + pane3.w * 0.45, pane3.y - 12.0);
    assert_eq!(t.app.active_pane_index(), 3);

    // Layout menu selects 2 vertical.
    t.click_id(ids::top_layout());
    t.click_id(ids::layout_vertical());
    t.wait_ready();
    assert_eq!(t.app.layout_mode(), LayoutMode::TwoVertical);
    assert_eq!(t.app.visible_pane_count(), 2);
    assert!(t.app.active_pane_index() < 2);

    // Shortcut to single pane clamps the active pane.
    t.key_mods(Key::Char('1'), ctrl_shift());
    assert_eq!(t.app.layout_mode(), LayoutMode::Single);
    assert_eq!(t.app.active_pane_index(), 0);

    // 2 horizontal via shortcut.
    t.key_mods(Key::Char('3'), ctrl_shift());
    t.wait_ready();
    assert_eq!(t.app.layout_mode(), LayoutMode::TwoHorizontal);
    let left = t.app.pane_chart_rect(0).unwrap();
    let right = t.app.pane_chart_rect(1).unwrap();
    assert!(right.x > left.x + left.w * 0.8);
    assert!((left.y - right.y).abs() < 2.0);
}

#[test]
fn chart_wheel_zoom_drag_pan_crosshair_and_zoom_commands() {
    let root = TestRoot::new();
    let mut t = TestApp::launch(&root, BARS);
    let (x, y, w, h) = demo_rect(&t);
    let px = x + w * 0.4;
    let py = y + h * 0.35;

    let width_before = t.app.pane_chart(0).unwrap().panes[0].time_scale.bar_width;
    t.wheel_event(px, py, 240.0);
    t.frame();
    t.frame();
    let width_after = t.app.pane_chart(0).unwrap().panes[0].time_scale.bar_width;
    assert!(
        width_after > width_before,
        "{width_before} -> {width_after}"
    );

    let offset_before = t.app.pane_chart(0).unwrap().panes[0]
        .time_scale
        .right_offset;
    t.mouse_move(px, py);
    t.mouse_down(px, py);
    t.frame();
    t.mouse_move(px + 90.0, py);
    t.frame();
    t.mouse_up(px + 90.0, py);
    t.frame();
    t.frame();
    let offset_after = t.app.pane_chart(0).unwrap().panes[0]
        .time_scale
        .right_offset;
    assert!(
        (offset_after - offset_before).abs() > 0.1,
        "pan did not move time scale: {offset_before} -> {offset_after}"
    );

    // Crosshair hover over the main plot.
    t.mouse_move(x + w * 0.5, y + h * 0.4);
    t.frame();
    t.frame();
    assert!(t.app.pane_chart(0).unwrap().crosshair_info().is_some());
    let semantics = t.semantics_text();
    assert!(
        semantics.contains("O ")
            && semantics.contains(" H ")
            && semantics.contains(" L ")
            && semantics.contains(" C "),
        "header readout should show OHLC: {semantics}"
    );

    // Zoom commands.
    let before = t.app.pane_chart(0).unwrap().panes[0].time_scale.bar_width;
    t.key_mods(Key::Char('='), ctrl());
    let zoomed = t.app.pane_chart(0).unwrap().panes[0].time_scale.bar_width;
    assert!(zoomed > before);
    t.key_mods(Key::Char('-'), ctrl());
    let out = t.app.pane_chart(0).unwrap().panes[0].time_scale.bar_width;
    assert!(out < zoomed);
    t.key_mods(Key::Char('0'), ctrl());
    let reset = t.app.pane_chart(0).unwrap().panes[0].time_scale.bar_width;
    assert!((reset - 7.0).abs() < 0.01, "reset bar width {reset}");
}

#[test]
fn dialogs_command_palette_and_theme_and_settings_persist() {
    let root = TestRoot::new();
    let mut t = TestApp::launch(&root, 160);

    // Settings dialog via click; close via Done.
    t.click_id(ids::top_settings());
    assert_eq!(t.app.dialog(), Some(Dialog::Settings));
    assert!(t.semantics_text().contains("Appearance"));
    t.click_id(ids::settings_done());
    assert_eq!(t.app.dialog(), None);

    // F1 About dialog with version, license and adapter notices; copy diagnostics.
    t.key(Key::F1);
    assert_eq!(t.app.dialog(), Some(Dialog::About));
    let text = t.semantics_text();
    assert!(text.contains(APP_VERSION), "about shows version");
    assert!(text.contains("AGPL-3.0-only"));
    assert!(text.contains("Binance"));
    assert!(text.contains("terms snapshot"));
    t.click_id(ids::about_copy());
    let copied = t.app.clipboard_text().expect("diagnostics copied");
    assert!(copied.contains(APP_VERSION));
    assert!(copied.contains("Backend:"));
    assert!(!copied.contains("C:\\"));
    t.click_id(ids::about_close());
    assert_eq!(t.app.dialog(), None);

    // Esc closes a modal.
    t.key_mods(Key::Char(','), ctrl());
    assert_eq!(t.app.dialog(), Some(Dialog::Settings));
    t.key(Key::Escape);
    assert_eq!(t.app.dialog(), None);

    // Add settings changes through the dialog controls.
    t.click_id(ids::top_settings());
    t.choose_dropdown(ids::settings_theme(), 1);
    assert_eq!(t.app.settings().theme, AppThemeKind::Light);
    t.click_id(ids::settings_magnet());
    assert!(t.app.settings().magnet);
    t.click_id(ids::settings_reduced_motion());
    assert!(t.app.settings().reduced_motion);
    t.click_id(ids::settings_sound());
    assert!(t.app.settings().sound);
    t.click_id(ids::settings_webhook());
    assert!(t.app.settings().local_webhook_opt_in);
    // Numeric input: focus the left text area, type 8, press Enter.
    t.click_id_at(ids::settings_swarm_workers(), 0.2, 0.5);
    t.events.push(InputEvent::KeyDown {
        key: Key::Char('a'),
        modifiers: ctrl(),
        repeat: false,
    });
    t.events.push(InputEvent::KeyUp {
        key: Key::Char('a'),
        modifiers: ctrl(),
    });
    t.events.push(InputEvent::TextInput(String::from("8")));
    t.frame();
    t.key(Key::Enter);
    assert_eq!(t.app.settings().swarm_workers, 8);
    t.click_id_at(ids::settings_swarm_budget(), 0.2, 0.5);
    t.events.push(InputEvent::KeyDown {
        key: Key::Char('a'),
        modifiers: ctrl(),
        repeat: false,
    });
    t.events.push(InputEvent::KeyUp {
        key: Key::Char('a'),
        modifiers: ctrl(),
    });
    t.events.push(InputEvent::TextInput(String::from("5000")));
    t.frame();
    t.key(Key::Enter);
    assert_eq!(t.app.settings().swarm_budget_units, 5000);
    assert!(t.app.set_timezone("America/New_York"));
    assert_eq!(t.app.settings().timezone, "America/New_York");
    assert!(!t.app.set_timezone("Mars/Olympus"));
    t.key(Key::Escape);
    assert_eq!(t.app.dialog(), None);

    // Alerts dialog (rules tab) and replay start dialog.
    t.click_id(ids::top_alerts());
    assert_eq!(t.app.dialog(), Some(Dialog::Alerts));
    let text = t.semantics_text();
    assert!(text.contains("No alert rules yet"), "{text}");
    assert!(text.contains("New rule"), "{text}");
    t.click_id(ids::alerts_close());
    assert_eq!(t.app.dialog(), None);
    t.click_id(ids::top_replay());
    assert_eq!(t.app.dialog(), Some(Dialog::ReplayStart));
    assert!(t.semantics_text().contains("Start replay"));
    t.click_id(ids::replay_start_cancel());
    assert_eq!(t.app.dialog(), None);

    // Command palette: Ctrl+K, filter "about", Enter opens About.
    t.key_mods(Key::Char('k'), ctrl());
    assert!(t.output().palette_open);
    t.type_text("about");
    t.key(Key::Enter);
    assert!(!t.output().palette_open);
    assert_eq!(t.app.dialog(), Some(Dialog::About));
    t.key(Key::Escape);
    assert_eq!(t.app.dialog(), None);

    // Palette-driven theme change.
    t.key_mods(Key::Char('k'), ctrl());
    t.type_text("high contrast");
    t.key(Key::Enter);
    assert_eq!(t.app.settings().theme, AppThemeKind::HighContrast);
    // Toggle theme goes dark -> light, high contrast -> dark.
    t.key_mods(Key::Char('t'), ctrl_shift());
    assert_eq!(t.app.settings().theme, AppThemeKind::Dark);

    // Restore theme Light for persistence assertions and flush.
    t.app.set_theme(AppThemeKind::Light);
    t.advance_ms(400);
    t.frame();
    t.advance_ms(100);
    t.frame();
    t.app.save_snapshot().expect("snapshot");
    drop(t);

    // Reopen: all settings restored from workspace + sidecar.
    let t2 = TestApp::launch(&root, 160);
    let s = t2.app.settings();
    assert_eq!(s.theme, AppThemeKind::Light);
    assert_eq!(s.timezone, "America/New_York");
    assert!(s.magnet);
    assert!(s.reduced_motion);
    assert!(s.sound);
    assert!(s.local_webhook_opt_in);
    assert_eq!(s.swarm_workers, 8);
    assert_eq!(s.swarm_budget_units, 5000);
    assert!(root.workspace_dir().join("workspace.json").exists());
    assert!(root.workspace_dir().join("app-prefs.conf").exists());
}

#[test]
fn watchlist_add_remove_select_undo_and_persist() {
    let root = TestRoot::new();
    let mut t = TestApp::launch(&root, 160);
    assert_eq!(t.app.watchlist(), ["BTCUSD", "ETHUSD", "SOLUSD"]);

    // Add first candidate (XRPUSD).
    t.click_id(ids::wl_add());
    t.wait_ready();
    assert_eq!(t.app.watchlist(), ["BTCUSD", "ETHUSD", "SOLUSD", "XRPUSD"]);
    assert!(t.app.quote("XRPUSD").is_some());

    // Remove the active symbol (BTCUSD) -> toast with Undo.
    t.click_id(ids::wl_remove());
    assert_eq!(t.app.watchlist(), ["ETHUSD", "SOLUSD", "XRPUSD"]);
    assert!(t.semantics_text().contains("Removed from watchlist"));
    t.click_id(ids::toast_action_undo());
    assert_eq!(t.app.watchlist(), ["BTCUSD", "ETHUSD", "SOLUSD", "XRPUSD"]);

    // Select watchlist row 1 (ETHUSD) by clicking its row; active pane switches.
    let list = t.node(ids::wl_list()).expect("watchlist list").bounds;
    t.click_at(list.x + 60.0, list.y + 28.0 + 14.0);
    t.wait_ready();
    assert_eq!(t.app.pane_symbol(0), Some("ETHUSD"));

    // Remove ETHUSD (now active) for persistence check.
    t.click_id(ids::wl_remove());
    assert_eq!(t.app.watchlist(), ["BTCUSD", "SOLUSD", "XRPUSD"]);
    t.advance_ms(400);
    t.frame();
    t.app.save_snapshot().expect("snapshot");
    drop(t);

    let t2 = TestApp::launch(&root, 160);
    assert_eq!(t2.app.watchlist(), ["BTCUSD", "SOLUSD", "XRPUSD"]);
    assert_eq!(t2.app.pane_symbol(0), Some("ETHUSD"));
}

#[test]
fn command_stack_undo_redo_more_than_100_edits() {
    let root = TestRoot::new();
    let mut t = TestApp::launch(&root, 120);
    assert!(t.app.undo_capacity() >= 100);
    assert_eq!(t.app.undo_depth(), 0);

    // 111 layout toggles: loads pane 1 once then serves from the loaded chart.
    for _ in 0..111 {
        let next = if t.app.layout_mode() == LayoutMode::Single {
            LayoutMode::TwoVertical
        } else {
            LayoutMode::Single
        };
        t.app.set_layout_mode(next);
    }
    assert_eq!(t.app.layout_mode(), LayoutMode::TwoVertical);
    assert_eq!(t.app.undo_depth(), 111);
    assert_eq!(t.app.redo_depth(), 0);

    // Keyboard undo/redo through the command registry (Ctrl+Z / Ctrl+Y).
    let before = t.app.layout_mode();
    t.key_mods(Key::Char('z'), ctrl());
    assert_ne!(t.app.layout_mode(), before);
    t.key_mods(Key::Char('y'), ctrl());
    assert_eq!(t.app.layout_mode(), before);
    assert_eq!(t.app.undo_depth(), 111);

    for _ in 0..111 {
        assert!(t.app.undo());
    }
    assert_eq!(t.app.layout_mode(), LayoutMode::Single);
    assert_eq!(t.app.undo_depth(), 0);
    assert_eq!(t.app.redo_depth(), 111);
    assert!(!t.app.undo());

    for _ in 0..111 {
        assert!(t.app.redo());
    }
    assert_eq!(t.app.layout_mode(), LayoutMode::TwoVertical);
    assert_eq!(t.app.undo_depth(), 111);
    assert_eq!(t.app.redo_depth(), 0);

    // Capacity eviction: 250 more edits keep only the newest 200 (>= 100).
    for _ in 0..250 {
        let next = if t.app.layout_mode() == LayoutMode::Single {
            LayoutMode::TwoVertical
        } else {
            LayoutMode::Single
        };
        t.app.set_layout_mode(next);
    }
    assert_eq!(t.app.undo_depth(), t.app.undo_capacity());
    assert!(t.app.undo_capacity() >= 100);

    // Pane symbol/timeframe edits and watchlist edits are undoable too.
    let mut t2 = TestApp::launch(&TestRoot::new(), 120);
    t2.choose_timeframe(Timeframe::M5);
    t2.wait_ready();
    assert_eq!(t2.app.pane_timeframe(0), Some(Timeframe::M5));
    t2.key_mods(Key::Char('z'), ctrl());
    assert_eq!(t2.app.pane_timeframe(0), Some(Timeframe::M1));
    t2.key_mods(Key::Char('y'), ctrl());
    assert_eq!(t2.app.pane_timeframe(0), Some(Timeframe::M5));
}

#[test]
fn workspace_recovery_banner_and_corrupt_quarantine() {
    let root = TestRoot::new();
    let mut t = TestApp::launch(&root, 120);
    // Clean open: no recovery notice.
    assert!(t.app.recovery_notice().is_none());
    assert!(!t.semantics_text().contains("Workspace recovered"));
    t.app.set_theme(AppThemeKind::Light);
    t.app.save_snapshot().expect("first snapshot");
    // Change to dark and snapshot again so the backup holds the light state.
    t.app.set_theme(AppThemeKind::Dark);
    t.app.save_snapshot().expect("second snapshot");
    t.advance_ms(100);
    t.app.save_snapshot().expect("third snapshot");
    t.wait_saved();
    drop(t);

    let workspace = root.workspace_dir();
    assert!(workspace.join("workspace.json").exists());
    assert!(workspace.join("workspace.json.bak").exists());
    // Corrupt the primary snapshot and the journal tail.
    fs::write(workspace.join("workspace.json"), b"{ not valid json at all")
        .expect("corrupt snapshot");
    fs::write(
        workspace.join("journal.jsonl"),
        b"{\"garbage\": \"truncated",
    )
    .expect("corrupt journal");

    let mut t2 = TestApp::launch(&root, 120);
    let notice = t2.app.recovery_notice().expect("recovery notice").clone();
    assert!(
        notice.summary.contains("Workspace recovered"),
        "{}",
        notice.summary
    );
    assert!(!notice.warnings.is_empty());
    let text = t2.semantics_text();
    assert!(text.contains("Workspace recovered"));
    assert!(text.contains("Details"));
    assert!(text.contains("Recovered"));
    // A corrupt file was preserved next to the workspace.
    let quarantined = fs::read_dir(&workspace)
        .expect("read workspace")
        .filter_map(Result::ok)
        .any(|entry| {
            entry
                .file_name()
                .to_string_lossy()
                .starts_with("workspace.corrupt.")
        });
    assert!(quarantined, "expected a workspace.corrupt.* file");

    // Details dialog lists the warning lines.
    t2.click_id(ids::notice_details());
    assert_eq!(t2.app.dialog(), Some(Dialog::Recovery));
    assert!(t2.semantics_text().contains("Workspace recovery"));
    t2.click_id(ids::recovery_close());
    assert_eq!(t2.app.dialog(), None);

    // Dismiss removes the banner.
    t2.click_id(ids::notice_dismiss());
    assert!(t2.app.recovery_notice().is_none());
    t2.frame();
    assert!(!t2.semantics_text().contains("Workspace recovered"));
}

#[test]
fn ui_thread_blocking_probe_sees_only_worker_threads() {
    let root = TestRoot::new();
    let probe = Arc::new(BlockingProbe::new());
    let options = AppOptions::headless(root.path())
        .with_demo_bars(160)
        .with_work_hook(probe.clone());
    let mut t = TestApp::launch_with(&root, options);
    // Switch symbol and timeframe, add a watchlist symbol.
    assert!(t.app.set_pane_symbol("ETHUSD"));
    t.wait_ready();
    t.choose_timeframe(Timeframe::M15);
    t.wait_ready();
    t.click_id(ids::wl_add());
    t.wait_ready();

    // Import a tiny CSV too (import work).
    let csv_path = root.path().join("probe.csv");
    fs::write(
        &csv_path,
        "time,open,high,low,close,volume\n1767225480000,100,102,99,101,10\n1767225540000,101,103,100,102,12\n",
    )
    .expect("write csv");
    t.click_id(ids::top_palette());
    t.type_text("import");
    t.key(Key::Enter);
    assert_eq!(t.app.dialog(), Some(Dialog::Import));
    t.set_text_input(ids::import_path(), &csv_path.display().to_string());
    t.set_text_input(ids::import_dataset(), "probe_ds");
    t.click_id(ids::import_run());
    t.wait_until(Duration::from_secs(10), |app| {
        matches!(app.app.import_phase(), ImportPhase::Done(_))
    });

    assert_eq!(probe.violations(), 0, "data work ran on the UI thread");
    assert!(probe.off_thread_calls() > 0);
    assert!(probe.history_calls() > 0, "history work observed");
    assert!(probe.quotes_calls() > 0, "quote work observed");
    assert_eq!(probe.import_calls(), 1);
}

#[test]
fn feed_states_are_explicit_distinct_and_shown_in_header() {
    let root = TestRoot::new();
    let mut t = TestApp::launch(&root, 120);
    // Pure state vocabulary checks.
    let mut labels = std::collections::BTreeSet::new();
    let mut colors = std::collections::BTreeSet::new();
    let mut icons = std::collections::BTreeSet::new();
    let theme = ochart_ui::Theme::dark();
    for state in FeedState::ALL {
        assert!(
            labels.insert(state.label()),
            "duplicate label {}",
            state.label()
        );
        let color = state.color(&theme);
        assert!(
            colors.insert((color.r, color.g, color.b)),
            "duplicate color for {}",
            state.label()
        );
        icons.insert(format!("{:?}", state.icon()));
        assert!(!state.description().is_empty());
    }
    assert_eq!(labels.len(), 6);
    assert_eq!(icons.len(), 6);
    assert_eq!(colors.len(), 6);

    // LIVE appears once (status strip); other states add a pane-header chip.
    t.app.set_feed_state(FeedState::Live);
    t.frame();
    assert_eq!(t.count_named("LIVE"), 1);
    for state in [
        FeedState::Reconnecting,
        FeedState::Stale,
        FeedState::Delayed,
        FeedState::Offline,
        FeedState::Replay,
    ] {
        t.app.set_feed_state(state);
        t.frame();
        let count = t.count_named(state.label());
        assert!(
            count >= 2,
            "{} should appear in status strip and pane header, found {count}",
            state.label()
        );
        let text = t.semantics_text();
        assert!(text.contains(state.label()));
    }
    // Restore LIVE.
    t.app.set_feed_state(FeedState::Live);
    t.frame();
    assert_eq!(t.count_named("LIVE"), 1);
}

#[test]
fn import_dialog_runs_worker_saves_dataset_and_reports_errors() {
    let root = TestRoot::new();
    let mut t = TestApp::launch(&root, 100);
    let csv_path = root.path().join("import_test.csv");
    fs::write(
        &csv_path,
        "time,open,high,low,close,volume\n\
1767225480000,100,102,99,101,10\n\
1767225540000,101,103,100,102,12\n\
1767225540000,101,104,100,103,14\n\
badtime,1,2,0.5,1.5,1\n\
1767225600000,103,105,102,104,16\n",
    )
    .expect("write import csv");

    t.key_mods(Key::Char('o'), ctrl());
    assert_eq!(t.app.dialog(), Some(Dialog::Import));
    t.choose_dropdown(ids::import_format(), 0); // Auto detect
    assert_eq!(t.app.dialog(), Some(Dialog::Import));
    t.set_text_input(ids::import_path(), &csv_path.display().to_string());
    t.set_text_input(ids::import_dataset(), "imported_test");
    t.click_id(ids::import_run());
    t.wait_until(Duration::from_secs(15), |app| {
        matches!(app.app.import_phase(), ImportPhase::Done(_))
    });
    let summary = match t.app.import_phase() {
        ImportPhase::Done(summary) => summary.clone(),
        other => panic!("unexpected phase {other:?}"),
    };
    assert!(summary.ok, "import failed: {:?}", summary.error);
    assert_eq!(summary.dataset, "imported_test");
    assert_eq!(summary.rows_read, 5);
    assert_eq!(summary.rows_accepted, 4);
    assert_eq!(summary.duplicates_removed, 1);
    assert_eq!(summary.rows_skipped, 1);
    assert_eq!(summary.bars, 3);
    assert!(summary.saved_path.ends_with("imported_test.ochb"));
    assert!(root.datasets_dir().join("imported_test.ochb").exists());
    assert!(root.datasets_dir().join("imported_test.meta.json").exists());
    let text = t.semantics_text();
    assert!(text.contains("bars imported into imported_test"));
    assert!(text.contains("Saved to"));
    assert!(text.contains("Skipped rows"));
    // Toasts are suppressed while a modal is open so they cannot cover modal buttons; closing
    // the dialog reveals the completion toast.
    assert!(!text.contains("Import complete"));
    t.click_id(ids::import_close());
    assert_eq!(t.app.dialog(), None);
    assert!(t.semantics_text().contains("Import complete"));
    // Reopen starts in Configure again; run a failing import.
    t.key_mods(Key::Char('o'), ctrl());
    assert_eq!(t.app.dialog(), Some(Dialog::Import));
    assert!(matches!(t.app.import_phase(), ImportPhase::Configure));
    t.set_text_input(
        ids::import_path(),
        &root.path().join("missing.csv").display().to_string(),
    );
    t.click_id(ids::import_run());
    t.wait_until(Duration::from_secs(15), |app| {
        matches!(app.app.import_phase(), ImportPhase::Done(_))
    });
    let failed = match t.app.import_phase() {
        ImportPhase::Done(summary) => summary.clone(),
        other => panic!("unexpected phase {other:?}"),
    };
    assert!(!failed.ok);
    assert!(failed.error.is_some());
    assert!(
        t.semantics_text().contains("Import failed")
            || t.semantics_text().contains("cannot open file")
    );
    t.click_id(ids::import_close());
    assert_eq!(t.app.dialog(), None);
    // Reopen starts in Configure again.
    t.key_mods(Key::Char('o'), ctrl());
    assert!(matches!(t.app.import_phase(), ImportPhase::Configure));

    // Format helpers exist for the dropdown choices.
    assert_eq!(ImportFormatChoice::ALL.len(), 3);
}

struct FakePlatform {
    path: String,
}

impl PlatformHooks for FakePlatform {
    fn pick_import_file(&mut self) -> Option<String> {
        Some(self.path.clone())
    }
}

#[test]
fn import_browse_uses_injected_platform_and_cancel_stops_running_import() {
    let root = TestRoot::new();
    let csv_path = root.path().join("browse.csv");
    let long_csv = {
        let mut text = String::from("time,open,high,low,close,volume\n");
        for row in 0..2000 {
            let t_ms = 1_767_225_600_000 + i64::from(row) * 60_000;
            text.push_str(&format!(
                "{t_ms},{},{},{},{},{}\n",
                100 + row,
                102 + row,
                99 + row,
                101 + row,
                10 + row
            ));
        }
        text
    };
    fs::write(&csv_path, long_csv).expect("write long csv");
    let options = AppOptions::headless(root.path())
        .with_demo_bars(120)
        .with_platform(Box::new(FakePlatform {
            path: csv_path.display().to_string(),
        }));
    let mut t = TestApp::launch_with(&root, options);
    t.key_mods(Key::Char('o'), ctrl());
    t.click_id(ids::import_browse());
    t.set_text_input(ids::import_dataset(), "browse_ds");
    let path_text = t.app.import_phase();
    assert!(matches!(path_text, ImportPhase::Configure));
    t.click_id(ids::import_run());
    // Immediately cancel while running (or after done if it was very fast). If the worker
    // finished saving while the cancel was clicked, the preserved report is shown instead.
    if matches!(t.app.import_phase(), ImportPhase::Running { .. }) {
        t.click_id(ids::import_cancel());
        assert!(matches!(
            t.app.import_phase(),
            ImportPhase::Configure | ImportPhase::Done(_)
        ));
    }
    // Waiting for the job to drain keeps the worker idle for teardown.
    t.wait_until(Duration::from_secs(15), |app| app.app.pending_jobs() == 0);
    assert!(t.app.last_import_summary().is_some());
    assert_eq!(t.app.dialog(), Some(Dialog::Import));
}

#[test]
fn keyboard_focus_shortcuts_and_esc_cancels_tool() {
    let root = TestRoot::new();
    let mut t = TestApp::launch(&root, 120);

    // Tab moves focus with visible focus ring.
    t.key(Key::Tab);
    let focused = t.app.focused_widget().expect("focus after Tab");
    assert!(t.app.focus_visible());
    assert!(t.output().find(focused).is_some());
    t.key(Key::Tab);
    assert_ne!(t.app.focused_widget(), Some(focused));
    assert!(t.output().focused.is_some());

    // Ctrl+S enqueues a snapshot on the persistence worker; completion shows a toast and status.
    t.key_mods(Key::Char('s'), ctrl());
    t.wait_saved();
    assert!(t.semantics_text().contains("Workspace saved"));
    assert!(root.workspace_dir().join("workspace.json").exists());

    // Ctrl+B toggles the watchlist column.
    assert!(t.app.watchlist_visible());
    t.key_mods(Key::Char('b'), ctrl());
    assert!(!t.app.watchlist_visible());
    assert!(!t.semantics_text().contains("Watchlist"));
    t.key_mods(Key::Char('b'), ctrl());
    assert!(t.app.watchlist_visible());

    // Ctrl+Shift+2/3/4/1 layouts.
    t.key_mods(Key::Char('2'), ctrl_shift());
    assert_eq!(t.app.layout_mode(), LayoutMode::TwoVertical);
    t.wait_ready();
    t.key_mods(Key::Char('1'), ctrl_shift());
    assert_eq!(t.app.layout_mode(), LayoutMode::Single);

    // Select the trendline tool with a click; Esc returns to Select.
    t.click_id(ids::rail_tool(1));
    assert_eq!(
        t.app.pane_chart(0).unwrap().drawing_tool.label(),
        "Trendline"
    );
    t.key(Key::Escape);
    assert_eq!(t.app.pane_chart(0).unwrap().drawing_tool.label(), "Select");

    // Magnet toggle from the rail.
    assert!(!t.app.settings().magnet);
    t.click_id(ids::rail_magnet());
    assert!(t.app.settings().magnet);
    t.click_id(ids::rail_magnet());
    assert!(!t.app.settings().magnet);

    // Ctrl+O / Ctrl+, open dialogs and Esc closes them. The Import dialog focuses its path text
    // field first, so the first Esc reverts/cancels the field and the second closes the dialog.
    t.key_mods(Key::Char('o'), ctrl());
    assert_eq!(t.app.dialog(), Some(Dialog::Import));
    t.key(Key::Escape);
    assert_eq!(t.app.dialog(), Some(Dialog::Import));
    t.key(Key::Escape);
    assert_eq!(t.app.dialog(), None);
    t.key_mods(Key::Char(','), ctrl());
    assert_eq!(t.app.dialog(), Some(Dialog::Settings));
    t.key(Key::Escape);
    assert_eq!(t.app.dialog(), None);
}

#[test]
fn drawing_tools_place_select_delete_and_hide_lock() {
    let root = TestRoot::new();
    let mut t = TestApp::launch(&root, 160);
    let (x, y, w, h) = demo_rect(&t);
    let p1 = (x + w * 0.30, y + h * 0.35);
    let p2 = (x + w * 0.55, y + h * 0.60);

    // Select Rectangle tool (ALL index 5) and place it with two clicks.
    t.click_id(ids::rail_tool(5));
    assert_eq!(
        t.app.pane_chart(0).unwrap().drawing_tool.label(),
        "Rectangle"
    );
    t.click_at(p1.0, p1.1);
    t.click_at(p2.0, p2.1);
    let chart = t.app.pane_chart(0).unwrap();
    assert_eq!(chart.drawings.len(), 1);
    assert!(chart.selection.is_some());
    assert_eq!(chart.drawing_tool.label(), "Select");
    let drawing = chart.drawings[0].clone();
    assert!(drawing.anchors.len() == 2);
    assert!(drawing.visible && !drawing.locked);

    // Hide / lock toggles apply to drawings.
    t.click_id(ids::rail_hide());
    let chart = t.app.pane_chart(0).unwrap();
    assert!(!chart.drawings[0].visible);
    t.click_id(ids::rail_hide());
    assert!(t.app.pane_chart(0).unwrap().drawings[0].visible);
    t.click_id(ids::rail_lock());
    assert!(t.app.pane_chart(0).unwrap().drawings[0].locked);
    t.click_id(ids::rail_lock());
    assert!(!t.app.pane_chart(0).unwrap().drawings[0].locked);

    // Re-select the drawing by clicking its body, then delete it from the rail.
    let cx = (p1.0 + p2.0) * 0.5;
    let cy = (p1.1 + p2.1) * 0.5;
    t.click_at(cx, cy);
    assert!(t.app.pane_chart(0).unwrap().selection.is_some());
    t.click_id(ids::rail_delete());
    assert!(t.app.pane_chart(0).unwrap().drawings.is_empty());
}

#[test]
fn layout_panes_and_settings_restore_from_workspace() {
    let root = TestRoot::new();
    let mut t = TestApp::launch(&root, 140);
    assert!(t.app.set_pane_symbol("ETHUSD")); // ETHUSD
    t.wait_ready();
    t.choose_timeframe(Timeframe::H1); // 1h
    t.wait_ready();
    t.key_mods(Key::Char('2'), ctrl_shift()); // 2 vertical
    t.wait_ready();
    t.app.set_active_pane(1);
    t.app.set_active_pane_symbol("SOLUSD");
    t.wait_ready();
    t.app.set_theme(AppThemeKind::Light);
    let tz_index = TimeZone::available()
        .iter()
        .position(|zone| *zone == "America/New_York")
        .expect("New York zone bundled");
    t.click_id(ids::status_timezone());
    let option = ids::status_timezone().child(&format!("option#{tz_index}"));
    if t.node(option).is_some() {
        t.click_id(option);
    } else {
        // Scroll with keyboard to the option and select it.
        for _ in 0..tz_index {
            t.key(Key::Down);
        }
        t.key(Key::Enter);
    }
    assert_eq!(t.app.settings().timezone, "America/New_York");
    t.key(Key::Escape);
    t.advance_ms(400);
    t.frame();
    t.app.save_snapshot().expect("snapshot");
    drop(t);

    let t2 = TestApp::launch(&root, 140);
    assert_eq!(t2.app.layout_mode(), LayoutMode::TwoVertical);
    assert_eq!(t2.app.active_pane_index(), 1);
    assert_eq!(t2.app.pane_symbol(0), Some("ETHUSD"));
    assert_eq!(t2.app.pane_timeframe(0), Some(Timeframe::H1));
    assert_eq!(t2.app.pane_symbol(1), Some("SOLUSD"));
    assert_eq!(t2.app.settings().theme, AppThemeKind::Light);
    assert_eq!(t2.app.settings().timezone, "America/New_York");
    assert_eq!(
        t2.app.autosave_state(),
        &ochart::state::AutosaveState::Saved
    );
    // View-only timezone never changes stored UTC bar timestamps.
    assert_eq!(t2.app.pane_chart(0).unwrap().timezone, "America/New_York");
    let bars = t2.app.pane_chart(0).unwrap().panes[0].series.bars.clone();
    assert!(bars.windows(2).all(|pair| pair[0].time() < pair[1].time()));
}

// ---- TradingView chart interaction parity (issue #124) -------------------------------------

fn chart_pane_rect(t: &TestApp) -> ochart_render::Rect {
    t.app.pane_chart_rect(0).expect("chart rect")
}

#[test]
fn p1_keyboard_navigation_and_scale_shortcuts() {
    use ochart_platform::{Key, Modifiers};

    let root = TestRoot::new();
    let mut t = TestApp::launch(&root, 300);
    let initial = t.app.pane_chart(0).unwrap().panes[0]
        .time_scale
        .right_offset;
    t.key(Key::Right);
    assert!(
        (t.app.pane_chart(0).unwrap().panes[0]
            .time_scale
            .right_offset
            - initial
            - 1.0)
            .abs()
            < 1e-3
    );
    t.key(Key::Left);
    assert!(
        (t.app.pane_chart(0).unwrap().panes[0]
            .time_scale
            .right_offset
            - initial)
            .abs()
            < 1e-3
    );

    t.key_mods(Key::Right, Modifiers::NONE.with_ctrl());
    assert!(
        (t.app.pane_chart(0).unwrap().panes[0]
            .time_scale
            .right_offset
            - initial
            - 10.0)
            .abs()
            < 1e-3
    );
    let wide = t.app.pane_chart(0).unwrap().panes[0].time_scale.bar_width;
    t.key_mods(Key::Up, Modifiers::NONE.with_ctrl());
    assert!(t.app.pane_chart(0).unwrap().panes[0].time_scale.bar_width > wide);
    t.key_mods(Key::Down, Modifiers::NONE.with_ctrl());
    assert!((t.app.pane_chart(0).unwrap().panes[0].time_scale.bar_width - wide).abs() < 1e-3);

    t.key_mods(Key::Right, Modifiers::NONE.with_alt().with_shift());
    assert_eq!(
        t.app.pane_chart(0).unwrap().panes[0]
            .time_scale
            .right_offset,
        ochart_engine::TimeScale::DEFAULT_RIGHT_OFFSET
    );
    t.key_mods(Key::Left, Modifiers::NONE.with_alt().with_shift());
    assert!(
        t.app.pane_chart(0).unwrap().panes[0]
            .time_scale
            .right_offset
            < initial
    );

    // Plain letter keys belong to symbol search (P1-09); the price-axis `A` badge is
    // exercised by `p1_07_09_price_axis_a_and_l_badges_route_clicks`.
    t.key_mods(Key::Char('l'), Modifiers::NONE.with_alt());
    assert!(t.app.pane_chart(0).unwrap().panes[0].price_scale.log);
    t.key_mods(Key::Char('i'), Modifiers::NONE.with_alt());
    assert!(t.app.pane_chart(0).unwrap().panes[0].price_scale.invert);
    t.key_mods(Key::Char('r'), Modifiers::NONE.with_alt());
    assert!(!t.app.pane_chart(0).unwrap().panes[0].price_scale.invert);
    assert!(!t.app.pane_chart(0).unwrap().panes[0].price_scale.log);
    assert!(t.app.pane_chart(0).unwrap().panes[0].price_scale.auto);
}

#[test]
fn p1_axis_drag_double_click_and_price_scale_menu() {
    use ochart_platform::{Modifiers, MouseButton};

    let root = TestRoot::new();
    let mut t = TestApp::launch(&root, 300);
    let rect = chart_pane_rect(&t);
    let layout = t.app.pane_chart(0).unwrap().layout();
    let time_axis = layout.time_axis;
    let price_axis = layout.plots[0].price_axis;

    // Time-axis drag stretches the time scale and reveals the -/+/Reset controls.
    let width_before = t.app.pane_chart(0).unwrap().panes[0].time_scale.bar_width;
    let press_x = time_axis.x + time_axis.w * 0.4;
    let press_y = time_axis.y + time_axis.h * 0.5;
    t.events.push(InputEvent::MouseDown {
        button: MouseButton::Left,
        x: press_x,
        y: press_y,
        modifiers: Modifiers::NONE,
    });
    t.frame();
    assert!(t.app.pane_chart(0).unwrap().time_axis_controls);
    assert_eq!(
        t.app.pane_chart(0).unwrap().time_axis_control_rects().len(),
        5
    );
    t.mouse_move_frame(press_x + 50.0, press_y);
    assert!(t.app.pane_chart(0).unwrap().panes[0].time_scale.bar_width > width_before);
    t.events.push(InputEvent::MouseUp {
        button: MouseButton::Left,
        x: press_x + 50.0,
        y: press_y,
        modifiers: Modifiers::NONE,
    });
    t.frame();
    // Double-click the time axis fits all bars (bounded bar width).
    t.advance_ms(100);
    t.click_at(press_x, press_y);
    t.advance_ms(100);
    t.click_at(press_x, press_y);
    assert!(!t.app.pane_chart(0).unwrap().time_axis_controls);
    assert!(t.app.pane_chart(0).unwrap().panes[0].time_scale.bar_width <= width_before);

    // Price-axis drag freezes auto-scale without affecting bar width.
    let price_press = ochart_render::Point::new(
        price_axis.x + price_axis.w * 0.5,
        price_axis.y + price_axis.h * 0.5,
    );
    let price_range_before = {
        let scale = &t.app.pane_chart(0).unwrap().panes[0].price_scale;
        scale.max - scale.min
    };
    t.events.push(InputEvent::MouseDown {
        button: MouseButton::Left,
        x: price_press.x,
        y: price_press.y,
        modifiers: Modifiers::NONE,
    });
    t.frame();
    t.mouse_move_frame(price_press.x, price_press.y - 40.0);
    t.events.push(InputEvent::MouseUp {
        button: MouseButton::Left,
        x: price_press.x,
        y: price_press.y - 40.0,
        modifiers: Modifiers::NONE,
    });
    t.frame();
    assert!(!t.app.pane_chart(0).unwrap().panes[0].price_scale.auto);
    assert!(
        t.app.pane_chart(0).unwrap().panes[0].price_scale.max
            - t.app.pane_chart(0).unwrap().panes[0].price_scale.min
            < price_range_before
    );

    // Double-click the price axis re-enables auto-fit.
    t.advance_ms(100);
    t.click_at(price_press.x, price_press.y);
    t.advance_ms(100);
    t.click_at(price_press.x, price_press.y);
    assert!(t.app.pane_chart(0).unwrap().panes[0].price_scale.auto);

    // Right-click the price axis opens its context menu; Logarithmic switches the mode.
    let current_price_axis = t.app.pane_chart(0).unwrap().layout().plots[0].price_axis;
    let menu_press = ochart_render::Point::new(
        current_price_axis.x + current_price_axis.w * 0.5,
        current_price_axis.y + current_price_axis.h * 0.5,
    );
    t.events.push(InputEvent::MouseDown {
        button: MouseButton::Right,
        x: menu_press.x,
        y: menu_press.y,
        modifiers: Modifiers::NONE,
    });
    t.frame();
    t.events.push(InputEvent::MouseUp {
        button: MouseButton::Right,
        x: menu_press.x,
        y: menu_press.y,
        modifiers: Modifiers::NONE,
    });
    t.frame();
    assert!(
        t.node(ids::price_scale_context_menu().child("popup"))
            .is_some()
    );
    t.click_id(ids::ctx_price_log());
    assert!(t.app.pane_chart(0).unwrap().panes[0].price_scale.log);
    assert!(
        t.node(ids::price_scale_context_menu().child("popup"))
            .is_none()
    );
    let _ = rect;
}

#[test]
fn p1_07_09_price_axis_a_and_l_badges_route_clicks() {
    use ochart_platform::{Modifiers, MouseButton};
    use ochart_render::Point;

    let root = TestRoot::new();
    let mut t = TestApp::launch(&root, 300);
    let rect = chart_pane_rect(&t);
    let price_axis = t.app.pane_chart(0).unwrap().layout().plots[0].price_axis;
    // Freeze auto-scale with a price-axis drag first (TradingView shows A inactive after drag).
    let drag_y = price_axis.y + price_axis.h * 0.5;
    let drag_x = price_axis.x + price_axis.w * 0.5;
    t.events.push(InputEvent::MouseDown {
        button: MouseButton::Left,
        x: drag_x,
        y: drag_y,
        modifiers: Modifiers::NONE,
    });
    t.frame();
    t.mouse_move_frame(drag_x, drag_y - 40.0);
    t.events.push(InputEvent::MouseUp {
        button: MouseButton::Left,
        x: drag_x,
        y: drag_y - 40.0,
        modifiers: Modifiers::NONE,
    });
    t.frame();
    assert!(!t.app.pane_chart(0).unwrap().panes[0].price_scale.auto);

    let rects = t.app.pane_chart(0).unwrap().price_axis_control_rects();
    assert_eq!(rects.len(), 2);
    let center = |index: usize| -> (f32, f32) {
        let rect = rects[index].0;
        (rect.x + rect.w * 0.5, rect.y + rect.h * 0.5)
    };
    let (ax, ay) = center(0);
    let (lx, ly) = center(1);
    t.click_at(ax, ay);
    assert!(t.app.pane_chart(0).unwrap().panes[0].price_scale.auto);
    t.click_at(lx, ly);
    assert!(t.app.pane_chart(0).unwrap().panes[0].price_scale.log);
    t.advance_ms(500);
    t.click_at(lx, ly);
    assert!(!t.app.pane_chart(0).unwrap().panes[0].price_scale.log);
    let _ = rect;
    let _ = Point::new(0.0, 0.0);
}

#[test]
fn p1_08_plot_double_click_maximizes_and_restores_a_pane() {
    use ochart::LayoutMode;

    let root = TestRoot::new();
    let mut t = TestApp::launch(&root, 300);
    t.app.set_layout_mode(LayoutMode::TwoVertical);
    t.frame_n(3);
    assert_eq!(t.app.visible_pane_count(), 2);
    let plot = t.app.pane_chart(1).unwrap().layout().plots[0].main_plot;
    let px = plot.x + plot.w * 0.5;
    let py = plot.y + plot.h * 0.5;
    let second_symbol = t.app.pane_symbol(1).expect("pane 1 symbol").to_owned();

    t.advance_ms(100);
    t.click_at(px, py);
    t.advance_ms(100);
    t.click_at(px, py);
    assert_eq!(
        t.app.visible_pane_count(),
        1,
        "plot double-click must maximize"
    );
    assert_eq!(t.app.pane_symbol(0), Some(second_symbol.as_str()));

    // Double-click again in the maximized plot restores the two-pane layout and order.
    let plot = t.app.pane_chart(0).unwrap().layout().plots[0].main_plot;
    let px = plot.x + plot.w * 0.5;
    let py = plot.y + plot.h * 0.5;
    t.advance_ms(100);
    t.click_at(px, py);
    t.advance_ms(100);
    t.click_at(px, py);
    assert_eq!(
        t.app.visible_pane_count(),
        2,
        "second double-click must restore"
    );
    assert_eq!(t.app.layout_mode(), LayoutMode::TwoVertical);
    assert_eq!(t.app.pane_symbol(1), Some(second_symbol.as_str()));
}

#[test]
fn p1_10_price_scale_menu_lock_ratio_and_move_scale_left() {
    use ochart_platform::{Modifiers, MouseButton};

    let root = TestRoot::new();
    let mut t = TestApp::launch(&root, 300);
    let price_axis = t.app.pane_chart(0).unwrap().layout().plots[0].price_axis;
    let x = price_axis.x + price_axis.w * 0.5;
    let y = price_axis.y + price_axis.h * 0.5;
    t.events.push(InputEvent::MouseDown {
        button: MouseButton::Right,
        x,
        y,
        modifiers: Modifiers::NONE,
    });
    t.frame();
    t.events.push(InputEvent::MouseUp {
        button: MouseButton::Right,
        x,
        y,
        modifiers: Modifiers::NONE,
    });
    t.frame();
    let text = t.semantics_text();
    assert!(text.contains("Lock price to bar ratio"), "{text}");
    assert!(text.contains("Move scale to left"), "{text}");
    t.click_id(ids::ctx_price_lock_bar_ratio());
    assert!(t.app.pane_chart(0).unwrap().price_bar_ratio_lock);
    assert!(!t.app.pane_chart(0).unwrap().panes[0].price_scale.auto);

    let price_axis = t.app.pane_chart(0).unwrap().layout().plots[0].price_axis;
    let x = price_axis.x + price_axis.w * 0.5;
    let y = price_axis.y + price_axis.h * 0.5;
    t.events.push(InputEvent::MouseDown {
        button: MouseButton::Right,
        x,
        y,
        modifiers: Modifiers::NONE,
    });
    t.frame();
    t.events.push(InputEvent::MouseUp {
        button: MouseButton::Right,
        x,
        y,
        modifiers: Modifiers::NONE,
    });
    t.frame();
    t.click_id(ids::ctx_price_move_left());
    assert!(t.app.pane_chart(0).unwrap().price_scale_on_left);
    assert!(
        t.app.pane_chart(0).unwrap().layout().plots[0].price_axis.x
            < t.app.pane_chart(0).unwrap().layout().plots[0].main_plot.x
    );
}

#[test]
fn p1_11_alt_d_opens_object_tree_and_alt_enter_toggles_maximize() {
    use ochart::LayoutMode;
    use ochart_platform::Modifiers;

    let root = TestRoot::new();
    let mut t = TestApp::launch(&root, 300);
    assert!(!t.app.object_tree_visible());
    t.key_mods(Key::Char('d'), Modifiers::NONE.with_alt());
    assert!(t.app.object_tree_visible());
    assert!(t.semantics_text().contains("Object tree"));

    t.app.set_layout_mode(LayoutMode::TwoVertical);
    t.frame_n(3);
    t.key_mods(Key::Enter, Modifiers::NONE.with_alt());
    t.frame();
    assert_eq!(t.app.visible_pane_count(), 1);
    t.key_mods(Key::Enter, Modifiers::NONE.with_alt());
    t.frame();
    assert_eq!(t.app.visible_pane_count(), 2);
}

#[test]
fn p1_13_bottom_time_axis_scroll_buttons() {
    use ochart_engine::TimeAxisControl;
    use ochart_platform::{Modifiers, MouseButton};

    let root = TestRoot::new();
    let mut t = TestApp::launch(&root, 300);
    let axis = t.app.pane_chart(0).unwrap().layout().time_axis;
    let press_x = axis.x + axis.w * 0.4;
    let press_y = axis.y + axis.h * 0.5;
    t.events.push(InputEvent::MouseDown {
        button: MouseButton::Left,
        x: press_x,
        y: press_y,
        modifiers: Modifiers::NONE,
    });
    t.frame();
    t.events.push(InputEvent::MouseUp {
        button: MouseButton::Left,
        x: press_x,
        y: press_y,
        modifiers: Modifiers::NONE,
    });
    t.frame();
    let rects = t.app.pane_chart(0).unwrap().time_axis_control_rects();
    let (scroll_rect, _control) = rects
        .iter()
        .find(|(_, control)| *control == TimeAxisControl::ScrollLeft)
        .expect("scroll left control");
    assert!(
        rects
            .iter()
            .any(|(_, c)| *c == TimeAxisControl::ScrollRight)
    );
    let width_before = t.app.pane_chart(0).unwrap().panes[0].time_scale.bar_width;
    let offset_before = t.app.pane_chart(0).unwrap().panes[0]
        .time_scale
        .right_offset;
    t.click_at(
        scroll_rect.x + scroll_rect.w * 0.5,
        scroll_rect.y + scroll_rect.h * 0.5,
    );
    assert!(
        (t.app.pane_chart(0).unwrap().panes[0].time_scale.bar_width - width_before).abs() < 1e-4
    );
    assert_ne!(
        t.app.pane_chart(0).unwrap().panes[0]
            .time_scale
            .right_offset,
        offset_before
    );
}
#[test]
fn alt_w_adds_active_symbol_to_demo_watchlist() {
    use ochart_platform::Modifiers;

    let root = TestRoot::new();
    let mut t = TestApp::launch(&root, 300);
    assert!(t.app.set_pane_symbol("ADAUSD"));
    assert!(!t.app.watchlist().contains(&String::from("ADAUSD")));
    t.key_mods(Key::Char('w'), Modifiers::NONE.with_alt());
    assert!(t.app.watchlist().contains(&String::from("ADAUSD")));
    t.key_mods(Key::Char('w'), Modifiers::NONE.with_alt());
    assert_eq!(
        t.app.watchlist().iter().filter(|s| *s == "ADAUSD").count(),
        1,
        "duplicate watchlist entries must not be added"
    );
}
#[test]
fn p1_10_price_bar_ratio_lock_couples_interactive_wheel_and_axis_zoom() {
    use ochart_platform::{Modifiers, MouseButton};

    let root = TestRoot::new();
    let mut t = TestApp::launch(&root, 300);
    let price_axis = t.app.pane_chart(0).unwrap().layout().plots[0].price_axis;
    let x = price_axis.x + price_axis.w * 0.5;
    let y = price_axis.y + price_axis.h * 0.5;
    t.events.push(InputEvent::MouseDown {
        button: MouseButton::Right,
        x,
        y,
        modifiers: Modifiers::NONE,
    });
    t.frame();
    t.events.push(InputEvent::MouseUp {
        button: MouseButton::Right,
        x,
        y,
        modifiers: Modifiers::NONE,
    });
    t.frame();
    t.click_id(ids::ctx_price_lock_bar_ratio());
    assert!(t.app.pane_chart(0).unwrap().price_bar_ratio_lock);

    let scale = |t: &TestApp| {
        let chart = t.app.pane_chart(0).unwrap();
        let pane = &chart.panes[0];
        (
            pane.time_scale.bar_width,
            pane.price_scale.max - pane.price_scale.min,
        )
    };
    let (width0, range0) = scale(&t);
    let plot = t.app.pane_chart(0).unwrap().layout().plots[0].main_plot;
    // Real wheel zoom over the plot widens bars by 10%; the locked price range must follow.
    t.wheel_event(plot.x + plot.w * 0.5, plot.y + plot.h * 0.5, 100.0);
    t.frame();
    let (width1, range1) = scale(&t);
    assert!(width1 > width0, "wheel zoom must widen bars");
    assert!(
        ((range1 / range0) / (f64::from(width1) / f64::from(width0)) - 1.0).abs() < 0.02,
        "locked price range must scale with bar width on wheel zoom: {range0} -> {range1}"
    );

    // Time-axis drag reveals the zoom-out control; clicking it must also keep the ratio coupled.
    let axis = t.app.pane_chart(0).unwrap().layout().time_axis;
    let press_x = axis.x + axis.w * 0.4;
    let press_y = axis.y + axis.h * 0.5;
    t.events.push(InputEvent::MouseDown {
        button: MouseButton::Left,
        x: press_x,
        y: press_y,
        modifiers: Modifiers::NONE,
    });
    t.frame();
    t.events.push(InputEvent::MouseUp {
        button: MouseButton::Left,
        x: press_x,
        y: press_y,
        modifiers: Modifiers::NONE,
    });
    t.frame();
    let zoom_out = t
        .app
        .pane_chart(0)
        .unwrap()
        .time_axis_control_rects()
        .into_iter()
        .find(|(_, control)| *control == ochart_engine::TimeAxisControl::ZoomOut)
        .expect("zoom out control")
        .0;
    let (width_before, range_before) = scale(&t);
    t.click_at(zoom_out.x + zoom_out.w * 0.5, zoom_out.y + zoom_out.h * 0.5);
    let (width2, range2) = scale(&t);
    assert!(width2 < width_before, "`-` control must narrow bars");
    assert!(
        ((range2 / range_before) / (f64::from(width2) / f64::from(width_before)) - 1.0).abs()
            < 0.02,
        "locked price range must scale with bar width on `-` control: {range_before} -> {range2}"
    );
}

#[test]
fn plain_a_opens_symbol_search_instead_of_auto_scale() {
    let root = TestRoot::new();
    let mut t = TestApp::launch(&root, 300);
    assert!(t.app.pane_chart(0).unwrap().panes[0].price_scale.auto);
    t.type_text("a");
    t.frame();
    assert!(t.app.symbol_search_open(), "plain `a` opens symbol search");
    assert_eq!(t.app.symbol_search_query(), "a");
    assert!(t.app.pane_chart(0).unwrap().panes[0].price_scale.auto);
}

#[test]
fn left_price_axis_shifts_time_axis_and_single_layout_exits_maximize() {
    use ochart::LayoutMode;
    use ochart_platform::{Modifiers, MouseButton};

    let root = TestRoot::new();
    let mut t = TestApp::launch(&root, 300);
    let price_axis = t.app.pane_chart(0).unwrap().layout().plots[0].price_axis;
    let x = price_axis.x + price_axis.w * 0.5;
    let y = price_axis.y + price_axis.h * 0.5;
    t.events.push(InputEvent::MouseDown {
        button: MouseButton::Right,
        x,
        y,
        modifiers: Modifiers::NONE,
    });
    t.frame();
    t.events.push(InputEvent::MouseUp {
        button: MouseButton::Right,
        x,
        y,
        modifiers: Modifiers::NONE,
    });
    t.frame();
    t.click_id(ids::ctx_price_move_left());
    let layout = t.app.pane_chart(0).unwrap().layout();
    assert_eq!(
        layout.time_axis.x, layout.plots[0].main_plot.x,
        "time axis must shift with the left price axis"
    );
    assert!(layout.time_axis.x > layout.area.x);

    // Maximize pane 1 (swapped into slot 0), then invoking Single layout restores pane order.
    t.app.set_layout_mode(LayoutMode::TwoVertical);
    t.app.set_active_pane(1);
    t.frame_n(3);
    let second = t.app.pane_symbol(1).expect("pane 1 symbol").to_owned();
    t.key_mods(Key::Enter, Modifiers::NONE.with_alt());
    t.frame();
    assert_eq!(t.app.visible_pane_count(), 1);
    assert_eq!(t.app.pane_symbol(0), Some(second.as_str()));
    t.app.set_layout_mode(LayoutMode::Single);
    t.frame();
    assert_eq!(
        t.app.pane_symbol(0),
        Some("BTCUSD"),
        "invoking Single while maximized must restore original pane order"
    );
}
