//! P3 timeframe, session alignment and range-bar regression tests.

use ochart_core::{ClosedBar, FormingBar, SessionCalendar, Timeframe, Trade, TradeSide, Weekday};
use ochart_data::aggregate::{
    aggregate_closed, aggregate_with_forming, aggregate_with_forming_and_session, can_aggregate,
};
use ochart_data::range::{
    RangeBarBuilder, RangeBuildError, RangeHistory, RangeUpdate, build_aligned_range_bars,
    build_range_history,
};

fn trade(time: i64, price: f64, quantity: f64, id: &str) -> Trade {
    Trade::new(time, price, quantity, Some(TradeSide::Buy), Some(id)).expect("valid trade")
}

#[test]
fn full_preset_catalogue_covers_parity_p3_01_to_p3_06() {
    let seconds: Vec<String> = Timeframe::SECONDS_PRESETS
        .iter()
        .map(|tf| tf.code())
        .collect();
    assert_eq!(seconds, ["1s", "5s", "10s", "15s", "30s", "45s"]);
    let minutes: Vec<String> = Timeframe::MINUTES_PRESETS
        .iter()
        .map(|tf| tf.code())
        .collect();
    assert_eq!(
        minutes,
        ["1m", "2m", "3m", "5m", "10m", "15m", "30m", "45m"]
    );
    let hours: Vec<String> = Timeframe::HOURS_PRESETS
        .iter()
        .map(|tf| tf.code())
        .collect();
    assert_eq!(hours, ["1h", "2h", "3h", "4h"]);
    let days: Vec<String> = Timeframe::DAY_PRESETS.iter().map(|tf| tf.code()).collect();
    assert_eq!(days, ["1d", "1w", "1M", "3M", "6M", "12M"]);
    let day_labels: Vec<String> = Timeframe::DAY_PRESETS
        .iter()
        .map(|tf| tf.display_code())
        .collect();
    assert_eq!(day_labels, ["1D", "1W", "1M", "3M", "6M", "12M"]);
    let ticks: Vec<String> = Timeframe::TICK_PRESETS.iter().map(|tf| tf.code()).collect();
    assert_eq!(ticks, ["1T", "10T", "100T", "1000T"]);
    let ranges: Vec<String> = Timeframe::RANGE_PRESETS
        .iter()
        .map(|tf| tf.code())
        .collect();
    assert_eq!(ranges, ["1R", "10R", "100R", "1000R"]);
    assert_eq!(Timeframe::DEFAULT_FAVORITES.len(), 8);
    assert_eq!(
        Timeframe::DEFAULT_FAVORITES,
        [
            Timeframe::M1,
            Timeframe::M5,
            Timeframe::M15,
            Timeframe::H1,
            Timeframe::H4,
            Timeframe::D1,
            Timeframe::W1,
            Timeframe::Months(1),
        ]
    );
    let groups = Timeframe::GROUPS;
    assert_eq!(groups.len(), 6);
    assert_eq!(groups[0].0, "SECONDS");
    assert_eq!(groups[1].0, "MINUTES");
    assert_eq!(groups[2].0, "HOURS");
    assert_eq!(groups[3].0, "DAYS");
    assert_eq!(groups[4].0, "TICKS");
    assert_eq!(groups[5].0, "RANGES");
    assert_eq!(groups[0].1.len(), 6);
    assert_eq!(groups[3].1.len(), 6);
    assert_eq!(Timeframe::ALL_PRESETS.len(), 32);
    for tf in Timeframe::ALL_PRESETS {
        let parsed: Timeframe = tf.code().parse().expect("canonical code parses");
        assert_eq!(parsed, tf, "round trip for {}", tf.code());
        assert_eq!(tf.to_string(), tf.code());
    }
}

#[test]
fn custom_interval_parsing_validates_bounds_and_kind_helpers() {
    let cases = [
        ("1s", Timeframe::Seconds(1)),
        ("7s", Timeframe::Seconds(7)),
        ("45s", Timeframe::Seconds(45)),
        ("2m", Timeframe::Minutes(2)),
        ("3m", Timeframe::Minutes(3)),
        ("7m", Timeframe::Minutes(7)),
        ("45m", Timeframe::Minutes(45)),
        ("2h", Timeframe::Hours(2)),
        ("3h", Timeframe::Hours(3)),
        ("7h", Timeframe::Hours(7)),
        ("3D", Timeframe::Days(3)),
        ("7D", Timeframe::Days(7)),
        ("1D", Timeframe::D1),
        ("1d", Timeframe::D1),
        ("1W", Timeframe::W1),
        ("1w", Timeframe::W1),
        ("1M", Timeframe::Months(1)),
        ("3M", Timeframe::Months(3)),
        ("6M", Timeframe::Months(6)),
        ("12M", Timeframe::Months(12)),
        ("7T", Timeframe::Ticks(7)),
        ("7R", Timeframe::Ranges(7)),
        ("1000R", Timeframe::Ranges(1000)),
    ];
    for (code, expected) in cases {
        let parsed: Timeframe = code.parse().unwrap_or_else(|_| panic!("parse {code}"));
        assert_eq!(parsed, expected, "code {code}");
        assert_eq!(parsed.code(), expected.code(), "canonical code for {code}");
    }
    assert!(Timeframe::Seconds(5).is_seconds());
    assert!(!Timeframe::M5.is_seconds());
    assert!(Timeframe::Ranges(10).is_range());
    assert_eq!(Timeframe::Ranges(10).range_count(), Some(10));
    assert!(!Timeframe::Ticks(10).is_range());
    assert_eq!(Timeframe::Seconds(5).duration_ms(), Some(5_000));
    assert_eq!(Timeframe::Minutes(7).duration_ms(), Some(420_000));
    assert_eq!(Timeframe::Hours(3).duration_ms(), Some(3 * 3_600_000));
    assert_eq!(Timeframe::Days(3).duration_ms(), Some(3 * 86_400_000));
    assert_eq!(Timeframe::Months(3).duration_ms(), Some(90 * 86_400_000));
    assert_eq!(Timeframe::Ranges(10).duration_ms(), None);
    assert_eq!(Timeframe::Ranges(10).bucket_start(0), None);
    assert_eq!(Timeframe::Ticks(10).duration_ms(), None);
    for invalid in [
        "", "0s", "0m", "0h", "0D", "0T", "0R", "01s", "01R", "-1s", "+1s", "1.5m", "1 s", "1S",
        "1r", "1t", "1000001R", "86401s", "10001m", "2401h", "36501D", "121M", "1Y",
    ] {
        assert!(
            invalid.parse::<Timeframe>().is_err(),
            "{invalid:?} must be rejected"
        );
    }
    assert_eq!(Timeframe::seconds(0), None);
    assert_eq!(Timeframe::seconds(1), Some(Timeframe::Seconds(1)));
    assert_eq!(Timeframe::ranges(1_000_001), None);
    assert_eq!(Timeframe::ranges(10), Some(Timeframe::Ranges(10)));
}

#[test]
fn sub_day_presets_bucket_deterministically_from_finest_source() {
    let day = 1_767_225_600_000; // 2026-01-01T00:00Z
    assert_eq!(
        Timeframe::Seconds(5).bucket_start(day + 6_999),
        Some(day + 5_000)
    );
    assert_eq!(
        Timeframe::Seconds(5).bucket_start(day - 1),
        Some(day - 5_000)
    );
    assert_eq!(
        Timeframe::Minutes(3).bucket_start(day + 7 * 60_000),
        Some(day + 6 * 60_000)
    );
    assert_eq!(
        Timeframe::Hours(2).bucket_start(day + 3 * 3_600_000),
        Some(day + 2 * 3_600_000)
    );
    assert!(can_aggregate(Timeframe::Seconds(1), Timeframe::Seconds(5)));
    assert!(can_aggregate(Timeframe::Seconds(5), Timeframe::M1));
    assert!(can_aggregate(Timeframe::Seconds(5), Timeframe::Minutes(3)));
    assert!(!can_aggregate(Timeframe::Seconds(7), Timeframe::Minutes(3)));
    assert!(!can_aggregate(Timeframe::M1, Timeframe::Ranges(10)));
    let bars: Vec<ClosedBar> = (0..5)
        .map(|i| {
            ClosedBar::new(
                day + i * 5_000,
                100.0 + i as f64,
                105.0,
                99.0,
                101.0 + i as f64,
                1.0,
            )
            .expect("second bar")
        })
        .collect();
    let out = aggregate_closed(Timeframe::Seconds(5), Timeframe::Seconds(25), &bars);
    assert_eq!(out.len(), 1);
    assert_eq!(out[0].time(), day);
    assert_eq!(out[0].volume(), 5.0);
}

#[test]
fn session_calendar_aligns_weeks_months_and_session_open() {
    let utc = SessionCalendar::utc();
    assert_eq!(utc.timezone_name(), "UTC");
    assert_eq!(utc.open_minute_local(), 0);
    assert_eq!(utc.week_start(), Weekday::Monday);
    // 2026-01-01 is Thursday; Monday of that week is 2025-12-29.
    let thursday = 1_767_225_600_000;
    let monday = thursday - 3 * 86_400_000;
    assert_eq!(
        Timeframe::W1.bucket_start_with_session(thursday, &utc),
        Some(monday)
    );
    // Calendar months: 1M and 3M align to Jan 1 / Apr 1 / Jul 1 / Oct 1.
    let april_first = 1_775_001_600_000;
    assert_eq!(
        Timeframe::Months(3).bucket_start_with_session(thursday, &utc),
        Some(thursday)
    );
    assert_eq!(
        Timeframe::Months(3).bucket_bounds_with_session(april_first, &utc),
        Some((april_first, april_first + 91 * 86_400_000))
    );
    let (start, end) = Timeframe::Months(1)
        .bucket_bounds_with_session(april_first + 86_400_000, &utc)
        .expect("bounds");
    assert_eq!(start, april_first);
    assert_eq!(end, april_first + 30 * 86_400_000);
    // Exchange session open at 09:30 America/New_York (14:30 UTC in winter).
    let ny = SessionCalendar::new("America/New_York", 9 * 60 + 30, Weekday::Monday)
        .expect("New York session");
    let open_winter = thursday + 14 * 3_600_000 + 30 * 60_000;
    assert_eq!(
        Timeframe::D1.bucket_start_with_session(open_winter, &ny),
        Some(open_winter)
    );
    assert_eq!(
        Timeframe::D1.bucket_start_with_session(open_winter - 1, &ny),
        Some(open_winter - 86_400_000)
    );
    assert_eq!(
        Timeframe::D1.bucket_start_with_session(open_winter - 1, &ny),
        Some(open_winter - 86_400_000)
    );
    assert!(
        Timeframe::M1
            .bucket_start_with_session(open_winter, &ny)
            .is_some()
    );
    assert_eq!(
        Timeframe::Seconds(1).bucket_start_with_session(open_winter, &ny),
        Some(open_winter)
    );
}

#[test]
fn calendar_month_aggregation_from_daily_never_uses_wrong_day_counts() {
    // January (31 days) and February (28 days in 2026) from daily bars.
    let jan1 = 1_767_225_600_000;
    let bars: Vec<ClosedBar> = (0..(31 + 28))
        .map(|i| {
            ClosedBar::new(
                jan1 + i * 86_400_000,
                100.0 + i as f64,
                105.0 + i as f64,
                99.0 + i as f64,
                101.0 + i as f64,
                1.0,
            )
            .expect("daily bar")
        })
        .collect();
    let out = aggregate_closed(Timeframe::D1, Timeframe::Months(1), &bars);
    assert_eq!(out.len(), 2);
    assert_eq!(out[0].time(), jan1);
    assert_eq!(out[0].volume(), 31.0);
    assert_eq!(out[0].close(), bars[30].close());
    assert_eq!(out[1].time(), jan1 + 31 * 86_400_000);
    assert_eq!(out[1].volume(), 28.0);
    assert_eq!(out[1].close(), bars[58].close());
    // No lookahead: a forming bar on Feb 28 must not alter the closed Jan bar and must be
    // reported as a provisional February bar at the February bucket start.
    let feb_bucket = jan1 + 31 * 86_400_000;
    let partial = FormingBar::new(
        feb_bucket + 27 * 86_400_000,
        500.0,
        510.0,
        490.0,
        505.0,
        2.0,
    )
    .expect("forming");
    let (closed, forming) = aggregate_with_forming(
        Timeframe::D1,
        Timeframe::Months(1),
        &bars[..31 + 27],
        Some(&partial),
    );
    assert_eq!(closed.len(), 1);
    assert_eq!(closed[0].time(), jan1);
    let forming = forming.expect("forming month");
    assert_eq!(forming.time(), feb_bucket);
    assert_eq!(forming.close(), 505.0);
}

#[test]
fn range_bars_close_on_minimum_tick_move_from_bar_reference_and_never_invent_trades() {
    // min_tick 0.5, 10R -> threshold 5.0 from first trade price (100.0).
    let trades = vec![
        trade(1_000, 100.0, 1.0, "1"),
        trade(1_100, 102.0, 2.0, "2"),
        trade(1_200, 99.0, 0.5, "3"),
        trade(1_300, 105.0, 3.0, "4"), // triggers +5.0 from 100.0
        trade(1_400, 106.0, 1.0, "5"),
    ];
    let history: RangeHistory = build_range_history(10, 0.5, &trades).expect("range history");
    assert_eq!(history.closed.len(), 1);
    let bar = &history.closed[0];
    assert_eq!(bar.time(), 1_000);
    assert_eq!(bar.open(), 100.0);
    assert_eq!(bar.high(), 105.0);
    assert_eq!(bar.low(), 99.0);
    assert_eq!(bar.close(), 105.0);
    assert_eq!(bar.volume(), 6.5);
    assert_eq!(history.trades, 5);
    assert_eq!(history.forming_trades, 1);
    let forming = history.forming.expect("forming bar");
    assert_eq!(forming.time(), 1_400);
    assert_eq!(forming.open(), 106.0);
    assert_eq!(forming.close(), 106.0);
    assert_eq!(forming.volume(), 1.0);
    // A tiny move below threshold must not close a bar (no synthetic/invented bars).
    let quiet = vec![
        trade(1_000, 100.0, 1.0, "1"),
        trade(1_100, 104.5, 1.0, "2"),
        trade(1_200, 95.5, 1.0, "3"),
    ];
    let quiet_history = build_range_history(10, 0.5, &quiet).expect("quiet");
    assert!(quiet_history.closed.is_empty());
    assert_eq!(quiet_history.forming_trades, 3);
    assert_eq!(quiet_history.forming.expect("forming").high(), 104.5);
    assert_eq!(quiet_history.forming.expect("forming").low(), 95.5);
}

#[test]
fn range_bar_builder_deduplicates_drops_late_trades_and_handles_downside_trigger() {
    let trades = vec![
        trade(1_000, 100.0, 1.0, "1"),
        trade(1_100, 98.0, 2.0, "2"),
        trade(1_200, 95.0, 0.5, "3"), // triggers -5.0 from 100.0
        trade(1_300, 93.0, 1.0, "4"),
        trade(1_300, 93.0, 1.0, "4"), // exact duplicate
    ];
    let (mut builder, history) = RangeBarBuilder::from_history(10, 0.5, &trades).expect("builder");
    assert_eq!(history.closed.len(), 1);
    assert_eq!(history.closed[0].close(), 95.0);
    assert_eq!(history.closed[0].volume(), 3.5);
    assert_eq!(history.duplicates, 1);
    assert_eq!(history.forming_trades, 1);
    let replay = builder.apply_trades(&trades).expect("replay");
    assert_eq!(replay.accepted, 0);
    assert_eq!(replay.duplicates, 5);
    assert!(replay.closed.is_empty());
    let late = builder
        .apply_trades(&[trade(500, 101.0, 1.0, "old")])
        .expect("late");
    assert_eq!(late.late_dropped, 1);
    assert_eq!(builder.late_dropped_count(), 1);
    assert_eq!(builder.range_ticks(), 10);
    assert_eq!(builder.min_tick(), 0.5);
}

#[test]
fn range_bars_nudge_same_millisecond_open_and_reject_invalid_parameters() {
    let trades = vec![
        trade(1_000, 100.0, 1.0, "1"),
        trade(1_000, 105.0, 2.0, "2"),
        trade(1_000, 100.0, 3.0, "3"),
        trade(1_000, 105.0, 4.0, "4"),
    ];
    let history = build_range_history(10, 0.5, &trades).expect("same-ms bars");
    assert_eq!(history.closed.len(), 2);
    assert_eq!(history.closed[0].time(), 1_000);
    assert_eq!(history.closed[1].time(), 1_001);
    assert_eq!(history.first_trade_time, Some(1_000));
    assert_eq!(history.last_trade_time, Some(1_000));
    assert_eq!(
        RangeBarBuilder::new(0, 0.5).err(),
        Some(RangeBuildError::InvalidRangeTicks(0))
    );
    assert_eq!(
        RangeBarBuilder::new(1_000_001, 0.5).err(),
        Some(RangeBuildError::InvalidRangeTicks(1_000_001))
    );
    assert_eq!(
        RangeBarBuilder::new(10, 0.0).err(),
        Some(RangeBuildError::InvalidMinTick(0.0))
    );
    assert!(matches!(
        RangeBarBuilder::new(10, f64::NAN),
        Err(RangeBuildError::InvalidMinTick(_))
    ));
    let aligned = build_aligned_range_bars(10, 0.5, &trades).expect("aligned");
    assert_eq!(aligned.len(), 2);
}

#[test]
fn range_and_tick_bar_builders_use_the_same_trade_ordering() {
    let trades = vec![
        trade(1_000, 100.0, 1.0, "1"),
        trade(1_100, 102.0, 1.0, "2"),
        trade(1_200, 104.0, 1.0, "3"),
        trade(1_300, 106.0, 1.0, "4"),
    ];
    let range = build_range_history(2, 1.0, &trades).expect("range");
    let ticks = ochart_data::tick::build_tick_history(2, &trades).expect("ticks");
    // Both builders consume the same 4 unique trades and close two bars, with no synthetic
    // trades or bars in either.
    assert_eq!(range.trades, ticks.trades);
    assert_eq!(range.first_trade_time, ticks.first_trade_time);
    assert_eq!(range.last_trade_time, ticks.last_trade_time);
    assert_eq!(range.closed.len(), 2);
    assert_eq!(range.closed[0].close(), 102.0);
    assert_eq!(range.closed[1].close(), 106.0);
    assert_eq!(ticks.closed.len(), 2);
    let update: RangeUpdate = RangeBarBuilder::new(2, 1.0)
        .expect("builder")
        .apply_trades(&trades)
        .expect("apply");
    assert_eq!(update.closed, range.closed);
}

/// Deterministic PRNG used for property-style tests without external dependencies.
struct Xorshift(u64);

impl Xorshift {
    fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }
}

#[test]
fn property_parsing_and_bucket_invariants_across_valid_and_extreme_inputs() {
    type Ctor = fn(u32) -> Option<Timeframe>;
    let suffixes: [(&str, Ctor); 7] = [
        ("s", Timeframe::seconds),
        ("m", Timeframe::minutes),
        ("h", Timeframe::hours),
        ("D", Timeframe::days),
        ("M", Timeframe::months),
        ("T", Timeframe::ticks),
        ("R", Timeframe::ranges),
    ];
    let calendar =
        SessionCalendar::new("America/New_York", 570, Weekday::Monday).expect("New York calendar");
    let utc = SessionCalendar::utc();
    let probes = [
        -86_400_000_000,
        -1,
        0,
        1_767_225_600_000,
        1_775_001_600_000,
        1_772_953_200_000, // New York DST spring-forward 2026-03-08T07:00Z
        1_793_512_800_000, // New York DST fall-back 2026-11-01T06:00Z
        i64::MAX / 2,
    ];
    for (suffix, ctor) in suffixes {
        for count in [
            1u32, 2, 3, 5, 7, 10, 15, 30, 45, 100, 1_000, 10_000, 86_400, 1_000_000,
        ] {
            let Some(tf) = ctor(count) else { continue };
            let code = format!("{count}{suffix}");
            assert_eq!(code.parse::<Timeframe>().expect("round trip"), tf);
            assert_eq!(
                tf.code()
                    .parse::<Timeframe>()
                    .expect("canonical round trip"),
                tf
            );
            let Some(duration) = tf.duration_ms() else {
                assert!(tf.is_tick() || tf.is_range());
                assert_eq!(tf.bucket_start(0), None);
                continue;
            };
            assert!(duration > 0);
            for &time in &probes {
                if let Some((start, end)) = tf.bucket_bounds(time) {
                    assert!(start <= time && time < end, "{tf} {time} {start}..{end}");
                }
                for session in [&utc, &calendar] {
                    if let Some((start, end)) = tf.bucket_bounds_with_session(time, session) {
                        assert!(start <= time && time < end, "{tf} {time} {start}..{end}");
                    }
                }
            }
            // Extreme times must never panic even when arithmetic overflows.
            let _ = tf.bucket_bounds(i64::MIN);
            let _ = tf.bucket_bounds(i64::MAX);
            let _ = tf.bucket_bounds_with_session(i64::MIN, &calendar);
            let _ = tf.bucket_bounds_with_session(i64::MAX, &calendar);
        }
    }
}

#[test]
fn property_range_bars_preserve_volume_order_and_never_exceed_threshold() {
    let mut rng = Xorshift(0x5EED_1234_5678_9ABC);
    let min_tick = 0.25;
    let range_ticks = 8;
    let threshold = f64::from(range_ticks) * min_tick;
    let trades: Vec<Trade> = (0..400)
        .map(|index| {
            let time = 1_767_225_600_000 + index as i64 * 10 + (rng.next() % 2) as i64;
            let price = 100.0 + ((rng.next() % 40) as f64 - 20.0) * min_tick;
            let quantity = 1.0 + (rng.next() % 100) as f64 / 100.0;
            trade(time, price, quantity, &index.to_string())
        })
        .collect();
    let history = build_range_history(range_ticks, min_tick, &trades).expect("range history");
    let unique = ochart_data::tick::sorted_unique_trades(&trades);
    // Every accepted trade belongs to exactly one bar (closed or forming).
    let bar_volume: f64 = history
        .closed
        .iter()
        .map(|bar| bar.volume())
        .chain(history.forming.iter().map(|bar| bar.volume()))
        .sum();
    let trade_volume: f64 = unique.iter().map(Trade::quantity).sum();
    assert!(
        (bar_volume - trade_volume).abs() < 1e-6,
        "bar_volume={bar_volume} trade_volume={trade_volume}"
    );
    assert_eq!(history.trades, unique.len());
    for pair in history.closed.windows(2) {
        assert!(
            pair[0].time() < pair[1].time(),
            "closed times strictly ascend"
        );
    }
    if let Some(forming) = history.forming {
        let reference = forming.open();
        assert!(forming.high() >= reference && forming.low() <= reference);
        for price in [forming.high(), forming.low()] {
            assert!(price - reference < threshold + 1e-6);
            assert!(reference - price < threshold + 1e-6);
        }
    }
    // Replaying the whole history again is idempotent and closes no extra bars.
    let (mut builder, _) =
        RangeBarBuilder::from_history(range_ticks, min_tick, &trades).expect("seeded builder");
    let replay = builder.apply_trades(&trades).expect("replay");
    assert!(replay.closed.is_empty());
    assert_eq!(replay.accepted, 0);
    assert_eq!(replay.duplicates, unique.len());
}

#[test]
fn property_aggregation_never_emits_bars_to_the_right_of_the_forming_cursor() {
    let session = SessionCalendar::utc();
    let day = 1_767_225_600_000;
    let daily: Vec<ClosedBar> = (0..95)
        .map(|index| {
            ClosedBar::new(
                day + index * 86_400_000,
                100.0 + index as f64,
                105.0 + index as f64,
                99.0 + index as f64,
                101.0 + index as f64,
                1.0,
            )
            .expect("daily bar")
        })
        .collect();
    let forming_time = day + 95 * 86_400_000;
    let partial =
        FormingBar::new(forming_time, 500.0, 510.0, 490.0, 505.0, 1.0).expect("forming day");
    for target in [Timeframe::W1, Timeframe::Months(1), Timeframe::Months(3)] {
        let (closed, forming) = aggregate_with_forming_and_session(
            Timeframe::D1,
            target,
            &daily,
            Some(&partial),
            Some(&session),
        );
        let bucket = target
            .bucket_start_with_session(forming_time, &session)
            .expect("forming bucket");
        assert!(
            closed
                .iter()
                .all(|bar| bar.time() + 86_400_000 <= forming_time)
        );
        assert!(closed.iter().all(|bar| bar.time() < bucket));
        if let Some(forming) = forming {
            assert_eq!(forming.time(), bucket);
            assert!(closed.iter().all(|bar| bar.time() != forming.time()));
        }
    }
}

#[test]
fn session_aligned_monthly_buckets_stay_inside_their_month_across_dst() {
    let ny =
        SessionCalendar::new("America/New_York", 570, Weekday::Monday).expect("New York session");
    // 2026-05-09T13:00Z = 09:00 EDT, before the 09:30 session open, still in May's monthly
    // bucket (May 1 09:30 EDT .. June 1 09:30 EDT), not April's.
    let may_ninth_before_open = 1_778_331_600_000;
    let (start, end) = Timeframe::Months(1)
        .bucket_bounds_with_session(may_ninth_before_open, &ny)
        .expect("May bucket");
    assert!(start <= may_ninth_before_open && may_ninth_before_open < end);
    let (_, next) = Timeframe::Months(1)
        .bucket_bounds_with_session(start, &ny)
        .expect("same bucket");
    assert_eq!(next, end);
    // 2026-05-01T13:00Z = 09:00 EDT, before May's session open, belongs to April's bucket.
    let may_first_before_open = 1_777_640_400_000;
    let (april_start, april_end) = Timeframe::Months(1)
        .bucket_bounds_with_session(may_first_before_open, &ny)
        .expect("April bucket");
    assert!(april_start < may_first_before_open && may_first_before_open < april_end);
    assert_eq!(april_end, start);
}
