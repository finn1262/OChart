//! Deribit keyless public market-data adapter (spot, inverse/linear perpetuals and dated futures).
//!
//! History: GET https://www.deribit.com/api/v2/public/get_tradingview_chart_data (whose
//! `volume` field is documented in base currency; `cost` is quote currency).
//! Live: wss://www.deribit.com/ws/api/v2 chart.trades.{instrument}.{resolution} and
//! trades.{instrument}.100ms channels. No API key, account or signature is used. Deribit's
//! native 1D candles open at 08:00 UTC, so OChart D1 and W1 are derived from native
//! 60-minute candles; H4 is derived from H1 too.

use ochart_core::{
    BarUpdate, ContractStyle, Expiry, MarketType, SeriesKey, SessionCalendar, Time, Timeframe,
    Trade, TradeSide, VolumeUnit, Weekday,
};
use ochart_net::{CancelToken, HttpClient, HttpRequest, HttpResponse, Url};
use ochart_sdk::AdapterError;
use serde_json::{Value, json};

use crate::adapter::{VenueAdapter, history_cap_for, plan_series, plan_trade_series};
use crate::descriptor::{
    AssetClass, IntervalMode, RateLimitSpec, TradeHistorySupport, VenueDescriptor,
    VenueDescriptorBuilder,
};
use crate::discovery::{
    MAX_SERVER_TIME_BODY_BYTES, MAX_SYMBOLS_PAGE_BYTES, finalize_symbols, require_positive,
    require_success, server_time_get, symbols_get,
};
use crate::history::{
    HistoryThrottle, endpoint_url, fetch_history as fetch_history_shared,
    fetch_trade_history as fetch_trade_history_shared, history_get, page_base_count,
    validate_rest_base, validate_ws_base,
};
use crate::live::{LiveAggregator, RolloverStore, feed_rollover_outcome};
use crate::parse::{
    BarStatus, RawBar, as_array, as_object, field, now_ms, parse_json_limited, parse_json_text,
    parse_json_value, raw_bar_from_fields, trade_from_values, updates_from_base_for_with_session,
    value_f64, value_i64, value_str,
};
use crate::subscription::LiveSubscription;
use crate::symbol::{
    CanonicalSymbol, default_symbols_from_table, find_default_symbol,
    has_valid_identifier_characters, spaced_pair_description,
};

const ID: &str = "deribit";
const VENUE: &str = "DERIBIT";
const REST_BASE: &str = "https://www.deribit.com";
const WS_BASE: &str = "wss://www.deribit.com/ws/api/v2";
const PAGE_MAX: usize = 5_000;
const TRADE_PAGE_MAX: usize = 1_000;
const BASE_BAR_BUDGET: usize = 20_000;
const KEEPALIVE_MS: u64 = 30_000;
const KEEPALIVE_TEXT: &str = "{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"public/ping\"}";

// Offline fallback list. Deribit lists only BTC-PERPETUAL and ETH-PERPETUAL as inverse
// perpetuals; the other majors trade as USDC-margined linear perpetuals (SOL/XRP/DOGE/ADA
// *_USDC-PERPETUAL). The previous SOL-PERPETUAL, XRP-PERPETUAL, DOGE-PERPETUAL and
// ADA-PERPETUAL entries do not exist at Deribit; the live instrument list is fetched by
// fetch_symbols() and this table only covers the offline/cache-miss fallback.
const DEFAULT_SYMBOLS: &[(&str, &str, &str, &str, &str)] = &[
    (
        "BTC-PERPETUAL",
        "BTC-PERPETUAL",
        "BTC-PERPETUAL",
        "BTC",
        "USD",
    ),
    (
        "ETH-PERPETUAL",
        "ETH-PERPETUAL",
        "ETH-PERPETUAL",
        "ETH",
        "USD",
    ),
    (
        "SOL_USDC-PERPETUAL",
        "SOL_USDC-PERPETUAL",
        "SOL_USDC-PERPETUAL",
        "SOL",
        "USD",
    ),
    (
        "XRP_USDC-PERPETUAL",
        "XRP_USDC-PERPETUAL",
        "XRP_USDC-PERPETUAL",
        "XRP",
        "USD",
    ),
    (
        "DOGE_USDC-PERPETUAL",
        "DOGE_USDC-PERPETUAL",
        "DOGE_USDC-PERPETUAL",
        "DOGE",
        "USD",
    ),
    (
        "ADA_USDC-PERPETUAL",
        "ADA_USDC-PERPETUAL",
        "ADA_USDC-PERPETUAL",
        "ADA",
        "USD",
    ),
];

fn err(message: impl AsRef<str>) -> AdapterError {
    crate::parse::adapter_error(ID, message)
}

fn descriptor_builder() -> VenueDescriptorBuilder {
    VenueDescriptor::builder(ID, VENUE, "Deribit", AssetClass::Crypto)
}

fn build_descriptor() -> Result<VenueDescriptor, AdapterError> {
    let rate = RateLimitSpec::unpublished(
        "history",
        1.0,
        3.0,
        "Deribit credit-based limits are tier-dependent per sub-account and were not published in the 2026-12-25 snapshot. OChart self-imposes a conservative 1 req/s with burst 3; no venue limit is claimed.",
    )?;
    descriptor_builder()
        .interval(Timeframe::M1, "1", IntervalMode::Native)
        .interval(Timeframe::M5, "5", IntervalMode::Native)
        .interval(Timeframe::M15, "15", IntervalMode::Native)
        .interval(Timeframe::M30, "30", IntervalMode::Native)
        .interval(Timeframe::H1, "60", IntervalMode::Native)
        .interval(
            Timeframe::H4,
            "60",
            IntervalMode::Derived {
                base: Timeframe::H1,
            },
        )
        .interval(
            Timeframe::D1,
            "60",
            IntervalMode::Derived {
                base: Timeframe::H1,
            },
        )
        .interval(
            Timeframe::W1,
            "60",
            IntervalMode::Derived {
                base: Timeframe::H1,
            },
        )
        .session_calendar(
            SessionCalendar::new("UTC", 8 * 60, Weekday::Monday)
                .expect("Deribit 08:00 UTC session"),
        )
        .history_note(
            "GET /api/v2/public/get_tradingview_chart_data returns up to about 5,000 candles per request and requires explicit start_timestamp and end_timestamp; OChart pages backwards in windows of at most 5,000 60-minute candles with a 20,000 base-bar budget per fetch. Deribit native 1D candles open at 08:00 UTC and are not UTC-day aligned, so H4, D1 and W1 are aggregated from native 60-minute candles (max 5,000 H4, 833 D1 or 119 W1 bars per fetch). Expired dated futures are rejected on live subscriptions.",
        )
        .trade_feed(
            TradeHistorySupport::TimeRange { max_trades: 1_000 },
            "GET /api/v2/public/get_last_trades_by_instrument: up to 1,000 trades per request, paged backwards with end_timestamp. WS trades.<instrument>.100ms notifications carry trade_id, timestamp (ms), price, amount and direction (buy/sell). Coinbase-routed spot (is_cbe_routed=true) has no public WS chart.trades or trades channel and is excluded from discovery; REST candles remain available for explicitly requested instruments.",
        )
        .rate_limit(rate)
        .terms_class(
            "Deribit Terms/API rules: derivatives and spot venue; full redistribution clause not read in the 2026-12-25 snapshot - unverified for public display. Keyless local instance only.",
        )
        .attribution_text(
            "Deribit public market data via www.deribit.com. Deribit terms apply; not affiliated with or endorsed by Deribit.",
        )
        .docs_url("https://docs.deribit.com/api-reference/market-data/public-get_tradingview_chart_data")
        .payload_notes(
            "Discovery uses /api/v2/public/get_instruments?currency=any&expired=false and keeps only open, active kind=future (inverse/linear perpetuals and dated futures) and non-Coinbase-routed kind=spot instruments; options, combos and past-UTC-expiry dated futures are excluded. Dated futures carry an explicit UTC Expiry derived from expiration_timestamp and cross-checked against the name suffix, ContractStyle is Inverse for instrument_type=reversed and Linear otherwise (Spot for spot pairs), and VolumeUnit is BaseAsset because the REST/WS chart volume field is documented in base currency (cost is quote currency) while contract_size is retained as instrument metadata. REST results are parallel arrays ticks, open, high, low, close, volume and include the bucket containing end_timestamp; the native 1D resolution opens at 08:00 UTC so it is not used. WS chart.trades.{instrument}.{resolution} subscription frames carry the current candle OHLCV with tick (bucket open ms) and have no closed flag: the adapter closes a bucket only when the next adjacent bucket starts and drops partially observed buckets after gaps. Derived H4/D1/W1 live bars aggregate the observed H1 rollover stream and emit closed target bars only for complete UTC buckets.",
        )
        .build()
}

/// Keyless Deribit market-data adapter.
pub struct DeribitAdapter {
    descriptor: VenueDescriptor,
    rest_base: String,
    ws_base: String,
    throttle: HistoryThrottle,
    rollover: RolloverStore,
    live: LiveAggregator,
}

impl DeribitAdapter {
    /// Creates the adapter with Deribit's production keyless endpoints.
    ///
    /// # Errors
    ///
    /// Returns an adapter error when built-in descriptor metadata fails validation.
    pub fn new() -> Result<Self, AdapterError> {
        Self::with_endpoints(REST_BASE, WS_BASE)
    }

    /// Creates the adapter against custom REST and WebSocket base URLs.
    ///
    /// Intended for local mock servers in tests and for diagnostics; production callers use
    /// [DeribitAdapter::new].
    ///
    /// # Errors
    ///
    /// Returns an adapter error when a base URL is invalid or uses the wrong scheme.
    pub fn with_endpoints(rest_base: &str, ws_base: &str) -> Result<Self, AdapterError> {
        let descriptor = build_descriptor()?;
        let rest_base = validate_rest_base(rest_base, ID)?;
        let ws_base = validate_ws_base(ws_base, ID)?;
        let throttle = HistoryThrottle::new(ID, descriptor.primary_rate_limit()?)?;
        let session = descriptor.session_calendar();
        Ok(Self {
            descriptor,
            rest_base,
            ws_base,
            throttle,
            rollover: RolloverStore::new(),
            live: LiveAggregator::with_session(ID, session),
        })
    }

    fn parse_chart_result(result: &Value) -> Result<Vec<RawBar>, AdapterError> {
        let object = as_object(result, ID, "chart result")?;
        let ticks = as_array(field(object, "ticks", ID, "chart result")?, ID, "ticks")?;
        let opens = as_array(field(object, "open", ID, "chart result")?, ID, "open")?;
        let highs = as_array(field(object, "high", ID, "chart result")?, ID, "high")?;
        let lows = as_array(field(object, "low", ID, "chart result")?, ID, "low")?;
        let closes = as_array(field(object, "close", ID, "chart result")?, ID, "close")?;
        let volumes = as_array(field(object, "volume", ID, "chart result")?, ID, "volume")?;
        let count = ticks.len();
        if [
            opens.len(),
            highs.len(),
            lows.len(),
            closes.len(),
            volumes.len(),
        ]
        .iter()
        .any(|length| *length != count)
        {
            return Err(err(format!(
                "chart result arrays have mismatched lengths (ticks {count})"
            )));
        }
        if count == 0 {
            return Ok(Vec::new());
        }
        let mut bars = Vec::with_capacity(count);
        for index in 0..count {
            let tick = ticks.get(index).ok_or_else(|| err("ticks index missing"))?;
            let open = opens.get(index).ok_or_else(|| err("open index missing"))?;
            let high = highs.get(index).ok_or_else(|| err("high index missing"))?;
            let low = lows.get(index).ok_or_else(|| err("low index missing"))?;
            let close = closes
                .get(index)
                .ok_or_else(|| err("close index missing"))?;
            let volume = volumes
                .get(index)
                .ok_or_else(|| err("volume index missing"))?;
            let time = value_i64(tick, ID, "tick")?;
            let open = value_f64(open, ID, "open")?;
            let high = value_f64(high, ID, "high")?;
            let low = value_f64(low, ID, "low")?;
            let close = value_f64(close, ID, "close")?;
            let volume = value_f64(volume, ID, "volume")?;
            bars.push(raw_bar_from_fields(
                time,
                [open, high, low, close, volume],
                BarStatus::Closed,
                ID,
                "chart candle",
            )?);
        }
        Ok(bars)
    }

    fn check_rpc_error(object: &serde_json::Map<String, Value>) -> Result<(), AdapterError> {
        if let Some(error) = object.get("error")
            && !error.is_null()
        {
            let code = error.get("code").and_then(Value::as_i64).unwrap_or(0);
            let message = error
                .get("message")
                .and_then(Value::as_str)
                .unwrap_or("unknown error");
            return Err(err(format!("Deribit RPC error {code}: {message}")));
        }
        Ok(())
    }
}

const MONTHS: [&str; 12] = [
    "JAN", "FEB", "MAR", "APR", "MAY", "JUN", "JUL", "AUG", "SEP", "OCT", "NOV", "DEC",
];

/// Parses a Deribit dated-contract suffix such as `1JAN27` or `27MAR26` into a UTC expiry.
fn parse_expiry_suffix(text: &str) -> Option<Expiry> {
    let bytes = text.as_bytes();
    if !(5..=7).contains(&bytes.len()) || !bytes.iter().all(u8::is_ascii_alphanumeric) {
        return None;
    }
    let split = bytes.len() - 5;
    if split == 0
        || split > 2
        || !bytes[..split].iter().all(u8::is_ascii_digit)
        || !bytes[split..split + 3].iter().all(u8::is_ascii_uppercase)
        || !bytes[split + 3..].iter().all(u8::is_ascii_digit)
    {
        return None;
    }
    let day: i64 = std::str::from_utf8(&bytes[..split]).ok()?.parse().ok()?;
    let month = MONTHS
        .iter()
        .position(|month| month.as_bytes() == &bytes[split..split + 3])?
        + 1;
    let year = 2_000
        + std::str::from_utf8(&bytes[split + 3..])
            .ok()?
            .parse::<i64>()
            .ok()?;
    Expiry::parse(&format!("{year:04}-{month:02}-{day:02}")).ok()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DeribitMarket {
    Spot,
    Perpetual,
    Future,
}

/// Canonical identity parsed from a Deribit instrument name (no API metadata needed).
struct ParsedInstrument {
    symbol: String,
    base: String,
    quote: String,
    display_name: String,
    description: String,
    market: DeribitMarket,
    expiry: Option<Expiry>,
    style: ContractStyle,
}

/// Splits a Deribit base/quote prefix (`BTC`, `BTC_USDC`) into its canonical parts.
fn split_base_quote(prefix: &str) -> Option<(String, String, ContractStyle)> {
    if let Some((base, quote)) = prefix.split_once('_') {
        if base.is_empty() || quote.is_empty() {
            return None;
        }
        Some((base.to_owned(), quote.to_owned(), ContractStyle::Linear))
    } else {
        Some((prefix.to_owned(), "USD".to_owned(), ContractStyle::Inverse))
    }
}

/// Parses a Deribit instrument name into full market identity.
///
/// Accepted shapes: `BASE_QUOTE` (spot), `BASE[-QUOTE]-PERPETUAL` and
/// `BASE[-QUOTE]-<D><MON><YY>` (dated futures). Options and combos, which have a strike
/// and call/put suffix after the expiry, are rejected.
fn parse_instrument_name(input: &str) -> Option<ParsedInstrument> {
    let alias = find_default_symbol(VENUE, DEFAULT_SYMBOLS, input);
    let symbol = alias
        .as_ref()
        .map(|found| found.symbol().to_owned())
        .unwrap_or_else(|| input.trim().to_ascii_uppercase());
    if symbol.len() < 3
        || symbol.len() > 48
        || !has_valid_identifier_characters(&symbol, &['-', '_'])
    {
        return None;
    }
    let Some((head, tail)) = symbol.split_once('-') else {
        let (base, quote) = symbol.split_once('_')?;
        if base.is_empty() || quote.is_empty() {
            return None;
        }
        let display_name = format!("{base}/{quote}");
        let description = spaced_pair_description(&display_name);
        return Some(ParsedInstrument {
            base: base.to_owned(),
            quote: quote.to_owned(),
            symbol,
            display_name,
            description,
            market: DeribitMarket::Spot,
            expiry: None,
            style: ContractStyle::Spot,
        });
    };
    // Options and option combos carry at least one more '-' segment after the expiry.
    if tail.contains('-') || tail.is_empty() {
        return None;
    }
    let (base, quote, name_style) = split_base_quote(head)?;
    if tail == "PERPETUAL" {
        let display_name = format!("{base}/{quote}");
        let description = if head.contains('_') {
            format!("{base}_{quote} Perpetual")
        } else {
            format!("{base} Perpetual")
        };
        return Some(ParsedInstrument {
            description,
            base,
            quote,
            symbol,
            display_name,
            market: DeribitMarket::Perpetual,
            expiry: None,
            style: name_style,
        });
    }
    let expiry = parse_expiry_suffix(tail)?;
    let display_name = format!("{base}/{quote}");
    Some(ParsedInstrument {
        description: format!("{base} {tail} Future"),
        base,
        quote,
        symbol,
        display_name,
        market: DeribitMarket::Future,
        expiry: Some(expiry),
        style: name_style,
    })
}

/// Builds a full-identity canonical symbol from parsed instrument parts and venue metadata.
///
/// Deribit's chart API documents `volume` as base currency (`cost` is quote currency), so
/// `VolumeUnit::BaseAsset` needs no multiplier; `contract_size` stays as instrument metadata.
fn build_canonical(
    parsed: ParsedInstrument,
    market_type: MarketType,
    expiry: Option<Expiry>,
    contract_style: ContractStyle,
    contract_size: Option<f64>,
) -> Option<CanonicalSymbol> {
    CanonicalSymbol::for_instrument(
        VENUE,
        &parsed.symbol,
        &parsed.symbol,
        &parsed.display_name,
        &parsed.base,
        &parsed.quote,
        &parsed.description,
        market_type,
        expiry,
        contract_style,
        VolumeUnit::BaseAsset,
        contract_size,
    )
    .ok()
}

fn canonical_from_name(input: &str) -> Option<CanonicalSymbol> {
    let parsed = parse_instrument_name(input)?;
    let market_type = match parsed.market {
        DeribitMarket::Spot => MarketType::Spot,
        DeribitMarket::Perpetual => MarketType::Perpetual,
        DeribitMarket::Future => MarketType::Future,
    };
    let expiry = parsed.expiry;
    let style = parsed.style;
    build_canonical(parsed, market_type, expiry, style, None)
}

fn is_legacy_default_perpetual(symbol: &str) -> bool {
    DEFAULT_SYMBOLS
        .iter()
        .any(|(name, _, _, _, _)| *name == symbol)
}

impl VenueAdapter for DeribitAdapter {
    fn descriptor(&self) -> &VenueDescriptor {
        &self.descriptor
    }

    fn default_symbols(&self) -> Vec<CanonicalSymbol> {
        // The offline fallback table lists only inverse/linear perpetual contracts.
        default_symbols_from_table(VENUE, DEFAULT_SYMBOLS)
            .into_iter()
            .filter_map(|symbol| canonical_from_name(symbol.symbol()))
            .collect()
    }

    fn canonical_symbol(&self, input: &str) -> Option<CanonicalSymbol> {
        canonical_from_name(input)
    }

    fn canonical_instrument(
        &self,
        input: &str,
        market_type: MarketType,
        expiry: Option<Expiry>,
    ) -> Option<CanonicalSymbol> {
        let parsed = parse_instrument_name(input)?;
        let style = parsed.style;
        match (market_type, expiry) {
            (MarketType::Spot, None) => {
                if parsed.market == DeribitMarket::Spot {
                    return build_canonical(parsed, MarketType::Spot, None, style, None);
                }
                // Pre-#97 legacy SeriesKey::new keys for Deribit carried no market type and
                // resolved the offline default perpetuals. Keep those exact names compatible;
                // every other instrument requires an explicit market type and expiry.
                if is_legacy_default_perpetual(&parsed.symbol) {
                    return build_canonical(parsed, MarketType::Perpetual, None, style, None);
                }
                None
            }
            (MarketType::Perpetual, None) if parsed.market == DeribitMarket::Perpetual => {
                build_canonical(parsed, MarketType::Perpetual, None, style, None)
            }
            (MarketType::Future, Some(expiry))
                if parsed.market == DeribitMarket::Future && parsed.expiry == Some(expiry) =>
            {
                build_canonical(parsed, MarketType::Future, Some(expiry), style, None)
            }
            _ => None,
        }
    }

    fn symbols_request(&self) -> Option<HttpRequest> {
        // All unexpired currencies and kinds in one bounded call: Deribit's full list
        // (spot, futures, perpetuals and options) is about 3.9 MiB, well inside the 24 MiB cap.
        // parse_symbols filters to spot and futures so options never enter discovery.
        let url = endpoint_url(
            format!(
                "{}/api/v2/public/get_instruments?currency=any&expired=false",
                self.rest_base
            ),
            ID,
            "instruments",
        )
        .ok()?;
        Some(symbols_get(url, MAX_SYMBOLS_PAGE_BYTES))
    }

    fn parse_symbols(&self, body: &[u8]) -> Result<Vec<CanonicalSymbol>, AdapterError> {
        let value = parse_json_limited(body, ID, "instruments", MAX_SYMBOLS_PAGE_BYTES)?;
        let object = as_object(&value, ID, "instruments")?;
        Self::check_rpc_error(object)?;
        let rows = as_array(
            field(object, "result", ID, "instruments")?,
            ID,
            "instruments result",
        )?;
        let mut candidates = Vec::new();
        for row in rows {
            let entry = as_object(row, ID, "instrument")?;
            let name = value_str(
                field(entry, "instrument_name", ID, "instrument")?,
                ID,
                "instrument_name",
            )?;
            let kind = value_str(field(entry, "kind", ID, "instrument")?, ID, "kind")?;
            if kind != "future" && kind != "spot" {
                continue;
            }
            let state = value_str(field(entry, "state", ID, "instrument")?, ID, "state")?;
            if state != "open" {
                continue;
            }
            let active = entry
                .get("is_active")
                .and_then(Value::as_bool)
                .unwrap_or(true);
            if !active {
                continue;
            }
            // Deribit documents that Coinbase-routed spot has no public chart.trades or
            // trades WS channel; exclude those pairs from live discovery to avoid dead streams.
            if kind == "spot"
                && entry
                    .get("is_cbe_routed")
                    .and_then(Value::as_bool)
                    .unwrap_or(false)
            {
                continue;
            }
            let Some(parsed) = parse_instrument_name(name) else {
                continue;
            };
            let expected_kind = match parsed.market {
                DeribitMarket::Spot => "spot",
                DeribitMarket::Perpetual | DeribitMarket::Future => "future",
            };
            if kind != expected_kind {
                continue;
            }
            if let Some(base) = entry.get("base_currency").and_then(Value::as_str)
                && !base.eq_ignore_ascii_case(&parsed.base)
            {
                continue;
            }
            if let Some(quote) = entry.get("quote_currency").and_then(Value::as_str)
                && !quote.eq_ignore_ascii_case(&parsed.quote)
            {
                continue;
            }
            let expiry = if parsed.market == DeribitMarket::Future {
                let Some(from_name) = parsed.expiry else {
                    continue;
                };
                if let Some(timestamp) = entry.get("expiration_timestamp") {
                    let millis = value_i64(timestamp, ID, "expiration_timestamp")?;
                    if Expiry::from_utc_ms(millis) != Some(from_name) {
                        continue;
                    }
                }
                if from_name.is_expired_at(now_ms()) {
                    continue;
                }
                Some(from_name)
            } else {
                None
            };
            let contract_style = match entry.get("instrument_type").and_then(Value::as_str) {
                Some("reversed") => ContractStyle::Inverse,
                Some(_) if parsed.market != DeribitMarket::Spot => ContractStyle::Linear,
                _ => parsed.style,
            };
            let contract_size = match entry.get("contract_size") {
                Some(size) => value_f64(size, ID, "contract_size")
                    .ok()
                    .filter(|size| size.is_finite() && *size > 0.0),
                None => None,
            };
            let market_type = match parsed.market {
                DeribitMarket::Spot => MarketType::Spot,
                DeribitMarket::Perpetual => MarketType::Perpetual,
                DeribitMarket::Future => MarketType::Future,
            };
            if let Some(canonical) =
                build_canonical(parsed, market_type, expiry, contract_style, contract_size)
            {
                let canonical = canonical.with_venue_symbol(name).unwrap_or(canonical);
                candidates.push(canonical);
            }
        }
        Ok(finalize_symbols(self, candidates))
    }

    fn server_time_request(&self) -> Option<HttpRequest> {
        let url = endpoint_url(
            format!("{}/api/v2/public/get_time", self.rest_base),
            ID,
            "time",
        )
        .ok()?;
        Some(server_time_get(url))
    }

    fn parse_server_time_response(&self, response: &HttpResponse) -> Result<i64, AdapterError> {
        require_success(ID, response, "server time")?;
        let value = parse_json_limited(
            &response.body,
            ID,
            "server time",
            MAX_SERVER_TIME_BODY_BYTES,
        )?;
        let object = as_object(&value, ID, "server time")?;
        Self::check_rpc_error(object)?;
        let millis = value_i64(field(object, "result", ID, "server time")?, ID, "result")?;
        require_positive(ID, millis, "server time")
    }

    fn max_history_bars(&self, timeframe: Timeframe) -> usize {
        let Some(base) = self
            .descriptor
            .interval(timeframe)
            .map(|support| support.base_timeframe())
            .or_else(|| {
                self.descriptor
                    .derived_interval(timeframe)
                    .map(|support| support.base_timeframe())
            })
        else {
            return 0;
        };
        history_cap_for(BASE_BAR_BUDGET, base, timeframe)
    }

    fn history_request(
        &self,
        series: &SeriesKey,
        limit: usize,
        end_time: Option<Time>,
    ) -> Result<HttpRequest, AdapterError> {
        let plan = plan_series(self, series)?;
        if limit == 0 {
            return Err(err("history limit must be at least 1"));
        }
        let cap = self.max_history_bars(series.timeframe());
        if limit > cap {
            return Err(err(format!(
                "requested {limit} bars for {} but Deribit can fetch at most {cap} bars for {} from its 20,000 base-bar budget",
                series,
                series.timeframe().code()
            )));
        }
        let count = page_base_count(limit, plan.base_timeframe, plan.target_timeframe, PAGE_MAX);
        let end = end_time.unwrap_or_else(now_ms);
        let base_duration = plan
            .base_timeframe
            .duration_ms()
            .ok_or_else(|| err("tick timeframes are not supported by candle history"))?;
        let end_bucket = plan
            .base_timeframe
            .bucket_start(end)
            .ok_or_else(|| err("end time is outside the supported bucket range"))?;
        let span = i64::try_from(count.saturating_sub(1))
            .unwrap_or(i64::MAX)
            .saturating_mul(base_duration);
        let start = end_bucket.saturating_sub(span).max(0);
        let url = format!(
            "{}/api/v2/public/get_tradingview_chart_data?instrument_name={}&resolution={}&start_timestamp={start}&end_timestamp={end}",
            self.rest_base,
            plan.canonical.venue_symbol(),
            plan.support.venue_interval()
        );
        let url: Url = endpoint_url(url, ID, "chart data")?;
        Ok(history_get(url, ID))
    }

    fn parse_history(
        &self,
        series: &SeriesKey,
        body: &[u8],
    ) -> Result<Vec<BarUpdate>, AdapterError> {
        let plan = plan_series(self, series)?;
        let value = parse_json_value(body, ID, "chart data")?;
        let object = as_object(&value, ID, "chart data")?;
        Self::check_rpc_error(object)?;
        let result = field(object, "result", ID, "chart data")?;
        let bars = Self::parse_chart_result(result)?;
        updates_from_base_for_with_session(
            series,
            Some(&plan.canonical),
            plan.base_timeframe,
            plan.target_timeframe,
            bars,
            ID,
            self.session_calendar(),
        )
    }

    fn live_subscription(&self, series: &SeriesKey) -> Result<LiveSubscription, AdapterError> {
        let plan = plan_series(self, series)?;
        let url = endpoint_url(self.ws_base.clone(), ID, "ws")?;
        let channel = format!(
            "chart.trades.{}.{}",
            plan.canonical.venue_symbol(),
            plan.support.venue_interval()
        );
        let subscribe = json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "public/subscribe",
            "params": {"channels": [channel]}
        })
        .to_string();
        Ok(LiveSubscription::new(
            url,
            Vec::new(),
            vec![subscribe],
            Some(KEEPALIVE_MS),
        ))
    }

    fn handle_ws_message(
        &self,
        series: &SeriesKey,
        message: &str,
    ) -> Result<Vec<BarUpdate>, AdapterError> {
        let plan = plan_series(self, series)?;
        let value = parse_json_text(message, ID, "ws")?;
        let object = as_object(&value, ID, "ws")?;
        Self::check_rpc_error(object)?;
        if object.get("method").and_then(Value::as_str) != Some("subscription") {
            if object.contains_key("result")
                || object.contains_key("method")
                || object.contains_key("id")
            {
                return Ok(Vec::new());
            }
            return Err(err("ws frame is missing a method, result or id"));
        }
        let params = as_object(field(object, "params", ID, "ws")?, ID, "ws params")?;
        let channel = value_str(field(params, "channel", ID, "ws params")?, ID, "ws channel")?;
        let expected = format!(
            "chart.trades.{}.{}",
            plan.canonical.venue_symbol(),
            plan.support.venue_interval()
        );
        if channel != expected {
            return Ok(Vec::new());
        }
        let data = as_object(field(params, "data", ID, "ws params")?, ID, "ws chart data")?;
        let time = value_i64(field(data, "tick", ID, "ws chart data")?, ID, "tick")?;
        let open = value_f64(field(data, "open", ID, "ws chart data")?, ID, "open")?;
        let high = value_f64(field(data, "high", ID, "ws chart data")?, ID, "high")?;
        let low = value_f64(field(data, "low", ID, "ws chart data")?, ID, "low")?;
        let close = value_f64(field(data, "close", ID, "ws chart data")?, ID, "close")?;
        let volume = value_f64(field(data, "volume", ID, "ws chart data")?, ID, "volume")?;
        let raw = raw_bar_from_fields(
            time,
            [open, high, low, close, volume],
            BarStatus::Forming,
            ID,
            "ws chart candle",
        )?;
        let base_tf = plan.base_timeframe;
        let target_tf = plan.target_timeframe;
        let outcome = self.rollover.update(series, base_tf, raw, ID)?;
        feed_rollover_outcome(&self.live, series, base_tf, target_tf, outcome)
    }

    fn keepalive_message(&self) -> Option<&'static str> {
        Some(KEEPALIVE_TEXT)
    }

    fn trade_subscription(&self, series: &SeriesKey) -> Result<LiveSubscription, AdapterError> {
        let canonical = plan_trade_series(self, series)?;
        let url = endpoint_url(self.ws_base.clone(), ID, "trade ws")?;
        let channel = format!("trades.{}.100ms", canonical.venue_symbol());
        let subscribe = json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "public/subscribe",
            "params": {"channels": [channel]}
        })
        .to_string();
        Ok(LiveSubscription::new(
            url,
            Vec::new(),
            vec![subscribe],
            Some(KEEPALIVE_MS),
        ))
    }

    fn parse_ws_trades(
        &self,
        series: &SeriesKey,
        message: &str,
    ) -> Result<Vec<Trade>, AdapterError> {
        let canonical = plan_trade_series(self, series)?;
        let value = parse_json_text(message, ID, "ws trade")?;
        let object = as_object(&value, ID, "ws trade")?;
        Self::check_rpc_error(object)?;
        if object.get("method").and_then(Value::as_str) != Some("subscription") {
            if object.contains_key("result")
                || object.contains_key("method")
                || object.contains_key("id")
            {
                return Ok(Vec::new());
            }
            return Err(err("ws trade frame is missing a method, result or id"));
        }
        let params = as_object(
            field(object, "params", ID, "ws trade")?,
            ID,
            "ws trade params",
        )?;
        let channel = value_str(
            field(params, "channel", ID, "ws trade params")?,
            ID,
            "ws trade channel",
        )?;
        let symbol = canonical.venue_symbol();
        let exact = format!("trades.{symbol}");
        let interval_prefix = format!("trades.{symbol}.");
        if channel != exact && !channel.starts_with(&interval_prefix) {
            return Ok(Vec::new());
        }
        let data = as_array(
            field(params, "data", ID, "ws trade params")?,
            ID,
            "ws trade data",
        )?;
        let mut trades = Vec::with_capacity(data.len());
        for item in data {
            let entry = as_object(item, ID, "ws trade item")?;
            if let Some(instrument) = entry.get("instrument_name").and_then(Value::as_str)
                && instrument != symbol
            {
                continue;
            }
            let price = value_f64(
                field(entry, "price", ID, "ws trade item")?,
                ID,
                "ws trade price",
            )?;
            let quantity = value_f64(
                field(entry, "amount", ID, "ws trade item")?,
                ID,
                "ws trade amount",
            )?;
            let time = value_i64(
                field(entry, "timestamp", ID, "ws trade item")?,
                ID,
                "ws trade timestamp",
            )?;
            let direction = value_str(
                field(entry, "direction", ID, "ws trade item")?,
                ID,
                "ws trade direction",
            )?;
            let side = match direction {
                "buy" => TradeSide::Buy,
                "sell" => TradeSide::Sell,
                other => {
                    return Err(err(format!(
                        "unexpected Deribit trade direction '{other}' (expected buy or sell)"
                    )));
                }
            };
            let trade_id = entry.get("trade_id").and_then(|value| match value {
                Value::String(text) if !text.trim().is_empty() => Some(text.trim().to_owned()),
                Value::Number(number) => number.as_i64().map(|id| id.to_string()),
                _ => None,
            });
            trades.push(trade_from_values(
                ID,
                time,
                price,
                quantity,
                Some(side),
                trade_id,
            )?);
        }
        Ok(trades)
    }

    fn trade_history_request(
        &self,
        series: &SeriesKey,
        limit: usize,
        end_time: Option<Time>,
    ) -> Result<HttpRequest, AdapterError> {
        let canonical = plan_trade_series(self, series)?;
        if limit == 0 {
            return Err(err("trade-history limit must be at least 1"));
        }
        if limit > TRADE_PAGE_MAX {
            return Err(err(format!(
                "requested {limit} trades but Deribit get_last_trades_by_instrument returns at most {TRADE_PAGE_MAX} trades per request"
            )));
        }
        let mut url = format!(
            "{}/api/v2/public/get_last_trades_by_instrument?instrument_name={}&count={limit}",
            self.rest_base,
            canonical.venue_symbol()
        );
        if let Some(end) = end_time {
            url.push_str(&format!("&end_timestamp={end}"));
        }
        let url: Url = endpoint_url(url, ID, "last trades")?;
        Ok(history_get(url, ID))
    }

    fn parse_trade_history(
        &self,
        series: &SeriesKey,
        body: &[u8],
    ) -> Result<Vec<Trade>, AdapterError> {
        let canonical = plan_trade_series(self, series)?;
        let value = parse_json_value(body, ID, "last trades")?;
        let object = as_object(&value, ID, "last trades")?;
        Self::check_rpc_error(object)?;
        let result = as_object(
            field(object, "result", ID, "last trades")?,
            ID,
            "last trades result",
        )?;
        let rows = as_array(
            field(result, "trades", ID, "last trades result")?,
            ID,
            "last trades",
        )?;
        let mut trades = Vec::with_capacity(rows.len());
        for row in rows {
            let entry = as_object(row, ID, "last trade")?;
            if let Some(instrument) = entry.get("instrument_name").and_then(Value::as_str)
                && instrument != canonical.venue_symbol()
            {
                continue;
            }
            let price = value_f64(
                field(entry, "price", ID, "last trade")?,
                ID,
                "last trade price",
            )?;
            let quantity = value_f64(
                field(entry, "amount", ID, "last trade")?,
                ID,
                "last trade amount",
            )?;
            let time = value_i64(
                field(entry, "timestamp", ID, "last trade")?,
                ID,
                "last trade timestamp",
            )?;
            let direction = value_str(
                field(entry, "direction", ID, "last trade")?,
                ID,
                "last trade direction",
            )?;
            let side = match direction {
                "buy" => TradeSide::Buy,
                "sell" => TradeSide::Sell,
                other => {
                    return Err(err(format!(
                        "unexpected Deribit trade direction '{other}' (expected buy or sell)"
                    )));
                }
            };
            let trade_id = entry.get("trade_id").and_then(|value| match value {
                Value::String(text) if !text.trim().is_empty() => Some(text.trim().to_owned()),
                Value::Number(number) => number.as_i64().map(|id| id.to_string()),
                _ => None,
            });
            trades.push(trade_from_values(
                ID,
                time,
                price,
                quantity,
                Some(side),
                trade_id,
            )?);
        }
        Ok(trades)
    }

    fn throttle_history_request(&self, cancel: &CancelToken) -> Result<(), AdapterError> {
        self.throttle.acquire(cancel)
    }

    fn fetch_history(
        &self,
        client: &HttpClient,
        series: &SeriesKey,
        limit: usize,
        end_time: Option<Time>,
        cancel: &CancelToken,
    ) -> Result<Vec<BarUpdate>, AdapterError> {
        fetch_history_shared(self, client, series, limit, end_time, cancel)
    }

    fn fetch_trade_history(
        &self,
        client: &HttpClient,
        series: &SeriesKey,
        limit: usize,
        end_time: Option<Time>,
        cancel: &CancelToken,
    ) -> Result<Vec<Trade>, AdapterError> {
        fetch_trade_history_shared(self, client, series, limit, end_time, cancel)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parse::MAX_HISTORY_BODY_BYTES;

    const T0: i64 = 1_767_225_600_000;
    const MINUTE: i64 = 60_000;
    const HOUR: i64 = 3_600_000;
    const DAY: i64 = 86_400_000;
    const SESSION_OPEN: i64 = 8 * 3_600_000; // Deribit native 1D opens 08:00 UTC
    const W0: i64 = 1_767_225_600_000 - 3 * DAY; // Monday 2025-12-29 00:00 UTC

    fn adapter() -> DeribitAdapter {
        DeribitAdapter::new().expect("deribit adapter")
    }

    fn key(timeframe: Timeframe) -> SeriesKey {
        SeriesKey::new("DERIBIT", "BTC-PERPETUAL", timeframe).expect("series")
    }

    fn history_fixture() -> &'static str {
        include_str!("../../../fixtures/providers/deribit/history.json")
    }

    fn ws_kline_fixture() -> &'static str {
        include_str!("../../../fixtures/providers/deribit/ws_kline.json")
    }

    fn ws_trade_fixture() -> &'static str {
        include_str!("../../../fixtures/providers/deribit/ws_trade.json")
    }

    fn chart_body(bars: &[(i64, f64)]) -> Vec<u8> {
        let ticks: Vec<Value> = bars.iter().map(|(tick, _)| json!(tick)).collect();
        let opens: Vec<Value> = bars.iter().map(|(_, open)| json!(open)).collect();
        let highs: Vec<Value> = bars.iter().map(|(_, open)| json!(open + 2.0)).collect();
        let lows: Vec<Value> = bars.iter().map(|(_, open)| json!(open - 1.0)).collect();
        let closes: Vec<Value> = bars.iter().map(|(_, open)| json!(open + 0.5)).collect();
        let volumes: Vec<Value> = bars.iter().map(|_| json!(1.0)).collect();
        serde_json::to_vec(&json!({
            "jsonrpc": "2.0",
            "result": {
                "ticks": ticks,
                "open": opens,
                "high": highs,
                "low": lows,
                "close": closes,
                "volume": volumes,
                "status": "ok"
            }
        }))
        .expect("json")
    }

    fn ws_update(resolution: &str, tick: i64, open: f64, close: f64) -> String {
        json!({
            "jsonrpc": "2.0",
            "method": "subscription",
            "params": {
                "channel": format!("chart.trades.BTC-PERPETUAL.{resolution}"),
                "data": {
                    "open": open,
                    "high": open.max(close) + 1.0,
                    "low": open.min(close) - 1.0,
                    "close": close,
                    "volume": 2.0,
                    "cost": 100.0,
                    "tick": tick
                }
            }
        })
        .to_string()
    }

    #[test]
    fn history_fixture_parses_parallel_arrays() {
        let updates = adapter()
            .parse_history(&key(Timeframe::M1), history_fixture().as_bytes())
            .expect("parse");
        assert_eq!(updates.len(), 10);
        for (index, update) in updates.iter().enumerate() {
            match update {
                BarUpdate::Closed(series, bar) => {
                    assert_eq!(series.venue(), "DERIBIT");
                    assert_eq!(series.symbol(), "BTC-PERPETUAL");
                    assert_eq!(bar.time(), T0 + index as i64 * MINUTE);
                    assert_eq!(bar.open(), 100.0 + index as f64);
                    assert_eq!(bar.high(), 102.5 + index as f64);
                    assert_eq!(bar.low(), 98.5 + index as f64);
                    assert_eq!(bar.close(), 100.75 + index as f64);
                    assert_eq!(bar.volume(), 10.0 + index as f64);
                }
                other => panic!("expected closed, got {other:?}"),
            }
        }
    }

    #[test]
    fn ws_native_candles_roll_over_and_drop_gaps() {
        let adapter = adapter();
        let series = key(Timeframe::M1);
        let first = adapter
            .handle_ws_message(&series, ws_kline_fixture())
            .expect("first");
        assert_eq!(first.len(), 1);
        assert!(
            matches!(&first[0], BarUpdate::Forming(_, bar) if bar.time() == T0 + 9 * MINUTE && bar.close() == 109.75)
        );

        let same = adapter
            .handle_ws_message(&series, &ws_update("1", T0 + 9 * MINUTE, 109.0, 110.5))
            .expect("same");
        assert_eq!(same.len(), 1);
        assert!(matches!(&same[0], BarUpdate::Forming(_, bar) if bar.close() == 110.5));

        let next = adapter
            .handle_ws_message(&series, &ws_update("1", T0 + 10 * MINUTE, 110.5, 111.0))
            .expect("next");
        assert_eq!(next.len(), 2);
        match &next[0] {
            BarUpdate::Closed(_, bar) => {
                assert_eq!(bar.time(), T0 + 9 * MINUTE);
                assert_eq!(bar.close(), 110.5);
            }
            other => panic!("expected closed, got {other:?}"),
        }
        assert!(matches!(&next[1], BarUpdate::Forming(_, bar) if bar.time() == T0 + 10 * MINUTE));

        let gap = adapter
            .handle_ws_message(&series, &ws_update("1", T0 + 13 * MINUTE, 111.0, 112.0))
            .expect("gap");
        assert_eq!(gap.len(), 1);
        assert!(gap[0].is_forming());
        assert!(
            adapter
                .handle_ws_message(&series, &ws_update("1", T0 + 9 * MINUTE, 1.0, 1.0))
                .expect("stale")
                .is_empty()
        );
        assert!(adapter.keepalive_message().is_some());
    }

    #[test]
    fn ws_ticker_subscribe_ack_and_errors() {
        let adapter = adapter();
        let series = key(Timeframe::M1);
        assert!(
            adapter
                .handle_ws_message(&series, ws_trade_fixture())
                .expect("ticker")
                .is_empty()
        );
        assert!(adapter
            .handle_ws_message(&series, r#"{"jsonrpc":"2.0","id":1,"result":["chart.trades.BTC-PERPETUAL.1"],"usIn":1,"usOut":2,"usDiff":1,"testnet":false}"#)
            .expect("ack")
            .is_empty());
        assert!(
            adapter
                .handle_ws_message(
                    &series,
                    r#"{"jsonrpc":"2.0","method":"heartbeat","params":{"type":"test_request"}}"#
                )
                .expect("heartbeat")
                .is_empty()
        );
        let error = adapter
            .handle_ws_message(
                &series,
                r#"{"jsonrpc":"2.0","id":1,"error":{"code":-32602,"message":"Invalid params"}}"#,
            )
            .expect_err("rpc error");
        assert!(error.message().contains("-32602"));
    }

    #[test]
    fn daily_and_weekly_history_are_derived_from_hourly_candles() {
        let adapter = adapter();
        let hourly: Vec<(i64, f64)> = (0..48)
            .map(|hour| (T0 + SESSION_OPEN + hour * HOUR, 100.0 + hour as f64))
            .collect();
        let daily = adapter
            .parse_history(&key(Timeframe::D1), &chart_body(&hourly))
            .expect("daily");
        assert_eq!(daily.len(), 2);
        match &daily[0] {
            BarUpdate::Closed(series, bar) => {
                assert_eq!(series.timeframe(), Timeframe::D1);
                assert_eq!(bar.time(), T0 + SESSION_OPEN);
                assert_eq!(bar.open(), 100.0);
                assert_eq!(bar.close(), 123.5);
                assert_eq!(bar.volume(), 24.0);
                assert_eq!(bar.high(), 125.0);
                assert_eq!(bar.low(), 99.0);
            }
            other => panic!("expected closed day, got {other:?}"),
        }
        assert!(
            matches!(&daily[1], BarUpdate::Closed(_, bar) if bar.time() == T0 + SESSION_OPEN + DAY)
        );
        assert!(adapter.max_history_bars(Timeframe::D1) == 833);
        assert!(adapter.max_history_bars(Timeframe::W1) == 119);
        assert!(adapter.max_history_bars(Timeframe::H4) == 5_000);

        let weekly = adapter
            .parse_history(&key(Timeframe::W1), &chart_body(&hourly))
            .expect("weekly");
        assert!(weekly.is_empty(), "48 hours do not complete a week");
        let two_weeks: Vec<(i64, f64)> = (0..336)
            .map(|hour| (W0 + SESSION_OPEN + hour * HOUR, 100.0 + (hour % 24) as f64))
            .collect();
        let weekly = adapter
            .parse_history(&key(Timeframe::W1), &chart_body(&two_weeks))
            .expect("weekly");
        assert_eq!(weekly.len(), 2);
        assert!(matches!(&weekly[0], BarUpdate::Closed(_, bar) if bar.time() == W0 + SESSION_OPEN));
        assert!(
            matches!(&weekly[1], BarUpdate::Closed(_, bar) if bar.time() == W0 + 7 * DAY + SESSION_OPEN)
        );
    }

    #[test]
    fn live_hourly_stream_aggregates_to_daily_bars() {
        let adapter = adapter();
        let series = key(Timeframe::D1);
        let mut last_updates = Vec::new();
        for hour in 8..=32 {
            let tick = T0 + hour * HOUR;
            last_updates = adapter
                .handle_ws_message(
                    &series,
                    &ws_update("60", tick, 100.0 + hour as f64, 100.5 + hour as f64),
                )
                .expect("hourly update");
        }
        let closed: Vec<_> = last_updates
            .iter()
            .filter_map(|update| match update {
                BarUpdate::Closed(_, bar) => Some(*bar),
                BarUpdate::Forming(..) => None,
            })
            .collect();
        assert_eq!(closed.len(), 1);
        assert_eq!(closed[0].time(), T0 + SESSION_OPEN);
        assert_eq!(closed[0].open(), 108.0);
        assert_eq!(closed[0].close(), 131.5);
        assert_eq!(closed[0].volume(), 48.0);
        let forming: Vec<_> = last_updates
            .iter()
            .filter_map(|update| match update {
                BarUpdate::Forming(_, bar) => Some(*bar),
                BarUpdate::Closed(..) => None,
            })
            .collect();
        let forming = forming.last().expect("forming day");
        assert_eq!(forming.time(), T0 + DAY + SESSION_OPEN);
        assert_eq!(forming.open(), 132.0);
    }

    #[test]
    fn malformed_payloads_are_rejected() {
        let adapter = adapter();
        let series = key(Timeframe::M1);
        for body in [
            &b""[..],
            b"not json",
            b"{}",
            br#"{"result":{}}"#,
            br#"{"error":{"code":-32602,"message":"Invalid params"}}"#,
            br#"{"result":{"ticks":[],"open":[1],"high":[],"low":[],"close":[],"volume":[]}}"#,
            br#"{"result":{"ticks":[1],"open":[1],"high":[2],"low":[0.5],"close":[1]}}"#,
            br#"{"result":{"ticks":[1],"open":["x"],"high":[2],"low":[0.5],"close":[1],"volume":[1]}}"#,
            br#"{"result":{"ticks":[1],"open":[1],"high":[0.5],"low":[2],"close":[1],"volume":[1]}}"#,
        ] {
            assert!(adapter.parse_history(&series, body).is_err(), "{body:?}");
        }
        let huge = vec![b' '; MAX_HISTORY_BODY_BYTES + 1];
        assert!(adapter.parse_history(&series, &huge).is_err());
        for message in [
            "",
            "not json",
            "{}",
            r#"{"method":"subscription","params":{}}"#,
            r#"{"method":"subscription","params":{"channel":"chart.trades.BTC-PERPETUAL.1"}}"#,
            r#"{"method":"subscription","params":{"channel":"chart.trades.BTC-PERPETUAL.1","data":{"tick":1}}}"#,
            r#"{"method":"subscription","params":{"channel":"chart.trades.BTC-PERPETUAL.1","data":{"tick":1,"open":1,"high":0.5,"low":2,"close":1,"volume":1}}}"#,
            r#"{"error":{"code":-32600,"message":"Invalid Request"}}"#,
        ] {
            assert!(
                adapter.handle_ws_message(&series, message).is_err(),
                "{message}"
            );
        }
        let other_channel = r#"{"method":"subscription","params":{"channel":"ticker.BTC-PERPETUAL.raw","data":{"last_price":1}}}"#;
        assert!(
            adapter
                .handle_ws_message(&series, other_channel)
                .expect("other channel")
                .is_empty()
        );
    }

    #[test]
    fn symbol_mapping_and_requests() {
        let adapter = adapter();
        for input in ["BTC-PERPETUAL", "btc-perpetual", "BTCPERPETUAL"] {
            let symbol = adapter
                .canonical_symbol(input)
                .unwrap_or_else(|| panic!("{input}"));
            assert_eq!(symbol.symbol(), "BTC-PERPETUAL");
            assert_eq!(symbol.venue(), "DERIBIT");
            assert_eq!(symbol.base(), "BTC");
        }
        let generic = adapter
            .canonical_symbol("btc_usdc-perpetual")
            .expect("generic");
        assert_eq!(generic.symbol(), "BTC_USDC-PERPETUAL");
        assert_eq!(generic.base(), "BTC");
        assert_eq!(generic.quote(), "USDC");
        assert_eq!(generic.market_type(), MarketType::Perpetual);
        assert_eq!(generic.contract_style(), ContractStyle::Linear);
        let generic = adapter
            .canonical_symbol("wif-perpetual")
            .expect("generic perpetual");
        assert_eq!(generic.symbol(), "WIF-PERPETUAL");
        assert_eq!(generic.base(), "WIF");
        assert_eq!(generic.quote(), "USD");
        assert_eq!(generic.contract_style(), ContractStyle::Inverse);
        let spot = adapter.canonical_symbol("btc_usdt").expect("spot");
        assert_eq!(spot.symbol(), "BTC_USDT");
        assert_eq!(spot.market_type(), MarketType::Spot);
        assert_eq!(spot.contract_style(), ContractStyle::Spot);
        assert_eq!(spot.display_name(), "BTC/USDT");
        let dated = adapter
            .canonical_symbol("btc-1jan27")
            .expect("dated future");
        assert_eq!(dated.symbol(), "BTC-1JAN27");
        assert_eq!(dated.market_type(), MarketType::Future);
        assert_eq!(
            dated.expiry(),
            Some(Expiry::parse("2027-01-01").expect("expiry"))
        );
        assert_eq!(dated.contract_style(), ContractStyle::Inverse);
        assert_eq!(dated.description(), "BTC 1JAN27 Future");
        assert!(adapter.canonical_symbol("BTC-27MAR26-100000-C").is_none());
        assert!(adapter.canonical_symbol("BTC-1JAN27-C").is_none());
        assert!(adapter.canonical_symbol("BTC-32JAN27").is_none());
        assert!(adapter.canonical_symbol("BTC").is_none());
        assert!(adapter.canonical_symbol("-BAD").is_none());
        assert!(adapter.canonical_symbol("BTC PERP").is_none());

        let custom =
            DeribitAdapter::with_endpoints("http://127.0.0.1:9", "ws://127.0.0.1:9/api/v2")
                .expect("endpoints");
        let series = key(Timeframe::M1);
        let end = T0 + 9 * MINUTE + 30_000;
        let request = custom
            .history_request(&series, 5, Some(end))
            .expect("request");
        let url = request.url().to_string();
        assert!(url.starts_with("http://127.0.0.1:9/api/v2/public/get_tradingview_chart_data?"));
        assert!(url.contains("instrument_name=BTC-PERPETUAL&resolution=1"));
        let expected_start = T0 + 9 * MINUTE - 5 * MINUTE;
        assert!(
            url.contains(&format!(
                "start_timestamp={expected_start}&end_timestamp={end}"
            )),
            "{url}"
        );

        let daily = custom
            .history_request(&key(Timeframe::D1), 2, Some(end))
            .expect("daily");
        let daily_url = daily.url().to_string();
        assert!(daily_url.contains("resolution=60"));
        // 2 days + 1 day padding + 1 forming slot = 73 hourly candles.
        let daily_start = T0 - 72 * HOUR;
        assert!(
            daily_url.contains(&format!("start_timestamp={daily_start}")),
            "{daily_url}"
        );
        let weekly = custom
            .history_request(&key(Timeframe::W1), 1, Some(end))
            .expect("weekly");
        let weekly_url = weekly.url().to_string();
        assert!(weekly_url.contains("resolution=60"));
        let weekly_start = T0 - 336 * HOUR;
        assert!(
            weekly_url.contains(&format!("start_timestamp={weekly_start}")),
            "{weekly_url}"
        );

        assert!(
            custom
                .history_request(&key(Timeframe::W1), 120, None)
                .is_err()
        );
        assert!(
            custom
                .history_request(&key(Timeframe::W1), 119, None)
                .is_ok()
        );
        assert!(
            custom
                .history_request(&key(Timeframe::M1), 20_001, None)
                .is_err()
        );
        assert!(
            custom
                .history_request(&key(Timeframe::M1), 0, None)
                .is_err()
        );

        let subscription = custom
            .live_subscription(&key(Timeframe::D1))
            .expect("ws daily");
        assert_eq!(subscription.ws_url.to_string(), "ws://127.0.0.1:9/api/v2");
        assert_eq!(
            subscription.subscribe_messages,
            vec![
                r#"{"id":1,"jsonrpc":"2.0","method":"public/subscribe","params":{"channels":["chart.trades.BTC-PERPETUAL.60"]}}"#
            ]
        );
        assert_eq!(subscription.keepalive_interval_ms, Some(30_000));
        assert_eq!(
            custom.keepalive_message(),
            Some(r#"{"jsonrpc":"2.0","id":1,"method":"public/ping"}"#)
        );
    }

    #[test]
    fn trade_feed_subscription_parsers_and_time_range_request() {
        let adapter =
            DeribitAdapter::with_endpoints("http://127.0.0.1:9", "ws://127.0.0.1:9/api/v2")
                .expect("endpoints");
        let series = key(Timeframe::Ticks(10));
        adapter.validate_series(&series).expect("tick series");
        let sub = adapter.trade_subscription(&series).expect("trade sub");
        assert_eq!(sub.ws_url.to_string(), "ws://127.0.0.1:9/api/v2");
        assert_eq!(
            sub.subscribe_messages,
            vec![
                json!({
                    "jsonrpc": "2.0",
                    "id": 1,
                    "method": "public/subscribe",
                    "params": {"channels": ["trades.BTC-PERPETUAL.100ms"]}
                })
                .to_string()
            ]
        );
        let trades = adapter
            .parse_ws_trades(&series, ws_trade_fixture())
            .expect("ws trades");
        assert_eq!(trades.len(), 1);
        assert_eq!(trades[0].time(), 1_767_226_141_000);
        assert_eq!(trades[0].price(), 109.0);
        assert_eq!(trades[0].quantity(), 1.0);
        assert_eq!(trades[0].side(), Some(TradeSide::Buy));
        assert_eq!(trades[0].id(), Some("BTC-1"));
        assert!(
            adapter
                .parse_ws_trades(
                    &series,
                    r#"{"jsonrpc":"2.0","id":1,"result":["trades.BTC-PERPETUAL.100ms"]}"#
                )
                .expect("ack")
                .is_empty()
        );
        let history = adapter
            .parse_trade_history(
                &series,
                include_str!("../../../fixtures/providers/deribit/trade_history.json").as_bytes(),
            )
            .expect("trade history");
        assert_eq!(history.len(), 4);
        assert_eq!(history[0].id(), Some("BTC-4"));
        assert_eq!(history[0].time(), 1_767_226_144_000);
        assert_eq!(history[0].price(), 109.75);
        assert_eq!(history[0].quantity(), 0.25);
        assert_eq!(history[0].side(), Some(TradeSide::Sell));
        let request = adapter
            .trade_history_request(&series, 1_000, Some(1_767_226_144_000))
            .expect("request");
        assert_eq!(
            request.url().to_string(),
            "http://127.0.0.1:9/api/v2/public/get_last_trades_by_instrument?instrument_name=BTC-PERPETUAL&count=1000&end_timestamp=1767226144000"
        );
        assert!(adapter.trade_history_request(&series, 1_001, None).is_err());
        assert_eq!(
            adapter.descriptor().trade_history(),
            TradeHistorySupport::TimeRange { max_trades: 1_000 }
        );
    }
}
