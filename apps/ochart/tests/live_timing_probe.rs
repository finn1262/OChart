//! Repeatable live-latency timing probes (issue #71).
//!
//! These tests are `#[ignore]`d because they are timing measurements, not deterministic
//! pass/fail tests. Run them in release mode for meaningful numbers:
//!
//! `cargo test --release -p ochart --test live_timing_probe -- --ignored --nocapture`
//!
//! Every probe prints machine-readable `OCHART_LIVE_PROBE ...` lines with p50/p95/max.
//! The probes use only public app APIs, mock HTTP + WebSocket servers on 127.0.0.1 and
//! synthetic data.

mod common;

use std::sync::Arc;
use std::time::{Duration, Instant};

use common::mocks::{MockWsServer, RangeHistoryServer, WsStep, binance_ws_kline};
use common::{START_TIME_MS, TestApp, TestRoot};
use ochart::app::App;
use ochart::commands::study_add_command;
use ochart::live_feed::{AdapterProvider, LIVE_INITIAL_HISTORY_BARS, LiveFeedOptions};
use ochart::state::{AppOptions, PaneFeedState, PaneLoadState};
use ochart::studies::StudyStatus;
use ochart_adapters::{BinanceAdapter, VenueAdapter};
use ochart_core::{ClosedBar, FormingBar};
use ochart_platform::{InputEvent, Modifiers, MouseButton};
use ochart_render::{DisplayItem, Renderer, rasterize};
use ochart_text::BitmapTextRasterizer;
use ochart_ui::text_bridge::{BorrowedTextRasterizer, RenderTextBridge};

const MINUTE: i64 = 60_000;

fn ms(duration: Duration) -> f64 {
    duration.as_secs_f64() * 1000.0
}

fn floor_minute(ms: i64) -> i64 {
    ms - ms.rem_euclid(MINUTE)
}

fn history_rows(base: i64, count: usize) -> Vec<(i64, f64, f64, f64, f64, f64)> {
    (0..count)
        .map(|index| {
            let close = 100.0 + index as f64;
            (
                base + index as i64 * MINUTE,
                close,
                close + 1.0,
                close - 1.0,
                close,
                10.0,
            )
        })
        .collect()
}

#[derive(Default)]
struct Samples(Vec<f64>);

impl Samples {
    fn push(&mut self, value: f64) {
        self.0.push(value);
    }

    fn summary(&self) -> String {
        let mut sorted = self.0.clone();
        sorted.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
        let n = sorted.len();
        if n == 0 {
            return String::from("n=0 p50=0 p95=0 max=0");
        }
        let pick = |p: f64| -> f64 {
            let rank = (p * n as f64).ceil() as usize;
            sorted[(rank.max(1) - 1).min(n - 1)]
        };
        let mean: f64 = sorted.iter().sum::<f64>() / n as f64;
        format!(
            "n={} p50={:.3} p95={:.3} max={:.3} mean={:.3}",
            n,
            pick(0.50),
            pick(0.95),
            sorted[n - 1],
            mean
        )
    }
}

struct MockProvider {
    rest: String,
    ws: String,
}

impl AdapterProvider for MockProvider {
    fn adapter(&self, venue: &str) -> Option<Arc<dyn VenueAdapter>> {
        if venue.eq_ignore_ascii_case("BINANCE") {
            BinanceAdapter::with_endpoints(&self.rest, &self.ws)
                .ok()
                .map(|adapter| Arc::new(adapter) as Arc<dyn VenueAdapter>)
        } else {
            None
        }
    }
}

fn provider(history: &RangeHistoryServer, ws: &MockWsServer) -> MockProvider {
    MockProvider {
        rest: history.base_url.clone(),
        ws: ws.url.clone(),
    }
}

fn live_options() -> LiveFeedOptions {
    LiveFeedOptions {
        stale_after_ms: 60_000,
        delayed_after_ms: 1_000_000_000_000,
        backoff_base_ms: 20,
        backoff_max_ms: 100,
        connect_timeout_ms: 2_000,
        keepalive_override_ms: None,
    }
}

fn launch_mock(root: &TestRoot, provider: MockProvider) -> TestApp {
    let app = App::open(
        AppOptions::headless(root.path())
            .with_demo_bars(8)
            .with_adapter_provider(Arc::new(provider))
            .with_live_feed_options(live_options()),
    )
    .expect("open app");
    let mut t = TestApp::from_app(app, 1440, 900, 1.0);
    t.wait_ready();
    t
}

fn wait_live_pane(t: &mut TestApp) {
    t.app.set_pane_venue("BINANCE");
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        t.frame();
        if t.app.pane_load_state(0) == Some(&PaneLoadState::Loaded)
            && t.app.pane_bar_count(0) == LIVE_INITIAL_HISTORY_BARS
            && t.app.pane_feed_state(0) == Some(&PaneFeedState::Live)
        {
            return;
        }
        assert!(
            Instant::now() < deadline,
            "live pane never became ready: load={:?} bars={} state={:?}",
            t.app.pane_load_state(0),
            t.app.pane_bar_count(0),
            t.app.pane_feed_state(0)
        );
        std::thread::sleep(Duration::from_millis(1));
    }
}

fn add_studies_and_wait(t: &mut TestApp, ids: &[&str]) {
    for id in ids {
        assert!(t.app.run_command(&study_add_command(id)), "add {id}");
    }
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        t.frame();
        let studies = t.app.pane_studies(0);
        if studies.len() == ids.len()
            && studies
                .iter()
                .all(|study| matches!(study.status, StudyStatus::Ready))
        {
            return;
        }
        assert!(
            Instant::now() < deadline,
            "studies never became ready: {:?}",
            studies
                .iter()
                .map(|study| (study.name.clone(), study.status.clone()))
                .collect::<Vec<_>>()
        );
        std::thread::sleep(Duration::from_millis(1));
    }
}

fn kline_requests(server: &RangeHistoryServer) -> usize {
    server
        .requests
        .lock()
        .expect("requests")
        .iter()
        .filter(|target| target.starts_with("/api/v3/klines"))
        .count()
}

/// Probe 1: mock WebSocket forming ticks -> app state -> display list -> CPU frame.
///
/// The mock server records each send instant immediately before writing the WebSocket text
/// frame. One frame is fully processed per loop iteration: `App::frame` (pump + UI + chart
/// display list), `Renderer::build_frame` and the CPU rasterizer, matching the headless
/// composition root. This measures venue-send-to-painted latency on loopback (no artificial
/// link latency) and the app/render cost split.
#[test]
#[ignore = "timing probe; run in release with --ignored --nocapture"]
fn probe_live_tick_latency() {
    const TICKS: usize = 80;
    const TICK_GAP_MS: u64 = 8;
    let root = TestRoot::new();
    let floor = floor_minute(START_TIME_MS);
    let start = floor - LIVE_INITIAL_HISTORY_BARS as i64 * MINUTE;
    let next_bar = floor;
    let rows = history_rows(start, LIVE_INITIAL_HISTORY_BARS);
    let mut script = vec![WsStep::Sleep(900)];
    for i in 0..TICKS {
        let close = 210.0 + i as f64 * 0.25;
        script.push(WsStep::TextMarked {
            label: format!("t{i}"),
            text: binance_ws_kline(
                "BTCUSDT",
                "1m",
                next_bar,
                209.0,
                close + 0.5,
                208.0,
                close,
                10.0 + i as f64,
                false,
            ),
        });
        script.push(WsStep::Sleep(TICK_GAP_MS));
    }
    script.push(WsStep::Sleep(20_000));
    let server = RangeHistoryServer::start(rows, 0);
    let ws = MockWsServer::start(vec![script]);
    let mut t = launch_mock(&root, provider(&server, &ws));
    wait_live_pane(&mut t);

    let mut text = BitmapTextRasterizer::new();
    let mut renderer = Renderer::new();
    let mut app_ms = Samples::default();
    let mut build_ms = Samples::default();
    let mut send_to_state_ms = Samples::default();
    let mut send_to_draw_ms = Samples::default();
    let mut network_ms = Samples::default();
    let mut processing_ms = Samples::default();
    let mut receipt_to_state_ms = Samples::default();
    let mut receipt_to_draw_ms = Samples::default();
    let mut text_hits = 0usize;
    let mut text_missing = 0usize;
    let mut last_idx: i64 = -1;
    let mut next_sample: usize = 0;
    let mut last_draw = None;
    let mut last_size = (1u32, 1u32);
    let _ = t.app.take_live_latency_samples();
    let deadline = Instant::now() + Duration::from_secs(20);
    while last_idx + 1 < TICKS as i64 && Instant::now() < deadline {
        let frame_start = Instant::now();
        let out = t.app.frame(&[], t.time_ms, &mut text);
        let frame_end = Instant::now();
        let width = out.size.0.max(1);
        let height = out.size.1.max(1);
        let draw = {
            let mut bridge = RenderTextBridge::new(BorrowedTextRasterizer::new(&mut text));
            renderer.build_frame(&out.display_list, width, height, out.clear, &mut bridge)
        };
        let build_end = Instant::now();
        app_ms.push(ms(frame_end.duration_since(frame_start)));
        build_ms.push(ms(build_end.duration_since(frame_end)));
        let marks = ws.marks.lock().expect("marks").clone();
        for sample in t.app.take_live_latency_samples() {
            assert_eq!(sample.updates, 1, "each mock text frame carries one update");
            let label = format!("t{next_sample}");
            if let Some((_, sent)) = marks.iter().find(|(name, _)| *name == label) {
                network_ms.push(ms(sample.received_at.duration_since(*sent)));
                processing_ms.push(ms(sample.applied_at.duration_since(sample.received_at)));
                receipt_to_state_ms.push(ms(frame_end.duration_since(sample.received_at)));
                receipt_to_draw_ms.push(ms(build_end.duration_since(sample.received_at)));
            }
            next_sample += 1;
        }
        if let Some(forming) = t.app.pane_forming(0) {
            let close = forming.close();
            let idx = ((close - 210.0) / 0.25).round() as i64;
            if idx > last_idx {
                let price_text = format!("{close:.2}");
                let has_text = out.display_list.items.iter().any(|item| {
                    matches!(item, DisplayItem::Text { text, .. } if text.contains(&price_text))
                });
                if has_text {
                    text_hits += 1;
                } else {
                    text_missing += 1;
                }
                for k in (last_idx + 1)..=idx {
                    if let Some((_, sent)) =
                        marks.iter().find(|(label, _)| *label == format!("t{k}"))
                    {
                        send_to_state_ms.push(ms(frame_end.duration_since(*sent)));
                        send_to_draw_ms.push(ms(build_end.duration_since(*sent)));
                    }
                }
                last_idx = idx;
                last_size = (width, height);
                last_draw = Some(draw);
            }
        }
    }
    assert_eq!(last_idx + 1, TICKS as i64, "all ticks were observed");
    assert_eq!(
        next_sample, TICKS,
        "one receipt -> apply latency sample per tick"
    );
    assert_eq!(
        text_missing, 0,
        "every painted price tag was in the display list"
    );
    // CPU reference rasterization cost of the final frame (the windowed app rasterizes text on
    // the GPU / DirectWrite and presents through Direct3D 11; the CPU rasterizer is the
    // headless golden/reference path). Measured separately so it does not pace the frame loop.
    let draw = last_draw.expect("final frame draw");
    let (width, height) = last_size;
    let mut raster_ms = Samples::default();
    let mut lit_pixels = 0usize;
    for _ in 0..5 {
        let started = Instant::now();
        let image = rasterize(&draw, width, height);
        raster_ms.push(ms(started.elapsed()));
        lit_pixels = image
            .pixels
            .as_chunks::<4>()
            .0
            .iter()
            .filter(|pixel| pixel[0] != 0 || pixel[1] != 0 || pixel[2] != 0)
            .count();
    }
    println!(
        "OCHART_LIVE_PROBE tick_latency bars={} ticks={} display_list_price_text_hits={} missing={} cpu_reference_lit_pixels={}",
        LIVE_INITIAL_HISTORY_BARS, TICKS, text_hits, text_missing, lit_pixels
    );
    println!(
        "OCHART_LIVE_PROBE tick_latency network_send_to_receipt_ms {}",
        network_ms.summary()
    );
    println!(
        "OCHART_LIVE_PROBE tick_latency processing_receipt_to_apply_ms {}",
        processing_ms.summary()
    );
    println!(
        "OCHART_LIVE_PROBE tick_latency receipt_to_state_frame_ms {}",
        receipt_to_state_ms.summary()
    );
    println!(
        "OCHART_LIVE_PROBE tick_latency receipt_to_draw_frame_ms {}",
        receipt_to_draw_ms.summary()
    );
    println!(
        "OCHART_LIVE_PROBE tick_latency send_to_state_ms {}",
        send_to_state_ms.summary()
    );
    println!(
        "OCHART_LIVE_PROBE tick_latency send_to_draw_frame_ms {}",
        send_to_draw_ms.summary()
    );
    println!(
        "OCHART_LIVE_PROBE tick_latency frame_app_ms {}",
        app_ms.summary()
    );
    println!(
        "OCHART_LIVE_PROBE tick_latency frame_build_ms {}",
        build_ms.summary()
    );
    println!(
        "OCHART_LIVE_PROBE tick_latency cpu_reference_raster_ms {}",
        raster_ms.summary()
    );
}

/// Probe 2: cost of one forming update and one closed-bar append at 299 and 20,000 bars with
/// three overlay studies attached (demo pane, public injected-feed APIs that share the live
/// update implementation).
#[test]
#[ignore = "timing probe; run in release with --ignored --nocapture"]
fn probe_update_cost_scaling() {
    for bars in [299usize, 20_000] {
        let root = TestRoot::new();
        let mut t = TestApp::launch(&root, bars);
        add_studies_and_wait(&mut t, &["sma", "ema", "bollinger"]);
        t.frame();
        let last = t.app.pane_chart(0).expect("chart").panes[0]
            .series
            .bars
            .last()
            .copied()
            .expect("last bar");
        let mut forming_ms = Samples::default();
        for i in 0..60 {
            let close = last.close() + 0.1 * (i + 1) as f64;
            let bar = FormingBar::new(
                last.time() + MINUTE,
                close,
                close + 1.0,
                close - 1.0,
                close,
                5.0,
            )
            .expect("forming");
            let started = Instant::now();
            assert!(t.app.apply_forming_bar(0, bar));
            let elapsed = started.elapsed();
            if i >= 10 {
                forming_ms.push(ms(elapsed));
            }
        }
        let mut closed_ms = Samples::default();
        let mut close = last.close();
        for i in 0..50 {
            let time = last.time() + (i as i64 + 1) * MINUTE;
            close += 0.5;
            let bar = ClosedBar::new(time, close - 0.5, close + 1.0, close - 1.0, close, 10.0)
                .expect("closed");
            let started = Instant::now();
            assert!(t.app.append_closed_bar(0, bar));
            closed_ms.push(ms(started.elapsed()));
        }
        println!(
            "OCHART_LIVE_PROBE update_cost bars={bars} studies=3 forming_ms {}",
            forming_ms.summary()
        );
        println!(
            "OCHART_LIVE_PROBE update_cost bars={bars} studies=3 closed_ms {}",
            closed_ms.summary()
        );
    }
}

/// Probe 3: a burst of 20 closed bars + 10 forming ticks sent back-to-back by the mock venue,
/// queued while the app renders no frame, then applied by a single `App::frame` call.
#[test]
#[ignore = "timing probe; run in release with --ignored --nocapture"]
fn probe_live_burst() {
    const CLOSED: usize = 20;
    const FORMING: usize = 10;
    let root = TestRoot::new();
    let floor = floor_minute(START_TIME_MS);
    let start = floor - LIVE_INITIAL_HISTORY_BARS as i64 * MINUTE;
    let next_bar = floor;
    let rows = history_rows(start, LIVE_INITIAL_HISTORY_BARS);
    let mut script = vec![WsStep::Sleep(1500)];
    for k in 0..CLOSED {
        let close = 220.0 + k as f64 * 0.25;
        script.push(WsStep::Text(binance_ws_kline(
            "BTCUSDT",
            "1m",
            next_bar + k as i64 * MINUTE,
            close - 0.5,
            close + 0.5,
            close - 1.0,
            close,
            10.0 + k as f64,
            true,
        )));
    }
    let forming_time = next_bar + CLOSED as i64 * MINUTE;
    for j in 0..FORMING {
        let close = 240.0 + j as f64 * 0.25;
        script.push(WsStep::Text(binance_ws_kline(
            "BTCUSDT",
            "1m",
            forming_time,
            239.0,
            close + 0.5,
            238.0,
            close,
            30.0 + j as f64,
            false,
        )));
    }
    script.push(WsStep::Mark(String::from("burst_done")));
    script.push(WsStep::Sleep(20_000));
    let server = RangeHistoryServer::start(rows, 0);
    let ws = MockWsServer::start(vec![script]);
    let mut t = launch_mock(&root, provider(&server, &ws));
    wait_live_pane(&mut t);
    add_studies_and_wait(&mut t, &["sma"]);
    t.frame();
    let requests_before = kline_requests(&server);
    let queued_before = t.app.queued_live_updates();
    let stats_before = t.app.live_update_stats();
    let _ = t.app.take_live_latency_samples();
    // Wait until every WebSocket message of the burst is queued by the socket worker without
    // pumping a frame, so the next App::frame applies the whole burst as one coalesced batch.
    let deadline = Instant::now() + Duration::from_secs(10);
    while t.app.queued_live_updates() < queued_before + (CLOSED + FORMING) as u64 {
        assert!(
            Instant::now() < deadline,
            "burst was never queued: queued={}",
            t.app.queued_live_updates()
        );
        std::thread::sleep(Duration::from_millis(1));
    }
    let mut text = BitmapTextRasterizer::new();
    let mut renderer = Renderer::new();
    let before_bars = t.app.pane_bar_count(0);
    let frame_start = Instant::now();
    let out = t.app.frame(&[], t.time_ms, &mut text);
    let frame_end = Instant::now();
    let _draw = {
        let mut bridge = RenderTextBridge::new(BorrowedTextRasterizer::new(&mut text));
        renderer.build_frame(
            &out.display_list,
            out.size.0.max(1),
            out.size.1.max(1),
            out.clear,
            &mut bridge,
        )
    };
    let build_end = Instant::now();
    let after_bars = t.app.pane_bar_count(0);
    let forming_close = t.app.pane_forming(0).map(|bar| bar.close());
    assert_eq!(
        after_bars,
        before_bars + CLOSED,
        "all closed bars applied in the burst frame"
    );
    assert_eq!(
        forming_close,
        Some(240.0 + (FORMING - 1) as f64 * 0.25),
        "latest forming tick wins"
    );
    let stats = t.app.live_update_stats();
    let delta_batches = stats.batches - stats_before.batches;
    let delta_updates = stats.updates - stats_before.updates;
    let delta_chart = stats.chart_commits - stats_before.chart_commits;
    let delta_study = stats.study_submits - stats_before.study_submits;
    assert_eq!(delta_batches, 1, "one coalesced batch");
    assert_eq!(delta_updates, (CLOSED + FORMING) as u64);
    assert_eq!(delta_chart, 1, "one chart commit");
    assert_eq!(delta_study, 1, "one study submission");
    let samples = t.app.take_live_latency_samples();
    let receipt_to_apply_ms = if let Some(first) = samples.first() {
        let earliest = samples
            .iter()
            .map(|sample| sample.received_at)
            .min()
            .expect("earliest receipt");
        ms(first.applied_at.duration_since(earliest))
    } else {
        0.0
    };
    println!(
        "OCHART_LIVE_PROBE burst closed={CLOSED} forming={FORMING} bars_before={before_bars} bars_after={after_bars} burst_frame_app_ms={:.3} burst_frame_build_ms={:.3} batch_updates={delta_updates} batches={delta_batches} chart_commits={delta_chart} study_submits={delta_study} samples={} receipt_to_apply_ms={receipt_to_apply_ms:.3} kline_rest_requests={}",
        ms(frame_end.duration_since(frame_start)),
        ms(build_end.duration_since(frame_end)),
        samples.len(),
        kline_requests(&server).saturating_sub(requests_before),
    );
    // Pump frames until the study recomputed from the coalesced closed bars.
    let deadline = Instant::now() + Duration::from_secs(10);
    let mut settled_frames = 0usize;
    loop {
        t.frame();
        settled_frames += 1;
        if t.app.pane_studies(0)[0].status == StudyStatus::Ready
            && t.app.pane_studies(0)[0].plots[0].values().len() == after_bars
        {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "post-burst study never became ready: {:?}",
            t.app.pane_studies(0)[0].status
        );
        std::thread::sleep(Duration::from_millis(1));
    }
    println!(
        "OCHART_LIVE_PROBE burst post_burst_study_ready=true settled_frames={settled_frames} study_values={}",
        t.app.pane_studies(0)[0].plots[0].values().len()
    );
}

/// Probe 4: repeated pan/zoom drags while the mock venue streams 12 minutes of 10 ticks each
/// plus a closed bar at every minute rollover, with three overlay studies attached.
#[test]
#[ignore = "timing probe; run in release with --ignored --nocapture"]
fn probe_streaming_pan() {
    const MINUTES: usize = 12;
    const TICKS_PER_MINUTE: usize = 10;
    let root = TestRoot::new();
    let floor = floor_minute(START_TIME_MS);
    let start = floor - LIVE_INITIAL_HISTORY_BARS as i64 * MINUTE;
    let next_bar = floor;
    let rows = history_rows(start, LIVE_INITIAL_HISTORY_BARS);
    let mut script = vec![WsStep::Sleep(1200)];
    let mut sequence = 0usize;
    for minute in 0..MINUTES {
        let bar_time = next_bar + minute as i64 * MINUTE;
        let mut close = 300.0;
        for _ in 0..TICKS_PER_MINUTE {
            sequence += 1;
            close = 300.0 + sequence as f64 * 0.25;
            script.push(WsStep::Text(binance_ws_kline(
                "BTCUSDT",
                "1m",
                bar_time,
                299.0,
                close + 0.5,
                298.0,
                close,
                5.0,
                false,
            )));
            script.push(WsStep::Sleep(8));
        }
        script.push(WsStep::Text(binance_ws_kline(
            "BTCUSDT",
            "1m",
            bar_time,
            299.0,
            close + 0.5,
            298.0,
            close,
            9.0,
            true,
        )));
    }
    let final_time = next_bar + MINUTES as i64 * MINUTE;
    script.push(WsStep::Text(binance_ws_kline(
        "BTCUSDT", "1m", final_time, 299.0, 310.0, 298.0, 305.0, 2.0, false,
    )));
    script.push(WsStep::Sleep(20_000));
    let server = RangeHistoryServer::start(rows, 0);
    let ws = MockWsServer::start(vec![script]);
    let mut t = launch_mock(&root, provider(&server, &ws));
    wait_live_pane(&mut t);
    add_studies_and_wait(&mut t, &["sma", "ema", "bollinger"]);
    t.frame();

    let mut text = BitmapTextRasterizer::new();
    let mut renderer = Renderer::new();
    let mut app_ms = Samples::default();
    let mut build_ms = Samples::default();
    let (cx, cy) = t
        .app
        .pane_chart_rect(0)
        .map(|rect| (rect.x + rect.w * 0.5, rect.y + rect.h * 0.5))
        .unwrap_or((720.0, 450.0));
    let stats_before = t.app.live_update_stats();
    let mut frames = 0usize;
    let deadline = Instant::now() + Duration::from_secs(25);
    loop {
        let phase = frames % 40;
        let delta_y = if phase < 20 { 45.0 } else { -45.0 };
        let dx = if (frames / 10).is_multiple_of(2) {
            8.0
        } else {
            -8.0
        };
        let events = vec![
            InputEvent::MouseMove { x: cx, y: cy },
            InputEvent::Wheel {
                x: cx,
                y: cy,
                delta_x: 0.0,
                delta_y,
                modifiers: Modifiers::NONE,
            },
            InputEvent::MouseDown {
                button: MouseButton::Left,
                x: cx,
                y: cy,
                modifiers: Modifiers::NONE,
            },
            InputEvent::MouseMove { x: cx + dx, y: cy },
            InputEvent::MouseUp {
                button: MouseButton::Left,
                x: cx + dx,
                y: cy,
                modifiers: Modifiers::NONE,
            },
        ];
        let frame_start = Instant::now();
        let out = t.app.frame(&events, t.time_ms, &mut text);
        let frame_end = Instant::now();
        let _draw = {
            let mut bridge = RenderTextBridge::new(BorrowedTextRasterizer::new(&mut text));
            renderer.build_frame(
                &out.display_list,
                out.size.0.max(1),
                out.size.1.max(1),
                out.clear,
                &mut bridge,
            )
        };
        let build_end = Instant::now();
        app_ms.push(ms(frame_end.duration_since(frame_start)));
        build_ms.push(ms(build_end.duration_since(frame_end)));
        frames += 1;
        let bars = t.app.pane_bar_count(0);
        let forming_close = t.app.pane_forming(0).map(|bar| bar.close());
        if bars == LIVE_INITIAL_HISTORY_BARS + MINUTES && forming_close == Some(305.0) {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "stream never completed: bars={bars} forming={forming_close:?}"
        );
    }
    // Let a few more frames settle outstanding study jobs.
    for _ in 0..10 {
        let out = t.app.frame(&[], t.time_ms, &mut text);
        let _ = renderer.build_frame(
            &out.display_list,
            out.size.0.max(1),
            out.size.1.max(1),
            out.clear,
            &mut RenderTextBridge::new(BorrowedTextRasterizer::new(&mut text)),
        );
    }
    let stats = t.app.live_update_stats();
    println!(
        "OCHART_LIVE_PROBE streaming_pan frames={frames} bars={} studies=3 updates={} batches={} closed={} chart_commits={} study_submits={} frame_app_ms={} frame_build_ms={}",
        t.app.pane_bar_count(0),
        stats.updates - stats_before.updates,
        stats.batches - stats_before.batches,
        stats.closed_bars - stats_before.closed_bars,
        stats.chart_commits - stats_before.chart_commits,
        stats.study_submits - stats_before.study_submits,
        app_ms.summary(),
        build_ms.summary()
    );
}
