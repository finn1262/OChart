//! Kraken keyless public market-data adapter for spot, perpetual and dated futures.
//!
//! Spot history: GET https://api.kraken.com/0/public/OHLC (720 committed candles plus the
//! current candle); spot live: wss://ws.kraken.com/v2 ohlc/trade channels. Futures history:
//! GET https://futures.kraken.com/api/charts/v1/trade/{symbol}/{resolution}; futures live:
//! Unified WebSocket wss://uws.kraken.com/v2/public ohlc/trade channels with
//! asset_class "derivatives". No API key, account or signature is used. Kraken's 1-week
//! interval (10080 minutes) opens Thursday 00:00 UTC, matching OChart's epoch-aligned
//! weekly buckets.

use std::collections::HashMap;
use std::sync::Mutex;

use ochart_core::{
    BarUpdate, ClosedBar, ContractStyle, Expiry, MarketType, SeriesKey, SessionCalendar, Time,
    Timeframe, Trade, TradeSide, VolumeUnit, Weekday,
};
use ochart_net::{CancelToken, HttpClient, HttpRequest, HttpResponse, Url};
use ochart_sdk::AdapterError;
use serde_json::Value;

use crate::adapter::{VenueAdapter, plan_series, plan_trade_series};
use crate::descriptor::{
    AssetClass, IntervalMode, RateLimitSpec, TradeHistorySupport, VenueDescriptor,
    VenueDescriptorBuilder,
};
use crate::discovery::{
    MAX_SERVER_TIME_BODY_BYTES, MAX_SYMBOLS_PAGE_BYTES, finalize_symbols, require_positive,
    require_success, send_symbols_request, server_time_get, symbols_get,
};
use crate::history::{
    HistoryThrottle, endpoint_url, fetch_history as fetch_history_shared,
    fetch_trade_history as fetch_trade_history_shared, history_get, validate_rest_base,
    validate_ws_base,
};
use crate::live::{Rollover, RolloverOutcome};
use crate::parse::{
    BarStatus, RawBar, as_array, as_object, field, normalize_volume, now_ms, parse_json_limited,
    parse_json_text, parse_json_value, parse_rfc3339_ms, raw_bar_from_fields, seconds_to_ms,
    trade_from_values, updates_from_base_for_with_session, value_bool, value_f64, value_i64,
    value_str,
};
use crate::subscription::LiveSubscription;
use crate::symbol::{
    CanonicalSymbol, default_symbols_from_table, find_default_symbol,
    has_valid_identifier_characters, split_quote_suffix,
};

const ID: &str = "kraken";
const VENUE: &str = "KRAKEN";
const REST_BASE: &str = "https://api.kraken.com";
const WS_BASE: &str = "wss://ws.kraken.com/v2";
const FUTURES_REST_BASE: &str = "https://futures.kraken.com";
const FUTURES_WS_BASE: &str = "wss://uws.kraken.com/v2/public";
const DEPTH_CAP: usize = 720;
const FUTURES_CANDLE_BODY_BYTES: usize = 4 * 1024 * 1024;
const TRADE_PAGE_MAX: usize = 1_000;
const KEEPALIVE_MS: u64 = 30_000;
const KEEPALIVE_TEXT: &str = "{\"method\":\"ping\"}";
/// Quote assets for Kraken's online AssetPairs.
///
/// `AUSD` and `RLUSD` are intentionally omitted: Kraken altnames concatenate base and quote
/// without a separator, so suffix splitting `ADAUSD` with `AUSD` or `MERLUSD` with `RLUSD`
/// would mislabel common `*USD` pairs. The remaining quotes cover 1,328 of 1,341 online
/// pairs, with the exclusions being ambiguous stablecoin-only codes.
const QUOTE_ASSETS: &[&str] = &[
    "USDT", "USDC", "USD", "EUR", "GBP", "JPY", "BTC", "ETH", "AED", "AUD", "CAD", "CHF", "DAI",
    "EURC", "EURCV", "EUROP", "FIDD", "PYUSD", "SOFID", "SOL", "USD1", "USDD", "USDQ", "XBT",
];

const DEFAULT_SYMBOLS: &[(&str, &str, &str, &str, &str)] = &[
    ("XBTUSD", "XBTUSD", "BTC/USD", "XBT", "USD"),
    ("ETHUSD", "ETHUSD", "ETH/USD", "ETH", "USD"),
    ("SOLUSD", "SOLUSD", "SOL/USD", "SOL", "USD"),
    ("XRPUSD", "XRPUSD", "XRP/USD", "XRP", "USD"),
    ("ADAUSD", "ADAUSD", "ADA/USD", "ADA", "USD"),
    // Kraken's legacy Dogecoin code is XDG (asset pairs list altname/wsname XDGUSD / XDG/USD;
    // REST also accepts DOGEUSD as an alias but the discovered list uses the pair altname).
    ("XDGUSD", "XDGUSD", "DOGE/USD", "XDG", "USD"),
    ("LINKUSD", "LINKUSD", "LINK/USD", "LINK", "USD"),
    ("AVAXUSD", "AVAXUSD", "AVAX/USD", "AVAX", "USD"),
];

fn err(message: impl AsRef<str>) -> AdapterError {
    crate::parse::adapter_error(ID, message)
}

fn descriptor_builder() -> VenueDescriptorBuilder {
    VenueDescriptor::builder(ID, VENUE, "Kraken", AssetClass::Crypto)
}

fn build_descriptor() -> Result<VenueDescriptor, AdapterError> {
    let rate = RateLimitSpec::new(
        "history",
        1,
        3_000,
        15.0,
        0.3,
        4.0,
        "Kraken REST call counter: Starter cap 15 with decay 0.33/s. OChart self-imposes 0.3 req/s with burst 4.",
    )?;
    descriptor_builder()
        .interval(Timeframe::M1, "1", IntervalMode::Native)
        .interval(Timeframe::M5, "5", IntervalMode::Native)
        .interval(Timeframe::M15, "15", IntervalMode::Native)
        .interval(Timeframe::M30, "30", IntervalMode::Native)
        .interval(Timeframe::H1, "60", IntervalMode::Native)
        .interval(Timeframe::H4, "240", IntervalMode::Native)
        .interval(Timeframe::D1, "1440", IntervalMode::Native)
        .interval(Timeframe::W1, "10080", IntervalMode::Native)
        .session_calendar(
            SessionCalendar::new("UTC", 0, Weekday::Thursday)
                .expect("UTC Thursday weekly session"),
        )
        .history_note(
            "Spot GET /0/public/OHLC returns up to 720 committed candles plus the current candle per interval and has no paging or end-time parameters. Futures GET /api/charts/v1/trade/{symbol}/{resolution} serves the eight native resolutions (1m,5m,15m,30m,1h,4h,1d,1w) with from/to unix-seconds paging; the endpoint documents up to 5,000 candles and live responses currently cap at 2,000 per request. Because VenueAdapter::max_history_bars is market-agnostic, OChart requests at most 720 bars per fetch for both spot and futures (M1 = 12 h, H1 = 30 d, D1 about 2 y, W1 about 13.8 y) and rejects over-cap requests explicitly instead of silently truncating. Native 10080-minute weekly candles open Thursday 00:00 UTC and align with OChart epoch weekly buckets.",
        )
        .trade_feed(
            TradeHistorySupport::Recent { max_trades: 1_000 },
            "Spot GET /0/public/Trades?pair=<pair>&count=<N>: newest up to 1,000 trades per request; there is no end-time cursor, so older tick history cannot be paged. Spot ws.kraken.com/v2 and derivatives uws.kraken.com/v2/public trade channel rows carry symbol, side (buy/sell), price, qty, trade_id and RFC3339 timestamp; derivatives have no public REST trade-history endpoint, so tick history is live-stream-only for PF/FF instruments.",
        )
        .rate_limit(rate)
        .terms_class(
            "Kraken Global Terms of Service (2 Dec 2026): content only for your own benefit; no third-party apps interacting with content without written consent; no scraping. Keyless local instance only.",
        )
        .attribution_text(
            "Kraken public market data via api.kraken.com, ws.kraken.com, futures.kraken.com and uws.kraken.com. Kraken Terms of Service apply; not affiliated with or endorsed by Kraken.",
        )
        .docs_url("https://docs.kraken.com/api/docs/rest-api/get-ohlc-data")
        .payload_notes(
            "Spot REST rows are [time (seconds), open, high, low, close, vwap, volume, count] ascending under a pair key such as XXBTZUSD; the final row is the current forming candle. Futures REST returns {candles:[{time (ms), open, high, low, close, volume}], more_candles} ascending; from/to query paging uses unix seconds. Spot WS v2 uses BTC/USD-style symbols while REST pairs use XBTUSD; canonical XBTUSD maps to BTC/USD. Futures use Unified WS wss://uws.kraken.com/v2/public with asset_class 'derivatives' and venue symbols such as PF_XBTUSD or FF_XBTUSD_270326 (legacy futures.ws/v1 has no ohlc feed and retires 2027-03-01). Both ohlc streams carry interval_begin RFC3339 timestamps (interval in minutes; 'timestamp' is deprecated); snapshots list closed candles then the current candle, updates refine it, and the next adjacent interval completes the previous bucket. The adapter tracks rollover state and never closes a bucket after a gap. Futures contracts are inverse-settled with base-asset candle volume; expiry is parsed from lastTradingTime (ISO or human month-name format) and cross-checked against the FF_*_YYMMDD symbol date.",
        )
        .build()
}

/// Calendar month names used by Kraken's human-readable `lastTradingTime` field.
const MONTH_NAMES: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];

/// Parses the `YYMMDD` settlement date from a `FF_<BASE><QUOTE>_<YYMMDD>` venue symbol.
fn expiry_from_symbol(symbol: &str) -> Option<Expiry> {
    let rest = symbol.strip_prefix("FF_")?;
    let (_, date) = rest.rsplit_once('_')?;
    let bytes = date.as_bytes();
    if bytes.len() != 6 || !bytes.iter().all(u8::is_ascii_digit) {
        return None;
    }
    let yy = i64::from(bytes[0] - b'0') * 10 + i64::from(bytes[1] - b'0');
    let month = i64::from(bytes[2] - b'0') * 10 + i64::from(bytes[3] - b'0');
    let day = i64::from(bytes[4] - b'0') * 10 + i64::from(bytes[5] - b'0');
    Expiry::parse(&format!("{:04}-{month:02}-{day:02}", 2_000 + yy)).ok()
}

/// Parses a futures `lastTradingTime` settlement date in ISO, month-name or numeric US form.
///
/// The derivatives instruments endpoint has served both `2027-03-26T08:00:00Z` and
/// `Friday, March 26, 2027 8:00:00 AM`; only the calendar date is authoritative for
/// OChart's UTC `Expiry`.
fn expiry_from_last_trading_time(text: &str) -> Option<Expiry> {
    let trimmed = text.trim();
    let bytes = trimmed.as_bytes();
    if bytes.len() >= 10
        && bytes[4] == b'-'
        && bytes[7] == b'-'
        && bytes[..10]
            .iter()
            .all(|byte| byte.is_ascii_digit() || *byte == b'-')
    {
        return trimmed.get(..10).and_then(|date| Expiry::parse(date).ok());
    }
    let parts: Vec<&str> = trimmed
        .split(|character: char| character == ',' || character.is_whitespace())
        .filter(|part| !part.is_empty())
        .collect();
    for (index, part) in parts.iter().enumerate() {
        if let Some(month) = MONTH_NAMES
            .iter()
            .position(|month| month.eq_ignore_ascii_case(part))
            .map(|position| position + 1)
        {
            let day = parts.get(index + 1)?.parse::<u32>().ok()?;
            let year = parts.get(index + 2)?.parse::<i64>().ok()?;
            return Expiry::parse(&format!("{year:04}-{month:02}-{day:02}")).ok();
        }
    }
    let date = trimmed.split_whitespace().next()?;
    let mut fields = date.split('/');
    let month = fields.next()?.parse::<u32>().ok()?;
    let day = fields.next()?.parse::<u32>().ok()?;
    let year = fields.next()?.parse::<i64>().ok()?;
    if fields.next().is_some() {
        return None;
    }
    Expiry::parse(&format!("{year:04}-{month:02}-{day:02}")).ok()
}

/// Converts Kraken's legacy spot asset codes to the current display codes.
fn display_base(base: &str) -> &str {
    match base {
        "XBT" => "BTC",
        "XDG" => "DOGE",
        other => other,
    }
}

/// Builds the full-identity canonical symbol for a `PF_*` perpetual or `FF_*_YYMMDD` future.
///
/// Both `canonical_symbol` and futures discovery use this constructor so base, quote and
/// display labels round-trip exactly. Kraken flexible futures are inverse-settled and report
/// candle volume in base-asset units; `contract_size` comes from the instruments endpoint
/// when discovered and stays `None` for offline lookups.
fn futures_canonical(symbol: &str, contract_size: Option<f64>) -> Option<CanonicalSymbol> {
    let symbol = symbol.trim().to_ascii_uppercase();
    let (market_type, expiry, pair) = if let Some(pair) = symbol.strip_prefix("PF_") {
        (MarketType::Perpetual, None, pair)
    } else if symbol.starts_with("FF_") {
        let expiry = expiry_from_symbol(&symbol)?;
        let rest = symbol.strip_prefix("FF_")?;
        let (pair, _) = rest.rsplit_once('_')?;
        (MarketType::Future, Some(expiry), pair)
    } else {
        return None;
    };
    let (base, quote) = split_quote_suffix(pair, QUOTE_ASSETS)?;
    if !has_valid_identifier_characters(&base, &[]) || base.is_empty() {
        return None;
    }
    let display = format!("{}/{quote}", display_base(&base));
    let description = match (market_type, expiry) {
        (MarketType::Perpetual, _) => format!("{} / {quote} Perpetual", display_base(&base)),
        (MarketType::Future, Some(expiry)) => {
            format!("{} / {quote} {expiry} Future", display_base(&base))
        }
        _ => return None,
    };
    CanonicalSymbol::for_instrument(
        VENUE,
        &symbol,
        &symbol,
        &display,
        &base,
        &quote,
        &description,
        market_type,
        expiry,
        ContractStyle::Inverse,
        VolumeUnit::BaseAsset,
        contract_size,
    )
    .ok()
}

/// Maps an OChart timeframe to the native Kraken Futures chart resolution.
fn futures_resolution(timeframe: Timeframe) -> Option<&'static str> {
    match timeframe {
        Timeframe::M1 => Some("1m"),
        Timeframe::M5 => Some("5m"),
        Timeframe::M15 => Some("15m"),
        Timeframe::M30 => Some("30m"),
        Timeframe::H1 => Some("1h"),
        Timeframe::H4 => Some("4h"),
        Timeframe::D1 => Some("1d"),
        Timeframe::W1 => Some("1w"),
        _ => None,
    }
}

/// True when the requested symbol resolves to a derivatives instrument.
fn is_derivatives(series: &SeriesKey) -> bool {
    series.market_type() != MarketType::Spot
}

struct KrakenState {
    rollover: Rollover,
    last_closed: Option<Time>,
}

impl KrakenState {
    fn new() -> Self {
        Self {
            rollover: Rollover::new(),
            last_closed: None,
        }
    }
}

struct KrakenLive {
    states: Mutex<HashMap<SeriesKey, KrakenState>>,
}

impl KrakenLive {
    fn new() -> Self {
        Self {
            states: Mutex::new(HashMap::new()),
        }
    }
}

/// Keyless Kraken market-data adapter covering spot, perpetual and dated futures.
pub struct KrakenAdapter {
    descriptor: VenueDescriptor,
    rest_base: String,
    ws_base: String,
    futures_rest_base: String,
    futures_ws_base: String,
    throttle: HistoryThrottle,
    live: KrakenLive,
    /// Full instrument metadata learned from futures discovery, keyed by uppercase symbol.
    futures_metadata: Mutex<HashMap<String, CanonicalSymbol>>,
}

struct KrakenRow {
    time: Time,
    open: f64,
    high: f64,
    low: f64,
    close: f64,
    volume: f64,
}

impl KrakenAdapter {
    /// Creates the adapter with Kraken's production keyless endpoints.
    ///
    /// # Errors
    ///
    /// Returns an adapter error when built-in descriptor metadata fails validation.
    pub fn new() -> Result<Self, AdapterError> {
        Self::with_endpoints(REST_BASE, WS_BASE)
    }

    /// Creates the adapter against custom spot REST and WebSocket base URLs.
    ///
    /// Intended for local mock servers in tests and for diagnostics; production callers use
    /// [KrakenAdapter::new]. Futures endpoints default to the production Kraken Futures hosts
    /// when the spot production bases are given, and to `rest_base`/`ws_base` for custom
    /// bases so local mock servers can serve both markets.
    ///
    /// # Errors
    ///
    /// Returns an adapter error when a base URL is invalid or uses the wrong scheme.
    pub fn with_endpoints(rest_base: &str, ws_base: &str) -> Result<Self, AdapterError> {
        let futures_rest = if rest_base.trim().trim_end_matches('/') == REST_BASE {
            FUTURES_REST_BASE
        } else {
            rest_base
        };
        let futures_ws = if ws_base.trim().trim_end_matches('/') == WS_BASE {
            FUTURES_WS_BASE
        } else {
            ws_base
        };
        Self::with_all_endpoints(rest_base, ws_base, futures_rest, futures_ws)
    }

    /// Creates the adapter against custom spot and futures REST/WebSocket base URLs.
    ///
    /// # Errors
    ///
    /// Returns an adapter error when a base URL is invalid or uses the wrong scheme.
    pub fn with_all_endpoints(
        rest_base: &str,
        ws_base: &str,
        futures_rest_base: &str,
        futures_ws_base: &str,
    ) -> Result<Self, AdapterError> {
        let descriptor = build_descriptor()?;
        let rest_base = validate_rest_base(rest_base, ID)?;
        let ws_base = validate_ws_base(ws_base, ID)?;
        let futures_rest_base = validate_rest_base(futures_rest_base, ID)?;
        let futures_ws_base = validate_ws_base(futures_ws_base, ID)?;
        let throttle = HistoryThrottle::new(ID, descriptor.primary_rate_limit()?)?;
        Ok(Self {
            descriptor,
            rest_base,
            ws_base,
            futures_rest_base,
            futures_ws_base,
            throttle,
            live: KrakenLive::new(),
            futures_metadata: Mutex::new(HashMap::new()),
        })
    }

    /// Builds the spot WebSocket pair name (BTC/USD, DOGE/USD) from a canonical spot symbol.
    fn ws_symbol(canonical: &CanonicalSymbol) -> Result<String, AdapterError> {
        let quote = canonical.quote();
        if quote.is_empty() {
            return Err(err(format!(
                "cannot build a Kraken WebSocket symbol for '{}'",
                canonical.symbol()
            )));
        }
        // Kraken WebSocket v2 uses the current asset codes (BTC, DOGE) while REST asset
        // pairs carry the legacy codes (XBT, XDG); verified live for BTC/* and DOGE/USD.
        let base = if canonical.base().eq_ignore_ascii_case("XBT") {
            "BTC"
        } else if canonical.base().eq_ignore_ascii_case("XDG") {
            "DOGE"
        } else {
            canonical.base()
        };
        Ok(format!("{base}/{quote}"))
    }

    /// Returns the expected and legacy/alternate stream symbols for one canonical instrument.
    fn stream_symbols(canonical: &CanonicalSymbol) -> (String, String) {
        if canonical.market_type() != MarketType::Spot {
            return (
                canonical.venue_symbol().to_owned(),
                canonical.venue_symbol().to_owned(),
            );
        }
        let expected = Self::ws_symbol(canonical).unwrap_or_default();
        let alternate = if canonical.base().eq_ignore_ascii_case("XBT")
            || canonical.base().eq_ignore_ascii_case("XDG")
        {
            format!("{}/{}", canonical.base(), canonical.quote())
        } else {
            expected.clone()
        };
        (expected, alternate)
    }

    fn cached_futures_canonical(&self, symbol: &str) -> Option<CanonicalSymbol> {
        let guard = self
            .futures_metadata
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        guard.get(&symbol.to_ascii_uppercase()).cloned()
    }

    fn parse_rest_row(row: &Value, status: BarStatus) -> Result<RawBar, AdapterError> {
        let Some(fields) = row.as_array() else {
            return Err(err("OHLC row is not an array"));
        };
        let [time, open, high, low, close, _vwap, volume, ..] = fields.as_slice() else {
            return Err(err("OHLC row has fewer than 7 fields"));
        };
        let seconds = value_i64(time, ID, "OHLC time")?;
        let time = seconds_to_ms(seconds, ID, "OHLC time")?;
        let open = value_f64(open, ID, "OHLC open")?;
        let high = value_f64(high, ID, "OHLC high")?;
        let low = value_f64(low, ID, "OHLC low")?;
        let close = value_f64(close, ID, "OHLC close")?;
        let volume = value_f64(volume, ID, "OHLC volume")?;
        raw_bar_from_fields(time, [open, high, low, close, volume], status, ID, "OHLC")
    }

    fn parse_ws_row(
        row: &Value,
        timeframe: Timeframe,
        canonical: &CanonicalSymbol,
        expected_symbol: &str,
        alternate_symbol: &str,
        expected_interval: i64,
    ) -> Result<Option<KrakenRow>, AdapterError> {
        let object = as_object(row, ID, "ws ohlc row")?;
        if let Some(symbol) = object.get("symbol").and_then(Value::as_str)
            && !symbol.eq_ignore_ascii_case(expected_symbol)
            && !symbol.eq_ignore_ascii_case(alternate_symbol)
        {
            return Ok(None);
        }
        if let Some(interval) = object.get("interval") {
            let interval = value_i64(interval, ID, "ws ohlc interval")?;
            if interval != expected_interval {
                return Ok(None);
            }
        }
        let open = value_f64(field(object, "open", ID, "ws ohlc")?, ID, "ws ohlc open")?;
        let high = value_f64(field(object, "high", ID, "ws ohlc")?, ID, "ws ohlc high")?;
        let low = value_f64(field(object, "low", ID, "ws ohlc")?, ID, "ws ohlc low")?;
        let close = value_f64(field(object, "close", ID, "ws ohlc")?, ID, "ws ohlc close")?;
        let volume = normalize_volume(
            value_f64(
                field(object, "volume", ID, "ws ohlc")?,
                ID,
                "ws ohlc volume",
            )?,
            canonical.volume_unit(),
            canonical.contract_size(),
            ID,
            "ws ohlc volume",
        )?;
        let time = if let Some(begin) = object.get("interval_begin") {
            parse_rfc3339_ms(
                value_str(begin, ID, "ws interval_begin")?,
                ID,
                "ws interval_begin",
            )?
        } else if let Some(timestamp) = object.get("timestamp") {
            let end = parse_rfc3339_ms(
                value_str(timestamp, ID, "ws timestamp")?,
                ID,
                "ws timestamp",
            )?;
            let duration = timeframe
                .duration_ms()
                .ok_or_else(|| err("tick timeframes are not supported by candle streams"))?;
            end.checked_sub(duration)
                .ok_or_else(|| err("ws ohlc timestamp overflows"))?
        } else {
            return Err(err("ws ohlc row has neither interval_begin nor timestamp"));
        };
        Ok(Some(KrakenRow {
            time,
            open,
            high,
            low,
            close,
            volume,
        }))
    }

    fn apply_rollover(
        state: &mut KrakenState,
        series: &SeriesKey,
        timeframe: Timeframe,
        row: &KrakenRow,
        updates: &mut Vec<BarUpdate>,
    ) -> Result<(), AdapterError> {
        let raw = raw_bar_from_fields(
            row.time,
            [row.open, row.high, row.low, row.close, row.volume],
            BarStatus::Forming,
            ID,
            "ws ohlc",
        )?;
        match state.rollover.update(timeframe, raw, ID)? {
            RolloverOutcome::Ignored => {}
            RolloverOutcome::Forming(bar) => {
                updates.push(BarUpdate::Forming(series.clone(), bar));
            }
            RolloverOutcome::Rollover(closed, forming) => {
                if state.last_closed.is_none_or(|last| closed.time() > last) {
                    state.last_closed = Some(closed.time());
                    updates.push(BarUpdate::Closed(series.clone(), closed));
                }
                updates.push(BarUpdate::Forming(series.clone(), forming));
            }
            RolloverOutcome::Gap(forming) => {
                updates.push(BarUpdate::Forming(series.clone(), forming));
            }
        }
        Ok(())
    }

    fn closed_from_row(row: &KrakenRow) -> Result<ClosedBar, AdapterError> {
        ClosedBar::new(row.time, row.open, row.high, row.low, row.close, row.volume)
            .map_err(|error| err(format!("invalid snapshot candle: {error}")))
    }
}

impl KrakenAdapter {
    /// Builds a bounded GET request for the derivatives instruments list.
    pub fn futures_instruments_request(&self) -> Option<HttpRequest> {
        let url = endpoint_url(
            format!("{}/derivatives/api/v3/instruments", self.futures_rest_base),
            ID,
            "futures instruments",
        )
        .ok()?;
        Some(symbols_get(url, MAX_SYMBOLS_PAGE_BYTES))
    }

    /// Parses the derivatives instruments list into full-identity tradable contracts.
    ///
    /// Only `flexible_futures` entries with `tradeable == true`, `isExpired == false`,
    /// `suspended != true`, a positive `contractSize` and a settlement date agreeing with
    /// the `FF_*_YYMMDD` symbol are accepted. Perpetuals (`PF_*`) must have no
    /// `lastTradingTime`. Discovered contract sizes are cached for later canonical lookups.
    ///
    /// # Errors
    ///
    /// Returns an adapter error for malformed, oversized or unsuccessful payloads.
    pub fn parse_futures_instruments(
        &self,
        body: &[u8],
    ) -> Result<Vec<CanonicalSymbol>, AdapterError> {
        let value = parse_json_limited(body, ID, "futures instruments", MAX_SYMBOLS_PAGE_BYTES)?;
        let object = as_object(&value, ID, "futures instruments")?;
        if object.get("result").and_then(Value::as_str) != Some("success") {
            return Err(err("futures instruments endpoint did not report success"));
        }
        let instruments = as_array(
            field(object, "instruments", ID, "futures instruments")?,
            ID,
            "futures instruments array",
        )?;
        let mut candidates = Vec::new();
        let mut metadata = HashMap::new();
        for entry in instruments {
            let entry = as_object(entry, ID, "futures instrument")?;
            if entry.get("type").and_then(Value::as_str) != Some("flexible_futures") {
                continue;
            }
            if !value_bool(
                field(entry, "tradeable", ID, "futures instrument")?,
                ID,
                "tradeable",
            )? {
                continue;
            }
            if value_bool(
                field(entry, "isExpired", ID, "futures instrument")?,
                ID,
                "isExpired",
            )? {
                continue;
            }
            if entry
                .get("suspended")
                .is_some_and(|value| value.as_bool() == Some(true))
            {
                continue;
            }
            let symbol_text = value_str(
                field(entry, "symbol", ID, "futures instrument")?,
                ID,
                "instrument symbol",
            )?;
            let Some(symbol) = futures_canonical(symbol_text, None) else {
                continue;
            };
            let api_base = entry.get("base").and_then(Value::as_str).unwrap_or("");
            let api_quote = entry.get("quote").and_then(Value::as_str).unwrap_or("");
            let base_matches = api_base.is_empty()
                || api_base.eq_ignore_ascii_case(symbol.base())
                || api_base.eq_ignore_ascii_case(display_base(symbol.base()));
            let quote_matches =
                api_quote.is_empty() || api_quote.eq_ignore_ascii_case(symbol.quote());
            if !base_matches || !quote_matches {
                continue;
            }
            let last_trading = entry
                .get("lastTradingTime")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|text| !text.is_empty());
            match symbol.market_type() {
                MarketType::Perpetual => {
                    if last_trading.is_some() {
                        continue;
                    }
                }
                MarketType::Future => {
                    let Some(date) = last_trading.and_then(expiry_from_last_trading_time) else {
                        continue;
                    };
                    if Some(date) != symbol.expiry() {
                        continue;
                    }
                }
                MarketType::Spot => continue,
            }
            let Ok(contract_size) = value_f64(
                field(entry, "contractSize", ID, "futures instrument")?,
                ID,
                "contractSize",
            ) else {
                continue;
            };
            if !contract_size.is_finite() || contract_size <= 0.0 {
                continue;
            }
            let (expiry, style, unit) = (
                symbol.expiry(),
                symbol.contract_style(),
                symbol.volume_unit(),
            );
            let Ok(symbol) =
                symbol.with_instrument_metadata(expiry, style, unit, Some(contract_size))
            else {
                continue;
            };
            metadata.insert(symbol.symbol().to_ascii_uppercase(), symbol.clone());
            candidates.push(symbol);
        }
        let mut guard = self
            .futures_metadata
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        guard.extend(metadata);
        drop(guard);
        Ok(finalize_symbols(self, candidates))
    }

    /// Fetches and parses the complete tradable Kraken Futures instrument list.
    ///
    /// # Errors
    ///
    /// Returns an adapter error when cancelled, throttled out, the HTTP request fails, or
    /// the response is malformed.
    pub fn fetch_futures_symbols(
        &self,
        client: &HttpClient,
        cancel: &CancelToken,
    ) -> Result<Vec<CanonicalSymbol>, AdapterError> {
        let Some(request) = self.futures_instruments_request() else {
            return Err(err("cannot build futures instruments request"));
        };
        let response = send_symbols_request(self, client, &request, cancel, "futures discovery")?;
        self.parse_futures_instruments(&response.body)
    }

    fn fetch_spot_symbols(
        &self,
        client: &HttpClient,
        cancel: &CancelToken,
    ) -> Result<Vec<CanonicalSymbol>, AdapterError> {
        let Some(request) = self.symbols_request() else {
            return Err(err("cannot build spot symbol discovery request"));
        };
        let response = send_symbols_request(self, client, &request, cancel, "symbol discovery")?;
        self.parse_symbols(&response.body)
    }

    /// Fetches spot and futures instruments as one deduplicated, full-identity catalog.
    ///
    /// Kraken serves spot and derivatives from separate REST hosts, so this method performs
    /// one bounded request per host.
    ///
    /// # Errors
    ///
    /// Returns an adapter error when either discovery request or parse fails.
    pub fn fetch_all_symbols(
        &self,
        client: &HttpClient,
        cancel: &CancelToken,
    ) -> Result<Vec<CanonicalSymbol>, AdapterError> {
        let mut symbols = self.fetch_spot_symbols(client, cancel)?;
        symbols.extend(self.fetch_futures_symbols(client, cancel)?);
        Ok(finalize_symbols(self, symbols))
    }

    fn parse_futures_candles(
        &self,
        series: &SeriesKey,
        body: &[u8],
        plan: &crate::adapter::SeriesPlan,
    ) -> Result<Vec<BarUpdate>, AdapterError> {
        let value = parse_json_limited(body, ID, "futures candles", FUTURES_CANDLE_BODY_BYTES)?;
        let object = as_object(&value, ID, "futures candles")?;
        let rows = as_array(
            field(object, "candles", ID, "futures candles")?,
            ID,
            "candles",
        )?;
        let duration = plan
            .base_timeframe
            .duration_ms()
            .ok_or_else(|| err("tick timeframes are not supported by candle streams"))?;
        let now = now_ms();
        let last_index = rows.len().saturating_sub(1);
        let mut bars = Vec::with_capacity(rows.len());
        for (index, row) in rows.iter().enumerate() {
            let candle = as_object(row, ID, "futures candle")?;
            let time = value_i64(
                field(candle, "time", ID, "futures candle")?,
                ID,
                "candle time",
            )?;
            let open = value_f64(
                field(candle, "open", ID, "futures candle")?,
                ID,
                "candle open",
            )?;
            let high = value_f64(
                field(candle, "high", ID, "futures candle")?,
                ID,
                "candle high",
            )?;
            let low = value_f64(
                field(candle, "low", ID, "futures candle")?,
                ID,
                "candle low",
            )?;
            let close = value_f64(
                field(candle, "close", ID, "futures candle")?,
                ID,
                "candle close",
            )?;
            let volume = value_f64(
                field(candle, "volume", ID, "futures candle")?,
                ID,
                "candle volume",
            )?;
            let status =
                if !rows.is_empty() && index == last_index && time.saturating_add(duration) > now {
                    BarStatus::Forming
                } else {
                    BarStatus::Closed
                };
            bars.push(raw_bar_from_fields(
                time,
                [open, high, low, close, volume],
                status,
                ID,
                "futures candle",
            )?);
        }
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
}

impl VenueAdapter for KrakenAdapter {
    fn descriptor(&self) -> &VenueDescriptor {
        &self.descriptor
    }

    fn default_symbols(&self) -> Vec<CanonicalSymbol> {
        default_symbols_from_table(VENUE, DEFAULT_SYMBOLS)
    }

    fn canonical_symbol(&self, input: &str) -> Option<CanonicalSymbol> {
        if let Some(found) = find_default_symbol(VENUE, DEFAULT_SYMBOLS, input) {
            return Some(found);
        }
        let upper = input.trim().to_ascii_uppercase();
        if upper.starts_with("PF_") || upper.starts_with("FF_") {
            return self
                .cached_futures_canonical(&upper)
                .or_else(|| futures_canonical(&upper, None));
        }
        let compact: String = input
            .trim()
            .chars()
            .filter(|character| *character != '/' && *character != '-')
            .collect::<String>()
            .to_ascii_uppercase();
        if !has_valid_identifier_characters(&compact, &[])
            || compact.len() < 5
            || compact.len() > 20
        {
            return None;
        }
        let (base, quote) = split_quote_suffix(&compact, QUOTE_ASSETS)?;
        let display_base = match base.as_str() {
            "XBT" => "BTC",
            "XDG" => "DOGE",
            other => other,
        };
        let display = format!("{display_base}/{quote}");
        Some(CanonicalSymbol::builtin(
            VENUE, &compact, &compact, &display, &base, &quote,
        ))
    }

    fn canonical_instrument(
        &self,
        input: &str,
        market_type: MarketType,
        expiry: Option<Expiry>,
    ) -> Option<CanonicalSymbol> {
        let upper = input.trim().to_ascii_uppercase();
        match market_type {
            MarketType::Spot => {
                if expiry.is_some() {
                    return None;
                }
                let symbol = self.canonical_symbol(input)?;
                (symbol.market_type() == MarketType::Spot).then_some(symbol)
            }
            MarketType::Perpetual => {
                if expiry.is_some() {
                    return None;
                }
                self.cached_futures_canonical(&upper)
                    .filter(|symbol| {
                        symbol.market_type() == MarketType::Perpetual && symbol.expiry().is_none()
                    })
                    .or_else(|| {
                        futures_canonical(&upper, None).filter(|symbol| {
                            symbol.market_type() == MarketType::Perpetual
                                && symbol.expiry().is_none()
                        })
                    })
            }
            MarketType::Future => {
                let expected = expiry?;
                self.cached_futures_canonical(&upper)
                    .filter(|symbol| {
                        symbol.market_type() == MarketType::Future
                            && symbol.expiry() == Some(expected)
                    })
                    .or_else(|| {
                        futures_canonical(&upper, None)
                            .filter(|symbol| symbol.expiry() == Some(expected))
                    })
            }
        }
    }

    fn symbols_request(&self) -> Option<HttpRequest> {
        let url = endpoint_url(
            format!("{}/0/public/AssetPairs", self.rest_base),
            ID,
            "AssetPairs",
        )
        .ok()?;
        Some(symbols_get(url, MAX_SYMBOLS_PAGE_BYTES))
    }

    fn fetch_symbols(
        &self,
        client: &HttpClient,
        cancel: &CancelToken,
    ) -> Result<Vec<CanonicalSymbol>, AdapterError> {
        if self.futures_rest_base == FUTURES_REST_BASE {
            // Production Kraken exposes spot and derivatives on two fixed hosts, so the
            // complete tradable catalog spans both. Custom/mock endpoints keep the legacy
            // single-request spot discovery; callers can use fetch_all_symbols explicitly.
            self.fetch_all_symbols(client, cancel)
        } else {
            self.fetch_spot_symbols(client, cancel)
        }
    }

    fn parse_symbols(&self, body: &[u8]) -> Result<Vec<CanonicalSymbol>, AdapterError> {
        let value = parse_json_limited(body, ID, "AssetPairs", MAX_SYMBOLS_PAGE_BYTES)?;
        let object = as_object(&value, ID, "AssetPairs")?;
        if let Some(errors) = object.get("error").and_then(Value::as_array)
            && !errors.is_empty()
        {
            let joined = errors
                .iter()
                .filter_map(Value::as_str)
                .collect::<Vec<_>>()
                .join("; ");
            return Err(err(format!("Kraken returned errors: {joined}")));
        }
        let result = as_object(
            field(object, "result", ID, "AssetPairs")?,
            ID,
            "AssetPairs result",
        )?;
        let mut candidates = Vec::new();
        for pair in result.values() {
            let entry = as_object(pair, ID, "AssetPairs pair")?;
            if entry.get("status").and_then(Value::as_str) != Some("online") {
                continue;
            }
            let Some(altname) = entry.get("altname").and_then(Value::as_str) else {
                continue;
            };
            let Some(wsname) = entry.get("wsname").and_then(Value::as_str) else {
                continue;
            };
            let Some(candidate) = self.canonical_symbol(altname) else {
                continue;
            };
            if candidate.symbol() != altname || candidate.venue_symbol() != altname {
                continue;
            }
            let Ok(expected_ws) = Self::ws_symbol(&candidate) else {
                continue;
            };
            // AssetPairs wsname uses the legacy asset code for XBT/XDG pairs; the adapter
            // subscription maps those to the current codes (BTC, DOGE). Accept either form
            // and reject pairs whose wsname base/quote disagrees with the canonical split
            // (for example a USD-suffixed stablecoin quote such as PYUSD mis-split as USD).
            let legacy_ws = format!("{}/{}", candidate.base(), candidate.quote());
            let ws_matches = wsname.eq_ignore_ascii_case(&expected_ws)
                || wsname.eq_ignore_ascii_case(&legacy_ws);
            if !ws_matches {
                continue;
            }
            candidates.push(candidate);
        }
        Ok(finalize_symbols(self, candidates))
    }

    fn server_time_request(&self) -> Option<HttpRequest> {
        let url = endpoint_url(format!("{}/0/public/Time", self.rest_base), ID, "Time").ok()?;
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
        if let Some(errors) = object.get("error").and_then(Value::as_array)
            && !errors.is_empty()
        {
            let joined = errors
                .iter()
                .filter_map(Value::as_str)
                .collect::<Vec<_>>()
                .join("; ");
            return Err(err(format!("Kraken returned errors: {joined}")));
        }
        let result = as_object(
            field(object, "result", ID, "server time")?,
            ID,
            "server time result",
        )?;
        let seconds = value_i64(
            field(result, "unixtime", ID, "server time")?,
            ID,
            "server time unixtime",
        )?;
        let millis = seconds_to_ms(seconds, ID, "server time")?;
        require_positive(ID, millis, "server time")
    }

    fn max_history_bars(&self, _timeframe: Timeframe) -> usize {
        // max_history_bars is market-agnostic: 720 is the real spot cap and the
        // conservative OChart per-fetch cap for futures (whose endpoint can serve more
        // but whose responses currently cap at 2,000). Over-cap requests are rejected.
        DEPTH_CAP
    }

    fn history_paginates(&self) -> bool {
        false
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
        if limit > DEPTH_CAP {
            return Err(err(format!(
                "requested {limit} bars for {} but Kraken returns at most {DEPTH_CAP} bars per fetch",
                series
            )));
        }
        let url = if is_derivatives(series) {
            let resolution = futures_resolution(series.timeframe())
                .ok_or_else(|| err("unsupported Kraken Futures resolution"))?;
            let mut url = format!(
                "{}/api/charts/v1/trade/{}/{}",
                self.futures_rest_base,
                plan.canonical.venue_symbol(),
                resolution
            );
            if let Some(end) = end_time {
                let duration = series
                    .timeframe()
                    .duration_ms()
                    .ok_or_else(|| err("tick timeframes are not supported by candle streams"))?;
                let to = end / 1_000;
                let window = (limit as i64 + 1).saturating_mul(duration / 1_000);
                let from = to.saturating_sub(window).max(0);
                url.push_str(&format!("?from={from}&to={to}"));
            }
            url
        } else {
            format!(
                "{}/0/public/OHLC?pair={}&interval={}",
                self.rest_base,
                plan.canonical.venue_symbol(),
                plan.support.venue_interval()
            )
        };
        let url: Url = endpoint_url(url, ID, "OHLC")?;
        Ok(history_get(url, ID))
    }

    fn parse_history(
        &self,
        series: &SeriesKey,
        body: &[u8],
    ) -> Result<Vec<BarUpdate>, AdapterError> {
        let plan = plan_series(self, series)?;
        if is_derivatives(series) {
            return self.parse_futures_candles(series, body, &plan);
        }
        let value = parse_json_value(body, ID, "OHLC")?;
        let object = as_object(&value, ID, "OHLC")?;
        if let Some(errors) = object.get("error").and_then(Value::as_array)
            && !errors.is_empty()
        {
            let joined = errors
                .iter()
                .filter_map(Value::as_str)
                .collect::<Vec<_>>()
                .join("; ");
            return Err(err(format!("Kraken returned errors: {joined}")));
        }
        let result = as_object(field(object, "result", ID, "OHLC")?, ID, "OHLC result")?;
        let rows = result
            .values()
            .find_map(Value::as_array)
            .ok_or_else(|| err("OHLC result has no pair rows"))?;
        let mut bars = Vec::with_capacity(rows.len());
        let last_index = rows.len().saturating_sub(1);
        for (index, row) in rows.iter().enumerate() {
            let status = if rows.is_empty() {
                BarStatus::Closed
            } else if index == last_index {
                BarStatus::Forming
            } else {
                BarStatus::Closed
            };
            bars.push(Self::parse_rest_row(row, status)?);
        }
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
        let interval = plan
            .support
            .venue_interval()
            .parse::<u32>()
            .map_err(|_| err("invalid Kraken interval metadata"))?;
        let (url, subscribe) = if is_derivatives(series) {
            let url = endpoint_url(self.futures_ws_base.clone(), ID, "futures ws")?;
            let subscribe = format!(
                "{{\"method\":\"subscribe\",\"params\":{{\"channel\":\"ohlc\",\"asset_class\":\"derivatives\",\"symbol\":[\"{}\"],\"interval\":{interval}}}}}",
                plan.canonical.venue_symbol()
            );
            (url, subscribe)
        } else {
            let ws_symbol = Self::ws_symbol(&plan.canonical)?;
            let url = endpoint_url(self.ws_base.clone(), ID, "ws")?;
            let subscribe = format!(
                "{{\"method\":\"subscribe\",\"params\":{{\"channel\":\"ohlc\",\"symbol\":[\"{ws_symbol}\"],\"interval\":{interval}}}}}"
            );
            (url, subscribe)
        };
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
        if message.trim().eq_ignore_ascii_case("pong") {
            return Ok(Vec::new());
        }
        let value = parse_json_text(message, ID, "ws")?;
        let object = as_object(&value, ID, "ws")?;
        if let Some(error) = object.get("error").and_then(Value::as_str)
            && !error.is_empty()
        {
            return Err(err(format!("Kraken rejected the request: {error}")));
        }
        if object.get("success").and_then(Value::as_bool) == Some(false) {
            let detail = object
                .get("error")
                .and_then(Value::as_str)
                .unwrap_or("request failed");
            return Err(err(format!("Kraken rejected the request: {detail}")));
        }
        let Some(channel) = object.get("channel").and_then(Value::as_str) else {
            if object.contains_key("method")
                || object.contains_key("success")
                || object.contains_key("error")
            {
                return Ok(Vec::new());
            }
            return Err(err("ws frame is missing a channel or method"));
        };
        if channel != "ohlc" {
            return Ok(Vec::new());
        }
        let message_type = object
            .get("type")
            .and_then(Value::as_str)
            .unwrap_or("update");
        if message_type != "snapshot" && message_type != "update" {
            return Ok(Vec::new());
        }
        let data = as_array(field(object, "data", ID, "ws ohlc")?, ID, "ws ohlc data")?;
        let timeframe = plan.target_timeframe;
        let (ws_symbol, alternate) = Self::stream_symbols(&plan.canonical);
        let expected_interval = plan
            .support
            .venue_interval()
            .parse::<i64>()
            .map_err(|_| err("invalid Kraken interval metadata"))?;
        let mut rows = Vec::new();
        for row in data {
            if let Some(row) = Self::parse_ws_row(
                row,
                timeframe,
                &plan.canonical,
                &ws_symbol,
                &alternate,
                expected_interval,
            )? {
                rows.push(row);
            }
        }
        rows.sort_by_key(|row| row.time);
        let mut guard = self
            .live
            .states
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let state = guard.entry(series.clone()).or_insert_with(KrakenState::new);
        let mut updates = Vec::new();
        if message_type == "snapshot" && !rows.is_empty() {
            let last_index = rows.len() - 1;
            for row in &rows[..last_index] {
                if state.last_closed.is_none_or(|last| row.time > last) {
                    let closed = Self::closed_from_row(row)?;
                    state.last_closed = Some(closed.time());
                    updates.push(BarUpdate::Closed(series.clone(), closed));
                }
            }
            Self::apply_rollover(state, series, timeframe, &rows[last_index], &mut updates)?;
        } else {
            for row in &rows {
                Self::apply_rollover(state, series, timeframe, row, &mut updates)?;
            }
        }
        Ok(updates)
    }

    fn keepalive_message(&self) -> Option<&'static str> {
        Some(KEEPALIVE_TEXT)
    }

    fn trade_subscription(&self, series: &SeriesKey) -> Result<LiveSubscription, AdapterError> {
        let canonical = plan_trade_series(self, series)?;
        let (url, subscribe) = if canonical.market_type() != MarketType::Spot {
            let url = endpoint_url(self.futures_ws_base.clone(), ID, "futures trade ws")?;
            let subscribe = format!(
                "{{\"method\":\"subscribe\",\"params\":{{\"channel\":\"trade\",\"asset_class\":\"derivatives\",\"symbol\":[\"{}\"],\"snapshot\":false}}}}",
                canonical.venue_symbol()
            );
            (url, subscribe)
        } else {
            let ws_symbol = Self::ws_symbol(&canonical)?;
            let url = endpoint_url(self.ws_base.clone(), ID, "trade ws")?;
            let subscribe = format!(
                "{{\"method\":\"subscribe\",\"params\":{{\"channel\":\"trade\",\"symbol\":[\"{ws_symbol}\"],\"snapshot\":false}}}}"
            );
            (url, subscribe)
        };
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
        if message.trim().eq_ignore_ascii_case("pong") {
            return Ok(Vec::new());
        }
        let value = parse_json_text(message, ID, "ws trade")?;
        let object = as_object(&value, ID, "ws trade")?;
        if let Some(error) = object.get("error").and_then(Value::as_str)
            && !error.is_empty()
        {
            return Err(err(format!("Kraken rejected the request: {error}")));
        }
        if object.get("success").and_then(Value::as_bool) == Some(false) {
            let detail = object
                .get("error")
                .and_then(Value::as_str)
                .unwrap_or("request failed");
            return Err(err(format!("Kraken rejected the request: {detail}")));
        }
        let Some(channel) = object.get("channel").and_then(Value::as_str) else {
            if object.contains_key("method")
                || object.contains_key("success")
                || object.contains_key("error")
            {
                return Ok(Vec::new());
            }
            return Err(err("ws trade frame is missing a channel or method"));
        };
        if channel != "trade" {
            return Ok(Vec::new());
        }
        let message_type = object
            .get("type")
            .and_then(Value::as_str)
            .unwrap_or("update");
        if message_type != "snapshot" && message_type != "update" {
            return Ok(Vec::new());
        }
        let data = as_array(field(object, "data", ID, "ws trade")?, ID, "ws trade data")?;
        let (ws_symbol, alternate) = Self::stream_symbols(&canonical);
        let mut trades = Vec::with_capacity(data.len());
        for row in data {
            let entry = as_object(row, ID, "ws trade row")?;
            let symbol = value_str(
                field(entry, "symbol", ID, "ws trade row")?,
                ID,
                "ws trade symbol",
            )?;
            if !symbol.eq_ignore_ascii_case(&ws_symbol) && !symbol.eq_ignore_ascii_case(&alternate)
            {
                continue;
            }
            let side = value_str(
                field(entry, "side", ID, "ws trade row")?,
                ID,
                "ws trade side",
            )?;
            let side = match side.to_ascii_lowercase().as_str() {
                "buy" => TradeSide::Buy,
                "sell" => TradeSide::Sell,
                other => {
                    return Err(err(format!(
                        "unexpected Kraken trade side '{other}' (expected buy or sell)"
                    )));
                }
            };
            let price = value_f64(
                field(entry, "price", ID, "ws trade row")?,
                ID,
                "ws trade price",
            )?;
            let quantity = value_f64(field(entry, "qty", ID, "ws trade row")?, ID, "ws trade qty")?;
            let trade_id = value_i64(
                field(entry, "trade_id", ID, "ws trade row")?,
                ID,
                "ws trade trade_id",
            )?
            .to_string();
            let timestamp = value_str(
                field(entry, "timestamp", ID, "ws trade row")?,
                ID,
                "ws trade timestamp",
            )?;
            let time = parse_rfc3339_ms(timestamp, ID, "ws trade timestamp")?;
            trades.push(trade_from_values(
                ID,
                time,
                price,
                quantity,
                Some(side),
                Some(trade_id),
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
        if canonical.market_type() != MarketType::Spot {
            return Err(err(format!(
                "Kraken Futures has no public REST trade-history endpoint for {}; use the Unified WS trade stream for tick bars",
                canonical.symbol()
            )));
        }
        if limit == 0 {
            return Err(err("trade-history limit must be at least 1"));
        }
        if limit > TRADE_PAGE_MAX {
            return Err(err(format!(
                "requested {limit} trades but Kraken Trades returns at most {TRADE_PAGE_MAX} trades per request"
            )));
        }
        if end_time.is_some() {
            return Err(err(
                "Kraken Trades returns only recent trades and cannot page older history",
            ));
        }
        let url = format!(
            "{}/0/public/Trades?pair={}&count={limit}",
            self.rest_base,
            canonical.venue_symbol()
        );
        let url: Url = endpoint_url(url, ID, "Trades")?;
        Ok(history_get(url, ID))
    }

    fn parse_trade_history(
        &self,
        series: &SeriesKey,
        body: &[u8],
    ) -> Result<Vec<Trade>, AdapterError> {
        let canonical = plan_trade_series(self, series)?;
        if canonical.market_type() != MarketType::Spot {
            return Err(err(format!(
                "Kraken Futures has no public REST trade-history parser for {}",
                canonical.symbol()
            )));
        }
        let value = parse_json_value(body, ID, "Trades")?;
        let object = as_object(&value, ID, "Trades")?;
        if let Some(errors) = object.get("error").and_then(Value::as_array)
            && !errors.is_empty()
        {
            let joined = errors
                .iter()
                .filter_map(Value::as_str)
                .collect::<Vec<_>>()
                .join("; ");
            return Err(err(format!("Kraken returned errors: {joined}")));
        }
        let result = as_object(field(object, "result", ID, "Trades")?, ID, "Trades result")?;
        let rows = result
            .values()
            .find_map(Value::as_array)
            .ok_or_else(|| err("Trades result has no pair rows"))?;
        let mut trades = Vec::with_capacity(rows.len());
        for row in rows {
            let Some(fields) = row.as_array() else {
                return Err(err("trade row is not an array"));
            };
            let [price, volume, time_seconds, side, ..] = fields.as_slice() else {
                return Err(err("trade row has fewer than 4 fields"));
            };
            let price = value_f64(price, ID, "trade price")?;
            let quantity = value_f64(volume, ID, "trade volume")?;
            // Kraken's public Trades rows carry epoch seconds as a JSON number with fractional
            // sub-second digits (older fixtures used whole seconds); accept both and keep
            // millisecond precision.
            let seconds = value_f64(time_seconds, ID, "trade time")?;
            let millis = (seconds * 1_000.0).round();
            if !millis.is_finite() || millis < 0.0 || millis > i64::MAX as f64 {
                return Err(err("trade time is out of range"));
            }
            let time = millis as i64;
            let side = value_str(side, ID, "trade side")?;
            let side = match side.to_ascii_lowercase().as_str() {
                "b" | "buy" => TradeSide::Buy,
                "s" | "sell" => TradeSide::Sell,
                other => {
                    return Err(err(format!(
                        "unexpected Kraken trade side '{other}' (expected b or s)"
                    )));
                }
            };
            let id = match fields.get(6) {
                Some(Value::Number(number)) => number.as_i64().map(|id| id.to_string()),
                Some(Value::String(text)) if !text.trim().is_empty() => {
                    Some(text.trim().to_owned())
                }
                Some(Value::String(_)) | Some(Value::Null) | None => None,
                Some(_) => return Err(err("trade id has an unexpected type")),
            };
            trades.push(trade_from_values(
                ID,
                time,
                price,
                quantity,
                Some(side),
                id,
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

    fn adapter() -> KrakenAdapter {
        KrakenAdapter::new().expect("kraken adapter")
    }

    fn key(timeframe: Timeframe) -> SeriesKey {
        SeriesKey::new("KRAKEN", "XBTUSD", timeframe).expect("series")
    }

    fn history_fixture() -> &'static str {
        include_str!("../../../fixtures/providers/kraken/history.json")
    }

    fn ws_kline_fixture() -> &'static str {
        include_str!("../../../fixtures/providers/kraken/ws_kline.json")
    }

    fn ws_trade_fixture() -> &'static str {
        include_str!("../../../fixtures/providers/kraken/ws_trade.json")
    }

    fn ohlc_update(begin: &str, timestamp: &str, open: f64, close: f64, volume: f64) -> String {
        serde_json::json!({
            "channel": "ohlc",
            "type": "update",
            "timestamp": timestamp,
            "data": [{
                "symbol": "BTC/USD",
                "open": open,
                "high": open.max(close) + 1.0,
                "low": open.min(close) - 1.0,
                "close": close,
                "trades": 2,
                "volume": volume,
                "vwap": (open + close) / 2.0,
                "interval_begin": begin,
                "interval": 1,
                "timestamp": timestamp
            }]
        })
        .to_string()
    }

    #[test]
    fn history_fixture_marks_last_row_forming() {
        let updates = adapter()
            .parse_history(&key(Timeframe::M1), history_fixture().as_bytes())
            .expect("parse");
        assert_eq!(updates.len(), 10);
        for (index, update) in updates.iter().take(9).enumerate() {
            match update {
                BarUpdate::Closed(series, bar) => {
                    assert_eq!(series.venue(), "KRAKEN");
                    assert_eq!(series.symbol(), "XBTUSD");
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
        match &updates[9] {
            BarUpdate::Forming(_, bar) => {
                assert_eq!(bar.time(), T0 + 9 * MINUTE);
                assert_eq!(bar.open(), 109.0);
                assert_eq!(bar.close(), 109.75);
                assert_eq!(bar.volume(), 19.0);
            }
            other => panic!("expected forming, got {other:?}"),
        }
    }

    #[test]
    fn ws_updates_roll_over_and_snapshots_emit_closed_history() {
        let adapter = adapter();
        let series = key(Timeframe::M1);
        let first = adapter
            .handle_ws_message(&series, ws_kline_fixture())
            .expect("first update");
        assert_eq!(first.len(), 1);
        assert!(
            matches!(&first[0], BarUpdate::Forming(_, bar) if bar.time() == T0 + 9 * MINUTE && bar.close() == 109.75)
        );

        let second = adapter
            .handle_ws_message(
                &series,
                &ohlc_update(
                    "2026-01-01T00:10:00.000000000Z",
                    "2026-01-01T00:11:00.000000000Z",
                    109.75,
                    111.0,
                    3.0,
                ),
            )
            .expect("rollover");
        assert_eq!(second.len(), 2);
        match &second[0] {
            BarUpdate::Closed(_, bar) => {
                assert_eq!(bar.time(), T0 + 9 * MINUTE);
                assert_eq!(bar.close(), 109.75);
                assert_eq!(bar.volume(), 19.0);
            }
            other => panic!("expected closed, got {other:?}"),
        }
        match &second[1] {
            BarUpdate::Forming(_, bar) => {
                assert_eq!(bar.time(), T0 + 10 * MINUTE);
                assert_eq!(bar.open(), 109.75);
                assert_eq!(bar.close(), 111.0);
            }
            other => panic!("expected forming, got {other:?}"),
        }
        let stale = adapter
            .handle_ws_message(
                &series,
                &ohlc_update(
                    "2026-01-01T00:09:00.000000000Z",
                    "2026-01-01T00:10:00.000000000Z",
                    100.0,
                    101.0,
                    1.0,
                ),
            )
            .expect("stale");
        assert!(stale.is_empty());

        let fresh = KrakenAdapter::new().expect("fresh kraken");
        let snapshot = serde_json::json!({
            "channel": "ohlc",
            "type": "snapshot",
            "timestamp": "2026-01-01T00:09:30.000000000Z",
            "data": [
                {"symbol": "BTC/USD", "open": 100.0, "high": 102.5, "low": 98.5, "close": 100.75, "volume": 10.0, "interval": 1, "interval_begin": "2026-01-01T00:07:00.000000000Z", "timestamp": "2026-01-01T00:08:00.000000000Z"},
                {"symbol": "BTC/USD", "open": 101.0, "high": 103.0, "low": 99.5, "close": 102.0, "volume": 11.0, "interval": 1, "interval_begin": "2026-01-01T00:08:00.000000000Z", "timestamp": "2026-01-01T00:09:00.000000000Z"},
                {"symbol": "BTC/USD", "open": 102.0, "high": 105.0, "low": 101.0, "close": 104.0, "volume": 5.0, "interval": 1, "interval_begin": "2026-01-01T00:09:00.000000000Z", "timestamp": "2026-01-01T00:10:00.000000000Z"}
            ]
        })
        .to_string();
        let updates = fresh
            .handle_ws_message(&series, &snapshot)
            .expect("snapshot");
        assert_eq!(updates.len(), 3);
        assert!(matches!(&updates[0], BarUpdate::Closed(_, bar) if bar.time() == T0 + 7 * MINUTE));
        assert!(matches!(&updates[1], BarUpdate::Closed(_, bar) if bar.time() == T0 + 8 * MINUTE));
        assert!(matches!(&updates[2], BarUpdate::Forming(_, bar) if bar.time() == T0 + 9 * MINUTE));
        // A repeated snapshot must not re-emit closed bars.
        let repeat = fresh
            .handle_ws_message(&series, &snapshot)
            .expect("repeat snapshot");
        assert_eq!(repeat.len(), 1);
        assert!(repeat[0].is_forming());
    }

    #[test]
    fn ws_trade_heartbeat_acks_and_errors() {
        let adapter = adapter();
        let series = key(Timeframe::M1);
        assert!(
            adapter
                .handle_ws_message(&series, ws_trade_fixture())
                .expect("trade")
                .is_empty()
        );
        assert!(
            adapter
                .handle_ws_message(&series, r#"{"channel":"heartbeat"}"#)
                .expect("heartbeat")
                .is_empty()
        );
        assert!(
            adapter
                .handle_ws_message(
                    &series,
                    r#"{"method":"subscribe","success":true,"result":{"channel":"ohlc"}}"#
                )
                .expect("ack")
                .is_empty()
        );
        assert!(
            adapter
                .handle_ws_message(&series, r#"{"method":"pong","success":true}"#)
                .expect("pong")
                .is_empty()
        );
        assert!(
            adapter
                .handle_ws_message(
                    &series,
                    r#"{"method":"subscribe","success":false,"error":"bad symbol"}"#
                )
                .is_err()
        );
        assert!(
            adapter
                .handle_ws_message(&series, "pong")
                .expect("plain pong")
                .is_empty()
        );
    }

    #[test]
    fn malformed_payloads_are_rejected() {
        let adapter = adapter();
        let series = key(Timeframe::M1);
        for body in [
            &b""[..],
            b"not json",
            b"{}",
            br#"{"error":[]}"#,
            br#"{"error":["EGeneral:Invalid arguments"],"result":{}}"#,
            br#"{"error":[],"result":{}}"#,
            br#"{"error":[],"result":{"XXBTZUSD":[["1","2"]]}}"#,
            br#"{"error":[],"result":{"XXBTZUSD":[[1767225600,"1","0.5","2","1","1","1",1]]}}"#,
            br#"{"error":[],"result":{"XXBTZUSD":[["bad","1","2","0.5","1","1","1",1]]}}"#,
        ] {
            assert!(adapter.parse_history(&series, body).is_err(), "{body:?}");
        }
        let huge = vec![b' '; MAX_HISTORY_BODY_BYTES + 1];
        assert!(adapter.parse_history(&series, &huge).is_err());
        for message in [
            "",
            "not json",
            "{}",
            r#"{"channel":"ohlc","type":"update"}"#,
            r#"{"channel":"ohlc","type":"update","data":[{}]}"#,
            r#"{"channel":"ohlc","type":"update","data":[{"symbol":"BTC/USD","interval":1,"interval_begin":"bad","open":1,"high":2,"low":0.5,"close":1,"volume":1}]}"#,
            r#"{"channel":"ohlc","type":"update","data":[{"symbol":"BTC/USD","interval":1,"interval_begin":"2026-01-01T00:09:00Z","open":1,"high":0.5,"low":2,"close":1,"volume":1}]}"#,
        ] {
            assert!(
                adapter.handle_ws_message(&series, message).is_err(),
                "{message}"
            );
        }
        let other_symbol = r#"{"channel":"ohlc","type":"update","data":[{"symbol":"ETH/USD","interval":1,"interval_begin":"2026-01-01T00:09:00Z","open":1,"high":2,"low":0.5,"close":1,"volume":1}]}"#;
        assert!(
            adapter
                .handle_ws_message(&series, other_symbol)
                .expect("other symbol")
                .is_empty()
        );
    }

    #[test]
    fn symbol_mapping_and_requests() {
        let adapter = adapter();
        for input in ["XBTUSD", "xbtusd", "BTC/USD", "btcusd"] {
            let symbol = adapter
                .canonical_symbol(input)
                .unwrap_or_else(|| panic!("{input}"));
            assert_eq!(symbol.symbol(), "XBTUSD");
            assert_eq!(symbol.venue(), "KRAKEN");
            assert_eq!(symbol.base(), "XBT");
            assert_eq!(symbol.quote(), "USD");
            assert_eq!(symbol.display_name(), "BTC/USD");
        }
        let generic = adapter.canonical_symbol("PEPE/USD").expect("generic");
        assert_eq!(generic.symbol(), "PEPEUSD");
        assert_eq!(generic.quote(), "USD");
        assert!(adapter.canonical_symbol("ABCXYZ").is_none());
        assert!(adapter.canonical_symbol("").is_none());

        let custom = KrakenAdapter::with_endpoints("http://127.0.0.1:9", "ws://127.0.0.1:9/v2")
            .expect("endpoints");
        let request = custom
            .history_request(&key(Timeframe::W1), 10, Some(123))
            .expect("request");
        assert_eq!(
            request.url().to_string(),
            "http://127.0.0.1:9/0/public/OHLC?pair=XBTUSD&interval=10080"
        );
        assert!(
            custom
                .history_request(&key(Timeframe::M1), 721, None)
                .is_err()
        );
        assert!(
            custom
                .history_request(&key(Timeframe::M1), 720, None)
                .is_ok()
        );
        assert!(
            custom
                .history_request(&key(Timeframe::M1), 0, None)
                .is_err()
        );
        assert!(!custom.history_paginates());
        assert_eq!(custom.max_history_bars(Timeframe::M1), DEPTH_CAP);
        assert_eq!(custom.max_history_bars(Timeframe::W1), DEPTH_CAP);

        let subscription = custom.live_subscription(&key(Timeframe::W1)).expect("ws");
        assert_eq!(subscription.ws_url.to_string(), "ws://127.0.0.1:9/v2");
        assert_eq!(
            subscription.subscribe_messages,
            vec![
                r#"{"method":"subscribe","params":{"channel":"ohlc","symbol":["BTC/USD"],"interval":10080}}"#
            ]
        );
        assert_eq!(subscription.keepalive_interval_ms, Some(30_000));
        assert_eq!(custom.keepalive_message(), Some(r#"{"method":"ping"}"#));
    }

    #[test]
    fn expiry_parsing_handles_iso_human_and_numeric_dates() {
        let expected = Expiry::parse("2027-03-26").expect("expiry");
        assert_eq!(expiry_from_symbol("FF_XBTUSD_270326"), Some(expected));
        assert_eq!(
            expiry_from_symbol("FF_SOLUSD_270625"),
            Expiry::parse("2027-06-25").ok()
        );
        assert_eq!(expiry_from_symbol("PF_XBTUSD"), None);
        assert_eq!(expiry_from_symbol("FF_XBTUSD_270332"), None);
        for text in [
            "2027-03-26T08:00:00Z",
            "Friday, March 26, 2027 8:00:00 AM",
            "3/26/2027 8:00:00 AM",
            "03/26/2027 08:00:00",
        ] {
            assert_eq!(
                expiry_from_last_trading_time(text),
                Some(expected),
                "{text}"
            );
        }
        assert_eq!(expiry_from_last_trading_time("not a date"), None);
        // Multi-byte UTF-8 must never panic on a non-boundary byte slice.
        for malformed in [
            "2027-03-😀",
            "2027-03-😀T08:00:00Z",
            "2027-03-é",
            "😀😀😀😀",
        ] {
            assert_eq!(
                expiry_from_last_trading_time(malformed),
                None,
                "{malformed}"
            );
        }
    }

    #[test]
    fn futures_canonical_symbols_carry_full_identity() {
        let perp = futures_canonical("PF_XBTUSD", Some(1.0)).expect("perp");
        assert_eq!(perp.symbol(), "PF_XBTUSD");
        assert_eq!(perp.market_type(), MarketType::Perpetual);
        assert_eq!(perp.expiry(), None);
        assert_eq!(perp.base(), "XBT");
        assert_eq!(perp.quote(), "USD");
        assert_eq!(perp.display_name(), "BTC/USD");
        assert_eq!(perp.description(), "BTC / USD Perpetual");
        assert_eq!(perp.contract_style(), ContractStyle::Inverse);
        assert_eq!(perp.volume_unit(), VolumeUnit::BaseAsset);
        assert_eq!(perp.contract_size(), Some(1.0));

        let future = futures_canonical("FF_XBTUSD_270326", Some(1.0)).expect("future");
        assert_eq!(future.market_type(), MarketType::Future);
        assert_eq!(future.expiry(), Expiry::parse("2027-03-26").ok());
        assert_eq!(future.description(), "BTC / USD 2027-03-26 Future");
        assert!(futures_canonical("PF_INVALID", None).is_none());
        assert!(futures_canonical("FF_XBTUSD_BAD", None).is_none());
    }

    #[test]
    fn weekly_candles_align_with_epoch_buckets() {
        // 2026-01-01T00:00Z is a Thursday and 2,922 epoch-aligned weeks after 1970-01-01.
        assert_eq!(Timeframe::W1.bucket_start(T0), Some(T0));
        assert_eq!(T0 % Timeframe::W1.duration_ms().expect("week"), 0);
    }

    #[test]
    fn trade_feed_subscription_parsers_and_recent_only_request() {
        let adapter = KrakenAdapter::with_endpoints("http://127.0.0.1:9", "ws://127.0.0.1:9/v2")
            .expect("endpoints");
        let series = key(Timeframe::Ticks(10));
        adapter.validate_series(&series).expect("tick series");
        let sub = adapter.trade_subscription(&series).expect("trade sub");
        assert_eq!(sub.ws_url.to_string(), "ws://127.0.0.1:9/v2");
        assert_eq!(
            sub.subscribe_messages,
            vec![
                r#"{"method":"subscribe","params":{"channel":"trade","symbol":["BTC/USD"],"snapshot":false}}"#
            ]
        );
        let trades = adapter
            .parse_ws_trades(&series, ws_trade_fixture())
            .expect("ws trades");
        assert_eq!(trades.len(), 1);
        assert_eq!(trades[0].time(), T0 + 9 * MINUTE + 31_000);
        assert_eq!(trades[0].price(), 109.5);
        assert_eq!(trades[0].quantity(), 0.1);
        assert_eq!(trades[0].side(), Some(TradeSide::Buy));
        assert_eq!(trades[0].id(), Some("1"));
        assert!(
            adapter
                .parse_ws_trades(&series, r#"{"channel":"heartbeat"}"#)
                .expect("heartbeat")
                .is_empty()
        );
        let history = adapter
            .parse_trade_history(
                &series,
                include_str!("../../../fixtures/providers/kraken/trade_history.json").as_bytes(),
            )
            .expect("trade history");
        assert_eq!(history.len(), 4);
        assert_eq!(history[0].id(), Some("4"));
        assert_eq!(history[0].time(), T0 + 9 * MINUTE + 4_000);
        assert_eq!(history[0].price(), 109.75);
        assert_eq!(history[0].quantity(), 0.25);
        assert_eq!(history[0].side(), Some(TradeSide::Sell));
        // Live Trades rows return fractional epoch seconds; the synthetic fixture mirrors
        // that provider shape with sub-second digits.
        let fractional = br#"{"error":[],"result":{"XXBTZUSD":[["110.25","0.5",1767226144.9535625,"b","l","",123]]}}"#;
        let parsed = adapter
            .parse_trade_history(&series, fractional)
            .expect("fractional trade time");
        assert_eq!(parsed.len(), 1);
        assert_eq!(parsed[0].time(), 1_767_226_144_954);
        assert_eq!(parsed[0].id(), Some("123"));
        let request = adapter
            .trade_history_request(&series, 1_000, None)
            .expect("request");
        assert_eq!(
            request.url().to_string(),
            "http://127.0.0.1:9/0/public/Trades?pair=XBTUSD&count=1000"
        );
        assert!(
            adapter
                .trade_history_request(&series, 1_000, Some(1))
                .is_err()
        );
        assert!(adapter.trade_history_request(&series, 1_001, None).is_err());
        assert_eq!(
            adapter.descriptor().trade_history(),
            TradeHistorySupport::Recent { max_trades: 1_000 }
        );
    }
}
