//! Deterministic accuracy tests for session alignment, forming-bar consistency, reconnect
//! dedupe and exact tick/range bar close with no lookahead.
//!
//! All fixtures are synthetic provider-shaped payloads served by ephemeral loopback mock
//! servers. No real venue market data is used.

mod common;

use std::collections::BTreeMap;

use common::{start_http_server, start_ws_server};
use ochart_adapters::{TradeHistorySupport, VenueAdapter, adapter_for_venue};
use ochart_core::{
    BarUpdate, ClosedBar, FormingBar, SeriesKey, SessionCalendar, Timeframe, Trade, TradeSide,
    Weekday,
};
use ochart_data::{RangeBarBuilder, TickBarBuilder};
use ochart_net::{CancelToken, HttpClient, WsMessage};
use serde_json::json;

const MINUTE: i64 = 60_000;
const DAY: i64 = 86_400_000;
/// Monday 2025-12-29 00:00 UTC.
const MONDAY: i64 = 1_767_225_600_000 - 3 * DAY;

fn kline_row(time: i64, open: f64, high: f64, low: f64, close: f64, volume: f64) -> Vec<String> {
    vec![
        time.to_string(),
        open.to_string(),
        high.to_string(),
        low.to_string(),
        close.to_string(),
        volume.to_string(),
    ]
}

fn kline_json(
    time: i64,
    open: f64,
    high: f64,
    low: f64,
    close: f64,
    volume: f64,
    closed: bool,
) -> String {
    json!({
        "e": "kline",
        "E": time + MINUTE - 1,
        "s": "BTCUSDT",
        "k": {
            "t": time,
            "T": time + MINUTE - 1,
            "s": "BTCUSDT",
            "i": "1m",
            "o": format!("{open}"),
            "h": format!("{high}"),
            "l": format!("{low}"),
            "c": format!("{close}"),
            "v": format!("{volume}"),
            "x": closed
        }
    })
    .to_string()
}

#[test]
fn session_calendars_match_observed_exchange_candle_boundaries() {
    let expectations: &[(&str, SessionCalendar, &str)] = &[
        ("binance", SessionCalendar::utc(), "1m"),
        ("bybit", SessionCalendar::utc(), "1"),
        ("okx", SessionCalendar::utc(), "1m"),
        ("coinbase", SessionCalendar::utc(), "ONE_MINUTE"),
        (
            "deribit",
            SessionCalendar::new("UTC", 8 * 60, Weekday::Monday).expect("deribit session"),
            "1",
        ),
        (
            "kraken",
            SessionCalendar::new("UTC", 0, Weekday::Thursday).expect("kraken session"),
            "1",
        ),
        (
            "hyperliquid",
            SessionCalendar::new("UTC", 0, Weekday::Thursday).expect("hyperliquid session"),
            "1m",
        ),
    ];
    for (id, calendar, m1_code) in expectations {
        let adapter = adapter_for_venue(id).expect("adapter");
        assert_eq!(
            adapter.session_calendar(),
            *calendar,
            "{id} session calendar"
        );
        assert_eq!(
            adapter
                .descriptor()
                .interval(Timeframe::M1)
                .expect("m1 mapping")
                .venue_interval(),
            *m1_code,
            "{id} native minute code"
        );
        let session_open = i64::from(calendar.open_minute_local()) * MINUTE;
        let week_day_offset = match calendar.week_start() {
            Weekday::Monday => 0,
            Weekday::Thursday => -4 * DAY,
            other => panic!("unexpected week start {other:?}"),
        };
        let week_start_instant = MONDAY + week_day_offset + session_open;
        let (week_start, week_end) = Timeframe::W1
            .bucket_bounds_with_session(week_start_instant, calendar)
            .expect("weekly bounds");
        assert_eq!(week_start, week_start_instant, "{id} weekly open");
        assert_eq!(week_end, week_start_instant + 7 * DAY, "{id} weekly close");
        assert_eq!(
            Timeframe::W1.bucket_start_with_session(
                week_start + 6 * DAY + 23 * 60 * MINUTE + 59_999,
                calendar
            ),
            Some(week_start),
            "{id} last millisecond of session week"
        );
    }
    // Native weekly candles on Monday-start venues match the session calendar; Thursday-start
    // venues match OChart's epoch-aligned weekly buckets.
    assert_eq!(MONDAY, 1_767_225_600_000 - 3 * DAY);
    assert_eq!(
        Timeframe::W1.bucket_bounds(MONDAY),
        Some((MONDAY - 4 * DAY, MONDAY + 3 * DAY)),
        "epoch weekly buckets still open Thursday for native 1w venues"
    );
    for id in ["binance", "bybit", "okx", "coinbase", "deribit"] {
        let adapter = adapter_for_venue(id).expect("adapter");
        assert_eq!(
            adapter.session_calendar().week_start(),
            Weekday::Monday,
            "{id} weekly session"
        );
    }
    for id in ["kraken", "hyperliquid"] {
        let adapter = adapter_for_venue(id).expect("adapter");
        assert_eq!(
            adapter.session_calendar().week_start(),
            Weekday::Thursday,
            "{id} weekly session"
        );
    }
}

#[test]
fn forming_bar_updates_in_place_and_closes_once_without_rewriting_history() {
    let base = MONDAY;
    let rest_body = serde_json::to_vec(&json!([
        kline_row(base, 100.0, 102.0, 99.0, 101.0, 1.0),
        kline_row(base + MINUTE, 101.0, 103.0, 100.0, 102.0, 2.0),
        kline_row(base + 2 * MINUTE, 102.0, 104.0, 101.0, 103.0, 3.0)
    ]))
    .expect("json");
    let (http, _requests) = start_http_server(vec![("200 OK".to_owned(), rest_body)]);
    let frames = vec![
        // Forming revision of the third minute: same open time, higher high/volume.
        kline_json(base + 2 * MINUTE, 102.0, 105.0, 101.0, 104.5, 4.0, false),
        // Closed event for the third minute.
        kline_json(base + 2 * MINUTE, 102.0, 105.0, 101.0, 104.5, 4.0, true),
    ];
    let (ws, _record) = start_ws_server(0, frames);
    let adapter = ochart_adapters::BinanceAdapter::with_endpoints(
        &http.url("http", ""),
        &ws.url("ws", "/ws"),
    )
    .expect("adapter");
    let series = SeriesKey::new("BINANCE", "BTCUSDT", Timeframe::M1).expect("series");
    let as_of = base + 2 * MINUTE + 30_000;
    let initial = adapter
        .fetch_history(
            &HttpClient::new(),
            &series,
            10,
            Some(as_of),
            &CancelToken::new(),
        )
        .expect("initial history");
    let mut history: BTreeMap<i64, ClosedBar> = BTreeMap::new();
    let mut forming: Option<FormingBar> = None;
    for update in initial {
        match update {
            BarUpdate::Closed(_, bar) => {
                assert!(
                    history.insert(bar.time(), bar).is_none(),
                    "duplicate initial bar"
                );
            }
            BarUpdate::Forming(_, bar) => forming = Some(bar),
        }
    }
    assert_eq!(history.len(), 2);
    let forming_bar = forming.expect("as-of forming bar");
    assert_eq!(forming_bar.time(), base + 2 * MINUTE);
    assert_eq!(forming_bar.volume(), 3.0);

    let subscription = adapter.live_subscription(&series).expect("subscription");
    let cancel = CancelToken::new();
    let cancel_thread = cancel.clone();
    let guard = std::thread::spawn(move || {
        for _ in 0..400 {
            if cancel_thread.is_cancelled() {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        cancel_thread.cancel();
    });
    let mut socket = subscription.open(5_000, &cancel).expect("ws connect");
    let mut live_frames = Vec::new();
    while live_frames.len() < 2 {
        match socket.read_message_timeout(std::time::Duration::from_secs(2)) {
            Ok(Some(WsMessage::Text(text))) => {
                for update in adapter.handle_ws_message(&series, &text).expect("ws parse") {
                    live_frames.push(update);
                }
            }
            Ok(None) => continue,
            other => panic!("unexpected ws frame: {other:?}"),
        }
    }
    cancel.cancel();
    let _ = socket.close();
    let _ = guard.join();
    assert_eq!(live_frames.len(), 2);
    assert!(matches!(&live_frames[0], BarUpdate::Forming(_, bar) if bar.volume() == 4.0));
    assert!(matches!(&live_frames[1], BarUpdate::Closed(_, bar) if bar.volume() == 4.0));
    // The forming revision never enters closed history; the closed update replaces it once.
    assert_eq!(history.len(), 2);
    history.insert(
        base + 2 * MINUTE,
        ClosedBar::new(base + 2 * MINUTE, 102.0, 105.0, 101.0, 104.5, 4.0).expect("closed"),
    );
    assert_eq!(history.len(), 3);
    assert_eq!(
        history.keys().copied().collect::<Vec<_>>(),
        vec![base, base + MINUTE, base + 2 * MINUTE]
    );
    assert_eq!(history.get(&base).expect("first bar").volume(), 1.0);
    assert_eq!(
        history.get(&(base + MINUTE)).expect("second bar").volume(),
        2.0
    );
}

#[test]
fn reconnect_gap_refetch_produces_no_duplicates_or_history_rewrite() {
    let base = MONDAY;
    let first = serde_json::to_vec(&json!([
        kline_row(base + 3 * MINUTE, 103.0, 104.0, 102.0, 103.5, 1.0),
        kline_row(base + 2 * MINUTE, 102.0, 103.0, 101.0, 102.5, 1.0),
        kline_row(base + MINUTE, 101.0, 102.0, 100.0, 101.5, 1.0),
        kline_row(base, 100.0, 101.0, 99.0, 100.5, 1.0)
    ]))
    .expect("json");
    let refetch = serde_json::to_vec(&json!([
        kline_row(base + 5 * MINUTE, 105.0, 106.0, 104.0, 105.5, 1.0),
        kline_row(base + 4 * MINUTE, 104.0, 105.0, 103.0, 104.5, 1.0),
        kline_row(base + 3 * MINUTE, 103.0, 104.0, 102.0, 103.5, 1.0)
    ]))
    .expect("json");
    let (http, requests) = start_http_server(vec![
        ("200 OK".to_owned(), first),
        ("200 OK".to_owned(), refetch),
    ]);
    let adapter =
        ochart_adapters::BinanceAdapter::with_endpoints(&http.url("http", ""), "ws://127.0.0.1:1")
            .expect("adapter");
    let series = SeriesKey::new("BINANCE", "BTCUSDT", Timeframe::M1).expect("series");
    let client = HttpClient::new();
    let cancel = CancelToken::new();
    let as_of = base + 5 * MINUTE + 30_000;
    let initial = adapter
        .fetch_history(&client, &series, 4, Some(as_of), &cancel)
        .expect("initial");
    let mut history: BTreeMap<i64, ClosedBar> = BTreeMap::new();
    for update in initial {
        if let BarUpdate::Closed(_, bar) = update {
            assert!(
                history.insert(bar.time(), bar).is_none(),
                "duplicate initial bar"
            );
        }
    }
    let first_snapshot = history.clone();
    assert_eq!(history.len(), 4);
    // Reconnect gap refetch asks for bars before the already-loaded window.
    let gap = adapter
        .fetch_history(
            &client,
            &series,
            10,
            Some(base + 6 * MINUTE + 30_000),
            &cancel,
        )
        .expect("gap refetch");
    let mut added = 0usize;
    for update in gap {
        if let BarUpdate::Closed(_, bar) = update {
            match history.get(&bar.time()) {
                Some(existing) => assert_eq!(*existing, bar, "history rewrite at {}", bar.time()),
                None => {
                    assert!(history.insert(bar.time(), bar).is_none());
                    added += 1;
                }
            }
        }
    }
    assert_eq!(added, 2, "only the two missing bars should be added");
    let times: Vec<i64> = history.keys().copied().collect();
    assert!(times.windows(2).all(|pair| pair[0] < pair[1]));
    assert_eq!(times.len(), 6);
    for (time, bar) in &first_snapshot {
        assert_eq!(
            history.get(time),
            Some(bar),
            "initial history was rewritten"
        );
    }
    let recorded = requests.lock().expect("requests");
    assert!(
        recorded.len() >= 2,
        "at least one initial request and one gap-refetch request"
    );
}

#[test]
fn tick_bars_close_on_exact_nth_trade_without_lookahead_or_duplicates() {
    let trades: Vec<Trade> = (0..23)
        .map(|index| {
            Trade::new(
                MONDAY + index * 100,
                100.0 + index as f64 * 0.25,
                1.0 + index as f64 * 0.1,
                Some(if index % 2 == 0 {
                    TradeSide::Buy
                } else {
                    TradeSide::Sell
                }),
                Some(format!("trade-{index}")),
            )
            .expect("trade")
        })
        .collect();
    let mut builder = TickBarBuilder::new(10).expect("10T builder");
    let first_update = builder.apply_trades(&trades[..12]).expect("first batch");
    assert_eq!(first_update.closed.len(), 1);
    assert_eq!(first_update.forming_trades, 2);
    let first = first_update.closed[0];
    assert_eq!(first.time(), trades[0].time());
    assert_eq!(first.open(), trades[0].price());
    assert_eq!(first.close(), trades[9].price());
    assert_eq!(first.high(), trades[9].price());
    assert_eq!(first.low(), trades[0].price());
    assert!((first.volume() - (0..10).map(|i| 1.0 + i as f64 * 0.1).sum::<f64>()).abs() < 1e-9);
    // No lookahead: trade 10 belongs to the forming bar, not the first closed bar.
    assert!(trades[10].time() > first.time());
    assert_eq!(
        first_update.forming.expect("forming bar").open(),
        trades[10].price()
    );

    // Reconnect overlapping batch: duplicates are dropped without rewriting the closed bar.
    let overlap = builder
        .apply_trades(&trades[..23])
        .expect("reconnect batch");
    assert_eq!(overlap.duplicates, 12);
    assert_eq!(
        overlap.closed.len(),
        1,
        "only the next complete 10T bar closes"
    );
    assert_eq!(overlap.closed[0].open(), trades[10].price());
    assert_eq!(overlap.closed[0].close(), trades[19].price());
    assert_eq!(overlap.forming_trades, 3);
    assert_eq!(builder.duplicate_count(), 12);
    assert_eq!(builder.late_dropped_count(), 0);
}

#[test]
fn range_bars_close_at_exact_threshold_without_lookahead_or_duplicates() {
    let range_ticks = 10u32;
    let min_tick = 0.5;
    let threshold = f64::from(range_ticks) * min_tick;
    assert!((threshold - 5.0).abs() < 1e-9);
    // Reference price = 100.0 (bar open). Threshold reached at 105.0 (trade 5).
    let prices = [
        100.0, 100.5, 101.0, 102.5, 104.0, 105.0, 104.5, 106.0, 107.0,
    ];
    let trades: Vec<Trade> = prices
        .iter()
        .enumerate()
        .map(|(index, price)| {
            Trade::new(
                MONDAY + index as i64 * 100,
                *price,
                1.0,
                Some(TradeSide::Buy),
                Some(format!("range-trade-{index}")),
            )
            .expect("trade")
        })
        .collect();
    let mut builder = RangeBarBuilder::new(range_ticks, min_tick).expect("10R builder");
    assert!((builder.threshold() - threshold).abs() < 1e-9);
    let first = builder.apply_trades(&trades[..7]).expect("first batch");
    assert_eq!(first.closed.len(), 1);
    let bar = first.closed[0];
    assert_eq!(bar.time(), trades[0].time());
    assert_eq!(bar.open(), 100.0);
    assert_eq!(bar.close(), 105.0, "bar closes on the triggering trade");
    assert_eq!(bar.high(), 105.0);
    assert_eq!(bar.low(), 100.0);
    assert!((bar.volume() - 6.0).abs() < 1e-9);
    // No lookahead: trades after the trigger start the forming bar with a new reference price.
    let forming = first.forming.expect("forming range bar");
    assert_eq!(forming.open(), 104.5);
    assert_eq!(
        first.forming_trades, 1,
        "only the post-trigger trade opens the next bar"
    );

    // Another batch with overlapping ids plus a trade that triggers from the new reference
    // (104.5 + 5.0 = 109.5).
    let mut extended = trades.clone();
    extended.push(
        Trade::new(
            MONDAY + 9 * 100,
            109.5,
            1.0,
            Some(TradeSide::Buy),
            Some("range-trade-9"),
        )
        .expect("trade"),
    );
    let second = builder.apply_trades(&extended).expect("reconnect batch");
    assert_eq!(second.duplicates, 7);
    assert_eq!(second.closed.len(), 1);
    assert_eq!(second.closed[0].time(), trades[6].time());
    assert_eq!(second.closed[0].open(), 104.5);
    assert_eq!(second.closed[0].close(), 109.5);
    assert_eq!(second.late_dropped, 0);
    assert_eq!(builder.duplicate_count(), 7);
}

#[test]
fn descriptors_declare_honest_trade_history_reach_and_no_second_or_range_native_claims() {
    let reach: &[(&str, TradeHistorySupport)] = &[
        (
            "binance",
            TradeHistorySupport::TimeRange { max_trades: 1_000 },
        ),
        ("bybit", TradeHistorySupport::Recent { max_trades: 1_000 }),
        ("okx", TradeHistorySupport::Recent { max_trades: 500 }),
        ("coinbase", TradeHistorySupport::Recent { max_trades: 100 }),
        ("kraken", TradeHistorySupport::Recent { max_trades: 1_000 }),
        ("hyperliquid", TradeHistorySupport::StreamOnly),
        (
            "deribit",
            TradeHistorySupport::TimeRange { max_trades: 1_000 },
        ),
    ];
    for (id, expected) in reach {
        let adapter = adapter_for_venue(id).expect("adapter");
        let descriptor = adapter.descriptor();
        assert_eq!(descriptor.trade_history(), *expected, "{id}");
        assert!(
            descriptor.trade_history_note().contains("trade")
                || descriptor.trade_history_note().contains("Trades"),
            "{id} trade history note"
        );
        // No venue claims a native range or second candle endpoint.
        for tf in [Timeframe::Seconds(1), Timeframe::Ranges(10)] {
            assert!(
                !descriptor.intervals().iter().any(|s| s.timeframe() == tf),
                "{id} must not claim native {tf}"
            );
        }
    }
}
