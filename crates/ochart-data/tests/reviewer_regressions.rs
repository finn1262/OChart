//! Regression tests for PR #132 review findings (DST/session bounds, derived base, exact dedupe, <n>W).

use ochart_core::{FormingBar, SessionCalendar, Timeframe, Trade, TradeSide, Weekday};
use ochart_data::aggregate::{aggregate_with_forming_and_session, can_aggregate};
use ochart_data::range::{RangeBarBuilder, build_aligned_range_bars};
use ochart_data::tick::{
    TICK_DEDUPE_MEMORY, TickBarBuilder, build_aligned_tick_bars, sorted_unique_trades,
};

fn ny() -> SessionCalendar {
    SessionCalendar::new("America/New_York", 9 * 60 + 30, Weekday::Monday)
        .expect("New York session")
}

fn trade(time: i64, price: f64, quantity: f64, id: &str) -> Trade {
    Trade::new(time, price, quantity, Some(TradeSide::Buy), Some(id)).expect("trade")
}

#[test]
fn session_multi_month_bounds_contain_time_and_advance_monotonically() {
    let session = ny();
    // 2026-02-01T05:00Z = 00:00 EST, 3M NY 09:30 bucket must be Jan 1 09:30 EST .. Apr 1 09:30 EDT.
    let feb_first = 1_769_922_000_000;
    let (start, end) = Timeframe::Months(3)
        .bucket_bounds_with_session(feb_first, &session)
        .expect("3M bounds");
    assert!(
        start <= feb_first && feb_first < end,
        "{start}..{end} does not contain {feb_first}"
    );
    let jan_open = 1_767_277_800_000; // 2026-01-01T14:30Z = 09:30 EST
    let apr_open = 1_775_050_200_000; // 2026-04-01T13:30Z = 09:30 EDT
    assert_eq!((start, end), (jan_open, apr_open));

    // Daily sweep across both DST transitions and every month boundary in 2026.
    let first_probe = 1_759_276_800_000; // 2025-10-01T00:00Z
    for tf in [
        Timeframe::Months(1),
        Timeframe::Months(3),
        Timeframe::Months(6),
        Timeframe::Months(12),
    ] {
        let mut previous: Option<(i64, i64)> = None;
        let mut time = first_probe;
        while time <= 1_798_761_600_000 {
            let (start, end) = tf
                .bucket_bounds_with_session(time, &session)
                .unwrap_or_else(|| panic!("{tf} bounds at {time}"));
            assert!(start < end, "{tf} zero-width bucket {start} at {time}");
            assert!(
                start <= time && time < end,
                "{tf} {time} outside {start}..{end}"
            );
            if let Some((prev_start, prev_end)) = previous {
                assert!(
                    start >= prev_start,
                    "{tf} non-monotonic start {start} < {prev_start}"
                );
                if start > prev_start {
                    assert_eq!(
                        start, prev_end,
                        "{tf} gap or overlap at {time}: {prev_end} -> {start}"
                    );
                }
            }
            previous = Some((start, end));
            time += 86_400_000;
        }
    }
}

#[test]
fn session_sub_day_bounds_are_dst_safe_and_never_look_ahead() {
    let session = ny();
    // Reviewer's exact failing case: 2026-03-08T07:00Z, first real hour after spring-forward.
    let spring = 1_772_953_200_000;
    let (start, end) = Timeframe::Hours(1)
        .bucket_bounds_with_session(spring, &session)
        .expect("1h bounds");
    assert!(
        start < end,
        "zero-width bucket at DST spring-forward: {start}..{end}"
    );
    assert!(
        start <= spring && spring < end,
        "{start}..{end} does not contain {spring}"
    );
    assert!(start <= spring, "bucket start in the future (lookahead)");

    // Dense 5-minute sweep across both 2026 US DST transitions.
    let sweeps: [(i64, i64, i64); 2] = [
        // (from, to, exact DST transition instant that must lie inside the sweep)
        (
            1_772_946_000_000,
            1_773_007_200_000,
            1_772_953_200_000, // 2026-03-08T07:00Z spring-forward
        ),
        (
            1_793_505_600_000,
            1_793_566_800_000,
            1_793_512_800_000, // 2026-11-01T06:00Z fall-back
        ),
    ];
    for (from, to, transition) in sweeps {
        assert!(
            from <= transition && transition <= to,
            "sweep {from}..{to} must straddle the DST transition {transition}"
        );
        let mut time = from;
        while time <= to {
            for tf in [
                Timeframe::Minutes(15),
                Timeframe::H1,
                Timeframe::Hours(2),
                Timeframe::D1,
                Timeframe::W1,
                Timeframe::Months(1),
                Timeframe::Months(3),
            ] {
                let (start, end) = tf
                    .bucket_bounds_with_session(time, &session)
                    .unwrap_or_else(|| panic!("{tf} bounds at {time}"));
                assert!(start < end, "{tf} zero-width bucket {start} at {time}");
                assert!(
                    start <= time && time < end,
                    "{tf} {time} outside {start}..{end}"
                );
            }
            time += 5 * 60_000;
        }
    }

    // Aggregation with the session calendar must never emit a forming bar in the future.
    let base_start = 1_772_950_200_000; // 2026-03-08T06:17Z (EST)
    let closed: Vec<_> = (0..3)
        .map(|i| {
            let t = base_start + i * 60_000;
            ochart_core::ClosedBar::new(t, 100.0 + i as f64, 105.0, 99.0, 101.0 + i as f64, 1.0)
                .expect("minute bar")
        })
        .collect();
    let forming_time = base_start + 3 * 60_000;
    let forming =
        FormingBar::new(forming_time, 103.0, 106.0, 100.0, 104.0, 1.0).expect("forming minute");
    let (_, out) = aggregate_with_forming_and_session(
        Timeframe::M1,
        Timeframe::H1,
        &closed,
        Some(&forming),
        Some(&session),
    );
    if let Some(out) = out {
        assert!(
            out.time() <= forming_time,
            "forming bar in the future: {}",
            out.time()
        );
    }
}

#[test]
fn exact_slice_dedupe_survives_more_than_8192_trades() {
    let total = TICK_DEDUPE_MEMORY + 200;
    let trades: Vec<Trade> = (0..total)
        .map(|i| {
            trade(
                1_000 + i as i64 * 10,
                100.0 + i as f64 * 0.01,
                1.0,
                &i.to_string(),
            )
        })
        .collect();
    let mut with_old_duplicate = trades.clone();
    // Exact-fingerprint duplicate from index 0 (sorts adjacent, still checked).
    with_old_duplicate.push(trades[0].clone());
    // Id-only duplicate whose first occurrence is > 8,192 trades earlier in sorted order.
    with_old_duplicate.push(trade(1_000 + total as i64 * 10, 999.0, 2.0, "0"));
    let unique = sorted_unique_trades(&with_old_duplicate);
    assert_eq!(
        unique.len(),
        total,
        "old duplicate beyond dedupe window was accepted"
    );
    assert_eq!(unique[0].id(), Some("0"));

    let tick_bars = build_aligned_tick_bars(10, &with_old_duplicate).expect("aligned tick bars");
    let expected_tick_bars = build_aligned_tick_bars(10, &trades).expect("clean tick bars");
    assert_eq!(tick_bars, expected_tick_bars);

    let range_bars =
        build_aligned_range_bars(10, 0.5, &with_old_duplicate).expect("aligned range bars");
    let expected_range_bars = build_aligned_range_bars(10, 0.5, &trades).expect("clean range bars");
    assert_eq!(range_bars, expected_range_bars);

    // Streaming builders remain bounded in memory.
    let mut builder = TickBarBuilder::new(10).expect("tick builder");
    let update = builder.apply_trades(&with_old_duplicate).expect("apply");
    assert!(update.duplicates >= 1);
    let mut range = RangeBarBuilder::new(10, 0.5).expect("range builder");
    let range_update = range.apply_trades(&with_old_duplicate).expect("apply");
    assert!(range_update.duplicates >= 1);
}

#[test]
fn custom_week_intervals_parse_and_bucket_with_bounds() {
    for (code, expected) in [
        ("1W", Timeframe::W1),
        ("2W", Timeframe::Weeks(2)),
        ("4W", Timeframe::Weeks(4)),
        ("52W", Timeframe::Weeks(52)),
    ] {
        assert_eq!(code.parse::<Timeframe>().expect("week parses"), expected);
        assert_eq!(
            expected.code(),
            if expected == Timeframe::W1 {
                "1w"
            } else {
                code
            }
        );
    }
    assert_eq!(Timeframe::weeks(0), None);
    assert_eq!(Timeframe::weeks(5_215), None);
    assert_eq!(Timeframe::weeks(3), Some(Timeframe::Weeks(3)));
    assert_eq!(Timeframe::Weeks(2).duration_ms(), Some(14 * 86_400_000));
    assert!(can_aggregate(Timeframe::D1, Timeframe::Weeks(2)));
    let day = 1_767_225_600_000;
    assert_eq!(Timeframe::Weeks(2).bucket_start(day), Some(day));
    for bad in ["0W", "01W", "5215W", "1.5W", "-1W"] {
        assert!(bad.parse::<Timeframe>().is_err(), "{bad} must be rejected");
    }
}
