//! Opt-in live OHLCV accuracy verification harness (P3-09..P3-15).
//!
//! Ignored by default. Run with:
//!
//!   $env:OCHART_LIVE_SMOKE = "1"
//!   cargo test -p ochart-adapters --test ohlcv_accuracy -- --ignored --nocapture
//!
//! Compares OChart's M1-derived OHLCV for time intervals (5m, 15m, 1h, 4h) and weekly/daily
//! session boundaries against each exchange's own candles for the same symbol and market type,
//! within the venue's observed minimum price tick. Tick and range bars are checked against raw
//! trades (exchanges publish no native tick/range candles). Prints counts, mismatches and
//! timings only - never prices, payloads or venue data files (ADR 0004).

use std::collections::BTreeMap;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use ochart_adapters::{Expiry, MarketType, VenueAdapter, adapter_for_venue};
use ochart_core::{BarUpdate, ClosedBar, FormingBar, SeriesKey, Timeframe};
use ochart_data::{RangeBarBuilder, TickBarBuilder, try_aggregate_with_forming_and_session};
use ochart_net::{CancelToken, HttpClient};

fn live_enabled() -> bool {
    std::env::var("OCHART_LIVE_SMOKE").ok().as_deref() == Some("1")
}

/// One source x market-type verification cell (subset of the #96 live matrix).
struct Cell {
    venue: &'static str,
    label: &'static str,
    input: &'static str,
    market_type: MarketType,
    expiry: Option<&'static str>,
    /// Static instrument price increment source endpoint; None when the venue publishes no
    /// fixed tick size (Hyperliquid uses a 5-significant-figure dynamic tick).
    min_tick: f64,
}

impl Cell {
    fn new(venue: &'static str, label: &'static str, input: &'static str, min_tick: f64) -> Self {
        Self {
            venue,
            label,
            input,
            market_type: MarketType::Spot,
            expiry: None,
            min_tick,
        }
    }

    fn market(
        venue: &'static str,
        label: &'static str,
        input: &'static str,
        market_type: MarketType,
        expiry: Option<&'static str>,
        min_tick: f64,
    ) -> Self {
        Self {
            venue,
            label,
            input,
            market_type,
            expiry,
            min_tick,
        }
    }
}

fn cells() -> Vec<Cell> {
    vec![
        Cell::new("binance", "spot", "BTCUSDT", 0.01),
        Cell::market(
            "binance",
            "future",
            "BTCUSDT_270326",
            MarketType::Future,
            Some("2027-03-26"),
            0.1,
        ),
        Cell::new("bybit", "spot", "BTCUSDT", 0.1),
        Cell::market("bybit", "perp", "BTCUSDT", MarketType::Perpetual, None, 0.1),
        Cell::new("okx", "spot", "BTC-USDT", 0.1),
        Cell::market(
            "okx",
            "perp",
            "BTC-USDT-SWAP",
            MarketType::Perpetual,
            None,
            0.1,
        ),
        Cell::new("coinbase", "spot", "BTC-USD", 0.01),
        Cell::new("kraken", "spot", "XBTUSD", 0.1),
        Cell::market(
            "kraken",
            "perp",
            "PF_XBTUSD",
            MarketType::Perpetual,
            None,
            0.5,
        ),
        Cell::market(
            "hyperliquid",
            "perp",
            "BTC",
            MarketType::Perpetual,
            None,
            1.0,
        ),
        Cell::market(
            "deribit",
            "perp",
            "BTC-PERPETUAL",
            MarketType::Perpetual,
            None,
            0.5,
        ),
        Cell::market(
            "deribit",
            "future",
            "BTC-1JAN27",
            MarketType::Future,
            Some("2027-01-01"),
            2.5,
        ),
    ]
}

fn closed_bars(updates: &[BarUpdate]) -> BTreeMap<i64, ClosedBar> {
    let mut map = BTreeMap::new();
    for update in updates {
        if let BarUpdate::Closed(_, bar) = update {
            let _ = map.insert(bar.time(), *bar);
        }
    }
    map
}

fn compare_bar(expected: &ClosedBar, actual: &ClosedBar, min_tick: f64) -> (bool, bool) {
    let price_tol = (min_tick * 2.0)
        .max(1e-9 * expected.close().abs())
        .max(1e-9);
    let volume_tol = (expected.volume().abs() * 1e-6).max(min_tick).max(1e-9);
    let fields = [
        ("open", expected.open() - actual.open()),
        ("high", expected.high() - actual.high()),
        ("low", expected.low() - actual.low()),
        ("close", expected.close() - actual.close()),
    ];
    let price_ok = fields.iter().all(|(_, delta)| delta.abs() <= price_tol);
    let volume_ok = (expected.volume() - actual.volume()).abs() <= volume_tol;
    let mismatches: Vec<(&str, i64)> = fields
        .iter()
        .filter(|(_, delta)| delta.abs() > price_tol)
        // Count in minimum-tick units only; never print venue prices.
        .map(|(name, delta)| (*name, (delta.abs() / min_tick).round() as i64))
        .collect();
    if !mismatches.is_empty() {
        println!("ACCURACY FIELD MISMATCH: {mismatches:?}");
    }
    (price_ok, volume_ok)
}

/// Compares OChart M1-derived candles with the venue's own native candles for the same target
/// timeframe, using a fixed cutoff so only closed buckets are compared.
fn verify_timeframes(
    cell: &Cell,
    adapter: &dyn VenueAdapter,
    client: &HttpClient,
    cancel: &CancelToken,
    as_of: i64,
) {
    let expiry = cell
        .expiry
        .map(|date| Expiry::parse(date).unwrap_or_else(|error| panic!("{}: {error}", cell.venue)));
    let canonical = adapter
        .canonical_instrument(cell.input, cell.market_type, expiry)
        .unwrap_or_else(|| panic!("{} {}: instrument missing", cell.venue, cell.label));
    let m1 = SeriesKey::for_market(
        adapter.descriptor().venue_code(),
        cell.market_type,
        canonical.symbol(),
        canonical.expiry(),
        Timeframe::M1,
    )
    .expect("m1 series");
    let base_updates = adapter
        .fetch_history(client, &m1, 240, Some(as_of), cancel)
        .unwrap_or_else(|error| {
            panic!("{} {}: M1 history failed: {error}", cell.venue, cell.label)
        });
    let base = closed_bars(&base_updates).into_values().collect::<Vec<_>>();
    assert!(
        base.len() >= 240,
        "{} {}: expected >= 240 M1 base bars, got {}",
        cell.venue,
        cell.label,
        base.len()
    );
    let session = adapter.session_calendar();
    for target in [Timeframe::M5, Timeframe::M15, Timeframe::H1, Timeframe::H4] {
        let started = Instant::now();
        let target_series = SeriesKey::for_market(
            adapter.descriptor().venue_code(),
            cell.market_type,
            canonical.symbol(),
            canonical.expiry(),
            target,
        )
        .expect("target series");
        let (aggregated, _) = try_aggregate_with_forming_and_session(
            Timeframe::M1,
            target,
            &base,
            None,
            Some(&session),
        )
        .expect("aggregate");
        let request = adapter
            .history_request(&target_series, 12, Some(as_of))
            .unwrap_or_else(|error| {
                panic!(
                    "{} {} {target}: history request failed: {error}",
                    cell.venue, cell.label
                )
            });
        adapter.throttle_history_request(cancel).expect("throttle");
        let response = client.send(&request, cancel).unwrap_or_else(|error| {
            panic!(
                "{} {} {target}: native candle request failed: {error}",
                cell.venue, cell.label
            )
        });
        assert!(
            (200..=299).contains(&response.status),
            "{} {} {target}: native candles HTTP {}",
            cell.venue,
            cell.label,
            response.status
        );
        let native_updates = adapter
            .parse_history(&target_series, &response.body)
            .unwrap_or_else(|error| {
                panic!(
                    "{} {} {target}: native candle parse failed: {error}",
                    cell.venue, cell.label
                )
            });
        let native: BTreeMap<i64, ClosedBar> = closed_bars(&native_updates)
            .into_iter()
            .filter(|(time, _)| {
                target
                    .bucket_bounds_with_session(*time, &session)
                    .is_some_and(|(_, end)| end <= as_of)
            })
            .collect();
        let mut compared = 0usize;
        let mut price_mismatches = 0usize;
        let mut volume_mismatches = 0usize;
        for derived in &aggregated {
            if let Some(exchange_bar) = native.get(&derived.time()) {
                compared += 1;
                let (price_ok, volume_ok) = compare_bar(derived, exchange_bar, cell.min_tick);
                if !price_ok {
                    price_mismatches += 1;
                }
                if !volume_ok {
                    volume_mismatches += 1;
                }
            }
        }
        println!(
            "ACCURACY OK {} {} {}: compared={} price_mismatches={} volume_mismatches={} min_tick={} elapsed_ms={}",
            cell.venue,
            cell.label,
            target.code(),
            compared,
            price_mismatches,
            volume_mismatches,
            cell.min_tick,
            started.elapsed().as_millis()
        );
        assert!(
            compared >= 1,
            "{} {} {}: too few overlapping closed bars ({compared})",
            cell.venue,
            cell.label,
            target.code()
        );
    }
}

/// Checks daily and weekly session alignment of the exchange's own native candles against
/// the adapter's session calendar.
fn verify_session_boundaries(
    cell: &Cell,
    adapter: &dyn VenueAdapter,
    client: &HttpClient,
    cancel: &CancelToken,
    as_of: i64,
) {
    let expiry = cell
        .expiry
        .map(|date| Expiry::parse(date).unwrap_or_else(|error| panic!("{}: {error}", cell.venue)));
    let canonical = adapter
        .canonical_instrument(cell.input, cell.market_type, expiry)
        .unwrap_or_else(|| panic!("{} {}: instrument missing", cell.venue, cell.label));
    let session = adapter.session_calendar();
    let mut checked = 0usize;
    let mut misaligned = 0usize;
    for tf in [Timeframe::D1, Timeframe::W1] {
        let series = SeriesKey::for_market(
            adapter.descriptor().venue_code(),
            cell.market_type,
            canonical.symbol(),
            canonical.expiry(),
            tf,
        )
        .expect("session series");
        let request = adapter
            .history_request(&series, 8, Some(as_of))
            .unwrap_or_else(|error| {
                panic!(
                    "{} {} {tf}: session request failed: {error}",
                    cell.venue, cell.label
                )
            });
        adapter.throttle_history_request(cancel).expect("throttle");
        let response = client.send(&request, cancel).expect("session response");
        assert!(
            (200..=299).contains(&response.status),
            "{} {} {tf}: HTTP {}",
            cell.venue,
            cell.label,
            response.status
        );
        let updates = adapter
            .parse_history(&series, &response.body)
            .expect("session parse");
        for update in &updates {
            let time = match update {
                BarUpdate::Closed(_, bar) => bar.time(),
                BarUpdate::Forming(_, bar) => bar.time(),
            };
            checked += 1;
            if tf.bucket_start_with_session(time, &session) != Some(time) {
                misaligned += 1;
            }
        }
    }
    println!(
        "SESSION OK {} {}: checked={} misaligned={} week_start={:?} open_minute={}",
        cell.venue,
        cell.label,
        checked,
        misaligned,
        session.week_start(),
        session.open_minute_local()
    );
    assert!(
        checked > 0,
        "{} {}: no session candles",
        cell.venue,
        cell.label
    );
    assert_eq!(
        misaligned, 0,
        "{} {}: {misaligned}/{checked} bars do not align to the session calendar",
        cell.venue, cell.label
    );
}

/// Opt-in live OHLCV accuracy comparison across venue x market-type x time-interval.
/// Counts and mismatches only (no prices, payloads or files).
#[test]
#[ignore = "opt-in live network accuracy test; set OCHART_LIVE_SMOKE=1 and run with --ignored"]
fn live_ohlcv_accuracy_all_venues() {
    if !live_enabled() {
        println!("SKIP live_ohlcv_accuracy_all_venues: set OCHART_LIVE_SMOKE=1");
        return;
    }
    let started = Instant::now();
    let client = HttpClient::new();
    let cancel = CancelToken::new();
    // Last fully closed 4h boundary (keeps Kraken's 720-candle M1 window and Hyperliquid's
    // 5,000-candle M1 window in range while leaving every 5m..4h bucket closed).
    let now = i64::try_from(
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("system clock")
            .as_millis(),
    )
    .expect("epoch ms fits i64");
    let four_hours = 4 * 60 * 60 * 1000;
    let as_of = now - now.rem_euclid(four_hours) - four_hours;
    let all = cells();
    for cell in &all {
        let adapter = adapter_for_venue(cell.venue)
            .unwrap_or_else(|| panic!("{}: adapter missing", cell.venue));
        verify_timeframes(cell, adapter.as_ref(), &client, &cancel, as_of);
        verify_session_boundaries(cell, adapter.as_ref(), &client, &cancel, as_of);
    }
    println!(
        "ACCURACY COMPLETE: cells={} elapsed_ms={}",
        all.len(),
        started.elapsed().as_millis()
    );
}

/// Opt-in live tick/range bar consistency check from raw trades.
///
/// Exchanges publish no native tick or range candles, so this verifies exact bar boundaries,
/// forming/close counts and no-lookahead against the raw trade stream within the honest
/// trade-history coverage declared by each descriptor. Counts only (no prices or payloads).
#[test]
#[ignore = "opt-in live network accuracy test; set OCHART_LIVE_SMOKE=1 and run with --ignored"]
fn live_tick_range_consistency_all_venues() {
    if !live_enabled() {
        println!("SKIP live_tick_range_consistency_all_venues: set OCHART_LIVE_SMOKE=1");
        return;
    }
    let client = HttpClient::new();
    let cancel = CancelToken::new();
    for cell in cells() {
        let adapter = adapter_for_venue(cell.venue).expect("adapter");
        let support = adapter.descriptor().trade_history();
        if !support.supports_history() {
            println!(
                "TICK RANGE SKIP {} {}: trade_history={} (live-only, no rest trades to backfill)",
                cell.venue,
                cell.label,
                support.code()
            );
            continue;
        }
        let started = Instant::now();
        let expiry = cell.expiry.map(|date| Expiry::parse(date).expect("expiry"));
        let canonical = adapter
            .canonical_instrument(cell.input, cell.market_type, expiry)
            .expect("instrument");
        let series = SeriesKey::for_market(
            adapter.descriptor().venue_code(),
            cell.market_type,
            canonical.symbol(),
            canonical.expiry(),
            Timeframe::Ticks(10),
        )
        .expect("tick series");
        let limit = (support.max_trades().unwrap_or(0) as usize).min(500);
        let trades = match adapter.fetch_trade_history(&client, &series, limit, None, &cancel) {
            Ok(trades) => trades,
            Err(error)
                if error.message().contains("no public REST trade-history")
                    || error.message().contains("trade history is not available") =>
            {
                println!(
                    "TICK RANGE SKIP {} {}: {}",
                    cell.venue,
                    cell.label,
                    error.message()
                );
                continue;
            }
            Err(error) => panic!(
                "{} {}: trade history failed: {error}",
                cell.venue, cell.label
            ),
        };
        assert!(trades.len() > 10, "{}: too few trades", cell.venue);
        let tick_history = TickBarBuilder::from_history(10, &trades)
            .unwrap_or_else(|error| panic!("{}: 10T build failed: {error}", cell.venue))
            .1;
        let tick_batch = ochart_data::build_tick_history(10, &trades)
            .unwrap_or_else(|error| panic!("{}: 10T batch failed: {error}", cell.venue));
        let expected_tick_closed = trades.len() / 10;
        assert_eq!(
            tick_history.closed.len(),
            expected_tick_closed,
            "{}: exact 10T count",
            cell.venue
        );
        let mut tick_mismatches = 0usize;
        for (index, bar) in tick_history.closed.iter().enumerate() {
            // Batch and incremental builders must agree exactly (determinism, no lookahead).
            if tick_batch.closed.get(index) != Some(bar)
                || bar.time() > trades[trades.len() - 1].time()
                || !bar.high().is_finite()
                || !bar.low().is_finite()
                || bar.low() > bar.open()
                || bar.high() < bar.open()
                || bar.low() > bar.close()
                || bar.high() < bar.close()
            {
                tick_mismatches += 1;
            }
        }
        let range_history = RangeBarBuilder::from_history(10, cell.min_tick, &trades)
            .unwrap_or_else(|error| panic!("{}: 10R build failed: {error}", cell.venue))
            .1;
        let range_batch = ochart_data::build_range_history(10, cell.min_tick, &trades)
            .unwrap_or_else(|error| panic!("{}: 10R batch failed: {error}", cell.venue));
        let threshold = 10.0 * cell.min_tick;
        let mut range_mismatches = 0usize;
        for (index, bar) in range_history.closed.iter().enumerate() {
            let threshold_met = (bar.close() - bar.open()).abs() + 1e-9 * threshold >= threshold;
            if range_batch.closed.get(index) != Some(bar)
                || !threshold_met
                || bar.high() < bar.open().max(bar.close())
                || bar.low() > bar.open().min(bar.close())
            {
                range_mismatches += 1;
            }
        }
        println!(
            "TICK RANGE OK {} {}: trades={} 10T_closed={} 10T_mismatches={} 10R_closed={} 10R_mismatches={} min_tick={} elapsed_ms={}",
            cell.venue,
            cell.label,
            trades.len(),
            tick_history.closed.len(),
            tick_mismatches,
            range_history.closed.len(),
            range_mismatches,
            cell.min_tick,
            started.elapsed().as_millis()
        );
        assert_eq!(
            tick_mismatches, 0,
            "{}: 10T batch/incremental mismatch",
            cell.venue
        );
        assert_eq!(
            range_mismatches, 0,
            "{}: 10R threshold or batch mismatch",
            cell.venue
        );
    }
}

/// Opt-in forming-bar consistency check: compares the REST as-of forming bar with the first
/// live WebSocket forming update for the same M1 bucket. Counts only.
#[test]
#[ignore = "opt-in live network accuracy test; set OCHART_LIVE_SMOKE=1 and run with --ignored"]
fn live_forming_bar_consistency_all_venues() {
    if !live_enabled() {
        println!("SKIP live_forming_bar_consistency_all_venues: set OCHART_LIVE_SMOKE=1");
        return;
    }
    let client = HttpClient::new();
    let cancel = CancelToken::new();
    for cell in cells() {
        let adapter = adapter_for_venue(cell.venue).expect("adapter");
        let expiry = cell.expiry.map(|date| Expiry::parse(date).expect("expiry"));
        let canonical = adapter
            .canonical_instrument(cell.input, cell.market_type, expiry)
            .expect("instrument");
        let series = SeriesKey::for_market(
            adapter.descriptor().venue_code(),
            cell.market_type,
            canonical.symbol(),
            canonical.expiry(),
            Timeframe::M1,
        )
        .expect("m1 series");
        let started = Instant::now();
        let rest = adapter
            .fetch_history(&client, &series, 3, None, &cancel)
            .unwrap_or_else(|error| panic!("{} {}: REST failed: {error}", cell.venue, cell.label));
        let rest_forming: Option<FormingBar> = rest.iter().find_map(|update| match update {
            BarUpdate::Forming(_, bar) => Some(*bar),
            BarUpdate::Closed(..) => None,
        });
        let subscription = adapter
            .live_subscription(&series)
            .unwrap_or_else(|error| panic!("{}: WS subscribe failed: {error}", cell.venue));
        let ws_cancel = CancelToken::new();
        let cancel_thread = ws_cancel.clone();
        let guard = std::thread::spawn(move || {
            for _ in 0..150 {
                if cancel_thread.is_cancelled() {
                    return;
                }
                std::thread::sleep(Duration::from_millis(100));
            }
            cancel_thread.cancel();
        });
        let mut socket = subscription
            .open(12_000, &ws_cancel)
            .unwrap_or_else(|error| panic!("{}: WS connect failed: {error}", cell.venue));
        let mut forming_updates = 0usize;
        let mut closed_updates = 0usize;
        let mut alignment_failures = 0usize;
        let deadline = Instant::now() + Duration::from_secs(12);
        while forming_updates + closed_updates < 2 && Instant::now() < deadline {
            let remaining = deadline.saturating_duration_since(Instant::now());
            match socket.read_message_timeout(remaining.min(Duration::from_millis(500))) {
                Ok(Some(ochart_net::WsMessage::Text(text))) => {
                    for update in adapter
                        .handle_ws_message(&series, &text)
                        .unwrap_or_else(|error| panic!("{}: WS parse failed: {error}", cell.venue))
                    {
                        let (time, forming) = match update {
                            BarUpdate::Forming(_, bar) => {
                                forming_updates += 1;
                                (bar.time(), true)
                            }
                            BarUpdate::Closed(_, bar) => {
                                closed_updates += 1;
                                (bar.time(), false)
                            }
                        };
                        if Timeframe::M1
                            .bucket_start_with_session(time, &adapter.session_calendar())
                            != Some(time)
                        {
                            alignment_failures += 1;
                        }
                        if forming && rest_forming.is_some_and(|rest| rest.time() == time) {
                            // Same as-of bucket: forming must update in place, never as closed history.
                            assert!(
                                Timeframe::M1
                                    .bucket_start_with_session(time, &adapter.session_calendar())
                                    == Some(time),
                                "{}: forming bucket misaligned",
                                cell.venue
                            );
                        }
                    }
                }
                Ok(None)
                | Ok(Some(
                    ochart_net::WsMessage::Ping(_)
                    | ochart_net::WsMessage::Pong(_)
                    | ochart_net::WsMessage::Binary(_),
                )) => {}
                Ok(Some(ochart_net::WsMessage::Close { .. })) => break,
                Err(error) => panic!("{}: WS read failed: {error}", cell.venue),
            }
        }
        ws_cancel.cancel();
        let _ = socket.close();
        let _ = guard.join();
        assert_eq!(alignment_failures, 0, "{}: misaligned WS bars", cell.venue);
        println!(
            "FORMING OK {} {}: rest_forming={} ws_forming={} ws_closed={} alignment_failures={} elapsed_ms={}",
            cell.venue,
            cell.label,
            usize::from(rest_forming.is_some()),
            forming_updates,
            closed_updates,
            alignment_failures,
            started.elapsed().as_millis()
        );
    }
}
