//! Engine tests for the TradingView-style chart experience additions: split candle colors,
//! gradient plot background, watermark, grid/crosshair/price-line/scale toggles, axis label
//! override, hidden-scale layout and the candle-close countdown label.

mod common;

use common::*;
use ochart_engine::{
    Chart, ChartEvent, ChartTheme, InputModifiers, MagnetMode, PriceScale, SeriesData, SeriesKind,
    TimeScale, WEAK_MAGNET_PIXELS, Watermark, format_countdown,
};
use ochart_render::{Color, DisplayItem, Point, Rect, TextAlign};

const WIDTH: u32 = 600;
const HEIGHT: u32 = 380;
const AREA: Rect = Rect::new(0.0, 0.0, WIDTH as f32, HEIGHT as f32);

fn golden(name: &str, chart: &Chart) {
    let (items, image) = render_chart(chart, WIDTH, HEIGHT);
    assert!(items > 10, "{name}: too few display items ({items})");
    let directory = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("goldens");
    let path = directory.join(name);
    let update = std::env::var("UPDATE_GOLDENS").is_ok_and(|value| value == "1");
    if update {
        std::fs::create_dir_all(&directory).expect("goldens dir");
        std::fs::write(&path, image.encode_png()).expect("write golden");
    }
    let bytes = std::fs::read(&path).unwrap_or_else(|error| {
        panic!(
            "missing golden {}: {error}; regenerate with UPDATE_GOLDENS=1",
            path.display()
        )
    });
    let (width, height, expected) = decode_stored_png(&bytes);
    assert_eq!((width, height), (WIDTH, HEIGHT), "{name}: dimensions");
    assert_eq!(expected, image.pixels, "{name}: pixel mismatch");
}

struct OwnedText {
    index: usize,
    x: f32,
    y: f32,
    max_width: Option<f32>,
    text: String,
    size_px: f32,
    color: Color,
    align: TextAlign,
}

fn owned_texts(chart: &Chart) -> Vec<OwnedText> {
    chart
        .build_display_list()
        .items
        .into_iter()
        .enumerate()
        .filter_map(|(index, item)| match item {
            DisplayItem::Text {
                x,
                y,
                max_width,
                text,
                style,
                color,
                align,
                ..
            } => Some(OwnedText {
                index,
                x,
                y,
                max_width,
                text,
                size_px: style.size_px,
                color,
                align,
            }),
            _ => None,
        })
        .collect()
}

/// Small rounded fill-only rectangles: the last-price and crosshair axis tags.
fn rounded_tag_rects(chart: &Chart) -> Vec<(usize, Rect, Option<Color>)> {
    chart
        .build_display_list()
        .items
        .into_iter()
        .enumerate()
        .filter_map(|(index, item)| match item {
            DisplayItem::Rect {
                rect,
                radius,
                fill,
                border,
            } if radius > 0.0 && border.is_none() => Some((index, rect, fill)),
            _ => None,
        })
        .collect()
}

#[test]
fn countdown_sits_beneath_last_price_tag_and_avoids_tick_labels() {
    let mut chart = golden_candle_chart(ChartTheme::dark(), 6.0, false);
    chart.countdown = Some(75_000);
    let layout = chart.layout();
    let axis = layout.plots[0].price_axis;
    let plot = layout.plots[0].main_plot;
    let items = chart.build_display_list().items;

    let tags = rounded_tag_rects(&chart);
    assert_eq!(tags.len(), 1, "one last-price tag");
    let (tag_index, tag_rect, tag_fill) = tags[0];
    assert!(tag_fill.is_some());

    let label_width = axis.w - 8.0;
    let countdown = owned_texts(&chart)
        .into_iter()
        .find(|item| item.text == "01:15")
        .expect("countdown label 01:15 rendered");
    assert!(countdown.index > tag_index, "countdown draws after the tag");
    assert_eq!(countdown.max_width, Some(label_width));
    assert!((countdown.x - (axis.x + 2.0)).abs() < 0.01);
    assert!(
        countdown.y > tag_rect.bottom(),
        "countdown below the tag when there is room"
    );
    assert!(countdown.y + countdown.size_px * 1.2 <= plot.bottom() + 0.01);
    assert_eq!(countdown.color, chart.theme.axis_text);

    // No axis-coloured tick label overlaps the countdown's vertical glyph band.
    let countdown_top = countdown.y;
    let countdown_bottom = countdown.y + countdown.size_px * 1.2;
    let mut checked = 0usize;
    for item in owned_texts(&chart) {
        if item.index == countdown.index || item.index == tag_index || item.text.is_empty() {
            continue;
        }
        if item.color != chart.theme.axis_text {
            continue;
        }
        checked += 1;
        let top = item.y;
        let bottom = top + item.size_px * 1.2;
        let overlaps = top < countdown_bottom - 0.01 && bottom > countdown_top + 0.01;
        assert!(
            !overlaps,
            "tick label {:?} at y={top} overlaps countdown y={countdown_top}",
            item.text
        );
    }
    assert!(checked > 0, "tick labels were present to check");
    let _ = items;
}

#[test]
fn countdown_flips_above_tag_near_bottom_and_never_leaves_the_plot() {
    let mut chart = golden_candle_chart(ChartTheme::dark(), 6.0, false);
    let last_close = chart.panes[0].series.last_sample().expect("last bar").close;
    // Manual scale pinning the last close 4% above the plot bottom.
    let mut scale = PriceScale::manual(last_close - 1.0, last_close + 24.0).expect("scale");
    scale.padding = 0.0;
    chart.panes[0].price_scale = scale;
    chart.countdown = Some(4_200_000); // 01:10:00
    let layout = chart.layout();
    let plot = layout.plots[0].main_plot;
    let tags = rounded_tag_rects(&chart);
    let (_, tag_rect, _) = tags[0];
    assert!(tag_rect.bottom() > plot.bottom() - 20.0, "tag near bottom");
    let cd = owned_texts(&chart)
        .into_iter()
        .find(|item| item.text == "01:10:00")
        .expect("countdown rendered");
    assert!(
        cd.y + cd.size_px * 1.2 <= tag_rect.y,
        "countdown flipped above the tag"
    );
    assert!(cd.y >= plot.y - 0.01, "countdown stays inside the plot");

    // Top edge: last close pinned near the plot top keeps the countdown below the tag.
    let mut scale = PriceScale::manual(last_close - 24.0, last_close + 1.0).expect("scale");
    scale.padding = 0.0;
    chart.panes[0].price_scale = scale;
    chart.refresh_scales();
    let tags = rounded_tag_rects(&chart);
    let (_, tag_rect, _) = tags[0];
    assert!(tag_rect.y < plot.y + 20.0, "tag near top");
    let cd = owned_texts(&chart)
        .into_iter()
        .find(|item| item.text == "01:10:00")
        .expect("countdown rendered");
    assert!(cd.y > tag_rect.bottom(), "countdown below tag near the top");
    assert!(cd.y + cd.size_px * 1.2 <= plot.bottom() + 0.01);
}

#[test]
fn countdown_follows_price_line_and_axis_visibility_and_short_panes() {
    let mut chart = golden_candle_chart(ChartTheme::dark(), 6.0, false);
    chart.countdown = Some(59_000);
    let axis = chart.layout().plots[0].price_axis;
    let has_countdown = |chart: &Chart| {
        owned_texts(chart)
            .into_iter()
            .any(|item| item.text == "00:59")
    };
    assert!(has_countdown(&chart));
    let label_width = axis.w - 8.0;
    assert!(
        owned_texts(&chart)
            .into_iter()
            .any(|item| { item.text == "00:59" && item.max_width == Some(label_width) })
    );

    // Price line hidden: tag, label and countdown disappear together.
    chart.theme.show_price_line = false;
    assert!(!has_countdown(&chart));
    let items = chart.build_display_list().items;
    let last_close = chart.panes[0].series.last_sample().expect("bar").close;
    let decimals = ochart_core::format::decimals_for_range(
        chart.panes[0].price_scale.sanitized().0,
        chart.panes[0].price_scale.sanitized().1,
    );
    let label = ochart_core::format::format_price(last_close, decimals);
    assert!(
        !items
            .iter()
            .any(|item| matches!(item, DisplayItem::Text { text, .. } if *text == label)),
        "last-price tag label hidden"
    );
    assert!(rounded_tag_rects(&chart).is_empty(), "no tag rect");
    let plot = chart.layout().plots[0].main_plot;
    assert!(
        !items.iter().any(|item| matches!(
            item,
            DisplayItem::Line { from, to, color, .. }
                if *color == chart.theme.bullish
                    && (from.y - to.y).abs() < 0.001
                    && (from.x - plot.x).abs() < 0.5
        )),
        "no dashed last-price line"
    );

    // Price axis hidden: no axis column, countdown never rendered even with the tag enabled.
    let mut chart = golden_candle_chart(ChartTheme::dark(), 6.0, false);
    chart.countdown = Some(59_000);
    chart.theme.show_price_axis = false;
    let layout = chart.layout();
    assert_eq!(layout.plots[0].price_axis.w, 0.0);
    assert_eq!(layout.plots[0].main_plot.w, AREA.w);
    assert!(!has_countdown(&chart));

    // Plot too short for tag + countdown: label omitted.
    let mut chart = golden_candle_chart(ChartTheme::dark(), 6.0, false);
    chart.set_area(Rect::new(0.0, 0.0, 300.0, 26.0));
    chart.countdown = Some(59_000);
    let layout = chart.layout();
    assert!(layout.plots[0].main_plot.h < 25.0);
    assert!(!has_countdown(&chart));
}

#[test]
fn countdown_text_formats_every_timeframe_duration() {
    for tf in ochart_core::Timeframe::ALL {
        let full = format_countdown(tf.duration_ms().expect("time timeframe"));
        assert!(!full.is_empty());
        assert!(full.chars().count() <= 10);
    }
    assert_eq!(format_countdown(60_000), "01:00");
    assert_eq!(format_countdown(300_000), "05:00");
    assert_eq!(format_countdown(3_600_000), "01:00:00");
    assert_eq!(format_countdown(14_400_000), "04:00:00");
    assert_eq!(format_countdown(86_400_000), "1d 00:00");
    assert_eq!(format_countdown(604_800_000), "7d 00:00");
}

#[test]
fn split_candle_body_border_and_wick_colors_are_independent() {
    let mut theme = ChartTheme::dark();
    let body_up = Color::rgb(0x1B, 0x3A, 0x6B);
    let body_down = Color::rgb(0x5A, 0x1F, 0x2A);
    let border_up = Color::rgb(0x7C, 0xC4, 0xFF);
    let border_down = Color::rgb(0xFF, 0x8A, 0x9B);
    let wick_up = Color::rgb(0x9A, 0xD8, 0xFF);
    let wick_down = Color::rgb(0xFF, 0xB3, 0xBF);
    theme.candle_body_up = body_up;
    theme.candle_body_down = body_down;
    theme.candle_border_up = border_up;
    theme.candle_border_down = border_down;
    theme.wick_up = wick_up;
    theme.wick_down = wick_down;
    let chart = golden_candle_chart(theme, 6.0, false);
    let items = chart.build_display_list().items;
    let has_body = |fill: Color, border: Color| {
        items.iter().any(|item| {
            matches!(
                item,
                DisplayItem::Rect {
                    fill: Some(f),
                    border: Some(b),
                    ..
                } if *f == fill && b.color == border
            )
        })
    };
    assert!(
        has_body(body_up, border_up),
        "bullish body uses its fill and border"
    );
    assert!(
        has_body(body_down, border_down),
        "bearish body uses its fill and border"
    );
    let has_line = |color: Color| {
        items
            .iter()
            .any(|item| matches!(item, DisplayItem::Line { color: c, .. } if *c == color))
    };
    assert!(has_line(wick_up), "bullish wicks use wick_up");
    assert!(has_line(wick_down), "bearish wicks use wick_down");

    // Default theme keeps bullish bodies hollow (background fill) and bearish bodies filled.
    let default = golden_candle_chart(ChartTheme::dark(), 6.0, false);
    let default_theme = default.theme.clone();
    let items = default.build_display_list().items;
    assert!(items.iter().any(|item| matches!(
        item,
        DisplayItem::Rect { fill: Some(f), border: Some(b), .. }
            if *f == default_theme.pane_background && b.color == default_theme.candle_border_up
    )));
    assert!(items.iter().any(|item| matches!(
        item,
        DisplayItem::Rect { fill: Some(f), border: Some(b), .. }
            if *f == default_theme.candle_body_down && b.color == default_theme.candle_border_down
    )));
    // With a gradient background a transparent up-body fill leaves the body unfilled so the
    // gradient bands show through.
    let mut theme = ChartTheme::dark();
    theme.pane_gradient = Some((Color::rgb(0x10, 0x10, 0x20), Color::rgb(0x04, 0x04, 0x08)));
    let chart = golden_candle_chart(theme, 6.0, false);
    let items = chart.build_display_list().items;
    assert!(items.iter().any(|item| matches!(
        item,
        DisplayItem::Rect { fill: None, border: Some(b), .. } if b.color == ChartTheme::dark().candle_border_up
    )));
}

#[test]
fn candle_part_visibility_hides_body_border_and_wick_per_direction() {
    use ochart_engine::CandlePartVisibility;

    // Every built-in theme defaults to all candle parts visible.
    for kind in ochart_engine::ThemeKind::ALL {
        assert_eq!(
            kind.theme().candle_parts,
            CandlePartVisibility::ALL,
            "{kind:?}"
        );
    }
    assert_eq!(CandlePartVisibility::default(), CandlePartVisibility::ALL);
    assert!(CandlePartVisibility::ALL.body(true) && CandlePartVisibility::ALL.body(false));
    assert!(CandlePartVisibility::ALL.border(true) && CandlePartVisibility::ALL.border(false));
    assert!(CandlePartVisibility::ALL.wick(true) && CandlePartVisibility::ALL.wick(false));

    let dark = ChartTheme::dark();
    // Explicit body fills keep body rects distinct from the plot background fill.
    let up_fill = Color::rgb(0x12, 0x34, 0x56);
    let down_fill = Color::rgb(0x65, 0x43, 0x21);
    let items_for = |parts: CandlePartVisibility| {
        let mut theme = ChartTheme::dark();
        theme.candle_parts = parts;
        theme.candle_body_up = up_fill;
        theme.candle_body_down = down_fill;
        // The last-price line/tag reuse the bullish/bearish palette colours; disable them so
        // the counts below isolate candle parts only.
        theme.show_price_line = false;
        golden_candle_chart(theme, 6.0, false)
            .build_display_list()
            .items
    };
    let items_with_border = |items: &[DisplayItem], color: Color| {
        items
            .iter()
            .filter(|item| {
                matches!(item, DisplayItem::Rect { border: Some(b), .. } if b.color == color)
            })
            .count()
    };
    let rects = |items: &[DisplayItem], fill: Option<Color>, border: Option<Color>| {
        items
            .iter()
            .filter(|item| match item {
                DisplayItem::Rect {
                    fill: f, border: b, ..
                } => *f == fill && b.as_ref().map(|b| b.color) == border,
                _ => false,
            })
            .count()
    };
    let lines = |items: &[DisplayItem], color: Color| {
        items
            .iter()
            .filter(|item| matches!(item, DisplayItem::Line { color: c, .. } if *c == color))
            .count()
    };

    let base = items_for(CandlePartVisibility::ALL);
    let up_body = items_with_border(&base, dark.candle_border_up);
    let down_body = items_with_border(&base, dark.candle_border_down);
    let up_wick = lines(&base, dark.wick_up);
    let down_wick = lines(&base, dark.wick_down);
    assert!(
        up_body > 0 && down_body > 0,
        "fixture has up and down candles"
    );
    assert!(
        up_wick > 0 && down_wick > 0,
        "fixture draws up and down wicks"
    );
    // The fixture has no doji/flat bars, so every bordered rect is a candle body.
    assert_eq!(
        up_body + down_body,
        rects(&base, Some(up_fill), Some(dark.candle_border_up))
            + rects(&base, Some(down_fill), Some(dark.candle_border_down))
    );

    // Hide the bullish body: outline-only rects remain, wick and bearish candles are untouched.
    let hidden = items_for(CandlePartVisibility {
        body_up: false,
        ..CandlePartVisibility::ALL
    });
    assert_eq!(
        rects(&hidden, Some(up_fill), Some(dark.candle_border_up)),
        0
    );
    assert_eq!(rects(&hidden, None, Some(dark.candle_border_up)), up_body);
    assert_eq!(
        items_with_border(&hidden, dark.candle_border_down),
        down_body
    );
    assert_eq!(lines(&hidden, dark.wick_up), up_wick);
    assert_eq!(lines(&hidden, dark.wick_down), down_wick);

    // Hide the bearish body: outline-only bearish rects remain, wick and bullish candles stay.
    let hidden = items_for(CandlePartVisibility {
        body_down: false,
        ..CandlePartVisibility::ALL
    });
    assert_eq!(rects(&hidden, Some(down_fill), None), 0);
    assert_eq!(
        rects(&hidden, None, Some(dark.candle_border_down)),
        down_body
    );
    assert_eq!(items_with_border(&hidden, dark.candle_border_up), up_body);
    assert_eq!(lines(&hidden, dark.wick_down), down_wick);
    assert_eq!(lines(&hidden, dark.wick_up), up_wick);

    // Hide the bullish border: filled body rects without outline remain; wick stays.
    let hidden = items_for(CandlePartVisibility {
        border_up: false,
        ..CandlePartVisibility::ALL
    });
    assert_eq!(items_with_border(&hidden, dark.candle_border_up), 0);
    assert_eq!(rects(&hidden, Some(up_fill), None), up_body);
    assert_eq!(
        items_with_border(&hidden, dark.candle_border_down),
        down_body
    );
    assert_eq!(lines(&hidden, dark.wick_up), up_wick);

    // Hide the bearish border: body fill without outline remains; wick stays.
    let hidden = items_for(CandlePartVisibility {
        border_down: false,
        ..CandlePartVisibility::ALL
    });
    assert_eq!(items_with_border(&hidden, dark.candle_border_down), 0);
    assert_eq!(rects(&hidden, Some(down_fill), None), down_body);
    assert_eq!(items_with_border(&hidden, dark.candle_border_up), up_body);
    assert_eq!(lines(&hidden, dark.wick_down), down_wick);

    // Hide each wick separately: only that direction's wick line disappears.
    let hidden = items_for(CandlePartVisibility {
        wick_up: false,
        ..CandlePartVisibility::ALL
    });
    assert_eq!(lines(&hidden, dark.wick_up), 0);
    assert_eq!(lines(&hidden, dark.wick_down), down_wick);
    assert_eq!(items_with_border(&hidden, dark.candle_border_up), up_body);
    let hidden = items_for(CandlePartVisibility {
        wick_down: false,
        ..CandlePartVisibility::ALL
    });
    assert_eq!(lines(&hidden, dark.wick_down), 0);
    assert_eq!(lines(&hidden, dark.wick_up), up_wick);
    assert_eq!(
        items_with_border(&hidden, dark.candle_border_down),
        down_body
    );

    // Hide all three bullish parts: bullish candles vanish entirely; bearish candles stay.
    let hidden = items_for(CandlePartVisibility {
        body_up: false,
        border_up: false,
        wick_up: false,
        ..CandlePartVisibility::ALL
    });
    assert_eq!(items_with_border(&hidden, dark.candle_border_up), 0);
    assert_eq!(lines(&hidden, dark.wick_up), 0);
    assert_eq!(rects(&hidden, Some(up_fill), None), 0);
    assert_eq!(
        items_with_border(&hidden, dark.candle_border_down),
        down_body
    );
    assert_eq!(
        rects(&hidden, Some(down_fill), Some(dark.candle_border_down)),
        down_body
    );
    assert_eq!(lines(&hidden, dark.wick_down), down_wick);
}

#[test]
fn doji_bars_follow_combined_part_switches_and_filled_bodies_keep_custom_colours() {
    use ochart_engine::{CandlePartVisibility, SeriesData, SeriesKind};

    let bars = vec![
        ochart_core::ClosedBar::new(0, 100.0, 102.0, 99.0, 101.0, 10.0).expect("up bar"),
        ochart_core::ClosedBar::new(60_000, 101.0, 103.0, 100.0, 101.0, 10.0).expect("doji bar"),
        ochart_core::ClosedBar::new(120_000, 101.0, 102.0, 98.0, 99.0, 10.0).expect("down bar"),
    ];
    let chart_for =
        |parts: CandlePartVisibility, body_up: Option<Color>, body_down: Option<Color>| {
            let mut theme = ChartTheme::dark();
            theme.candle_parts = parts;
            theme.show_price_line = false;
            if let Some(color) = body_up {
                theme.candle_body_up = color;
            }
            if let Some(color) = body_down {
                theme.candle_body_down = color;
            }
            let mut chart = Chart::new(
                Rect::new(0.0, 0.0, 420.0, 320.0),
                SeriesData::new("TEST:PART", SeriesKind::Candles, bars.clone()),
            )
            .with_theme(theme);
            chart.panes[0].time_scale = ochart_engine::TimeScale::with_bar_width(12.0);
            chart.refresh_scales();
            chart
        };
    let neutral = ChartTheme::dark().neutral;
    let neutral_lines = |chart: &Chart| {
        chart
            .build_display_list()
            .items
            .into_iter()
            .filter(|item| matches!(item, DisplayItem::Line { color, .. } if *color == neutral))
            .count()
    };
    let neutral_ticks = |chart: &Chart| {
        chart
            .build_display_list()
            .items
            .into_iter()
            .filter(|item| {
                matches!(
                    item,
                    DisplayItem::Rect {
                        rect,
                        radius,
                        fill: Some(fill),
                        border: None,
                    } if *radius == 0.0 && *fill == neutral && (rect.h - 1.0).abs() < 0.01
                )
            })
            .count()
    };

    // Default: the doji draws its neutral wick line and its 1 px neutral body tick.
    let chart = chart_for(CandlePartVisibility::ALL, None, None);
    assert_eq!(neutral_lines(&chart), 1);
    assert_eq!(neutral_ticks(&chart), 1);
    // Hiding both wicks hides the doji wick; hiding both bodies hides the doji tick. Border
    // flags never affect doji ticks (they have no outline).
    let chart = chart_for(
        CandlePartVisibility {
            wick_up: false,
            wick_down: false,
            ..CandlePartVisibility::ALL
        },
        None,
        None,
    );
    assert_eq!(neutral_lines(&chart), 0);
    assert_eq!(neutral_ticks(&chart), 1);
    let chart = chart_for(
        CandlePartVisibility {
            body_up: false,
            body_down: false,
            ..CandlePartVisibility::ALL
        },
        None,
        None,
    );
    assert_eq!(neutral_lines(&chart), 1);
    assert_eq!(neutral_ticks(&chart), 0);
    let chart = chart_for(
        CandlePartVisibility {
            wick_up: false,
            wick_down: true,
            body_up: false,
            body_down: false,
            border_up: false,
            border_down: false,
        },
        None,
        None,
    );
    // Either wick flag keeps the neutral wick; either body flag keeps the tick.
    assert_eq!(neutral_lines(&chart), 1);
    assert_eq!(neutral_ticks(&chart), 0);
    let chart = chart_for(
        CandlePartVisibility {
            border_up: false,
            border_down: false,
            ..CandlePartVisibility::ALL
        },
        None,
        None,
    );
    assert_eq!(neutral_lines(&chart), 1);
    assert_eq!(neutral_ticks(&chart), 1);

    // A fully hidden body with a visible border draws an unfilled outline at the body rect, so
    // hiding the border afterwards removes the outline too.
    let body_up = Color::rgb(0x11, 0x22, 0x33);
    let body_down = Color::rgb(0x44, 0x55, 0x66);
    let chart = chart_for(CandlePartVisibility::ALL, Some(body_up), Some(body_down));
    let items = chart.build_display_list().items;
    let filled = |fill: Color, border: Option<Color>| {
        items
            .iter()
            .filter(|item| {
                matches!(item, DisplayItem::Rect { fill: Some(f), border: b, .. }
                    if *f == fill && b.as_ref().map(|b| b.color) == border)
            })
            .count()
    };
    let dark = ChartTheme::dark();
    assert_eq!(filled(body_up, Some(dark.candle_border_up)), 1);
    assert_eq!(filled(body_down, Some(dark.candle_border_down)), 1);
    let chart = chart_for(
        CandlePartVisibility {
            body_up: false,
            body_down: false,
            ..CandlePartVisibility::ALL
        },
        Some(body_up),
        Some(body_down),
    );
    let items = chart.build_display_list().items;
    let outline_only = |border: Color| {
        items
            .iter()
            .filter(|item| {
                matches!(item, DisplayItem::Rect { fill: None, border: Some(b), .. } if b.color == border)
            })
            .count()
    };
    assert_eq!(outline_only(dark.candle_border_up), 1);
    assert_eq!(outline_only(dark.candle_border_down), 1);
    // Hidden border keeps the filled body rect without an outline.
    let chart = chart_for(
        CandlePartVisibility {
            border_up: false,
            border_down: false,
            ..CandlePartVisibility::ALL
        },
        Some(body_up),
        Some(body_down),
    );
    let items = chart.build_display_list().items;
    assert!(items.iter().any(|item| matches!(
        item,
        DisplayItem::Rect { fill: Some(f), border: None, .. } if *f == body_up
    )));
    assert!(items.iter().any(|item| matches!(
        item,
        DisplayItem::Rect { fill: Some(f), border: None, .. } if *f == body_down
    )));
    assert!(!items.iter().any(|item| matches!(
        item,
        DisplayItem::Rect { border: Some(b), .. }
            if b.color == dark.candle_border_up || b.color == dark.candle_border_down
    )));
}

#[test]
fn gradient_background_bands_and_watermark_render_behind_grid() {
    let top = Color::rgb(0x16, 0x22, 0x33);
    let bottom = Color::rgb(0x08, 0x0C, 0x12);
    let mut theme = ChartTheme::dark();
    theme.pane_gradient = Some((top, bottom));
    let mut chart = golden_candle_chart(theme, 6.0, false);
    chart.watermark = Some(Watermark::new(
        "  OChart\n Demo  ",
        Color::rgba(0x80, 0x90, 0xA0, 0x38),
    ));
    let layout = chart.layout();
    let plot = layout.plots[0].main_plot;
    let items = chart.build_display_list().items;

    // 32 horizontal bands interpolating top -> bottom exactly tile the plot.
    let band_items: Vec<(usize, Rect, Color)> = items
        .iter()
        .enumerate()
        .filter_map(|(index, item)| match item {
            DisplayItem::Rect {
                rect,
                radius,
                fill: Some(fill),
                border: None,
            } if *radius == 0.0
                && (rect.x - plot.x).abs() < 0.01
                && (rect.w - plot.w).abs() < 0.01
                && rect.y >= plot.y - 0.01
                && rect.bottom() <= plot.bottom() + 0.01
                && rect.h < plot.h =>
            {
                Some((index, *rect, *fill))
            }
            _ => None,
        })
        .collect();
    assert_eq!(band_items.len(), 32, "gradient band count");
    let band_h = plot.h / 32.0;
    let mut cursor = plot.y;
    for (band, &(_, rect, color)) in band_items.iter().enumerate() {
        let t = band as f32 / 31.0;
        assert!((rect.y - cursor).abs() < 0.02, "band {band} contiguous");
        let expected_h = if band == 31 {
            plot.bottom() - rect.y
        } else {
            band_h
        };
        assert!((rect.h - expected_h).abs() < 0.02);
        assert_eq!(color, top.lerp(bottom, t), "band {band} color");
        cursor = rect.bottom();
    }
    assert!((cursor - plot.bottom()).abs() < 0.02);
    assert_eq!(band_items[0].2, top);
    assert_eq!(band_items[31].2, bottom);

    // Watermark: sanitized, centered, translucent, drawn after bands and before grid/series.
    let watermark = owned_texts(&chart)
        .into_iter()
        .find(|item| item.text == "OChart Demo")
        .expect("watermark text");
    assert_eq!(watermark.align, TextAlign::Center);
    assert_eq!(watermark.max_width, Some(plot.w));
    assert!((watermark.x - plot.x).abs() < 0.01);
    assert!(
        watermark.size_px >= 24.0,
        "watermark is large ({})",
        watermark.size_px
    );
    assert_eq!(watermark.color, Color::rgba(0x80, 0x90, 0xA0, 0x38));
    assert!(
        watermark.index > band_items.last().expect("bands").0,
        "watermark above bands"
    );
    let first_grid_line = items
        .iter()
        .position(|item| matches!(item, DisplayItem::Line { .. }))
        .expect("grid lines");
    assert!(
        watermark.index < first_grid_line,
        "watermark behind grid and candles"
    );
    let first_candle = items
        .iter()
        .position(|item| {
            matches!(
                item,
                DisplayItem::Rect {
                    border: Some(_),
                    ..
                }
            )
        })
        .expect("candles");
    assert!(watermark.index < first_candle);
    // Vertically centered in the plot (text block height ~ size * 1.25).
    let expected_y = plot.y + (plot.h - watermark.size_px * 1.25) * 0.5;
    assert!((watermark.y - expected_y).abs() < 0.5);

    // Empty / control-only watermark text renders nothing.
    let mut chart = golden_candle_chart(ChartTheme::dark(), 6.0, false);
    chart.watermark = Some(Watermark::new(" \n\t\u{0007} ", Color::WHITE));
    assert!(
        !chart
            .build_display_list()
            .items
            .iter()
            .any(|item| matches!(item, DisplayItem::Text { style, .. } if style.size_px > 20.0))
    );
}

#[test]
fn grid_crosshair_price_line_and_axis_color_switches() {
    let base = golden_candle_chart(ChartTheme::dark(), 6.0, false);
    let base_items = base.build_display_list().items;
    let grid_lines = |items: &[DisplayItem], major: Color, minor: Color| {
        items
            .iter()
            .filter(|item| {
                matches!(item, DisplayItem::Line { color, .. } if *color == major || *color == minor)
            })
            .count()
    };
    let default_grid = grid_lines(&base_items, base.theme.grid_major, base.theme.grid_minor);
    assert!(default_grid > 2, "default grid lines present");

    // Grid hidden: no palette grid lines remain.
    let mut hidden = golden_candle_chart(ChartTheme::dark(), 6.0, false);
    hidden.theme.show_grid = false;
    let hidden_items = hidden.build_display_list().items;
    assert_eq!(
        grid_lines(
            &hidden_items,
            hidden.theme.grid_major,
            hidden.theme.grid_minor
        ),
        0
    );

    // Single grid color override paints both horizontal and vertical grid lines.
    let grid_color = Color::rgb(0x33, 0x44, 0x55);
    let mut custom = golden_candle_chart(ChartTheme::dark(), 6.0, false);
    custom.theme.grid_color = Some(grid_color);
    let custom_items = custom.build_display_list().items;
    let override_lines = custom_items
        .iter()
        .filter(|item| matches!(item, DisplayItem::Line { color, .. } if *color == grid_color))
        .count();
    assert!(override_lines > 2, "override grid lines drawn");
    assert_eq!(
        grid_lines(
            &custom_items,
            custom.theme.grid_major,
            custom.theme.grid_minor
        ),
        0
    );

    // Axis text override recolors tick labels but not price tags or drawings.
    let axis_color = Color::rgb(0xF2, 0xD0, 0x6B);
    let mut tinted = golden_candle_chart(ChartTheme::dark(), 6.0, false);
    tinted.theme.axis_text_color = Some(axis_color);
    let tick_labels: Vec<_> = owned_texts(&tinted)
        .into_iter()
        .filter(|item| item.x >= AREA.w - 68.0 && item.max_width == Some(68.0 - 8.0))
        .collect();
    assert!(!tick_labels.is_empty());
    let tinted_count = tick_labels
        .iter()
        .filter(|item| item.color == axis_color)
        .count();
    assert!(tinted_count > 0, "tick labels use the override color");
    let tag_labels = tick_labels
        .iter()
        .filter(|item| item.color != axis_color)
        .count();
    assert!(
        tag_labels <= 1,
        "only the last-price tag label keeps its color"
    );
    assert_eq!(tinted.theme.axis_text_color(), axis_color);

    // Crosshair: hovering paints dashed crosshair lines and tags; disabling removes them
    // completely, matching an unhovered chart item-for-item.
    let mut hovered = golden_candle_chart(ChartTheme::dark(), 6.0, false);
    let tf = hovered.transform(0).expect("transform");
    let bar = hovered.panes[0].series.sample_at(40).expect("bar");
    hovered.pointer_move(
        ochart_render::Point::new(tf.index_to_x(40.0) + 0.5, tf.price_to_y(bar.close) + 1.0),
        InputModifiers::NONE,
    );
    assert!(hovered.crosshair_info().is_some());
    let hovered_items = hovered.build_display_list().items;
    assert!(hovered_items.iter().any(
        |item| matches!(item, DisplayItem::Line { color, .. } if *color == hovered.theme.crosshair)
    ));
    let mut crosshair_off = hovered.clone();
    crosshair_off.theme.show_crosshair = false;
    let off_items = crosshair_off.build_display_list().items;
    assert!(!off_items.iter().any(
        |item| matches!(item, DisplayItem::Line { color, .. } if *color == crosshair_off.theme.crosshair)
    ));
    let mut plain = golden_candle_chart(ChartTheme::dark(), 6.0, false);
    plain.countdown = crosshair_off.countdown;
    plain.watermark = crosshair_off.watermark.clone();
    assert_eq!(off_items, plain.build_display_list().items);

    // Price line color override paints line and tag fill with the chosen color and picks a
    // readable label.
    let line_color = Color::rgb(0xFF, 0xC8, 0x57);
    let mut priced = golden_candle_chart(ChartTheme::dark(), 6.0, false);
    priced.theme.price_line_color = Some(line_color);
    let tags = rounded_tag_rects(&priced);
    assert_eq!(tags.len(), 1);
    assert_eq!(tags[0].2, Some(line_color));
    let items = priced.build_display_list().items;
    let dashed = items
        .iter()
        .filter(|item| matches!(item, DisplayItem::Line { color, .. } if *color == line_color))
        .count();
    assert!(dashed >= 2, "dashed line segments use the override");
    let tag_rect = tags[0].1;
    let label = owned_texts(&priced)
        .into_iter()
        .find(|item| {
            item.x == tag_rect.x + 2.0 && item.y >= tag_rect.y && item.y < tag_rect.bottom()
        })
        .expect("tag label");
    assert_eq!(
        label.color,
        Color::rgb(0x0D, 0x11, 0x17),
        "light fill uses dark text"
    );
    let dark_fill = Color::rgb(0x10, 0x20, 0x30);
    let mut priced = golden_candle_chart(ChartTheme::dark(), 6.0, false);
    priced.theme.price_line_color = Some(dark_fill);
    let tags = rounded_tag_rects(&priced);
    let tag_rect = tags[0].1;
    let label = owned_texts(&priced)
        .into_iter()
        .find(|item| {
            item.x == tag_rect.x + 2.0 && item.y >= tag_rect.y && item.y < tag_rect.bottom()
        })
        .expect("tag label");
    assert_eq!(label.color, Color::WHITE, "dark fill uses white text");
}

#[test]
fn hidden_scales_expand_the_plot_and_keep_transforms_working() {
    let mut chart = golden_candle_chart(ChartTheme::dark(), 6.0, false);
    let full = chart.layout();
    let plot_full = full.plots[0].main_plot;
    assert_eq!(full.time_axis.h, 24.0);
    assert!(full.plots[0].price_axis.w > 0.0);
    let bar = chart.panes[0].series.sample_at(40).expect("bar");
    let anchor_time = bar.time;
    let anchor_price = bar.close;

    chart.theme.show_price_axis = false;
    chart.theme.show_time_axis = false;
    let layout = chart.layout();
    let axis = layout.plots[0].price_axis;
    let plot = layout.plots[0].main_plot;
    assert_eq!(axis.w, 0.0);
    assert_eq!(layout.time_axis.h, 0.0);
    assert_eq!(plot.w, AREA.w);
    assert_eq!(plot.h, AREA.h);
    assert_eq!(layout.plots[0].price_axis.x, AREA.w);

    // Transforms, hit tests and drawings keep working on the expanded plot.
    let tf = chart.transform(0).expect("transform");
    assert_eq!(tf.plot, plot);
    let point = chart
        .data_to_pixel(0, anchor_time, anchor_price)
        .expect("data to pixel");
    assert!(plot.contains(point.x, point.y));
    assert!(point.x < plot_full.x + plot_full.w);
    let back = chart.pixel_to_data(0, point).expect("pixel to data");
    assert!((back.price - anchor_price).abs() < 1e-6);
    assert_eq!(back.time, anchor_time);
    // Crosshair/cursor tags never render outside the missing scales.
    chart.pointer_move(point, InputModifiers::NONE);
    let items = chart.build_display_list().items;
    assert!(
        !items.iter().any(|item| match item {
            DisplayItem::Text { x, .. } => *x >= AREA.w - 0.5,
            _ => false,
        }),
        "no labels render where the price axis was removed"
    );
    assert!(
        !items
            .iter()
            .any(|item| matches!(item, DisplayItem::Text { y, .. } if *y >= AREA.h - 0.5)),
        "no time labels render below the removed time axis"
    );
    // Drawings created in data space still render clipped to the expanded plot.
    chart
        .create_drawing(
            ochart_engine::DrawingTool::Rectangle,
            vec![
                ochart_engine::DataAnchor::new(anchor_time, anchor_price + 2.0),
                ochart_engine::DataAnchor::new(anchor_time + 120_000, anchor_price - 1.0),
            ],
        )
        .expect("drawing");
    assert_eq!(chart.drawings.len(), 1);
    assert!(!chart.build_display_list().is_empty());

    // Price axis hidden alone: time axis and horizontal plot bounds stay intact.
    let mut chart = golden_candle_chart(ChartTheme::dark(), 6.0, false);
    chart.theme.show_price_axis = false;
    let layout = chart.layout();
    assert_eq!(layout.plots[0].main_plot.w, AREA.w);
    assert_eq!(layout.plots[0].main_plot.h, AREA.h - 24.0);
    assert_eq!(layout.time_axis.h, 24.0);
    let mut chart = golden_candle_chart(ChartTheme::dark(), 6.0, false);
    chart.theme.show_time_axis = false;
    let layout = chart.layout();
    assert_eq!(layout.plots[0].main_plot.h, AREA.h);
    assert_eq!(layout.plots[0].main_plot.w, AREA.w - 68.0);
}

#[test]
fn golden_custom_style_watermark_countdown() {
    let mut theme = ChartTheme::dark();
    let top = Color::rgb(0x16, 0x22, 0x33);
    let bottom = Color::rgb(0x08, 0x0C, 0x12);
    theme.pane_gradient = Some((top, bottom));
    theme.background = top;
    theme.candle_body_up = Color::rgb(0x1B, 0x3A, 0x6B);
    theme.candle_body_down = Color::rgb(0x5A, 0x1F, 0x2A);
    theme.candle_border_up = Color::rgb(0x7C, 0xC4, 0xFF);
    theme.candle_border_down = Color::rgb(0xFF, 0x8A, 0x9B);
    theme.wick_up = Color::rgb(0x9A, 0xD8, 0xFF);
    theme.wick_down = Color::rgb(0xFF, 0xB3, 0xBF);
    theme.grid_color = Some(Color::rgb(0x24, 0x33, 0x46));
    theme.axis_text_color = Some(Color::rgb(0xD0, 0xD8, 0xE2));
    theme.price_line_color = Some(Color::rgb(0xFF, 0xC8, 0x57));
    let mut chart = golden_candle_chart(theme, 6.0, true);
    chart.watermark = Some(Watermark::new(
        "OCHART DEMO",
        Color::rgba(0x8F, 0xB8, 0xE8, 0x40),
    ));
    chart.countdown = Some(75_000);
    golden("custom_style_watermark_countdown.png", &chart);
}

#[test]
fn golden_minimal_chart_hidden_scales_grid_crosshair_price_line() {
    let mut theme = ChartTheme::dark();
    theme.show_price_axis = false;
    theme.show_time_axis = false;
    theme.show_grid = false;
    theme.show_crosshair = false;
    theme.show_price_line = false;
    let mut chart = golden_candle_chart(theme, 6.0, true);
    chart.watermark = Some(Watermark::new(
        "OCHART",
        Color::rgba(0x95, 0xA4, 0xB6, 0x30),
    ));
    chart.countdown = Some(42_000);
    let tf = chart.transform(0).expect("transform");
    let bar = chart.panes[0].series.sample_at(40).expect("bar");
    chart.pointer_move(
        ochart_render::Point::new(tf.index_to_x(40.0), tf.price_to_y(bar.close)),
        InputModifiers::NONE,
    );
    golden("minimal_chart_hidden_scales.png", &chart);
}

// ---- TradingView interaction parity (P1) --------------------------------------------------

fn plot_bottom(chart: &Chart) -> f32 {
    chart.plot_rect(0).map(|rect| rect.bottom()).unwrap_or(0.0)
}

fn center(rect: Rect) -> Point {
    Point::new(rect.x + rect.w * 0.5, rect.y + rect.h * 0.5)
}

fn parity_chart(bar_count: usize) -> Chart {
    let bars = common::synthetic_bars(bar_count, common::golden_start_ms(), 60_000, 100.0, 0.002);
    let mut chart = Chart::new(
        Rect::new(0.0, 0.0, 1200.0, 700.0),
        SeriesData::new("DEMO:BTCUSD", SeriesKind::Candles, bars),
    );
    chart.panes[0].time_scale = TimeScale::with_bar_width(8.0);
    chart.fit_time_all();
    chart.refresh_scales();
    chart
}

#[test]
fn p1_time_axis_drag_stretches_and_compresses_without_panning() {
    use ochart_engine::{ChartEvent, TimeAxisControl};

    let mut chart = parity_chart(200);
    let layout = chart.layout();
    let axis = layout.time_axis;
    let press = Point::new(axis.x + 300.0, axis.y + axis.h * 0.5);
    let before = chart.transform(0).expect("transform");
    let anchor_index =
        before
            .time
            .x_to_index(press.x, before.plot.x, before.plot.w, before.total_bars);

    assert_eq!(chart.pointer_down(press, InputModifiers::NONE), None);
    assert!(chart.time_axis_controls);
    assert_eq!(chart.time_axis_control_rects().len(), 5);
    assert!(
        chart
            .time_axis_control_at(center(chart.time_axis_control_rects()[1].0))
            .is_some()
    );

    let moved = chart.pointer_move(Point::new(press.x + 60.0, press.y), InputModifiers::NONE);
    assert_eq!(moved, Some(ChartEvent::ViewChanged));
    let wider = chart.transform(0).expect("transform");
    assert!(
        wider.time.bar_width > before.time.bar_width,
        "drag right widens time scale: {} -> {}",
        before.time.bar_width,
        wider.time.bar_width
    );
    let anchor_after = wider
        .time
        .x_to_index(press.x, wider.plot.x, wider.plot.w, wider.total_bars);
    assert!(
        (anchor_after - anchor_index).abs() < 0.05,
        "time-axis drag must not pan the bar under the anchor: {anchor_index} -> {anchor_after}"
    );

    // Dragging back to the press x restores the original bar width exactly (no drift).
    assert_eq!(
        chart.pointer_move(press, InputModifiers::NONE),
        Some(ChartEvent::ViewChanged)
    );
    assert!((chart.transform(0).unwrap().time.bar_width - before.time.bar_width).abs() < 1e-4);

    // Drag left compresses the time scale (narrower bars).
    assert_eq!(
        chart.pointer_move(Point::new(press.x - 60.0, press.y), InputModifiers::NONE),
        Some(ChartEvent::ViewChanged)
    );
    assert!(chart.transform(0).unwrap().time.bar_width < before.time.bar_width);
    chart.pointer_up(Point::new(press.x - 60.0, press.y), InputModifiers::NONE);
    assert!(
        chart.time_axis_controls,
        "controls remain visible after the drag"
    );

    // Clicking the reset control hides them and fits the time scale.
    let reset_rect = chart
        .time_axis_control_rects()
        .into_iter()
        .find(|(_, control)| *control == TimeAxisControl::Reset)
        .expect("reset control")
        .0;
    assert_eq!(
        chart.pointer_down(center(reset_rect), InputModifiers::NONE),
        None
    );
    assert!(!chart.time_axis_controls);
    assert!(chart.transform(0).unwrap().time.bar_width <= before.time.bar_width);
}

#[test]
fn p1_price_axis_drag_freezes_only_the_dragged_pane() {
    use ochart_engine::{ChartEvent, PaneId, PaneModel};

    let mut chart = parity_chart(200);
    let mut second = PaneModel::new(
        PaneId(2),
        "SECOND",
        parity_chart(200).panes[0].series.clone(),
    );
    second.price_scale = PriceScale::manual(50.0, 300.0).expect("manual");
    chart.add_pane(second);
    let layout = chart.layout();
    let axis = layout.plots[0].price_axis;
    let before_range = {
        let s = chart.transform(0).unwrap().price;
        (s.min, s.max)
    };
    let other_before = chart.panes[1].price_scale.clone();
    let press = Point::new(axis.x + axis.w * 0.5, axis.y + axis.h * 0.5);

    assert_eq!(chart.pointer_down(press, InputModifiers::NONE), None);
    assert_eq!(
        chart.pointer_move(Point::new(press.x, press.y - 50.0), InputModifiers::NONE),
        Some(ChartEvent::ViewChanged)
    );
    chart.pointer_up(Point::new(press.x, press.y - 50.0), InputModifiers::NONE);
    let scale = &chart.panes[0].price_scale;
    assert!(!scale.auto, "price-axis drag turns auto-scale off");
    assert!(scale.max - scale.min < before_range.1 - before_range.0);
    assert_eq!(
        chart.panes[1].price_scale, other_before,
        "other panes are independent"
    );

    // Double-click / A re-enables auto-scale and fits visible bars again.
    assert_eq!(chart.toggle_auto_scale(0), Some(true));
    assert!(chart.panes[0].price_scale.auto);
    chart.pointer_move(press, InputModifiers::NONE);
}

#[test]
fn p1_weak_magnet_and_ctrl_toggle_respect_threshold() {
    let mut chart = parity_chart(200);
    let tf = chart.transform(0).expect("transform");
    let bar20 = chart.panes[0].series.sample_at(20).expect("bar");
    let x = tf.index_to_x(20.0);
    let y_near = tf.price_to_y(bar20.high) + 3.0;
    let mut y_far = tf.price_to_y(bar20.high) + 40.0;
    while y_far < plot_bottom(&chart)
        && [bar20.open, bar20.high, bar20.low, bar20.close]
            .iter()
            .any(|price| (tf.price_to_y(*price) - y_far).abs() <= WEAK_MAGNET_PIXELS + 2.0)
    {
        y_far += 1.0;
    }

    chart.set_magnet_mode(MagnetMode::Weak);
    assert_eq!(chart.magnet_mode(), MagnetMode::Weak);
    assert!(chart.magnet, "bool API stays in sync with magnet mode");
    chart.pointer_move(Point::new(x, y_near), InputModifiers::NONE);
    let info = chart.crosshair_info().expect("crosshair");
    assert!(info.snapped_to_ohlc, "weak magnet snaps within threshold");
    assert_eq!(info.price, bar20.high);

    chart.pointer_move(Point::new(x, y_far), InputModifiers::NONE);
    let info = chart.crosshair_info().expect("crosshair");
    assert!(
        !info.snapped_to_ohlc,
        "weak magnet stays free past threshold"
    );
    assert!((info.price - tf.y_to_price(y_far)).abs() < 1e-6);

    // Ctrl temporarily forces strong snapping at the same pointer position; releasing Ctrl
    // immediately restores the free price without another mouse move.
    assert!(chart.set_snap_modifier(true));
    let info = chart.crosshair_info().expect("crosshair");
    assert!(info.snapped_to_ohlc);
    assert!(chart.set_snap_modifier(false));
    let info = chart.crosshair_info().expect("crosshair");
    assert!(!info.snapped_to_ohlc);
    assert!((info.price - tf.y_to_price(y_far)).abs() < 1e-6);
    chart.set_magnet(false);
    assert_eq!(chart.magnet_mode(), MagnetMode::Off);
}

#[test]
fn p1_display_list_for_frame_reuses_base_and_matches_full_list() {
    let mut chart = parity_chart(10_000);
    let plot = chart.plot_rect(0).expect("plot");
    chart.pointer_move(
        Point::new(plot.x + 200.0, plot.y + 150.0),
        InputModifiers::NONE,
    );
    let first = chart.display_list_for_frame();
    let full = chart.build_display_list();
    if first.items.len() != full.items.len() {
        panic!(
            "len {} vs {}\ncached tail={:#?}\nfull tail={:#?}",
            first.items.len(),
            full.items.len(),
            &first.items[first.items.len().saturating_sub(8)..],
            &full.items[full.items.len().saturating_sub(8)..]
        );
    }
    for (i, (a, b)) in first.items.iter().zip(full.items.iter()).enumerate() {
        if a != b {
            panic!("first diff at {i}:\n  cached={a:?}\n  full  ={b:?}");
        }
    }

    for step in 0..12usize {
        chart.pointer_move(
            Point::new(plot.x + 220.0 + step as f32 * 6.0, plot.y + 160.0),
            InputModifiers::NONE,
        );
        let cached = chart.display_list_for_frame();
        let full = chart.build_display_list();
        assert_eq!(
            cached.items.len(),
            full.items.len(),
            "step {step} length mismatch"
        );
        for (i, (a, b)) in cached.items.iter().zip(full.items.iter()).enumerate() {
            if a != b {
                panic!("step {step} first diff at {i}:\n  cached={a:?}\n  full  ={b:?}");
            }
        }
    }
    // A view change invalidates the cached base list.
    assert!(chart.zoom_in());
    assert_eq!(
        chart.display_list_for_frame().items,
        chart.build_display_list().items
    );
}

#[test]
fn p1_shift_wheel_pans_and_panning_is_one_to_one() {
    let mut chart = parity_chart(10_000);
    chart.panes[0].time_scale = TimeScale::with_bar_width(8.0);
    let tf = chart.transform(0).expect("transform");
    let plot = tf.plot;
    let anchor = Point::new(plot.x + 300.0, plot.y + 150.0);
    let offset_before = chart.panes[0].time_scale.right_offset;
    assert_eq!(
        chart.wheel(anchor, 120.0, InputModifiers::shift()),
        Some(ChartEvent::ViewChanged)
    );
    assert!(chart.panes[0].time_scale.right_offset < offset_before);
    assert!((chart.panes[0].time_scale.bar_width - tf.time.bar_width).abs() < 1e-6);

    // 1:1 pointer pan: the bar under a fixed pixel shifts by exactly dx / bar_width.
    let before_x = chart.transform(0).unwrap().time.x_to_index(
        anchor.x,
        plot.x,
        plot.w,
        chart.panes[0].series.total_slots(),
    );
    chart.pointer_down(anchor, InputModifiers::NONE);
    assert_eq!(
        chart.pointer_move(Point::new(anchor.x + 40.0, anchor.y), InputModifiers::NONE),
        Some(ChartEvent::ViewChanged)
    );
    chart.pointer_up(Point::new(anchor.x + 40.0, anchor.y), InputModifiers::NONE);
    let after = chart.transform(0).unwrap();
    let after_x = after
        .time
        .x_to_index(anchor.x, plot.x, plot.w, after.total_bars);
    assert!(
        ((before_x - after_x) - 40.0 / after.time.bar_width).abs() < 1e-3,
        "pan drift: expected {:.4}, got {:.4}",
        40.0 / after.time.bar_width,
        before_x - after_x
    );
}

#[test]
fn p1_keyboard_view_helpers_and_scale_modes() {
    use ochart_engine::PriceScaleMode;

    let mut chart = parity_chart(10_000);
    let before = chart.panes[0].time_scale.right_offset;
    assert!(chart.pan_by_bars(1.0));
    assert!((chart.panes[0].time_scale.right_offset - before - 1.0).abs() < 1e-4);
    assert!(chart.jump_to_first());
    let first_offset = chart.panes[0].time_scale.right_offset;
    assert!(first_offset < before);
    assert!(chart.jump_to_last());
    assert_eq!(
        chart.panes[0].time_scale.right_offset,
        TimeScale::DEFAULT_RIGHT_OFFSET
    );

    assert_eq!(chart.toggle_log_scale(0), Some(true));
    assert!(chart.panes[0].price_scale.log);
    assert_eq!(chart.toggle_log_scale(0), Some(false));
    assert_eq!(chart.toggle_invert_scale(0), Some(true));
    assert!(chart.panes[0].price_scale.invert);
    assert!(chart.set_price_scale_mode(0, PriceScaleMode::Percent));
    assert_eq!(chart.panes[0].price_scale.mode, PriceScaleMode::Percent);
    assert_eq!(chart.toggle_auto_scale(0), Some(false));
    assert!(!chart.panes[0].price_scale.auto);
    assert_eq!(chart.toggle_auto_scale(0), Some(true));
    assert!(chart.panes[0].price_scale.auto);
}

#[test]
fn p1_display_list_cache_invalidates_on_in_place_bar_and_study_color_changes() {
    use ochart_engine::{PlotKind, StudyPlot};

    let mut chart = parity_chart(120);
    let plot = chart.plot_rect(0).expect("plot");
    chart.pointer_move(
        Point::new(plot.x + 200.0, plot.y + 150.0),
        InputModifiers::NONE,
    );
    let baseline = chart.display_list_for_frame();
    assert_eq!(baseline.items, chart.build_display_list().items);

    // Same-length interior bar replacement with an unchanged last bar (gap-heal path):
    // revision bump must invalidate the cached base and emit the changed candle/volume.
    let mut bars = chart.panes[0].series.bars.clone();
    let last_time = bars.last().expect("last").time();
    let last_close = bars.last().expect("last").close();
    bars[40] = ochart_core::ClosedBar::new(bars[40].time(), 50.0, 60.0, 40.0, 55.0, 999.0)
        .expect("replacement bar");
    assert_eq!(bars.last().expect("last").time(), last_time);
    assert_eq!(bars.last().expect("last").close(), last_close);
    chart.panes[0].series.replace_bars(bars);
    chart.refresh_scales();
    let replaced = chart.display_list_for_frame();
    assert_ne!(
        replaced.items, baseline.items,
        "interior bar change was cached"
    );
    assert_eq!(replaced.items, chart.build_display_list().items);

    // Study colour change (public field mutation) must also produce a fresh display list.
    chart.panes[0].add_study(StudyPlot::overlay(
        "sma",
        "sma20",
        "SMA 20",
        PlotKind::Line,
        Color::rgb(0x11, 0x22, 0x33),
        vec![100.0; 120],
    ));
    let before_color = chart.display_list_for_frame();
    assert_eq!(before_color.items, chart.build_display_list().items);
    chart.panes[0].studies[0].color = Color::rgb(0xEE, 0xDD, 0xCC);
    let after_color = chart.display_list_for_frame();
    assert_ne!(
        after_color.items, before_color.items,
        "study colour change was cached"
    );
    assert_eq!(after_color.items, chart.build_display_list().items);
}

#[test]
fn p1_09_price_axis_a_and_l_badges_toggle_auto_and_log_scale() {
    use ochart_engine::PriceAxisControl;

    let mut chart = parity_chart(200);
    let rects = chart.price_axis_control_rects();
    assert_eq!(
        rects.len(),
        2,
        "A and L badges must be visible on the price axis"
    );
    assert_eq!(rects[0].1, PriceAxisControl::AutoScale);
    assert_eq!(rects[1].1, PriceAxisControl::Logarithmic);
    assert!(rects[0].2, "auto-scale badge is active by default");
    assert!(!rects[1].2, "log badge is inactive by default");

    let a_center = Point::new(
        rects[0].0.x + rects[0].0.w * 0.5,
        rects[0].0.y + rects[0].0.h * 0.5,
    );
    let l_center = Point::new(
        rects[1].0.x + rects[1].0.w * 0.5,
        rects[1].0.y + rects[1].0.h * 0.5,
    );
    assert_eq!(
        chart.price_axis_control_at(a_center),
        Some(PriceAxisControl::AutoScale)
    );
    assert_eq!(
        chart.price_axis_control_at(l_center),
        Some(PriceAxisControl::Logarithmic)
    );

    chart.pointer_down(a_center, InputModifiers::NONE);
    assert!(!chart.panes[0].price_scale.auto);
    assert!(!chart.price_axis_control_rects()[0].2);
    chart.pointer_down(l_center, InputModifiers::NONE);
    assert!(chart.panes[0].price_scale.log);
    assert!(chart.price_axis_control_rects()[1].2);
    chart.pointer_down(a_center, InputModifiers::NONE);
    assert!(chart.panes[0].price_scale.auto);
    chart.pointer_down(l_center, InputModifiers::NONE);
    assert!(!chart.panes[0].price_scale.log);
}

#[test]
fn p1_13_time_axis_scroll_buttons_pan_without_resizing() {
    use ochart_engine::TimeAxisControl;

    let mut chart = parity_chart(200);
    chart.time_axis_controls = true;
    let rects = chart.time_axis_control_rects();
    let scroll_left = rects
        .iter()
        .find(|(_, control)| *control == TimeAxisControl::ScrollLeft);
    let scroll_right = rects
        .iter()
        .find(|(_, control)| *control == TimeAxisControl::ScrollRight);
    assert!(scroll_left.is_some() && scroll_right.is_some());
    let width_before = chart.panes[0].time_scale.bar_width;
    let offset_before = chart.panes[0].time_scale.right_offset;
    let (left_rect, _) = scroll_left.expect("left");
    chart.pointer_down(
        Point::new(left_rect.x + 1.0, left_rect.y + 1.0),
        InputModifiers::NONE,
    );
    assert_eq!(chart.panes[0].time_scale.right_offset, offset_before);
    assert!((chart.panes[0].time_scale.bar_width - width_before).abs() < 1e-4);
}

#[test]
fn p1_10_lock_price_to_bar_ratio_couples_manual_price_range_to_bar_width() {
    let mut chart = parity_chart(200);
    let width_before = chart.panes[0].time_scale.bar_width;
    let range_before = chart.panes[0].price_scale.max - chart.panes[0].price_scale.min;
    assert_eq!(chart.toggle_price_bar_ratio_lock(0), Some(true));
    assert!(chart.price_bar_ratio_lock);
    assert!(!chart.panes[0].price_scale.auto);
    chart.panes[0].time_scale.bar_width = width_before * 2.0;
    chart.refresh_scales();
    let range_after = chart.panes[0].price_scale.max - chart.panes[0].price_scale.min;
    assert!(
        (range_after / range_before - 2.0).abs() < 1e-3,
        "price range must scale with bar width: {range_before} -> {range_after}"
    );
    assert_eq!(chart.toggle_price_bar_ratio_lock(0), Some(false));
    assert!(!chart.price_bar_ratio_lock);
}

#[test]
fn p1_10_move_scale_to_left_places_price_axis_before_plot() {
    let mut chart = parity_chart(200);
    assert!(!chart.price_scale_on_left);
    let right = chart.layout().plots[0].price_axis.x;
    let plot_x = chart.layout().plots[0].main_plot.x;
    assert!(right > plot_x);
    chart.set_price_scale_on_left(true);
    let layout = chart.layout();
    assert!(layout.plots[0].price_axis.x < layout.plots[0].main_plot.x);
    assert_eq!(
        layout.plots[0].price_axis.right(),
        layout.plots[0].main_plot.x
    );
    chart.set_price_scale_on_left(false);
    assert!(chart.layout().plots[0].price_axis.x > chart.layout().plots[0].main_plot.x);
}
