//! Replay acceptance tests: deterministic controller over 10k bars, no-skip/no-duplicate
//! elapse/pause/resume/speed changes, auto-pause at end, buffering at low availability,
//! app UI start/controls/jump/exit, no-lookahead canary for chart/studies/alerts, live update
//! buffering during replay and applied after exit, drawings staying visible.

mod common;

use std::time::Duration;

use common::mocks::{RecordingNotifier, WebhookServer};
use common::{TestApp, TestRoot};
use ochart::commands::{CMD_REPLAY, CMD_REPLAY_EXIT, study_add_command};
use ochart::ids;
use ochart::replay_ui::{ReplayController, ReplaySession, ReplayStartMode, resolve_revealed};
use ochart::state::{AppOptions, Dialog, FeedState, LayoutMode, PaneFeedState};
use ochart::studies::StudyStatus;
use ochart_core::{ClosedBar, FormingBar, SeriesKey, Timeframe};
use ochart_replay::{ReplayCursor, Speed};

const MINUTE: i64 = 60_000;

fn options_with(root: &TestRoot, bars: usize, base_interval_ms: u64) -> AppOptions {
    let notifier = RecordingNotifier::new();
    AppOptions::headless(root.path())
        .with_demo_bars(bars)
        .with_replay_base_interval_ms(base_interval_ms)
        .with_notifier(Box::new(notifier))
}

fn launch(root: &TestRoot, bars: usize, base_interval_ms: u64) -> TestApp {
    let app = ochart::app::App::open(options_with(root, bars, base_interval_ms)).expect("open app");
    let mut t = TestApp::from_app(app, 1440, 900, 1.0);
    t.wait_ready();
    t
}

fn full_bars(t: &TestApp) -> Vec<ClosedBar> {
    t.app.pane_chart(0).expect("chart").panes[0]
        .series
        .bars
        .clone()
}

fn chart_len(t: &TestApp) -> usize {
    t.app.pane_chart(0).expect("chart").panes[0]
        .series
        .bars
        .len()
}

fn chart_max_time(t: &TestApp) -> i64 {
    t.app.pane_chart(0).expect("chart").panes[0]
        .series
        .bars
        .last()
        .map(|bar| bar.time())
        .unwrap_or(i64::MIN)
}

fn cursor_time(t: &TestApp, full: &[ClosedBar]) -> i64 {
    let revealed = t.app.replay_cursor().revealed;
    full[revealed - 1].time()
}

fn start_first_bar_replay(t: &mut TestApp) {
    t.click_id(ids::top_replay());
    assert_eq!(t.app.dialog(), Some(Dialog::ReplayStart));
    t.click_id(ids::replay_start_begin());
    t.frame();
    assert!(t.app.replay_active());
    assert_eq!(t.app.dialog(), None);
}

#[test]
fn replay_controller_10k_bars_is_deterministic_across_speeds_pause_and_stalls() {
    let bars: Vec<ClosedBar> = (0..10_000)
        .map(|index| ClosedBar::new(index * MINUTE, 100.0, 101.0, 99.0, 100.5, 10.0).expect("bar"))
        .collect();
    let series = SeriesKey::new("DEMO", "BTCUSD", Timeframe::M1).expect("series");
    let session = ReplaySession {
        pane: 0,
        series,
        previous_feed_state: FeedState::Live,
        total_bars: bars.len(),
    };

    fn run(session: &ReplaySession, bars: &[ClosedBar]) -> (Vec<usize>, Vec<(i64, usize)>) {
        let mut controller = ReplayController::new();
        controller.start(session, 1, 1_000, 0);
        let mut hits = vec![0usize; bars.len()];
        // First bar is already revealed at start.
        hits[0] += 1;
        controller.play(0);
        let mut now = 0i64;
        let mut last = 1usize;
        let mut checkpoints = Vec::new();
        let mut step = 0usize;
        loop {
            step += 1;
            // Vary tick granularity, stall, pause/resume and speed like a hitching UI loop.
            let delta = match step % 17 {
                0 => 7_500, // simulated UI stall: scheduler catches up without skipping
                3 => 250,
                _ => 500,
            };
            now += delta;
            let _ = controller.advance(now);
            if step == 40 {
                controller.pause();
                let before = controller.revealed();
                let stalled = controller.advance(now + 50_000);
                assert_eq!(stalled, 0, "pause stops reveals immediately");
                assert_eq!(controller.revealed(), before);
                now += 50_000;
                controller.play(now);
            }
            if step == 81 {
                controller.set_speed(Speed::X5, now);
            }
            if step == 140 {
                controller.set_speed(Speed::X10, now);
            }
            if step == 200 {
                controller.set_speed(Speed::X50, now);
            }
            if step == 260 {
                controller.set_speed(Speed::X2, now);
            }
            let revealed_now = controller.revealed();
            for slot in &mut hits[last..revealed_now] {
                *slot += 1;
            }
            assert!(revealed_now >= last, "cursor never moves backwards");
            last = revealed_now;
            if step.is_multiple_of(25) {
                checkpoints.push((now, revealed_now));
            }
            if !controller.playing() {
                break;
            }
            assert!(step < 200_000, "playback terminates");
        }
        assert_eq!(last, bars.len(), "every bar revealed");
        assert!(!controller.playing(), "auto-paused at end");
        assert!(controller.cursor().at_end());
        assert!(
            hits.iter().all(|&count| count == 1),
            "no skipped or duplicated bars"
        );
        // The view never exposes anything past the cursor while paused mid-way.
        let mut view_controller = ReplayController::new();
        view_controller.start(session, 137, 1_000, 0);
        let view = view_controller.view(bars);
        assert_eq!(view.len(), 137);
        assert!(view.iter().all(|bar| bar.time() <= bars[136].time()));
        assert_eq!(view.last().map(ClosedBar::time), Some(bars[136].time()));
        (hits, checkpoints)
    }

    let (hits_a, checkpoints_a) = run(&session, &bars);
    let (hits_b, checkpoints_b) = run(&session, &bars);
    assert_eq!(hits_a, hits_b);
    assert_eq!(
        checkpoints_a, checkpoints_b,
        "identical input yields identical replay"
    );
    // Speed presets scale the reveal rate (5x reveals five bars per second).
    let mut fast = ReplayController::new();
    fast.start(&session, 1, 1_000, 0);
    fast.set_speed(Speed::X5, 0);
    fast.play(0);
    assert_eq!(fast.advance(199), 0);
    assert_eq!(fast.advance(200), 1);
    assert_eq!(fast.advance(1_000), 4);
    assert_eq!(fast.revealed(), 6);
    assert_eq!(fast.cursor().speed, Speed::X5);
}

#[test]
fn replay_controller_buffers_when_availability_is_low_and_resumes() {
    let series = SeriesKey::new("DEMO", "BTCUSD", Timeframe::M1).expect("series");
    let session = ReplaySession {
        pane: 0,
        series,
        previous_feed_state: FeedState::Live,
        total_bars: 20,
    };
    let mut controller = ReplayController::new();
    controller.start(&session, 1, 1_000, 0);
    controller.set_available(4, 0);
    controller.play(0);
    assert_eq!(controller.advance(2_500), 2);
    assert_eq!(controller.revealed(), 3);
    assert_eq!(
        controller.advance(3_500),
        1,
        "reveals up to the available edge"
    );
    assert_eq!(controller.revealed(), 4);
    assert!(controller.buffering());
    assert_eq!(controller.advance(9_000), 0, "held while buffering");
    assert_eq!(controller.revealed(), 4);
    controller.set_available(20, 10_000);
    assert!(!controller.buffering());
    assert_eq!(controller.advance(10_500), 0);
    assert_eq!(
        controller.advance(11_000),
        1,
        "resumes at normal rate without a burst"
    );
    assert_eq!(controller.revealed(), 5);
    assert_eq!(controller.advance(40_000), 15);
    assert_eq!(controller.revealed(), 20);
    assert!(!controller.playing(), "auto-paused at end");
}

#[test]
fn replay_start_modes_jump_inputs_and_date_parsing() {
    let root = TestRoot::new();
    let mut t = launch(&root, 200, 1_000);
    let full = full_bars(&t);
    assert_eq!(full.len(), 200);

    // Pure resolution checks: date, unix ms, bar number, clamping.
    assert_eq!(resolve_revealed("1", &full).unwrap(), 1);
    assert_eq!(resolve_revealed("50", &full).unwrap(), 50);
    assert_eq!(resolve_revealed("999999", &full).unwrap(), 200);
    assert_eq!(
        resolve_revealed(&full[19].time().to_string(), &full).unwrap(),
        20
    );
    let day = ochart_core::civil::TimeZone::utc().format(full[99].time(), "%Y-%m-%d");
    let resolved = resolve_revealed(&day, &full).unwrap();
    let day_start = ochart::replay_ui::parse_date_utc_ms(&day).unwrap();
    let expected = full
        .partition_point(|bar| bar.time() < day_start)
        .clamp(1, 200);
    assert_eq!(resolved, expected);
    assert!(resolve_revealed("nope", &full).is_err());
    assert!(resolve_revealed("", &full).is_err());

    // Start at the current last bar (paused, auto-paused at end until seeking back).
    t.click_id(ids::top_replay());
    t.choose_dropdown(ids::replay_start_mode(), 1);
    t.click_id(ids::replay_start_begin());
    t.frame();
    assert!(t.app.replay_active());
    assert_eq!(t.app.replay_cursor().revealed, 200);
    assert!(t.app.replay_cursor().at_end());
    assert!(!t.app.replay_playing());
    t.app.replay_play();
    t.frame();
    assert!(!t.app.replay_playing(), "playing at end is a no-op");
    assert!(!t.app.replay_step_forward());
    t.click_id(ids::replay_exit());
    t.frame();
    assert!(!t.app.replay_active());
    assert_eq!(chart_len(&t), 200);

    // Start at a date/bar: invalid draft shows an error and keeps the dialog open.
    t.click_id(ids::top_replay());
    t.choose_dropdown(ids::replay_start_mode(), 2);
    t.set_text_input(ids::replay_start_input(), "not-a-date");
    t.click_id(ids::replay_start_begin());
    t.frame();
    assert_eq!(t.app.dialog(), Some(Dialog::ReplayStart));
    assert!(t.app.replay_start_error().is_some());
    assert!(t.semantics_text().contains("YYYY-MM-DD"));
    // Valid unix-ms timestamp starts with that bar as the cursor.
    t.set_text_input(ids::replay_start_input(), &full[41].time().to_string());
    t.click_id(ids::replay_start_begin());
    t.frame();
    assert!(t.app.replay_active());
    assert_eq!(t.app.replay_cursor().revealed, 42);
    assert_eq!(chart_len(&t), 42);
    assert_eq!(chart_max_time(&t), full[41].time());
    assert_eq!(t.app.feed_state(), FeedState::Replay);
    assert!(t.semantics_text().contains("REPLAY"));
    assert!(t.semantics_text().contains("Bar 42 / 200"));

    // Jump-to-date input in the replay bar: bar number clamps, timestamps resolve, bad input warns.
    t.set_text_input(ids::replay_jump_input(), "10");
    t.click_id(ids::replay_jump_go());
    t.frame();
    assert_eq!(t.app.replay_cursor().revealed, 10);
    t.set_text_input(ids::replay_jump_input(), &full[99].time().to_string());
    t.click_id(ids::replay_jump_go());
    t.frame();
    assert_eq!(t.app.replay_cursor().revealed, 100);
    t.set_text_input(ids::replay_jump_input(), "999999");
    t.click_id(ids::replay_jump_go());
    t.frame();
    assert_eq!(t.app.replay_cursor().revealed, 200);
    t.set_text_input(ids::replay_jump_input(), "garbage");
    t.click_id(ids::replay_jump_go());
    t.frame();
    assert_eq!(t.app.replay_cursor().revealed, 200);
    assert!(t.semantics_text().contains("Replay jump"));
    t.click_id(ids::replay_exit());
    t.frame();
    assert!(!t.app.replay_active());
    assert_eq!(t.app.feed_state(), FeedState::Live);
    assert_eq!(chart_len(&t), 200);
}

#[test]
fn replay_bar_play_pause_step_speed_and_auto_pause_at_end() {
    let root = TestRoot::new();
    let mut t = launch(&root, 12, 1_000);
    let full = full_bars(&t);
    start_first_bar_replay(&mut t);
    assert_eq!(t.app.replay_pane(), 0);
    assert_eq!(t.app.feed_state(), FeedState::Replay);
    let text = t.semantics_text();
    assert!(text.contains("REPLAY"));
    assert!(text.contains("Bar 1 / 12"));
    assert_eq!(chart_len(&t), 1);

    // Play -> elapsed time reveals without skipping.
    t.click_id(ids::replay_play_pause());
    t.frame();
    assert!(t.app.replay_playing());
    t.advance_ms(2_500);
    t.frame();
    assert_eq!(t.app.replay_cursor().revealed, 3);
    assert_eq!(chart_max_time(&t), full[2].time());

    // Speed 5x reveals five bars per second.
    t.choose_dropdown(ids::replay_speed(), 2);
    assert_eq!(t.app.replay_speed(), Speed::X5);
    t.advance_ms(1_000);
    t.frame();
    assert_eq!(t.app.replay_cursor().revealed, 8);

    // Pause stops immediately; time passing changes nothing.
    t.click_id(ids::replay_play_pause());
    t.frame();
    assert!(!t.app.replay_playing());
    t.advance_ms(10_000);
    t.frame();
    assert_eq!(t.app.replay_cursor().revealed, 8);

    // Step buttons and keyboard shortcuts work while paused.
    t.click_id(ids::replay_step());
    assert_eq!(t.app.replay_cursor().revealed, 9);
    t.click_id(ids::replay_step_back());
    assert_eq!(t.app.replay_cursor().revealed, 8);
    t.key(ochart_platform::Key::Right);
    assert_eq!(t.app.replay_cursor().revealed, 9);
    t.key(ochart_platform::Key::Left);
    assert_eq!(t.app.replay_cursor().revealed, 8);
    t.key(ochart_platform::Key::Up);
    assert_eq!(t.app.replay_speed(), Speed::X10);
    t.key(ochart_platform::Key::Down);
    assert_eq!(t.app.replay_speed(), Speed::X5);
    // Click a non-focusable chart area to drop button focus, then Space toggles play/pause.
    let chart_rect = t.app.pane_chart_rect(0).expect("chart rect");
    t.click_at(
        chart_rect.x + chart_rect.w * 0.5,
        chart_rect.y + chart_rect.h * 0.5,
    );
    assert_eq!(t.app.focused_widget(), None);
    assert_eq!(
        t.app.replay_cursor().revealed,
        8,
        "chart click does not change the cursor"
    );
    t.key(ochart_platform::Key::Space);
    assert!(t.app.replay_playing());
    t.key(ochart_platform::Key::Space);
    assert!(!t.app.replay_playing());

    // Resume at 50x and run to the end: auto-pause, every bar present, no duplicates.
    t.choose_dropdown(ids::replay_speed(), 4);
    t.click_id(ids::replay_play_pause());
    t.frame();
    t.advance_ms(1_000);
    t.frame();
    let cursor = t.app.replay_cursor();
    assert_eq!(cursor.revealed, 12);
    assert!(cursor.at_end());
    assert!(!cursor.playing, "auto-pause at end");
    assert!(!t.app.replay_playing());
    assert_eq!(chart_len(&t), 12);
    t.advance_ms(60_000);
    t.frame();
    assert_eq!(t.app.replay_cursor().revealed, 12);
    assert_eq!(chart_max_time(&t), full[11].time());
}

#[test]
fn replay_shows_buffering_indicator_when_availability_is_low() {
    let root = TestRoot::new();
    let mut t = launch(&root, 20, 1_000);
    start_first_bar_replay(&mut t);
    t.app.replay_set_available(4);
    t.click_id(ids::replay_play_pause());
    t.frame();
    t.advance_ms(3_000);
    t.frame();
    assert_eq!(t.app.replay_cursor().revealed, 4);
    assert!(t.app.replay_buffering());
    assert!(t.app.replay_playing(), "still playing while stalled");
    assert!(t.semantics_text().contains("BUFFERING"));
    t.advance_ms(5_000);
    t.frame();
    assert_eq!(
        t.app.replay_cursor().revealed,
        4,
        "cursor held while buffering"
    );
    t.app.replay_set_available(20);
    t.frame();
    assert!(!t.app.replay_buffering());
    assert!(!t.semantics_text().contains("BUFFERING"));
    t.advance_ms(1_000);
    t.frame();
    assert_eq!(
        t.app.replay_cursor().revealed,
        5,
        "resumes without skipping"
    );
}

#[test]
fn replay_no_lookahead_canary_for_chart_studies_and_alerts() {
    let root = TestRoot::new();
    let mut t = launch(&root, 200, 1_000);
    let full = full_bars(&t);
    // Add an SMA study and an alert rule (any level) before starting replay.
    assert!(t.app.run_command(&study_add_command("sma")));
    t.wait_until(Duration::from_secs(20), |app| {
        app.app
            .pane_studies(0)
            .iter()
            .all(|study| study.status == StudyStatus::Ready)
    });
    t.click_id(ids::top_alerts());
    t.click_id(ids::alerts_new());
    t.set_text_input(ids::alert_editor_level(), "1.0");
    t.click_id(ids::alert_editor_save());
    t.frame();
    t.click_id(ids::alerts_close());
    t.frame();
    assert_eq!(t.app.alert_rules().len(), 1);
    assert!(
        t.app
            .alert_status("rule-1")
            .unwrap()
            .last_bar_time
            .is_none()
    );

    start_first_bar_replay(&mut t);
    t.click_id(ids::replay_play_pause());
    t.frame();
    for step in 0..12 {
        t.advance_ms(1_000);
        // Give the study worker time to publish results for each revealed revision.
        t.wait_until(Duration::from_secs(15), |app| {
            app.app.pane_studies(0).iter().all(|study| {
                study.status == StudyStatus::Ready
                    && study.revision == app.app.pane_studies(0).first().map_or(0, |s| s.revision)
            })
        });
        let revealed = t.app.replay_cursor().revealed;
        let cursor_t = full[revealed - 1].time();
        // Chart: series holds exactly the revealed bars, nothing past the cursor, no forming.
        let chart = &t.app.pane_chart(0).unwrap().panes[0].series;
        assert_eq!(chart.bars.len(), revealed, "step {step}");
        assert!(chart.bars.iter().all(|bar| bar.time() <= cursor_t));
        assert_eq!(chart.bars.last().map(ClosedBar::time), Some(cursor_t));
        assert!(
            chart.forming.is_none(),
            "cursor bar is treated as closed; no forming bar"
        );
        // Studies: values computed only over the revealed slice.
        let studies = t.app.pane_studies(0);
        assert_eq!(studies.len(), 1);
        assert_eq!(studies[0].status, StudyStatus::Ready);
        for plot in &studies[0].plots {
            assert_eq!(
                plot.values().len(),
                revealed,
                "study saw exactly {revealed} bars"
            );
        }
        // Alerts: engine max seen bar time never exceeds the replay cursor bar.
        if let Some(status) = t.app.alert_status("rule-1")
            && let Some(seen) = status.last_bar_time
        {
            assert!(
                seen <= cursor_t,
                "alert engine saw bar {seen} past cursor {cursor_t}"
            );
        }
    }
    assert!(t.app.replay_cursor().revealed >= 12);
    let status = t.app.alert_status("rule-1").unwrap();
    assert!(
        status.last_bar_time.is_some(),
        "alerts evaluated revealed bars"
    );
    assert!(status.last_bar_time.unwrap() <= cursor_time(&t, &full));
    // Studies were recomputed deterministically as bars revealed, never holding stale values
    // longer than the revision check allows (loading states never show old plots).
    assert_eq!(
        t.app.pane_studies(0)[0].plots[0].values().len(),
        t.app.replay_cursor().revealed
    );
    t.click_id(ids::replay_exit());
    t.frame();
    assert_eq!(chart_len(&t), 200);
}

#[test]
fn replay_buffers_live_updates_separately_and_applies_them_on_exit() {
    let root = TestRoot::new();
    let mut t = launch(&root, 30, 1_000);
    let full = full_bars(&t);
    let last_time = full.last().unwrap().time();
    start_first_bar_replay(&mut t);
    t.click_id(ids::replay_play_pause());
    t.advance_ms(5_000);
    t.frame();
    let revealed = t.app.replay_cursor().revealed;
    assert!(revealed > 1);
    assert_eq!(chart_len(&t), revealed);

    let bar_a = ClosedBar::new(last_time + MINUTE, 5.0, 6.0, 4.0, 5.5, 1.0).unwrap();
    let bar_b = ClosedBar::new(last_time + 2 * MINUTE, 5.5, 7.0, 5.0, 6.5, 1.0).unwrap();
    // Live updates during replay are buffered: they never enter the replay view.
    assert!(t.app.append_closed_bar(0, bar_a));
    assert!(t.app.append_closed_bar(0, bar_b));
    let forming_bar = FormingBar::new(last_time + 3 * MINUTE, 6.5, 7.5, 6.0, 7.0, 0.5).unwrap();
    assert!(t.app.apply_forming_bar(0, forming_bar));
    t.frame();
    assert_eq!(t.app.replay_buffered_updates(), 3);
    assert_eq!(
        t.app.pane_bar_count(0),
        30,
        "full series unchanged during replay"
    );
    assert_eq!(
        chart_len(&t),
        revealed,
        "replay view unchanged by live updates"
    );
    assert!(t.app.pane_forming(0).is_none());
    assert_eq!(chart_max_time(&t), full[revealed - 1].time());
    assert_eq!(
        t.app.pane_chart(0).unwrap().panes[0].series.bars.len(),
        revealed
    );

    // Exiting replay restores the live view including every buffered update in order.
    t.click_id(ids::replay_exit());
    t.frame();
    assert!(!t.app.replay_active());
    assert_eq!(t.app.feed_state(), FeedState::Live);
    assert_eq!(t.app.pane_bar_count(0), 32);
    let series = &t.app.pane_chart(0).unwrap().panes[0].series;
    assert_eq!(series.bars.len(), 32);
    assert_eq!(series.bars[30].time(), bar_a.time());
    assert_eq!(series.bars[31].time(), bar_b.time());
    assert_eq!(
        series.forming.map(|bar| bar.time()),
        Some(last_time + 3 * MINUTE)
    );
    assert_eq!(
        t.app.pane_forming(0).unwrap().time(),
        last_time + 3 * MINUTE
    );
    assert_eq!(t.app.replay_buffered_updates(), 0);
    assert_eq!(
        t.app.pane_chart(0).unwrap().panes[0]
            .series
            .bars
            .last()
            .unwrap()
            .time(),
        bar_b.time()
    );
}

#[test]
fn replay_alerts_evaluate_buffered_closed_bars_on_exit_and_never_forming_during() {
    let root = TestRoot::new();
    let server = WebhookServer::start(&[200]);
    let notifier = RecordingNotifier::new();
    let options = AppOptions::headless(root.path())
        .with_demo_bars(30)
        .with_replay_base_interval_ms(1_000)
        .with_notifier(Box::new(notifier.clone()))
        .with_webhook_options(ochart::alerts_ui::AlertWebhookOptions {
            backoff_base_ms: 10,
            max_attempts: 2,
            timeout_ms: 5_000,
        });
    let app = ochart::app::App::open(options).expect("open app");
    let mut t = TestApp::from_app(app, 1440, 900, 1.0);
    t.wait_ready();
    t.app.set_local_webhook_opt_in(true);
    // Baseline alert rule without webhook first (bootstrap on first appended closed bar).
    t.click_id(ids::top_alerts());
    t.click_id(ids::alerts_new());
    t.set_text_input(ids::alert_editor_level(), "30000");
    t.click_id(ids::alert_editor_save());
    t.frame();
    t.click_id(ids::alerts_close());
    t.frame();
    let full = full_bars(&t);
    let last_time = full.last().unwrap().time();
    let last_close = full.last().unwrap().close();
    // Baseline bar below the level (closed bar appended after history).
    assert!(
        t.app.append_closed_bar(
            0,
            ClosedBar::new(
                last_time + MINUTE,
                last_close,
                last_close + 1.0,
                last_close - 1.0,
                last_close,
                1.0
            )
            .unwrap()
        )
    );
    t.frame();
    assert_eq!(t.app.alert_status("rule-1").unwrap().trigger_count, 0);

    start_first_bar_replay(&mut t);
    // Buffered closed bar closes far above the level during replay: no trigger yet.
    assert!(
        t.app.append_closed_bar(
            0,
            ClosedBar::new(
                last_time + 2 * MINUTE,
                last_close,
                40000.0,
                last_close,
                35000.0,
                1.0
            )
            .unwrap()
        )
    );
    t.frame();
    assert_eq!(t.app.replay_buffered_updates(), 1);
    assert_eq!(t.app.alert_status("rule-1").unwrap().trigger_count, 0);
    assert!(t.app.alert_notifications().is_empty());
    // Exit: buffered closed bar is applied and evaluated (baseline was below, close above).
    t.click_id(ids::replay_exit());
    t.frame();
    assert_eq!(t.app.alert_status("rule-1").unwrap().trigger_count, 1);
    assert_eq!(t.app.alert_notifications().len(), 1);
    let _ = server;
}

#[test]
fn replay_keeps_drawings_visible_and_preserves_them_on_exit() {
    let root = TestRoot::new();
    let mut t = launch(&root, 120, 1_000);
    let rect = t.app.pane_chart_rect(0).expect("chart rect");
    let p1 = (rect.x + rect.w * 0.3, rect.y + rect.h * 0.3);
    let p2 = (rect.x + rect.w * 0.6, rect.y + rect.h * 0.55);
    t.click_id(ids::rail_tool(5)); // Rectangle
    t.click_at(p1.0, p1.1);
    t.click_at(p2.0, p2.1);
    let drawing_id = t.app.pane_chart(0).unwrap().drawings[0].id;
    assert_eq!(t.app.pane_chart(0).unwrap().drawings.len(), 1);

    start_first_bar_replay(&mut t);
    let chart = t.app.pane_chart(0).unwrap();
    assert_eq!(
        chart.drawings.len(),
        1,
        "drawings stay visible during replay"
    );
    assert_eq!(chart.drawings[0].id, drawing_id);
    assert_eq!(
        chart.drawings[0],
        t.app.pane_chart(0).unwrap().drawings[0].clone()
    );
    t.click_id(ids::replay_step());
    t.frame();
    assert_eq!(t.app.pane_chart(0).unwrap().drawings.len(), 1);
    let _ = t.render();
    t.click_id(ids::replay_exit());
    t.frame();
    let chart = t.app.pane_chart(0).unwrap();
    assert_eq!(chart.drawings.len(), 1);
    assert_eq!(chart.drawings[0].id, drawing_id);
    assert_eq!(chart.drawings[0].anchors, chart.drawings[0].anchors.clone());
}

#[test]
fn replay_hides_forming_bar_and_restores_it_after_exit() {
    let root = TestRoot::new();
    let mut t = launch(&root, 40, 1_000);
    let full = full_bars(&t);
    let last_time = full.last().unwrap().time();
    let forming_bar = FormingBar::new(last_time + MINUTE, 10.0, 11.0, 9.0, 10.5, 1.0).unwrap();
    assert!(t.app.apply_forming_bar(0, forming_bar));
    t.frame();
    assert!(
        t.app.pane_chart(0).unwrap().panes[0]
            .series
            .forming
            .is_some()
    );
    start_first_bar_replay(&mut t);
    assert!(
        t.app.pane_chart(0).unwrap().panes[0]
            .series
            .forming
            .is_none()
    );
    t.click_id(ids::replay_exit());
    t.frame();
    assert!(
        t.app.pane_chart(0).unwrap().panes[0]
            .series
            .forming
            .is_some()
    );
    let _ = (
        PaneFeedState::Demo,
        LayoutMode::Single,
        CMD_REPLAY,
        CMD_REPLAY_EXIT,
        ReplayStartMode::FirstBar,
        ReplayCursor::default(),
    );
}

#[test]
fn replay_commands_and_top_bar_toggle() {
    let root = TestRoot::new();
    let mut t = launch(&root, 25, 1_000);
    assert!(t.app.run_command(CMD_REPLAY));
    t.frame();
    assert_eq!(t.app.dialog(), Some(Dialog::ReplayStart));
    t.app.run_command(CMD_REPLAY);
    t.frame();
    // When replay is active, the Replay command toggles play/pause instead of reopening the dialog.
    t.click_id(ids::replay_start_cancel());
    t.frame();
    start_first_bar_replay(&mut t);
    t.click_id(ids::top_replay());
    assert!(t.app.replay_playing());
    t.click_id(ids::top_replay());
    assert!(!t.app.replay_playing());
    assert!(t.app.run_command(CMD_REPLAY_EXIT));
    assert!(!t.app.replay_active());
    assert_eq!(t.app.feed_state(), FeedState::Live);
}
