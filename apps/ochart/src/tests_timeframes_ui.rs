//! Regression tests for the TradingView-style timeframe menu and trade-derived bars
//! (P3-01..P3-08, P3-13).

use ochart_adapters::{AssetClass, TradeHistorySupport, VenueDescriptor};
use ochart_core::{ClosedBar, Timeframe, Trade};

use crate::timeframe_menu::{
    SEARCH_PLACEHOLDER, compact_rows, edit_list_rows, format_favourites, interval_capability,
    parse_custom_interval, parse_favourites,
};
use crate::trade_bars::{TradeBarBuilder, infer_min_tick, uses_trade_feed};

fn trade(time: i64, price: f64, qty: f64) -> Trade {
    Trade::new(time, price, qty, None, None::<String>).expect("valid trade")
}

fn descriptor_with_trades(support: TradeHistorySupport) -> VenueDescriptor {
    let mut builder = VenueDescriptor::builder("testvenue", "TEST", "Test", AssetClass::Crypto)
        .history_note("test")
        .rate_limit(
            ochart_adapters::RateLimitSpec::new("history", 100, 1_000, 5.0, 1.0, 1.0, "test")
                .expect("rate limit"),
        )
        .terms_class("test")
        .attribution_text("Test")
        .docs_url("https://example.invalid/api")
        .payload_notes("test")
        .trade_feed(support, "raw trade feed note");
    for timeframe in Timeframe::ALL {
        builder = builder.interval(timeframe, "1m", ochart_adapters::IntervalMode::Native);
    }
    builder.build().expect("descriptor")
}

fn plain_descriptor() -> VenueDescriptor {
    let mut builder = VenueDescriptor::builder("demo", "DEMO", "Demo", AssetClass::Crypto)
        .history_note("test")
        .rate_limit(
            ochart_adapters::RateLimitSpec::new("history", 100, 1_000, 5.0, 1.0, 1.0, "test")
                .expect("rate limit"),
        )
        .terms_class("test")
        .attribution_text("Test")
        .docs_url("https://example.invalid/api")
        .payload_notes("test");
    for timeframe in Timeframe::ALL {
        builder = builder.interval(timeframe, "1m", ochart_adapters::IntervalMode::Native);
    }
    builder.build().expect("descriptor")
}

#[test]
fn grouped_dropdown_contains_every_tradingview_preset_in_order() {
    let rows = compact_rows(
        &Timeframe::DEFAULT_FAVORITES,
        &Timeframe::ALL_PRESETS,
        Some(&descriptor_with_trades(TradeHistorySupport::TimeRange {
            max_trades: 1000,
        })),
        true,
        Timeframe::M1,
    );
    let by_group = |group: &str| -> Vec<Timeframe> {
        rows.iter()
            .filter(|row| row.group == Some(group))
            .map(|row| row.timeframe)
            .collect()
    };
    assert_eq!(by_group("SECONDS"), Timeframe::SECONDS_PRESETS);
    assert_eq!(by_group("MINUTES"), Timeframe::MINUTES_PRESETS);
    assert_eq!(by_group("HOURS"), Timeframe::HOURS_PRESETS);
    assert_eq!(by_group("DAYS"), Timeframe::DAY_PRESETS);
    assert_eq!(by_group("TICKS"), Timeframe::TICK_PRESETS);
    assert_eq!(by_group("RANGES"), Timeframe::RANGE_PRESETS);
    assert_eq!(
        rows.iter()
            .filter(|row| row.group == Some("FAVOURITES"))
            .map(|row| row.timeframe)
            .collect::<Vec<_>>(),
        Timeframe::DEFAULT_FAVORITES
    );
    assert!(rows.iter().all(|row| row.enabled));
}

#[test]
fn favourites_round_trip_through_prefs_text() {
    assert_eq!(
        format_favourites(&Timeframe::DEFAULT_FAVORITES),
        "1m,5m,15m,1h,4h,1d,1w,1M"
    );
    assert_eq!(
        parse_favourites(&format_favourites(&Timeframe::DEFAULT_FAVORITES)),
        Timeframe::DEFAULT_FAVORITES
    );
    assert_eq!(
        parse_favourites("bad,0m,1D,7m,,10R"),
        vec![Timeframe::D1, Timeframe::Minutes(7), Timeframe::Ranges(10)]
    );
}

#[test]
fn custom_interval_entry_accepts_valid_units_and_rejects_invalid() {
    assert_eq!(SEARCH_PLACEHOLDER, "Search or add: 5m, 2h, 1D");
    for (input, expected) in [
        ("1s", Timeframe::Seconds(1)),
        ("45s", Timeframe::Seconds(45)),
        ("7m", Timeframe::Minutes(7)),
        ("2h", Timeframe::Hours(2)),
        ("1D", Timeframe::D1),
        ("3D", Timeframe::Days(3)),
        ("2W", Timeframe::Weeks(2)),
        ("3M", Timeframe::Months(3)),
        ("25T", Timeframe::Ticks(25)),
        ("50R", Timeframe::Ranges(50)),
        ("5", Timeframe::M5),
        ("120", Timeframe::Minutes(120)),
    ] {
        assert_eq!(parse_custom_interval(input), Ok(expected), "input {input}");
    }
    for bad in [
        "", "0m", "10001m", "86401s", "121M", "0R", "1x", "1.5m", "m5", "abc",
    ] {
        let error = parse_custom_interval(bad).expect_err("must reject");
        assert!(!error.trim().is_empty(), "inline error for {bad}");
    }
    assert!(
        parse_custom_interval("0m")
            .expect_err("zero")
            .contains("at least 1")
    );
    // Non-ASCII input must never panic on byte slicing.
    assert!(parse_custom_interval("5é").is_err());
    assert!(parse_custom_interval("5µm").is_err());
}

#[test]
fn disabled_entries_explain_missing_trade_feed_and_limited_history() {
    let no_trades = plain_descriptor();
    for tf in [
        Timeframe::Seconds(5),
        Timeframe::Ticks(10),
        Timeframe::Ranges(10),
    ] {
        let capability = interval_capability(Some(&no_trades), true, tf);
        assert!(
            !capability.enabled(),
            "{} must be disabled",
            tf.display_code()
        );
        assert!(!capability.note().is_empty());
    }
    assert!(interval_capability(Some(&no_trades), true, Timeframe::Months(3)).enabled());
    let rows = compact_rows(
        &Timeframe::DEFAULT_FAVORITES,
        &Timeframe::ALL_PRESETS,
        Some(&no_trades),
        true,
        Timeframe::M1,
    );
    for row in rows.iter().filter(|row| {
        row.group == Some("TICKS") || row.group == Some("RANGES") || row.group == Some("SECONDS")
    }) {
        assert!(!row.enabled);
        assert!(!row.note.is_empty());
    }
    let edit = edit_list_rows(
        &Timeframe::DEFAULT_FAVORITES,
        &Timeframe::ALL_PRESETS,
        Some(&descriptor_with_trades(TradeHistorySupport::StreamOnly)),
        true,
    );
    let tick = edit
        .iter()
        .find(|row| row.timeframe == Timeframe::Ticks(10))
        .expect("tick row");
    assert!(tick.enabled);
    assert!(tick.note.to_lowercase().contains("raw trade feed note"));
}

#[test]
fn trade_defined_and_second_intervals_use_the_trade_feed() {
    assert!(uses_trade_feed(Timeframe::Seconds(5)));
    assert!(uses_trade_feed(Timeframe::Ticks(10)));
    assert!(uses_trade_feed(Timeframe::Ranges(10)));
    assert!(!uses_trade_feed(Timeframe::M1));
    assert!(!uses_trade_feed(Timeframe::Months(3)));
}

#[test]
fn seconds_bars_build_from_raw_trades_without_inventing_buckets() {
    let trades = vec![
        trade(1_000, 100.0, 1.0),
        trade(1_500, 101.0, 2.0),
        trade(2_000, 99.0, 1.0),
        trade(5_000, 102.0, 1.0),
    ];
    let (mut builder, history) = TradeBarBuilder::from_trades(Timeframe::Seconds(1), None, &trades)
        .expect("second bars from trades");
    assert_eq!(
        history.closed.len(),
        2,
        "two 1s buckets completed: 1000ms and 2000ms"
    );
    assert_eq!(history.closed[0].time(), 1_000);
    assert_eq!(history.closed[0].open(), 100.0);
    assert_eq!(history.closed[0].high(), 101.0);
    assert_eq!(history.closed[0].low(), 100.0);
    assert_eq!(history.closed[0].close(), 101.0);
    assert_eq!(history.closed[0].volume(), 3.0);
    assert_eq!(history.closed[1].time(), 2_000);
    assert_eq!(history.closed[1].open(), 99.0);
    assert_eq!(history.closed[1].close(), 99.0);
    assert_eq!(history.first_trade_time, Some(1_000));
    let forming = history.forming.expect("forming 5000ms bar");
    assert_eq!(forming.time(), 5_000);
    let update = builder
        .apply_trades(&[trade(5_200, 103.0, 1.0), trade(6_500, 105.0, 1.0)])
        .expect("live trades");
    assert_eq!(update.closed.len(), 1);
    assert_eq!(update.closed[0].time(), 5_000);
    assert_eq!(update.closed[0].close(), 103.0);
    assert_eq!(update.forming.map(|bar| bar.time()), Some(6_000));
    let _: Option<ClosedBar> = None;
}

#[test]
fn range_bars_build_from_raw_trades_with_inferred_min_tick() {
    let trades = vec![
        trade(1_000, 100.0, 1.0),
        trade(1_100, 100.5, 1.0),
        trade(1_200, 101.0, 2.0),
        trade(1_300, 100.0, 1.0),
    ];
    assert_eq!(infer_min_tick(&trades), Some(0.5));
    let (_builder, history) = TradeBarBuilder::from_trades(Timeframe::Ranges(2), None, &trades)
        .expect("range bars from trades");
    assert_eq!(history.closed.len(), 1);
    assert_eq!(history.closed[0].time(), 1_000);
    assert_eq!(history.closed[0].open(), 100.0);
    assert_eq!(history.closed[0].high(), 101.0);
    assert_eq!(history.closed[0].close(), 101.0);
    assert_eq!(history.closed[0].volume(), 4.0);
    assert_eq!(history.forming.map(|bar| bar.time()), Some(1_300));
}

#[test]
fn tick_bars_still_build_from_raw_trades() {
    let trades = vec![
        trade(1_000, 10.0, 1.0),
        trade(1_100, 11.0, 2.0),
        trade(1_200, 12.0, 3.0),
    ];
    let (_builder, history) =
        TradeBarBuilder::from_trades(Timeframe::Ticks(2), None, &trades).expect("tick bars");
    assert_eq!(history.closed.len(), 1);
    assert_eq!(history.closed[0].close(), 11.0);
    assert_eq!(history.forming.unwrap().time(), 1_200);
}
