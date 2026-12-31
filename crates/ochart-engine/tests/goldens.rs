//! CPU golden snapshots for the chart engine.
//!
//! Each test renders a deterministic chart through `ochart_render::Renderer` and the CPU
//! reference rasterizer with a fixed 3x5 bitmap text rasterizer, then compares the RGBA pixels
//! against a checked-in PNG under `tests/goldens/`. Regenerate with:
//!
//! ```text
//! $env:UPDATE_GOLDENS = "1"; cargo test -p ochart-engine --test goldens
//! ```
//!
//! Inspect every regenerated PNG before committing it.

mod common;

use common::*;
use ochart_core::ClosedBar;
use ochart_engine::{
    Chart, ChartTheme, DataAnchor, DrawingStyle, DrawingTool, HistoryStart, InputModifiers,
    LineStyle, PaneId, PaneModel, PlotKind, SeriesData, SeriesKind, StudyPlot, ThemeKind,
    TimeScale,
};
use ochart_render::{Point, Rect};

const WIDTH: u32 = 600;
const HEIGHT: u32 = 380;
const AREA: Rect = Rect::new(0.0, 0.0, WIDTH as f32, HEIGHT as f32);

fn golden(name: &str, chart: &Chart) {
    let (items, image) = render_chart(chart, WIDTH, HEIGHT);
    assert_eq!(image.width, WIDTH, "{name}: width");
    assert_eq!(image.height, HEIGHT, "{name}: height");
    assert!(
        items > 10,
        "{name}: suspiciously small display list ({items} items)"
    );

    let directory = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("goldens");
    let path = directory.join(name);
    let update = std::env::var("UPDATE_GOLDENS").is_ok_and(|value| value == "1");
    if update {
        std::fs::create_dir_all(&directory).expect("create goldens directory");
        let png = image.encode_png();
        std::fs::write(&path, png).expect("write golden png");
    }
    let bytes = std::fs::read(&path).unwrap_or_else(|error| {
        panic!(
            "missing golden {}: {error}; regenerate with UPDATE_GOLDENS=1",
            path.display()
        )
    });
    let (width, height, expected) = decode_stored_png(&bytes);
    assert_eq!(
        (width, height),
        (WIDTH, HEIGHT),
        "{name}: golden dimensions"
    );
    if expected != image.pixels {
        let actual_path = std::env::temp_dir().join(format!("ochart-golden-actual-{name}"));
        let _ = image.save_png(&actual_path);
        let differing = expected
            .as_chunks::<4>()
            .0
            .iter()
            .zip(image.pixels.as_chunks::<4>().0.iter())
            .filter(|(left, right)| left != right)
            .count();
        panic!(
            "golden {name} differs in {differing} pixels ({items} display items); actual saved to {}",
            actual_path.display()
        );
    }
    // Every golden except the empty chart must have visible non-background content.
    let background = [
        chart.theme.background.r,
        chart.theme.background.g,
        chart.theme.background.b,
    ];
    let content_pixels = image
        .pixels
        .as_chunks::<4>()
        .0
        .iter()
        .filter(|pixel| [pixel[0], pixel[1], pixel[2]] != background)
        .count();
    if name == "empty_chart.png" {
        assert!(
            content_pixels < 80_000,
            "empty chart should stay mostly blank"
        );
    } else {
        assert!(
            content_pixels > 2_000,
            "{name}: only {content_pixels} non-background pixels"
        );
    }
}

#[test]
fn golden_candles_dark() {
    let chart = golden_candle_chart(ChartTheme::dark(), 6.0, true);
    golden("candles_dark.png", &chart);
}

#[test]
fn golden_candles_light_new_york_timezone() {
    let mut chart = golden_candle_chart(ChartTheme::light(), 6.0, true);
    assert!(chart.set_timezone("America/New_York"));
    let (_, image) = render_chart(&chart, WIDTH, HEIGHT);
    assert_eq!(image.width, WIDTH);
    golden("candles_light.png", &chart);
}

#[test]
fn golden_high_contrast_dark() {
    let chart = golden_candle_chart(ChartTheme::high_contrast_dark(), 6.0, true);
    golden("high_contrast_dark.png", &chart);
}

#[test]
fn golden_series_types_multipane() {
    let theme = ChartTheme::dark();
    let bars = golden_series();
    let ohlc = PaneModel::new(
        PaneId(1),
        "DEMO:OHLC",
        SeriesData::new("DEMO:OHLC", SeriesKind::Ohlc, bars.clone()),
    );
    let line = PaneModel::new(
        PaneId(2),
        "DEMO:LINE",
        SeriesData::new("DEMO:LINE", SeriesKind::Line, bars.clone()).with_color(theme.series[1]),
    );
    let area = PaneModel::new(
        PaneId(3),
        "DEMO:AREA",
        SeriesData::new("DEMO:AREA", SeriesKind::Area, bars).with_color(theme.series[2]),
    );
    let mut chart = Chart::with_panes(AREA, theme, vec![ohlc, line, area]);
    let scale = TimeScale::with_bar_width(6.0);
    for pane in &mut chart.panes {
        pane.time_scale = scale;
    }
    chart.refresh_scales();
    let layout = chart.layout();
    assert_eq!(layout.plots.len(), 3);
    assert_eq!(layout.splitters.len(), 2);
    golden("series_types.png", &chart);
}

#[test]
fn golden_studies_overlay_and_own_pane() {
    let bars = golden_series();
    let closes: Vec<f64> = bars.iter().map(ClosedBar::close).collect();
    let theme = ChartTheme::dark();
    let mut chart = Chart::new(
        AREA,
        SeriesData::new("DEMO:BTCUSD", SeriesKind::Candles, bars),
    );
    chart.panes[0].time_scale = TimeScale::with_bar_width(6.0);
    let rsi = oscillator(&closes);
    let signal: Vec<f64> = rsi
        .iter()
        .map(|value| value - 3.0 + (value * 0.11).sin() * 2.5)
        .collect();
    chart.panes[0].add_study(StudyPlot::overlay(
        "sma",
        "sma5",
        "SMA 5",
        PlotKind::Line,
        theme.series[1],
        sma(&closes, 5),
    ));
    chart.panes[0].add_study(StudyPlot::own_pane(
        "rsi",
        "rsi",
        "RSI",
        PlotKind::Line,
        theme.series[0],
        rsi,
    ));
    chart.panes[0].add_study(StudyPlot::own_pane(
        "rsi",
        "signal",
        "Signal",
        PlotKind::Line,
        theme.series[2],
        signal,
    ));
    chart.panes[0].add_study(StudyPlot::own_pane(
        "macd",
        "hist",
        "Histogram",
        PlotKind::Histogram,
        theme.series[3],
        momentum(&closes),
    ));
    chart.refresh_scales();
    let layout = chart.layout();
    assert_eq!(layout.plots[0].sub_plots.len(), 2);
    golden("studies_overlay_own_pane.png", &chart);
}

fn anchor(bars: &[ClosedBar], index: usize, price: f64) -> DataAnchor {
    DataAnchor::new(bars[index].time(), price)
}

#[test]
fn golden_drawings_all_eight_tools() {
    let bars = golden_series();
    let theme = ChartTheme::dark();
    let series =
        SeriesData::new("DEMO:BTCUSD", SeriesKind::Candles, bars.clone()).with_volume(false);
    let mut chart = Chart::new(AREA, series).with_theme(theme);
    chart.panes[0].time_scale = TimeScale::with_bar_width(6.0);
    chart.refresh_scales();

    chart
        .create_drawing(
            DrawingTool::Trendline,
            vec![anchor(&bars, 2, 97.5), anchor(&bars, 16, 101.5)],
        )
        .expect("trendline");
    chart
        .create_drawing(
            DrawingTool::Ray,
            vec![anchor(&bars, 20, 107.0), anchor(&bars, 30, 114.0)],
        )
        .expect("ray");
    chart
        .create_drawing(DrawingTool::HorizontalLine, vec![anchor(&bars, 0, 109.6)])
        .expect("horizontal");
    chart
        .create_drawing(DrawingTool::VerticalLine, vec![anchor(&bars, 70, 105.0)])
        .expect("vertical");
    chart
        .create_drawing(
            DrawingTool::Rectangle,
            vec![anchor(&bars, 52, 103.5), anchor(&bars, 68, 110.5)],
        )
        .expect("rectangle");
    let fibonacci = chart
        .create_drawing(
            DrawingTool::Fibonacci,
            vec![anchor(&bars, 34, 104.0), anchor(&bars, 46, 112.0)],
        )
        .expect("fibonacci");
    let text = chart
        .create_drawing(DrawingTool::Text, vec![anchor(&bars, 60, 101.5)])
        .expect("text");
    assert!(chart.set_drawing_text(text, "Accumulation"));
    chart
        .create_drawing(
            DrawingTool::Measure,
            vec![anchor(&bars, 6, 98.0), anchor(&bars, 20, 102.0)],
        )
        .expect("measure");
    chart.select_drawing(Some(fibonacci));
    assert_eq!(chart.drawings.len(), 8);
    golden("drawings_all_tools.png", &chart);
}

#[test]
fn golden_drawings_full_tool_set_with_styles() {
    let bars = golden_series();
    let theme = ChartTheme::dark();
    let series =
        SeriesData::new("DEMO:BTCUSD", SeriesKind::Candles, bars.clone()).with_volume(false);
    let mut chart = Chart::new(AREA, series).with_theme(theme);
    chart.panes[0].time_scale = TimeScale::with_bar_width(6.0);
    chart.refresh_scales();

    let circle = chart
        .create_drawing(
            DrawingTool::Circle,
            vec![anchor(&bars, 8, 99.5), anchor(&bars, 22, 104.5)],
        )
        .expect("circle");
    chart.set_drawing_style(
        circle,
        DrawingStyle::new()
            .with_color(ochart_render::Color::rgba(59, 130, 246, 255))
            .with_width(2.0)
            .with_line_style(LineStyle::Dotted)
            .with_fill_alpha(40),
    );
    let path = chart
        .create_drawing(
            DrawingTool::Path,
            vec![
                anchor(&bars, 4, 104.0),
                anchor(&bars, 10, 107.0),
                anchor(&bars, 16, 103.5),
                anchor(&bars, 22, 106.5),
            ],
        )
        .expect("path");
    chart.set_drawing_style(
        path,
        DrawingStyle::new()
            .with_color(ochart_render::Color::rgba(34, 197, 94, 255))
            .with_width(2.0)
            .with_line_style(LineStyle::Dashed)
            .with_stroke_alpha(200),
    );
    let brush = chart
        .create_drawing(
            DrawingTool::Brush,
            vec![
                anchor(&bars, 26, 100.8),
                anchor(&bars, 29, 101.6),
                anchor(&bars, 32, 100.7),
                anchor(&bars, 35, 101.8),
                anchor(&bars, 38, 100.5),
                anchor(&bars, 41, 101.4),
            ],
        )
        .expect("brush");
    chart.set_drawing_style(
        brush,
        DrawingStyle::new()
            .with_color(ochart_render::Color::rgba(249, 115, 22, 255))
            .with_width(3.0),
    );
    let trendline = chart
        .create_drawing(
            DrawingTool::Trendline,
            vec![anchor(&bars, 24, 108.0), anchor(&bars, 42, 110.0)],
        )
        .expect("trendline");
    chart.set_drawing_style(
        trendline,
        DrawingStyle::new()
            .with_color(ochart_render::Color::rgba(168, 85, 247, 255))
            .with_line_style(LineStyle::Dashed)
            .with_stroke_alpha(160),
    );
    let long = chart
        .create_drawing(
            DrawingTool::LongPosition,
            vec![anchor(&bars, 48, 102.0), anchor(&bars, 62, 105.0)],
        )
        .expect("long");
    chart.set_drawing_style(
        long,
        DrawingStyle::new()
            .with_color(ochart_render::Color::rgba(34, 197, 94, 255))
            .with_width(1.5),
    );
    let short = chart
        .create_drawing(
            DrawingTool::ShortPosition,
            vec![anchor(&bars, 48, 108.0), anchor(&bars, 62, 105.0)],
        )
        .expect("short");
    chart.set_drawing_style(
        short,
        DrawingStyle::new()
            .with_color(ochart_render::Color::rgba(239, 68, 68, 255))
            .with_width(1.5),
    );
    // Selecting the Brush shows only its first and last handles in the golden.
    chart.select_drawing(Some(brush));
    assert_eq!(chart.drawings.len(), 6);
    golden("drawings_full_tool_set.png", &chart);
}

#[test]
fn golden_drawing_edit_state_with_pending_preview() {
    let bars: Vec<ClosedBar> = golden_series().into_iter().take(60).collect();
    let theme = ChartTheme::dark();
    let series =
        SeriesData::new("DEMO:BTCUSD", SeriesKind::Candles, bars.clone()).with_volume(false);
    let mut chart = Chart::new(AREA, series).with_theme(theme);
    chart.panes[0].time_scale = TimeScale::with_bar_width(12.0);
    chart.panes[0].time_scale.right_offset = 3.0;
    chart.refresh_scales();

    let trendline = chart
        .create_drawing(
            DrawingTool::Trendline,
            vec![anchor(&bars, 42, 103.0), anchor(&bars, 57, 111.5)],
        )
        .expect("trendline");
    chart
        .create_drawing(
            DrawingTool::Measure,
            vec![anchor(&bars, 45, 104.5), anchor(&bars, 54, 113.0)],
        )
        .expect("measure");
    let label = chart
        .create_drawing(DrawingTool::Text, vec![anchor(&bars, 50, 102.0)])
        .expect("text");
    assert!(chart.set_drawing_text(label, "Breakout"));
    chart.select_drawing(Some(trendline));
    chart.set_drawing_tool(DrawingTool::Fibonacci);
    assert_eq!(
        chart.pointer_down(Point::new(150.0, 250.0), InputModifiers::NONE),
        None
    );
    assert_eq!(
        chart.pointer_move(Point::new(330.0, 130.0), InputModifiers::NONE),
        None
    );
    golden("drawing_edit_state.png", &chart);
}

#[test]
fn golden_crosshair_with_magnet() {
    let bars = golden_series();
    let closes: Vec<f64> = bars.iter().map(ClosedBar::close).collect();
    let series = SeriesData::new("DEMO:BTCUSD", SeriesKind::Candles, bars);
    let mut chart = Chart::new(AREA, series);
    chart.panes[0].time_scale = TimeScale::with_bar_width(6.0);
    chart.panes[0].add_study(StudyPlot::overlay(
        "sma",
        "sma5",
        "SMA 5",
        PlotKind::Line,
        chart.theme.series[1],
        sma(&closes, 5),
    ));
    chart.refresh_scales();
    chart.set_magnet(true);
    let tf = chart.transform(0).expect("transform");
    let bar = chart.panes[0].series.sample_at(42).expect("bar 42");
    let x = tf.index_to_x(42.0) + 1.5;
    let y = tf.price_to_y(bar.close) + 2.0;
    chart.pointer_move(Point::new(x, y), InputModifiers::NONE);
    let info = chart.crosshair_info().expect("crosshair");
    assert_eq!(info.bar_index, Some(42));
    assert!(info.snapped_to_ohlc);
    golden("crosshair.png", &chart);
}

#[test]
fn golden_own_pane_oscillators_light() {
    let bars = golden_series();
    let closes: Vec<f64> = bars.iter().map(ClosedBar::close).collect();
    let series = SeriesData::new("DEMO:LINE", SeriesKind::Line, bars);
    let mut chart = Chart::new(AREA, series).with_theme(ChartTheme::light());
    chart.panes[0].time_scale = TimeScale::with_bar_width(6.0);
    chart.panes[0].time_scale.right_offset = 4.0;
    let theme = chart.theme.clone();
    chart.panes[0].add_study(StudyPlot::overlay(
        "markers",
        "close-dots",
        "Closes",
        PlotKind::Dots,
        theme.series[4],
        closes.clone(),
    ));
    let rsi = oscillator(&closes);
    let signal: Vec<f64> = rsi.iter().map(|value| value - 2.0).collect();
    chart.panes[0].add_study(StudyPlot::own_pane(
        "rsi",
        "rsi",
        "RSI",
        PlotKind::Line,
        theme.series[0],
        rsi,
    ));
    chart.panes[0].add_study(StudyPlot::own_pane(
        "rsi",
        "signal",
        "Signal",
        PlotKind::Line,
        theme.series[1],
        signal,
    ));
    chart.panes[0].add_study(StudyPlot::own_pane(
        "macd",
        "hist",
        "Histogram",
        PlotKind::Histogram,
        theme.series[3],
        momentum(&closes),
    ));
    chart.refresh_scales();
    golden("own_pane_oscillators.png", &chart);
}

#[test]
fn golden_tick_history_start_marker() {
    // Irregular tick-bar times (uneven millisecond gaps) with a history-start marker.
    const BASE: i64 = 1_767_225_600_000;
    let offsets = [
        0i64, 1_000, 1_003, 1_100, 1_101, 5_000, 9_000, 9_100, 15_000, 20_000,
    ];
    let bars: Vec<ClosedBar> = offsets
        .iter()
        .enumerate()
        .map(|(index, offset)| {
            let open = 100.0 + index as f64 * 0.75;
            let close = if index % 2 == 0 {
                open + 0.5
            } else {
                open - 0.25
            };
            ClosedBar::new(
                BASE + offset,
                open,
                open.max(close) + 0.4,
                open.min(close) - 0.4,
                close,
                2.0 + index as f64,
            )
            .expect("valid tick bar")
        })
        .collect();
    let series =
        SeriesData::new("BINANCE:BTCUSDT 10T", SeriesKind::Candles, bars).with_irregular_time(true);
    let mut chart = Chart::new(AREA, series);
    chart.panes[0].time_scale = TimeScale::with_bar_width(28.0);
    chart.refresh_scales();
    chart.set_history_start(Some(
        HistoryStart::new(BASE, "History begins")
            .with_detail("Tick history starts 2026-01-01 00:00 UTC"),
    ));
    let (_, image) = render_chart(&chart, WIDTH, HEIGHT);
    assert_eq!(image.width, WIDTH);
    golden("tick_history_start.png", &chart);
}

#[test]
fn golden_empty_chart() {
    let chart = Chart::new(
        AREA,
        SeriesData::new("DEMO:EMPTY", SeriesKind::Candles, Vec::new()),
    );
    golden("empty_chart.png", &chart);
}

#[test]
fn themes_are_distinct_and_rendering_is_deterministic() {
    let mut images: Vec<(ThemeKind, Vec<u8>)> = Vec::new();
    for kind in ThemeKind::ALL {
        let chart = golden_candle_chart(kind.theme(), 6.0, true);
        let (first_items, first) = render_chart(&chart, WIDTH, HEIGHT);
        let (second_items, second) = render_chart(&chart, WIDTH, HEIGHT);
        assert_eq!(first_items, second_items);
        assert_eq!(
            first.pixels, second.pixels,
            "{kind:?} must render deterministically"
        );
        assert_eq!(chart.build_display_list(), chart.build_display_list());
        images.push((kind, first.pixels));
    }
    for left in 0..images.len() {
        for right in left + 1..images.len() {
            assert_ne!(
                images[left].1, images[right].1,
                "{:?} and {:?} rendered identically",
                images[left].0, images[right].0
            );
        }
    }
    // The first display item fills the area with the theme background; the top-left pixel is
    // the active pane outline drawn in the selection colour over it.
    for kind in [
        ThemeKind::Dark,
        ThemeKind::Light,
        ThemeKind::HighContrastDark,
        ThemeKind::HighContrastLight,
    ] {
        let theme = kind.theme();
        let chart = golden_candle_chart(theme.clone(), 6.0, true);
        let list = chart.build_display_list();
        match list.items.first().expect("background item") {
            ochart_render::DisplayItem::Rect {
                rect, fill, border, ..
            } => {
                assert_eq!(
                    (rect.x, rect.y, rect.w, rect.h),
                    (0.0, 0.0, WIDTH as f32, HEIGHT as f32)
                );
                assert_eq!(*fill, Some(theme.background));
                assert!(border.is_none());
            }
            other => panic!("unexpected first display item: {other:?}"),
        }
        let (_, image) = render_chart(&chart, WIDTH, HEIGHT);
        let corner = image.pixel(WIDTH - 1, 0).expect("corner pixel");
        assert_eq!(
            &corner,
            &[theme.selection.r, theme.selection.g, theme.selection.b, 255],
            "{kind:?} corner is the active pane outline"
        );
    }
}

#[test]
fn zoom_levels_and_dpi_scaled_areas_render() {
    // Several bar widths and a 2x-DPI sized canvas exercise visible-range clipping and labels.
    for (bar_width, width, height) in [(1.0f32, 600u32, 380u32), (24.0, 600, 380), (8.0, 1200, 760)]
    {
        let bars = golden_series();
        let mut chart = Chart::new(
            Rect::new(0.0, 0.0, width as f32, height as f32),
            SeriesData::new("DEMO:BTCUSD", SeriesKind::Candles, bars),
        );
        chart.panes[0].time_scale = TimeScale::with_bar_width(bar_width);
        chart.refresh_scales();
        let (items, image) = render_chart(&chart, width, height);
        assert!(items > 10, "bar width {bar_width}: {items} items");
        assert_eq!(image.width, width);
        assert_eq!(image.height, height);
    }
}

#[test]
fn golden_catalogue_drawing_families() {
    let bars = golden_series();
    let series =
        SeriesData::new("DEMO:BTCUSD", SeriesKind::Candles, bars.clone()).with_volume(false);
    let mut chart = Chart::new(AREA, series).with_theme(ChartTheme::dark());
    chart.panes[0].time_scale = TimeScale::with_bar_width(6.0);
    chart.refresh_scales();

    chart
        .create_drawing(
            DrawingTool::ParallelChannel,
            vec![
                anchor(&bars, 4, 98.0),
                anchor(&bars, 20, 104.0),
                anchor(&bars, 12, 108.0),
            ],
        )
        .expect("parallel channel");
    chart
        .create_drawing(
            DrawingTool::Pitchfork,
            vec![
                anchor(&bars, 24, 106.0),
                anchor(&bars, 34, 101.0),
                anchor(&bars, 38, 110.0),
            ],
        )
        .expect("pitchfork");
    chart
        .create_drawing(
            DrawingTool::FibChannel,
            vec![anchor(&bars, 40, 100.0), anchor(&bars, 52, 112.0)],
        )
        .expect("fib channel");
    chart
        .create_drawing(
            DrawingTool::GannBox,
            vec![
                anchor(&bars, 55, 99.0),
                anchor(&bars, 67, 111.0),
                anchor(&bars, 61, 105.0),
            ],
        )
        .expect("gann box");
    chart
        .create_drawing(
            DrawingTool::XABCDPattern,
            vec![
                anchor(&bars, 10, 97.0),
                anchor(&bars, 16, 106.0),
                anchor(&bars, 22, 101.0),
                anchor(&bars, 28, 109.0),
                anchor(&bars, 34, 103.0),
            ],
        )
        .expect("xabcd");
    chart
        .create_drawing(DrawingTool::AnchoredVwap, vec![anchor(&bars, 2, 98.0)])
        .expect("anchored vwap");
    chart
        .create_drawing(
            DrawingTool::Arrow,
            vec![anchor(&bars, 46, 108.0), anchor(&bars, 50, 114.0)],
        )
        .expect("arrow");
    let note = chart
        .create_drawing(DrawingTool::Note, vec![anchor(&bars, 58, 113.0)])
        .expect("note");
    assert!(chart.set_drawing_text(note, "Catalogue note"));
    chart
        .create_drawing(DrawingTool::Icon, vec![anchor(&bars, 70, 105.0)])
        .expect("icon");

    chart.select_drawing(Some(note));
    assert_eq!(chart.drawings.len(), 9);
    golden("catalogue_drawing_families.png", &chart);
}
