//! P3 adapter capability and interval validation regression tests.

use ochart_adapters::{TradeHistorySupport, adapter_for_venue};
use ochart_core::Timeframe;

#[test]
fn descriptors_declare_honest_second_tick_range_and_candle_capabilities() {
    let expectations: &[(&str, TradeHistorySupport)] = &[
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
    for (venue, expected_trade) in expectations {
        let adapter = adapter_for_venue(venue).expect("venue adapter");
        let descriptor = adapter.descriptor();
        assert_eq!(descriptor.trade_history(), *expected_trade, "{venue}");
        assert_eq!(
            descriptor.supports_tick_bars(),
            expected_trade.is_supported(),
            "{venue}"
        );
        assert_eq!(
            descriptor.supports_range_bars(),
            expected_trade.is_supported(),
            "{venue}"
        );
        assert!(!descriptor.trade_history_note().is_empty(), "{venue}");
        // Candle-derived new intervals are honest derivations from a mapped base.
        for tf in [
            Timeframe::Minutes(2),
            Timeframe::Hours(2),
            Timeframe::Months(3),
        ] {
            assert_eq!(
                descriptor.extended_interval_source(tf),
                ochart_adapters::ExtendedIntervalSource::Candle {
                    base: descriptor
                        .derived_interval(tf)
                        .expect("derived")
                        .base_timeframe()
                },
                "{venue} {tf}"
            );
            assert!(descriptor.derived_interval(tf).is_some(), "{venue} {tf}");
        }
        // Seconds and non-candle trade-defined intervals need a raw trade feed; no feed means unsupported.
        let seconds_source = descriptor.extended_interval_source(Timeframe::Seconds(5));
        let range_source = descriptor.extended_interval_source(Timeframe::Ranges(10));
        assert_eq!(
            seconds_source.is_supported(),
            expected_trade.is_supported(),
            "{venue} seconds"
        );
        assert_eq!(
            range_source.is_supported(),
            expected_trade.is_supported(),
            "{venue} ranges"
        );
        assert_eq!(
            descriptor.supports_seconds(),
            expected_trade.is_supported(),
            "{venue}"
        );
        let symbol = adapter
            .default_symbols()
            .into_iter()
            .next()
            .expect("symbol");
        for tf in [
            Timeframe::Minutes(2),
            Timeframe::Hours(2),
            Timeframe::Months(3),
        ] {
            let key = symbol.series_key(tf).expect("series key");
            adapter
                .validate_series(&key)
                .expect("derived candle interval validates");
        }
        for tf in [
            Timeframe::Seconds(5),
            Timeframe::Ticks(10),
            Timeframe::Ranges(10),
        ] {
            let key = symbol.series_key(tf).expect("series key");
            assert_eq!(
                adapter.validate_series(&key).is_ok(),
                expected_trade.is_supported(),
                "{venue} {tf}"
            );
        }
    }
}

#[test]
fn unknown_venue_has_no_descriptor() {
    assert!(adapter_for_venue("UNKNOWN").is_none());
}

#[test]
fn derived_base_is_coarsest_reliable_candle_source_not_always_1m() {
    let binance = adapter_for_venue("binance").expect("binance");
    let descriptor = binance.descriptor();
    let expectations = [
        (Timeframe::Minutes(2), Timeframe::M1),
        (Timeframe::Minutes(45), Timeframe::M15),
        (Timeframe::Hours(2), Timeframe::H1),
        (Timeframe::Hours(3), Timeframe::H1),
        (Timeframe::Months(1), Timeframe::D1),
        (Timeframe::Months(3), Timeframe::D1),
        (Timeframe::Months(6), Timeframe::D1),
        (Timeframe::Months(12), Timeframe::D1),
    ];
    for (target, expected_base) in expectations {
        let derived = descriptor
            .derived_interval(target)
            .expect("derived interval");
        assert_eq!(
            derived.base_timeframe(),
            expected_base,
            "{target} should derive from {expected_base}, not {}",
            derived.base_timeframe()
        );
        let ratio = target.duration_ms().expect("target duration")
            / expected_base.duration_ms().expect("base duration");
        let cap = 10_000 / ratio;
        assert!(
            cap >= 27,
            "{target} from {expected_base} has unusably short cap {cap} (ratio {ratio})"
        );
    }
}
