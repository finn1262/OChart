//! Display-list build performance checks for large series.
//!
//! The non-ignored test guards culling and degenerate-input safety. Run the ignored benchmarks in
//! release mode to record numbers:
//!
//! ```text
//! cargo test -p ochart-engine --release --test perf -- --ignored --nocapture
//! ```

mod common;

use std::time::{Duration, Instant};

use common::{MockTextRasterizer, golden_start_ms, sma, synthetic_bars};
use ochart_core::ClosedBar;
use ochart_engine::{
    Chart, PaneId, PaneModel, PlotKind, SeriesData, SeriesKind, StudyPlot, TimeScale,
};
use ochart_render::{Rect, Renderer};

const WIDTH: u32 = 1920;
const HEIGHT: u32 = 1080;

fn big_bars(count: usize) -> Vec<ClosedBar> {
    synthetic_bars(count, golden_start_ms(), 60_000, 100.0, 0.002)
}

fn build_100k_chart() -> Chart {
    let bars = big_bars(100_000);
    let closes: Vec<f64> = bars.iter().map(ClosedBar::close).collect();
    let theme = ochart_engine::ChartTheme::dark();
    let mut chart = Chart::new(
        Rect::new(0.0, 0.0, WIDTH as f32, HEIGHT as f32),
        SeriesData::new("DEMO:BTCUSD", SeriesKind::Candles, bars),
    );
    chart.panes[0].add_study(StudyPlot::overlay(
        "sma",
        "sma20",
        "SMA 20",
        PlotKind::Line,
        theme.series[1],
        sma(&closes, 20),
    ));
    chart.panes[0].add_study(StudyPlot::overlay(
        "sma",
        "sma50",
        "SMA 50",
        PlotKind::Line,
        theme.series[2],
        sma(&closes, 50),
    ));
    let band: Vec<f64> = closes
        .iter()
        .enumerate()
        .map(|(index, close)| close - 1.5 + (index as f64 * 0.01).sin())
        .collect();
    chart.panes[0].add_study(StudyPlot::overlay(
        "band",
        "band",
        "Band",
        PlotKind::Line,
        theme.series[3],
        band,
    ));
    chart.refresh_scales();
    chart
}

fn build_four_pane_chart() -> Chart {
    let theme = ochart_engine::ChartTheme::dark();
    let mut panes = Vec::new();
    for index in 0..4 {
        let bars = big_bars(10_000);
        let closes: Vec<f64> = bars.iter().map(ClosedBar::close).collect();
        let mut pane = PaneModel::new(
            PaneId(index + 1),
            format!("PANE {}", index + 1),
            SeriesData::new(
                format!("DEMO:P{}", index + 1),
                if index % 2 == 0 {
                    SeriesKind::Candles
                } else {
                    SeriesKind::Line
                },
                bars,
            ),
        );
        pane.add_study(StudyPlot::overlay(
            "sma",
            "sma20",
            "SMA 20",
            PlotKind::Line,
            theme.series[1],
            sma(&closes, 20),
        ));
        panes.push(pane);
    }
    let mut chart = Chart::with_panes(
        Rect::new(0.0, 0.0, WIDTH as f32, HEIGHT as f32),
        theme,
        panes,
    );
    let scale = TimeScale::with_bar_width(8.0);
    for pane in &mut chart.panes {
        pane.time_scale = scale;
    }
    chart.refresh_scales();
    chart
}

fn percentile(sorted: &[Duration], fraction: f64) -> Duration {
    if sorted.is_empty() {
        return Duration::ZERO;
    }
    let index = ((sorted.len() - 1) as f64 * fraction).round() as usize;
    sorted[index.min(sorted.len() - 1)]
}

fn report(label: &str, mut samples: Vec<Duration>, items: usize) {
    samples.sort();
    let p50 = percentile(&samples, 0.50).as_secs_f64() * 1000.0;
    let p95 = percentile(&samples, 0.95).as_secs_f64() * 1000.0;
    let p99 = percentile(&samples, 0.99).as_secs_f64() * 1000.0;
    let max = samples
        .last()
        .map(|value| value.as_secs_f64() * 1000.0)
        .unwrap_or(0.0);
    let mean = samples
        .iter()
        .map(|value| value.as_secs_f64() * 1000.0)
        .sum::<f64>()
        / samples.len().max(1) as f64;
    println!(
        "{label}: items={items} n={} mean={mean:.3} ms p50={p50:.3} ms p95={p95:.3} ms p99={p99:.3} ms max={max:.3} ms",
        samples.len()
    );
}

#[test]
fn display_list_builds_for_100k_bars_with_bounded_items() {
    let chart = build_100k_chart();
    let started = Instant::now();
    let list = chart.build_display_list();
    let elapsed = started.elapsed();
    assert!(
        elapsed < Duration::from_secs(10),
        "debug build took {elapsed:?}"
    );
    assert!(
        list.items.len() > 200,
        "expected visible content, got {} items",
        list.items.len()
    );
    assert!(
        list.items.len() < 8_000,
        "visible-range culling failed: {} items",
        list.items.len()
    );
    // Every drawing is clipped by visible ranges: the list must not contain ~100k bars.
    let hundred_k = chart.build_display_list();
    assert_eq!(list.items.len(), hundred_k.items.len());

    // Panning to the oldest bars still builds a bounded list.
    let mut panned = build_100k_chart();
    assert!(panned.pan_by_bars(-1_000_000.0));
    let panned_list = panned.build_display_list();
    assert!(panned_list.items.len() > 100 && panned_list.items.len() < 8_000);

    // Maximum zoom-out (0.5 px bars) reveals thousands of bars but stays bounded and safe.
    let mut zoomed_out = build_100k_chart();
    zoomed_out.panes[0].time_scale.bar_width = TimeScale::MIN_BAR_WIDTH;
    let zoomed_list = zoomed_out.build_display_list();
    assert!(
        zoomed_list.items.len() < 80_000,
        "{} items",
        zoomed_list.items.len()
    );
}

#[test]
fn four_pane_layout_and_build_are_bounded() {
    let mut chart = build_four_pane_chart();
    let layout = chart.layout();
    assert_eq!(layout.plots.len(), 4);
    assert_eq!(layout.splitters.len(), 3);
    let list = chart.build_display_list();
    assert!(
        list.items.len() > 400 && list.items.len() < 40_000,
        "{} items",
        list.items.len()
    );
    assert!(chart.pan_by_bars(-25.0));
    let _ = chart.build_display_list();
}

#[test]
#[ignore = "benchmark: run with --release --ignored --nocapture"]
fn bench_100k_bars_display_list() {
    let chart = build_100k_chart();
    let _ = chart.build_display_list();
    let mut samples = Vec::new();
    let mut items = 0usize;
    for _ in 0..40 {
        let started = Instant::now();
        let list = chart.build_display_list();
        samples.push(started.elapsed());
        items = list.items.len();
    }
    report(
        "100k-bar single pane (1920x1080, 3 overlays) build_display_list",
        samples,
        items,
    );

    let four = build_four_pane_chart();
    let _ = four.build_display_list();
    let mut samples = Vec::new();
    let mut items = 0usize;
    for _ in 0..40 {
        let started = Instant::now();
        let list = four.build_display_list();
        samples.push(started.elapsed());
        items = list.items.len();
    }
    report(
        "4 panes x 10k bars (1920x1080, 1 overlay each) build_display_list",
        samples,
        items,
    );

    let zoomed = {
        let mut chart = build_100k_chart();
        chart.panes[0].time_scale.bar_width = TimeScale::MIN_BAR_WIDTH;
        chart
    };
    let _ = zoomed.build_display_list();
    let mut samples = Vec::new();
    let mut items = 0usize;
    for _ in 0..20 {
        let started = Instant::now();
        let list = zoomed.build_display_list();
        samples.push(started.elapsed());
        items = list.items.len();
    }
    report(
        "100k-bar max zoom-out (0.5 px bars) build_display_list",
        samples,
        items,
    );
}

#[test]
#[ignore = "benchmark: run with --release --ignored --nocapture"]
fn bench_100k_bars_frame_build_and_cpu_rasterize() {
    let chart = build_100k_chart();
    let list = chart.build_display_list();
    let mut renderer = Renderer::new();
    let mut text = MockTextRasterizer::new(2);
    let mut frame_samples = Vec::new();
    for _ in 0..12 {
        let started = Instant::now();
        let frame = renderer.build_frame(&list, WIDTH, HEIGHT, chart.theme.background, &mut text);
        frame_samples.push(started.elapsed());
        std::hint::black_box(frame.batches.len());
    }
    let frame = renderer.build_frame(&list, WIDTH, HEIGHT, chart.theme.background, &mut text);
    report(
        "100k-bar display list -> DrawFrame (Renderer::build_frame, 1920x1080)",
        frame_samples,
        frame.batches.len(),
    );
    let mut raster_samples = Vec::new();
    for _ in 0..8 {
        let started = Instant::now();
        let image = ochart_render::rasterize(&frame, WIDTH, HEIGHT);
        raster_samples.push(started.elapsed());
        std::hint::black_box(image.pixels.len());
    }
    report(
        "100k-bar DrawFrame -> RgbaImage (CPU reference rasterizer, 1920x1080)",
        raster_samples,
        0,
    );
}

fn build_10k_chart() -> Chart {
    let bars = big_bars(10_000);
    let closes: Vec<f64> = bars.iter().map(ClosedBar::close).collect();
    let theme = ochart_engine::ChartTheme::dark();
    let mut chart = Chart::new(
        Rect::new(0.0, 0.0, WIDTH as f32, HEIGHT as f32),
        SeriesData::new("DEMO:BTCUSD", SeriesKind::Candles, bars),
    );
    chart.panes[0].add_study(StudyPlot::overlay(
        "sma",
        "sma20",
        "SMA 20",
        PlotKind::Line,
        theme.series[1],
        sma(&closes, 20),
    ));
    chart.refresh_scales();
    chart
}

#[test]
#[ignore = "benchmark: run with --release --ignored --nocapture"]
fn bench_10k_bars_crosshair_movement() {
    use ochart_engine::InputModifiers;
    use ochart_render::Point;

    let mut chart = build_10k_chart();
    let plot = chart.plot_rect(0).expect("plot");
    let _ = chart.build_display_list();
    let mut full_samples = Vec::new();
    let mut items = 0usize;
    for step in 0..60usize {
        let x = plot.x + 60.0 + step as f32 * 4.0;
        let y = plot.y + plot.h * (0.3 + 0.4 * (step as f32 / 60.0).sin().abs());
        chart.pointer_move(Point::new(x, y), InputModifiers::NONE);
        let started = Instant::now();
        let list = chart.build_display_list();
        full_samples.push(started.elapsed());
        items = list.items.len();
    }
    report(
        "10k-bar crosshair move: full build_display_list",
        full_samples,
        items,
    );

    let mut cached_chart = build_10k_chart();
    let cached_plot = cached_chart.plot_rect(0).expect("plot");
    let _ = cached_chart.display_list_for_frame();
    let mut cached_samples = Vec::new();
    let mut cached_items = 0usize;
    for step in 0..60usize {
        let x = cached_plot.x + 60.0 + step as f32 * 4.0;
        let y = cached_plot.y + cached_plot.h * (0.3 + 0.4 * (step as f32 / 60.0).sin().abs());
        cached_chart.pointer_move(Point::new(x, y), InputModifiers::NONE);
        let started = Instant::now();
        let list = cached_chart.display_list_for_frame();
        cached_samples.push(started.elapsed());
        cached_items = list.items.len();
    }
    report(
        "10k-bar crosshair move: display_list_for_frame (cached base)",
        cached_samples,
        cached_items,
    );
}
