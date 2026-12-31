//! Coinbase keyless public market-data adapter (Advanced Trade market endpoints).
//!
//! Covers spot pairs and CFM US crypto derivatives (perpetual "Perp" products and dated
//! futures) through one adapter. History: GET
//! https://api.coinbase.com/api/v3/brokerage/market/products/{id}/candles.
//! Trade history: GET /api/v3/brokerage/market/products/{id}/ticker?limit=<N> (public snapshot,
//! capped by the live endpoint at 100 trades per response; treated as recent-only).
//! Live: wss://advanced-trade-ws.coinbase.com candles channel for native 5-minute buckets and
//! market_trades channel for trade-built bars at all other intervals. No API key, account or
//! signature is used; see the descriptor payload notes and docs/adapters.md for the
//! derived-bar limitations.

use std::collections::{BTreeSet, HashMap};
use std::sync::Mutex;

use ochart_core::{
    BarUpdate, ClosedBar, ContractStyle, Expiry, FormingBar, MarketType, SeriesKey, Time,
    Timeframe, Trade, TradeSide, VolumeUnit,
};
use ochart_net::{CancelToken, HttpClient, HttpRequest, HttpResponse, Url};
use ochart_sdk::AdapterError;
use serde_json::{Map, Value};

use crate::adapter::{VenueAdapter, history_cap_for, plan_series, plan_trade_series};
use crate::descriptor::{
    AssetClass, IntervalMode, RateLimitSpec, TradeHistorySupport, VenueDescriptor,
    VenueDescriptorBuilder,
};
use crate::discovery::{
    MAX_SERVER_TIME_BODY_BYTES, MAX_SYMBOL_PAGES, MAX_SYMBOLS, MAX_SYMBOLS_PAGE_BYTES,
    encode_query_value, finalize_symbols, optional_i64, require_positive, require_success,
    send_symbols_request, server_time_get, symbols_get,
};
use crate::history::{
    HistoryThrottle, endpoint_url, fetch_history as fetch_history_shared,
    fetch_trade_history as fetch_trade_history_shared, history_get, page_base_count,
    validate_rest_base, validate_ws_base,
};
use crate::live::{Rollover, RolloverOutcome, outcome_to_updates};
use crate::parse::{
    BarStatus, MAX_HISTORY_BODY_BYTES, RawBar, as_array, as_object, field, normalize_volume,
    parse_json_limited, parse_json_text, parse_json_value, parse_rfc3339_ms, raw_bar_from_fields,
    seconds_to_ms, trade_from_values, updates_from_base_for_with_session, value_bool, value_f64,
    value_i64, value_str,
};
use crate::subscription::LiveSubscription;
use crate::symbol::{
    CanonicalSymbol, default_symbols_from_table, find_default_symbol,
    has_valid_identifier_characters,
};

const ID: &str = "coinbase";
const VENUE: &str = "COINBASE";
const REST_BASE: &str = "https://api.coinbase.com";
const WS_BASE: &str = "wss://advanced-trade-ws.coinbase.com";
const PAGE_MAX: usize = 350;
const BASE_BAR_BUDGET: usize = 10_000;
const MAX_SNAPSHOT_TRADES: usize = 500;
const TRADE_PAGE_MAX: usize = 100;
const MAX_TRADE_BATCH: usize = 1_000;
const FUTURE_PAGE_MAX: usize = 100;
/// Coinbase CFM perpetual products use this sentinel date in both the product ID and the
/// far-future contract_expiry field; dated contracts carry their real settlement date.
const PERP_SENTINEL_DATE: &str = "20DEC30";
const PERP_SENTINEL_EXPIRY_YEAR: i32 = 2080;
const MAX_WS_CANDLES: usize = 500;

const DEFAULT_SYMBOLS: &[(&str, &str, &str, &str, &str)] = &[
    ("BTC-USD", "BTC-USD", "BTC/USD", "BTC", "USD"),
    ("ETH-USD", "ETH-USD", "ETH/USD", "ETH", "USD"),
    ("SOL-USD", "SOL-USD", "SOL/USD", "SOL", "USD"),
    ("XRP-USD", "XRP-USD", "XRP/USD", "XRP", "USD"),
    ("DOGE-USD", "DOGE-USD", "DOGE/USD", "DOGE", "USD"),
    ("ADA-USD", "ADA-USD", "ADA/USD", "ADA", "USD"),
    ("AVAX-USD", "AVAX-USD", "AVAX/USD", "AVAX", "USD"),
    ("LINK-USD", "LINK-USD", "LINK/USD", "LINK", "USD"),
];

fn err(message: impl AsRef<str>) -> AdapterError {
    crate::parse::adapter_error(ID, message)
}

fn descriptor_builder() -> VenueDescriptorBuilder {
    VenueDescriptor::builder(ID, VENUE, "Coinbase", AssetClass::Crypto)
}

fn build_descriptor() -> Result<VenueDescriptor, AdapterError> {
    let rate = RateLimitSpec::unpublished(
        "history",
        1.5,
        3.0,
        "Coinbase REST public limits were not read in the 2026-12-25 snapshot; the snapshot publishes only 8 unauthenticated WS messages/s/IP (bursts up to 20). OChart self-imposes 1.5 req/s with burst 3; no REST venue limit is claimed.",
    )?;
    descriptor_builder()
        .interval(Timeframe::M1, "ONE_MINUTE", IntervalMode::Native)
        .interval(Timeframe::M5, "FIVE_MINUTE", IntervalMode::Native)
        .interval(Timeframe::M15, "FIFTEEN_MINUTE", IntervalMode::Native)
        .interval(Timeframe::M30, "THIRTY_MINUTE", IntervalMode::Native)
        .interval(Timeframe::H1, "ONE_HOUR", IntervalMode::Native)
        .interval(Timeframe::H4, "FOUR_HOUR", IntervalMode::Native)
        .interval(Timeframe::D1, "ONE_DAY", IntervalMode::Native)
        .interval(
            Timeframe::W1,
            "ONE_DAY",
            IntervalMode::Derived {
                base: Timeframe::D1,
            },
        )
        .history_note(
            "Advanced Trade GET /api/v3/brokerage/market/products/{id}/candles: up to 350 candles per request (newest first) with granularity ONE_MINUTE..ONE_DAY. The same endpoint serves spot pairs and CFM US crypto derivatives (Perp and dated futures); derivative candle volume is reported in contracts and is multiplied by contract_size centrally. H4 uses native FOUR_HOUR candles and W1 is aggregated from native D1 candles using OChart's Monday 00:00 UTC weekly session calendar; 10,000 base bars allow at most 1,428 W1 bars per fetch. Coinbase Exchange candles are not used.",
        )
        .trade_feed(
            TradeHistorySupport::Recent { max_trades: 100 },
            "Advanced Trade public GET /api/v3/brokerage/market/products/{id}/ticker?limit=<N>: returns a snapshot of the newest trades (the live public endpoint caps a response at 100 trades); OChart treats it as a recent-only snapshot and does not page older tick history. WS market_trades events carry product_id, trade_id, price, size, time (RFC3339) and side (BUY/SELL).",
        )
        .rate_limit(rate)
        .terms_class(
            "Coinbase Market Data Terms (7 Aug 2026): personal/research use only; no third-party display, redistribution or dissemination of data or derived works without written consent. Keyless local instance only.",
        )
        .attribution_text(
            "Coinbase public market data via api.coinbase.com and advanced-trade-ws.coinbase.com (spot and CFM US crypto derivatives). Coinbase Market Data Terms apply; not affiliated with or endorsed by Coinbase.",
        )
        .docs_url("https://docs.cdp.coinbase.com/advanced-trade/reference/products/candles")
        .payload_notes(
            "REST candles are objects {start (Unix seconds string), low, high, open, close, volume} newest first with no closed flag; fetch_history derives forming from the cutoff. CFM derivative candle volume is in contracts and is normalised centrally with future_product_details.contract_size. Live M5 bars use the WebSocket candles channel (5-minute buckets, 1 s updates, {start, high, low, open, close, volume, product_id}); snapshots seed the newest forming bucket and updates advance the rollover, with contract volume normalised centrally. All other live intervals build bars from market_trades trades (price, size, RFC3339 time) into OChart UTC buckets: open = first observed trade, high/low = extrema, close = last trade, volume = summed size; trade size is normalised centrally with contract_size so trade-derived bars, trade feeds and REST/WS candles share the same base-asset volume unit. Trades observed from mid-bucket give a provisional forming bar; a closed bar built from trades seen since subscribing can be partial after connecting mid-bucket, so the app may replace it with REST history. Snapshot trades are limited to the newest bucket and at most 500 trades. Snapshot events replace that series' trade-built bucket state with trades from the newest bucket only (at most 500 trades per message), and a subscriptions acknowledgement for the subscribed channel and product resets the series state, so reconnect snapshots never add overlapping trades or candles to an existing bucket. WebSocket subscriptions acknowledge with a subscriptions channel and carry no closed flag.",
        )
        .build()
}

/// Cache of discovered CFM instrument metadata.
///
/// [VenueAdapter::canonical_symbol] has no HTTP client, so discovery populates this cache with
/// venue-authoritative display names, contract styles and contract sizes. Fallback product-ID
/// parsing covers direct input until [CoinbaseAdapter::ensure_instrument_metadata] enriches it.
#[derive(Default)]
struct InstrumentCache {
    by_symbol: HashMap<String, CanonicalSymbol>,
    by_display: HashMap<String, CanonicalSymbol>,
}

impl InstrumentCache {
    fn insert(&mut self, symbol: &CanonicalSymbol) {
        self.by_symbol
            .insert(symbol.symbol().to_ascii_uppercase(), symbol.clone());
        self.by_display
            .insert(symbol.display_name().to_ascii_uppercase(), symbol.clone());
    }

    fn by_symbol(&self, input: &str) -> Option<&CanonicalSymbol> {
        self.by_symbol.get(&input.to_ascii_uppercase())
    }

    fn by_display(&self, input: &str) -> Option<&CanonicalSymbol> {
        self.by_display.get(&input.trim().to_ascii_uppercase())
    }
}

struct SymbolsPage {
    symbols: Vec<CanonicalSymbol>,
    next_cursor: Option<String>,
    /// Whether any product declared product_type (the live API supports product_type filtering;
    /// synthetic fixtures omit it).
    typed: bool,
}

fn month_number(text: &str) -> Option<u32> {
    match text {
        "JAN" => Some(1),
        "FEB" => Some(2),
        "MAR" => Some(3),
        "APR" => Some(4),
        "MAY" => Some(5),
        "JUN" => Some(6),
        "JUL" => Some(7),
        "AUG" => Some(8),
        "SEP" => Some(9),
        "OCT" => Some(10),
        "NOV" => Some(11),
        "DEC" => Some(12),
        _ => None,
    }
}

/// Parses a CFM product ID shaped CODE-DDMONYY-VENUE (for example BIT-29JAN27-CDE).
///
/// Returns the contract code, the date encoded in the product ID and whether that date is the
/// documented perpetual sentinel (20DEC30). Dated product IDs carry their expiry here, so
/// identity resolution works even before discovery has cached full instrument metadata.
fn parse_cfm_product_id(input: &str) -> Option<(String, Expiry, bool)> {
    let parts: Vec<&str> = input.split('-').collect();
    if parts.len() != 3 {
        return None;
    }
    let (code, date, venue) = (parts[0], parts[1], parts[2]);
    if !(2..=4).contains(&code.len())
        || !has_valid_identifier_characters(code, &[])
        || date.len() != 7
        || !(2..=4).contains(&venue.len())
        || !has_valid_identifier_characters(venue, &[])
        || !date.as_bytes()[0..2].iter().all(u8::is_ascii_digit)
        || !date.as_bytes()[5..7].iter().all(u8::is_ascii_digit)
    {
        return None;
    }
    let day: u32 = date[0..2].parse().ok()?;
    let month = month_number(&date[2..5])?;
    let year: i32 = date[5..7].parse().ok()?;
    let expiry = Expiry::parse(&format!("{:04}-{month:02}-{day:02}", 2000 + year)).ok()?;
    let is_perp = date == PERP_SENTINEL_DATE;
    Some((code.to_owned(), expiry, is_perp))
}

/// Builds a CFM CanonicalSymbol from a product ID when discovery metadata is not cached.
///
/// Contract size is left unset here and enriched lazily by
/// [CoinbaseAdapter::ensure_instrument_metadata]; volume normalisation refuses contract volume
/// without a positive contract size rather than guessing a multiplier.
fn cfm_from_product_id(input: &str) -> Option<CanonicalSymbol> {
    let (code, date_expiry, is_perp) = parse_cfm_product_id(input)?;
    let date = input.split('-').nth(1)?;
    let (market_type, expiry, display_name, description) = if is_perp {
        (
            MarketType::Perpetual,
            None,
            format!("{code} Perp"),
            format!("{code} Perpetual"),
        )
    } else {
        (
            MarketType::Future,
            Some(date_expiry),
            format!("{code} {}-{}-{}", &date[0..2], &date[2..5], &date[5..7]),
            format!("{code} {date_expiry} Future"),
        )
    };
    CanonicalSymbol::for_instrument(
        VENUE,
        input,
        input,
        display_name,
        &code,
        "USD",
        description,
        market_type,
        expiry,
        ContractStyle::Linear,
        VolumeUnit::Contracts,
        None,
    )
    .ok()
}

fn optional_bool(
    object: &Map<String, Value>,
    name: &str,
    context: &str,
) -> Result<Option<bool>, AdapterError> {
    match object.get(name) {
        None | Some(Value::Null) => Ok(None),
        Some(value) => value_bool(value, ID, context).map(Some),
    }
}

fn optional_text<'a>(object: &'a Map<String, Value>, name: &str) -> Option<&'a str> {
    object
        .get(name)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|text| !text.is_empty())
}

fn active_product(
    entry: &Map<String, Value>,
    product_type: Option<&str>,
) -> Result<bool, AdapterError> {
    if optional_bool(entry, "trading_disabled", "product trading_disabled")?.unwrap_or(false)
        || optional_bool(entry, "is_disabled", "product is_disabled")?.unwrap_or(false)
    {
        return Ok(false);
    }
    let status = optional_text(entry, "status").unwrap_or("");
    Ok(if product_type == Some("FUTURE") {
        status.is_empty() || status == "online"
    } else {
        status == "online"
    })
}

/// Parses one CFM US derivative product into a full-identity CanonicalSymbol.
///
/// Classification is explicit: funding rate, display name and the sentinel expiry distinguish
/// perpetuals from dated contracts; non-crypto futures (equities, indices, metals, energy) and
/// already-expired dated contracts are excluded from discovery.
fn parse_future_product(
    entry: &Map<String, Value>,
    product_id: &str,
    quote: &str,
) -> Result<Option<CanonicalSymbol>, AdapterError> {
    let details = as_object(
        field(entry, "future_product_details", ID, "product")?,
        ID,
        "future_product_details",
    )?;
    let is_crypto = match optional_bool(details, "non_crypto", "product non_crypto")? {
        Some(true) => false,
        Some(false) => true,
        None => {
            optional_text(details, "futures_asset_type") == Some("FUTURES_ASSET_TYPE_CRYPTO")
                || optional_text(details, "sector") == Some("FUTURES_SECTOR_CRYPTO")
        }
    };
    if !is_crypto {
        return Ok(None);
    }
    let Some(expiry_text) = optional_text(details, "contract_expiry") else {
        return Ok(None);
    };
    // Only the leading YYYY-MM-DD of the RFC3339 timestamp is needed. Validate ASCII digits
    // and separators before slicing so multi-byte UTF-8 can never panic on a char boundary.
    let bytes = expiry_text.as_bytes();
    if bytes.len() < 10
        || !bytes[0..4].iter().all(u8::is_ascii_digit)
        || bytes[4] != b'-'
        || !bytes[5..7].iter().all(u8::is_ascii_digit)
        || bytes[7] != b'-'
        || !bytes[8..10].iter().all(u8::is_ascii_digit)
    {
        return Ok(None);
    }
    // All sliced offsets are validated ASCII byte positions and therefore char boundaries.
    let date_text = &expiry_text[..10];
    let expiry_year: i32 = date_text[..4].parse().unwrap_or(0);
    let Some(expiry) = Expiry::parse(date_text).ok() else {
        return Ok(None);
    };
    let Some(display_name) = optional_text(entry, "display_name")
        .or_else(|| optional_text(details, "contract_display_name"))
        .or_else(|| optional_text(details, "display_name"))
    else {
        return Ok(None);
    };
    let has_funding = optional_text(details, "funding_rate").is_some();
    let is_perp = has_funding
        || display_name.to_ascii_lowercase().ends_with("perp")
        || expiry_year >= PERP_SENTINEL_EXPIRY_YEAR;
    let (market_type, expiry, description) = if is_perp {
        (MarketType::Perpetual, None, display_name.to_owned())
    } else {
        if expiry.is_expired_at(crate::parse::now_ms()) {
            return Ok(None);
        }
        (
            MarketType::Future,
            Some(expiry),
            format!("{display_name} Future"),
        )
    };
    let contract_size = match details.get("contract_size") {
        None | Some(Value::Null) => None,
        Some(value) => {
            let size = value_f64(value, ID, "product contract_size")?;
            if !size.is_finite() || size <= 0.0 {
                return Ok(None);
            }
            Some(size)
        }
    };
    let base = optional_text(details, "contract_root_unit")
        .or_else(|| display_name.split_whitespace().next())
        .unwrap_or("");
    let quote = if quote.is_empty() { "USD" } else { quote };
    if !has_valid_identifier_characters(base, &[]) || base.len() > 20 {
        return Ok(None);
    }
    Ok(CanonicalSymbol::for_instrument(
        VENUE,
        product_id,
        product_id,
        display_name,
        base,
        quote,
        description,
        market_type,
        expiry,
        ContractStyle::Linear,
        VolumeUnit::Contracts,
        contract_size,
    )
    .ok())
}

struct BucketState {
    bucket: Time,
    open: f64,
    high: f64,
    low: f64,
    close: f64,
    volume: f64,
}

impl BucketState {
    fn new(bucket: Time, price: f64, size: f64) -> Self {
        Self {
            bucket,
            open: price,
            high: price,
            low: price,
            close: price,
            volume: size,
        }
    }

    fn to_forming_update(
        &self,
        series: &SeriesKey,
        timeframe: Timeframe,
    ) -> Result<BarUpdate, AdapterError> {
        let bar = FormingBar::new(
            self.bucket,
            self.open,
            self.high,
            self.low,
            self.close,
            self.volume,
        )
        .map_err(|error| {
            err(format!(
                "invalid trade-built forming {} bar: {error}",
                timeframe.code()
            ))
        })?;
        Ok(BarUpdate::Forming(series.clone(), bar))
    }

    fn to_closed_update(
        &self,
        series: &SeriesKey,
        timeframe: Timeframe,
    ) -> Result<BarUpdate, AdapterError> {
        let bar = ClosedBar::new(
            self.bucket,
            self.open,
            self.high,
            self.low,
            self.close,
            self.volume,
        )
        .map_err(|error| {
            err(format!(
                "invalid trade-built closed {} bar: {error}",
                timeframe.code()
            ))
        })?;
        Ok(BarUpdate::Closed(series.clone(), bar))
    }
}

/// Per-series trade bucket builder for Coinbase live market_trades messages.
struct TradeBars {
    states: Mutex<HashMap<SeriesKey, BucketState>>,
}

fn validate_trade_values(price: f64, size: f64) -> Result<(), AdapterError> {
    if !price.is_finite() || price < 0.0 {
        return Err(err("trade price must be finite and non-negative"));
    }
    if !size.is_finite() || size < 0.0 {
        return Err(err("trade size must be finite and non-negative"));
    }
    Ok(())
}

impl TradeBars {
    fn new() -> Self {
        Self {
            states: Mutex::new(HashMap::new()),
        }
    }

    /// Resets one exact series (venue, market type, symbol, expiry and timeframe) so
    /// spot/perp or different dated expiries sharing a symbol never interfere.
    fn reset_series(&self, series: &SeriesKey) {
        let mut guard = self
            .states
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        guard.remove(series);
    }

    fn replace_snapshot(
        &self,
        series: &SeriesKey,
        timeframe: Timeframe,
        trades: &[ParsedTrade],
    ) -> Result<Option<BarUpdate>, AdapterError> {
        let Some(first) = trades.first() else {
            return Ok(None);
        };
        validate_trade_values(first.price, first.size)?;
        let bucket = timeframe
            .bucket_start(first.time)
            .ok_or_else(|| err("trade timestamp is outside the supported bucket range"))?;
        let mut state = BucketState::new(bucket, first.price, first.size);
        for trade in &trades[1..] {
            validate_trade_values(trade.price, trade.size)?;
            let trade_bucket = timeframe
                .bucket_start(trade.time)
                .ok_or_else(|| err("trade timestamp is outside the supported bucket range"))?;
            if trade_bucket != bucket {
                return Err(err("snapshot trades span more than one bucket"));
            }
            state.high = state.high.max(trade.price);
            state.low = state.low.min(trade.price);
            state.close = trade.price;
            let volume = state.volume + trade.size;
            if !volume.is_finite() {
                return Err(err("trade volume overflow"));
            }
            state.volume = volume;
        }
        let update = state.to_forming_update(series, timeframe)?;
        let mut guard = self
            .states
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        guard.insert(series.clone(), state);
        Ok(Some(update))
    }

    fn apply(
        &self,
        series: &SeriesKey,
        timeframe: Timeframe,
        time: Time,
        price: f64,
        size: f64,
    ) -> Result<Vec<BarUpdate>, AdapterError> {
        validate_trade_values(price, size)?;
        let bucket = timeframe
            .bucket_start(time)
            .ok_or_else(|| err("trade timestamp is outside the supported bucket range"))?;
        let mut guard = self
            .states
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let mut updates = Vec::new();
        match guard.get_mut(series) {
            None => {
                let state = BucketState::new(bucket, price, size);
                updates.push(state.to_forming_update(series, timeframe)?);
                guard.insert(series.clone(), state);
            }
            Some(state) => match bucket.cmp(&state.bucket) {
                std::cmp::Ordering::Less => {}
                std::cmp::Ordering::Equal => {
                    state.high = state.high.max(price);
                    state.low = state.low.min(price);
                    state.close = price;
                    let volume = state.volume + size;
                    if !volume.is_finite() {
                        return Err(err("trade volume overflow"));
                    }
                    state.volume = volume;
                    updates.push(state.to_forming_update(series, timeframe)?);
                }
                std::cmp::Ordering::Greater => {
                    updates.push(state.to_closed_update(series, timeframe)?);
                    let next = BucketState::new(bucket, price, size);
                    updates.push(next.to_forming_update(series, timeframe)?);
                    *state = next;
                }
            },
        }
        Ok(updates)
    }
}

/// Keyless Coinbase Advanced Trade market-data adapter.
pub struct CoinbaseAdapter {
    descriptor: VenueDescriptor,
    rest_base: String,
    ws_base: String,
    throttle: HistoryThrottle,
    trades: TradeBars,
    candles: Mutex<HashMap<SeriesKey, Rollover>>,
    instruments: Mutex<InstrumentCache>,
}

impl CoinbaseAdapter {
    /// Creates the adapter with Coinbase's production keyless endpoints.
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
    /// [CoinbaseAdapter::new].
    ///
    /// # Errors
    ///
    /// Returns an adapter error when a base URL is invalid or uses the wrong scheme.
    pub fn with_endpoints(rest_base: &str, ws_base: &str) -> Result<Self, AdapterError> {
        let descriptor = build_descriptor()?;
        let rest_base = validate_rest_base(rest_base, ID)?;
        let ws_base = validate_ws_base(ws_base, ID)?;
        let throttle = HistoryThrottle::new(ID, descriptor.primary_rate_limit()?)?;
        Ok(Self {
            descriptor,
            rest_base,
            ws_base,
            throttle,
            trades: TradeBars::new(),
            candles: Mutex::new(HashMap::new()),
            instruments: Mutex::new(InstrumentCache::default()),
        })
    }

    fn cache_instrument(&self, symbol: &CanonicalSymbol) {
        let mut guard = self
            .instruments
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        guard.insert(symbol);
    }

    /// Feeds one live M5 candle into the rollover state of the exact series.
    fn update_candle(
        &self,
        series: &SeriesKey,
        bar: RawBar,
    ) -> Result<RolloverOutcome, AdapterError> {
        let mut guard = self
            .candles
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let state = guard.entry(series.clone()).or_default();
        state.update(series.timeframe(), bar, ID)
    }

    /// Clears the forming rollover state for one exact series on reconnect acknowledgement.
    fn reset_candle(&self, series: &SeriesKey) {
        let mut guard = self
            .candles
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        guard.remove(series);
    }

    /// Enriches a directly requested CFM product with its contract size from the public product
    /// endpoint when discovery has not already cached it.
    fn ensure_instrument_metadata(
        &self,
        client: &HttpClient,
        cancel: &CancelToken,
        canonical: &CanonicalSymbol,
    ) -> Result<CanonicalSymbol, AdapterError> {
        if canonical.volume_unit() != VolumeUnit::Contracts || canonical.contract_size().is_some() {
            return Ok(canonical.clone());
        }
        {
            let guard = self
                .instruments
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            if let Some(cached) = guard.by_symbol(canonical.symbol())
                && cached.contract_size().is_some()
            {
                return Ok(cached.clone());
            }
        }
        let url = endpoint_url(
            format!(
                "{}/api/v3/brokerage/market/products/{}",
                self.rest_base,
                canonical.venue_symbol()
            ),
            ID,
            "product",
        )?;
        self.throttle.acquire(cancel)?;
        if cancel.is_cancelled() {
            return Err(err("product metadata request was cancelled"));
        }
        let response = client
            .send(&history_get(url, ID), cancel)
            .map_err(|error| err(format!("product metadata request failed: {error}")))?;
        require_success(ID, &response, "product metadata")?;
        let value = parse_json_limited(&response.body, ID, "product", MAX_HISTORY_BODY_BYTES)?;
        let object = as_object(&value, ID, "product")?;
        let details = as_object(
            field(object, "future_product_details", ID, "product")?,
            ID,
            "future_product_details",
        )?;
        let size = value_f64(
            field(details, "contract_size", ID, "product metadata")?,
            ID,
            "product contract_size",
        )?;
        let enriched = canonical.clone().with_instrument_metadata(
            canonical.expiry(),
            canonical.contract_style(),
            canonical.volume_unit(),
            Some(size),
        )?;
        self.cache_instrument(&enriched);
        Ok(enriched)
    }

    /// Parses one WS candles frame and normalises its volume centrally.
    fn parse_ws_candle(
        object: &Map<String, Value>,
        canonical: &CanonicalSymbol,
    ) -> Result<RawBar, AdapterError> {
        let mut bar = Self::parse_candle(object)?;
        bar.volume = normalize_volume(
            bar.volume,
            canonical.volume_unit(),
            canonical.contract_size(),
            ID,
            "ws candle",
        )?;
        Ok(bar)
    }

    fn handle_ws_candles(
        &self,
        series: &SeriesKey,
        canonical: &CanonicalSymbol,
        object: &Map<String, Value>,
    ) -> Result<Vec<BarUpdate>, AdapterError> {
        let events = as_array(
            field(object, "events", ID, "ws candles")?,
            ID,
            "ws candles events",
        )?;
        let mut snapshot_newest: Option<RawBar> = None;
        let mut updates = Vec::new();
        for event in events {
            let event = as_object(event, ID, "ws candles event")?;
            let event_type = event
                .get("type")
                .and_then(Value::as_str)
                .unwrap_or("update");
            let Some(candles_value) = event.get("candles") else {
                continue;
            };
            let candles = as_array(candles_value, ID, "ws candles")?;
            if candles.len() > MAX_WS_CANDLES {
                return Err(err(format!(
                    "candle batch of {} entries exceeds the {MAX_WS_CANDLES} entry limit",
                    candles.len()
                )));
            }
            if event_type == "snapshot" {
                for candle in candles {
                    let candle = as_object(candle, ID, "ws candle")?;
                    if candle.get("product_id").and_then(Value::as_str)
                        != Some(canonical.venue_symbol())
                    {
                        continue;
                    }
                    let bar = Self::parse_ws_candle(candle, canonical)?;
                    if snapshot_newest.is_none_or(|current| bar.time > current.time) {
                        snapshot_newest = Some(bar);
                    }
                }
                continue;
            }
            for candle in candles {
                let candle = as_object(candle, ID, "ws candle")?;
                if candle.get("product_id").and_then(Value::as_str)
                    != Some(canonical.venue_symbol())
                {
                    continue;
                }
                let bar = Self::parse_ws_candle(candle, canonical)?;
                let outcome = self.update_candle(series, bar)?;
                updates.extend(outcome_to_updates(series, outcome));
            }
        }
        if let Some(bar) = snapshot_newest {
            let outcome = self.update_candle(series, bar)?;
            updates.extend(outcome_to_updates(series, outcome));
        }
        Ok(updates)
    }

    /// Parses one venue candle with the raw venue-reported volume.
    ///
    /// REST history delegates contract-to-base conversion to the central
    /// [updates_from_base_for]; live 5-minute candles normalise explicitly at ingestion.
    fn parse_candle(object: &Map<String, Value>) -> Result<RawBar, AdapterError> {
        let start = value_i64(field(object, "start", ID, "candle")?, ID, "candle start")?;
        let time = seconds_to_ms(start, ID, "candle start")?;
        let open = value_f64(field(object, "open", ID, "candle")?, ID, "candle open")?;
        let high = value_f64(field(object, "high", ID, "candle")?, ID, "candle high")?;
        let low = value_f64(field(object, "low", ID, "candle")?, ID, "candle low")?;
        let close = value_f64(field(object, "close", ID, "candle")?, ID, "candle close")?;
        let volume = value_f64(field(object, "volume", ID, "candle")?, ID, "candle volume")?;
        raw_bar_from_fields(
            time,
            [open, high, low, close, volume],
            BarStatus::Closed,
            ID,
            "candle",
        )
    }

    /// Parses one trade and normalises its size into base-asset units using the instrument's
    /// volume unit and contract size, so trade-derived bars agree with REST/WS candles.
    fn parse_trade(
        value: &Value,
        expected_product: &str,
        canonical: &CanonicalSymbol,
    ) -> Result<Option<ParsedTrade>, AdapterError> {
        let object = as_object(value, ID, "trade")?;
        let product = value_str(
            field(object, "product_id", ID, "trade")?,
            ID,
            "trade product_id",
        )?;
        if product != expected_product {
            return Ok(None);
        }
        let price = value_f64(field(object, "price", ID, "trade")?, ID, "trade price")?;
        let raw_size = value_f64(field(object, "size", ID, "trade")?, ID, "trade size")?;
        let size = normalize_volume(
            raw_size,
            canonical.volume_unit(),
            canonical.contract_size(),
            ID,
            "trade size",
        )?;
        let time_text = value_str(field(object, "time", ID, "trade")?, ID, "trade time")?;
        let trade_id = object.get("trade_id").and_then(Value::as_str).unwrap_or("");
        if time_text.len() > 64 || trade_id.len() > 64 {
            return Err(err("trade identifier or timestamp is too long"));
        }
        let time = parse_rfc3339_ms(time_text, ID, "trade time")?;
        let trade_id = trade_id.to_owned();
        let side = match object.get("side").and_then(Value::as_str) {
            Some(text) if text.eq_ignore_ascii_case("BUY") => Some(TradeSide::Buy),
            Some(text) if text.eq_ignore_ascii_case("SELL") => Some(TradeSide::Sell),
            _ => None,
        };
        Ok(Some(ParsedTrade {
            time,
            price,
            size,
            trade_id,
            side,
        }))
    }

    fn parse_symbols_page(&self, body: &[u8]) -> Result<SymbolsPage, AdapterError> {
        let value = parse_json_limited(body, ID, "products", MAX_SYMBOLS_PAGE_BYTES)?;
        let object = as_object(&value, ID, "products")?;
        if let Some(detail) = object.get("error").and_then(Value::as_str)
            && !detail.is_empty()
        {
            return Err(err(format!("Coinbase returned an error: {detail}")));
        }
        let products = as_array(field(object, "products", ID, "products")?, ID, "products")?;
        let mut candidates = Vec::new();
        let mut typed = false;
        for row in products {
            let entry = as_object(row, ID, "product")?;
            let product_type = optional_text(entry, "product_type");
            if product_type.is_some() {
                typed = true;
            }
            if !active_product(entry, product_type)? {
                continue;
            }
            let product_id = value_str(
                field(entry, "product_id", ID, "product")?,
                ID,
                "product product_id",
            )?;
            let quote = optional_text(entry, "quote_currency_id").unwrap_or("");
            let candidate =
                if product_type == Some("FUTURE") || entry.contains_key("future_product_details") {
                    parse_future_product(entry, product_id, quote)?
                } else {
                    let base = value_str(
                        field(entry, "base_currency_id", ID, "product")?,
                        ID,
                        "product base_currency_id",
                    )?;
                    let display = format!("{base}/{quote}");
                    CanonicalSymbol::new(VENUE, product_id, product_id, display, base, quote)
                        .ok()
                        .and_then(|symbol| {
                            symbol
                                .with_instrument_metadata(
                                    None,
                                    ContractStyle::Spot,
                                    VolumeUnit::BaseAsset,
                                    None,
                                )
                                .ok()
                        })
                };
            if let Some(candidate) = candidate {
                self.cache_instrument(&candidate);
                candidates.push(candidate);
            }
        }
        let next = object
            .get("pagination")
            .and_then(Value::as_object)
            .and_then(|pagination| pagination.get("next_cursor"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|cursor| !cursor.is_empty())
            .map(str::to_owned);
        Ok(SymbolsPage {
            symbols: candidates,
            next_cursor: next,
            typed,
        })
    }
}

struct ParsedTrade {
    time: Time,
    price: f64,
    size: f64,
    trade_id: String,
    side: Option<TradeSide>,
}

fn sort_trades(trades: &mut [ParsedTrade]) {
    trades.sort_by(|a, b| {
        a.time.cmp(&b.time).then_with(|| {
            let a_id = a.trade_id.parse::<u128>().ok();
            let b_id = b.trade_id.parse::<u128>().ok();
            a_id.cmp(&b_id).then_with(|| a.trade_id.cmp(&b.trade_id))
        })
    });
}

impl VenueAdapter for CoinbaseAdapter {
    fn descriptor(&self) -> &VenueDescriptor {
        &self.descriptor
    }

    fn default_symbols(&self) -> Vec<CanonicalSymbol> {
        default_symbols_from_table(VENUE, DEFAULT_SYMBOLS)
    }

    fn canonical_symbol(&self, input: &str) -> Option<CanonicalSymbol> {
        {
            let guard = self
                .instruments
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            if let Some(found) = guard.by_symbol(input).or_else(|| guard.by_display(input)) {
                return Some(found.clone());
            }
        }
        if let Some(found) = find_default_symbol(VENUE, DEFAULT_SYMBOLS, input) {
            return Some(found);
        }
        let normalized = input.trim().replace('/', "-").to_ascii_uppercase();
        let (base, quote) = normalized.split_once('-')?;
        if quote.contains('-')
            || !has_valid_identifier_characters(base, &[])
            || !has_valid_identifier_characters(quote, &[])
            || base.len() > 20
            || quote.len() > 20
        {
            return cfm_from_product_id(&normalized);
        }
        let symbol = format!("{base}-{quote}");
        let display = format!("{base}/{quote}");
        Some(CanonicalSymbol::builtin(
            VENUE, &symbol, &symbol, &display, base, quote,
        ))
    }

    fn canonical_instrument(
        &self,
        input: &str,
        market_type: MarketType,
        expiry: Option<Expiry>,
    ) -> Option<CanonicalSymbol> {
        {
            let guard = self
                .instruments
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            if let Some(found) = guard.by_symbol(input).or_else(|| guard.by_display(input)) {
                return (found.market_type() == market_type && found.expiry() == expiry)
                    .then(|| found.clone());
            }
        }
        if market_type == MarketType::Spot && expiry.is_none() {
            return self.canonical_symbol(input).filter(|found| {
                found.market_type() == MarketType::Spot && found.expiry().is_none()
            });
        }
        let normalized = input.trim().replace('/', "-").to_ascii_uppercase();
        let (_, date_expiry, is_perp) = parse_cfm_product_id(&normalized)?;
        let matches = match (market_type, expiry) {
            (MarketType::Perpetual, None) => is_perp,
            (MarketType::Future, Some(requested)) => !is_perp && requested == date_expiry,
            _ => false,
        };
        matches.then(|| cfm_from_product_id(&normalized)).flatten()
    }

    fn symbols_request(&self) -> Option<HttpRequest> {
        let url = endpoint_url(
            format!(
                "{}/api/v3/brokerage/market/products?limit=250",
                self.rest_base
            ),
            ID,
            "products",
        )
        .ok()?;
        Some(symbols_get(url, MAX_SYMBOLS_PAGE_BYTES))
    }

    fn parse_symbols(&self, body: &[u8]) -> Result<Vec<CanonicalSymbol>, AdapterError> {
        let page = self.parse_symbols_page(body)?;
        Ok(finalize_symbols(self, page.symbols))
    }

    fn fetch_symbols(
        &self,
        client: &HttpClient,
        cancel: &CancelToken,
    ) -> Result<Vec<CanonicalSymbol>, AdapterError> {
        let mut collected = Vec::new();
        // Spot products are discovered first with the legacy unpaginated URL. When the
        // responses declare product_type (the live Advanced Trade API), a second pass fetches
        // CFM US derivative products explicitly with product_type=FUTURE.
        let mut typed = false;
        let mut cursor: Option<String> = None;
        let mut seen: BTreeSet<String> = BTreeSet::new();
        let mut future_pass = false;
        for _page in 0..MAX_SYMBOL_PAGES {
            if cancel.is_cancelled() {
                return Err(err("symbol discovery was cancelled"));
            }
            let mut url = if future_pass {
                format!(
                    "{}/api/v3/brokerage/market/products?product_type=FUTURE&limit={FUTURE_PAGE_MAX}",
                    self.rest_base
                )
            } else {
                format!(
                    "{}/api/v3/brokerage/market/products?limit=250",
                    self.rest_base
                )
            };
            if let Some(current) = &cursor {
                url.push_str("&cursor=");
                url.push_str(&encode_query_value(current));
            }
            let url: Url = endpoint_url(url, ID, "products")?;
            let request = symbols_get(url, MAX_SYMBOLS_PAGE_BYTES);
            let response = send_symbols_request(self, client, &request, cancel, "products")?;
            let page = self.parse_symbols_page(&response.body)?;
            typed |= page.typed;
            if collected.len().saturating_add(page.symbols.len()) > MAX_SYMBOLS * 2 {
                return Err(err(format!(
                    "products returned more than {} entries",
                    MAX_SYMBOLS * 2
                )));
            }
            collected.extend(page.symbols);
            match page.next_cursor {
                Some(next_cursor) => {
                    if !seen.insert(next_cursor.clone()) {
                        return Err(err("products pagination cursor repeated"));
                    }
                    cursor = Some(next_cursor);
                }
                None => {
                    if !future_pass && typed {
                        future_pass = true;
                        cursor = None;
                        seen.clear();
                        continue;
                    }
                    return Ok(finalize_symbols(self, collected));
                }
            }
        }
        Err(err(format!(
            "products pagination exceeded {MAX_SYMBOL_PAGES} pages"
        )))
    }

    fn server_time_request(&self) -> Option<HttpRequest> {
        let url = endpoint_url(
            format!("{}/api/v3/brokerage/time", self.rest_base),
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
        if let Some(millis) = optional_i64(object, "epochMillis", ID, "server time")? {
            return require_positive(ID, millis, "server time");
        }
        if let Some(seconds) = optional_i64(object, "epochSeconds", ID, "server time")? {
            let millis = seconds
                .checked_mul(1_000)
                .ok_or_else(|| err("server time overflows milliseconds"))?;
            return require_positive(ID, millis, "server time");
        }
        Err(err(
            "server time: missing epochMillis and epochSeconds fields",
        ))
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
                "requested {limit} bars for {} but Coinbase can fetch at most {cap} bars for {}",
                series,
                series.timeframe().code()
            )));
        }
        let count = page_base_count(limit, plan.base_timeframe, plan.target_timeframe, PAGE_MAX);
        let mut url = format!(
            "{}/api/v3/brokerage/market/products/{}/candles?granularity={}&limit={count}",
            self.rest_base,
            plan.canonical.venue_symbol(),
            plan.support.venue_interval()
        );
        if let Some(end_ms) = end_time {
            let end_sec = end_ms.div_euclid(1_000);
            let base_secs = plan
                .base_timeframe
                .duration_ms()
                .ok_or_else(|| err("tick timeframes are not supported by candle history"))?
                / 1_000;
            let span = i64::try_from(count.max(1) - 1)
                .unwrap_or(i64::MAX)
                .saturating_mul(base_secs);
            let start_sec = end_sec.saturating_sub(span).max(0);
            url.push_str(&format!("&start={start_sec}&end={end_sec}"));
        }
        let url: Url = endpoint_url(url, ID, "candles")?;
        Ok(history_get(url, ID))
    }

    fn parse_history(
        &self,
        series: &SeriesKey,
        body: &[u8],
    ) -> Result<Vec<BarUpdate>, AdapterError> {
        let plan = plan_series(self, series)?;
        let value = parse_json_value(body, ID, "candles")?;
        let object = as_object(&value, ID, "candles")?;
        if let Some(detail) = object.get("error").and_then(Value::as_str)
            && !detail.is_empty()
        {
            return Err(err(format!("Coinbase returned an error: {detail}")));
        }
        let candles = as_array(field(object, "candles", ID, "candles")?, ID, "candles")?;
        let mut bars = Vec::with_capacity(candles.len());
        for candle in candles {
            let candle = as_object(candle, ID, "candle")?;
            bars.push(Self::parse_candle(candle)?);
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
        let url = endpoint_url(self.ws_base.clone(), ID, "ws")?;
        let channel = if plan.target_timeframe == Timeframe::M5 {
            "candles"
        } else {
            "market_trades"
        };
        let subscribe = format!(
            "{{\"type\":\"subscribe\",\"product_ids\":[\"{}\"],\"channel\":\"{channel}\"}}",
            plan.canonical.venue_symbol()
        );
        Ok(LiveSubscription::new(
            url,
            Vec::new(),
            vec![subscribe],
            None,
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
        if object.get("type").and_then(Value::as_str) == Some("error")
            || object.get("channel").and_then(Value::as_str) == Some("error")
        {
            let detail = object
                .get("message")
                .and_then(Value::as_str)
                .unwrap_or("unknown error");
            return Err(err(format!("Coinbase error frame: {detail}")));
        }
        let expected_product = plan.canonical.venue_symbol();
        let use_candles = plan.target_timeframe == Timeframe::M5;
        let active_channel = if use_candles {
            "candles"
        } else {
            "market_trades"
        };
        let channel = object.get("channel").and_then(Value::as_str);
        if channel == Some("subscriptions") {
            let events = as_array(field(object, "events", ID, "ws")?, ID, "ws events")?;
            let mut acknowledged = false;
            for event in events {
                let event = as_object(event, ID, "ws subscriptions event")?;
                let Some(subscriptions) = event.get("subscriptions") else {
                    continue;
                };
                let subscriptions = as_object(subscriptions, ID, "ws subscriptions")?;
                let Some(products) = subscriptions.get(active_channel) else {
                    continue;
                };
                let products = as_array(products, ID, "ws subscriptions products")?;
                for product in products {
                    if value_str(product, ID, "ws subscriptions product")? == expected_product {
                        acknowledged = true;
                    }
                }
            }
            if acknowledged {
                if use_candles {
                    self.reset_candle(series);
                } else {
                    self.trades.reset_series(series);
                }
            }
            return Ok(Vec::new());
        }
        match channel {
            Some("candles") if use_candles => {
                return self.handle_ws_candles(series, &plan.canonical, object);
            }
            Some("market_trades") if !use_candles => {}
            Some(_) => return Ok(Vec::new()),
            None => {
                if object.contains_key("type") {
                    return Ok(Vec::new());
                }
                return Err(err("ws frame is missing a channel"));
            }
        }
        let events = as_array(field(object, "events", ID, "ws")?, ID, "ws events")?;
        let mut updates = Vec::new();
        let mut last_forming: Option<BarUpdate> = None;
        for event in events {
            let event = as_object(event, ID, "ws event")?;
            let event_type = event
                .get("type")
                .and_then(Value::as_str)
                .unwrap_or("update");
            let Some(trades_value) = event.get("trades") else {
                continue;
            };
            let trades = as_array(trades_value, ID, "ws trades")?;
            if trades.len() > MAX_SNAPSHOT_TRADES {
                return Err(err(format!(
                    "trade batch of {} entries exceeds the {MAX_SNAPSHOT_TRADES} entry limit",
                    trades.len()
                )));
            }
            let mut parsed = Vec::new();
            for trade in trades {
                if let Some(trade) = Self::parse_trade(trade, expected_product, &plan.canonical)? {
                    parsed.push(trade);
                }
            }
            if parsed.is_empty() {
                continue;
            }
            sort_trades(&mut parsed);
            if event_type == "snapshot" {
                let timeframe = plan.target_timeframe;
                let newest_bucket = parsed
                    .iter()
                    .filter_map(|trade| timeframe.bucket_start(trade.time))
                    .max();
                let Some(newest_bucket) = newest_bucket else {
                    continue;
                };
                parsed.retain(|trade| timeframe.bucket_start(trade.time) == Some(newest_bucket));
                if let Some(update) = self.trades.replace_snapshot(series, timeframe, &parsed)? {
                    last_forming = Some(update);
                }
                continue;
            }
            for trade in parsed {
                for update in self.trades.apply(
                    series,
                    plan.target_timeframe,
                    trade.time,
                    trade.price,
                    trade.size,
                )? {
                    if update.is_forming() {
                        last_forming = Some(update);
                    } else {
                        updates.push(update);
                    }
                }
            }
        }
        if let Some(forming) = last_forming {
            updates.push(forming);
        }
        Ok(updates)
    }

    fn trade_subscription(&self, series: &SeriesKey) -> Result<LiveSubscription, AdapterError> {
        let canonical = plan_trade_series(self, series)?;
        let url = endpoint_url(self.ws_base.clone(), ID, "trade ws")?;
        let subscribe = format!(
            "{{\"type\":\"subscribe\",\"product_ids\":[\"{}\"],\"channel\":\"market_trades\"}}",
            canonical.venue_symbol()
        );
        Ok(LiveSubscription::new(
            url,
            Vec::new(),
            vec![subscribe],
            None,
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
        if object.get("type").and_then(Value::as_str) == Some("error")
            || object.get("channel").and_then(Value::as_str) == Some("error")
        {
            let detail = object
                .get("message")
                .and_then(Value::as_str)
                .unwrap_or("unknown error");
            return Err(err(format!("Coinbase error frame: {detail}")));
        }
        match object.get("channel").and_then(Value::as_str) {
            Some("market_trades") => {}
            Some(_) => return Ok(Vec::new()),
            None => {
                if object.contains_key("type") {
                    return Ok(Vec::new());
                }
                return Err(err("ws trade frame is missing a channel"));
            }
        }
        let expected_product = canonical.venue_symbol();
        let events = as_array(
            field(object, "events", ID, "ws trade")?,
            ID,
            "ws trade events",
        )?;
        let mut trades = Vec::new();
        for event in events {
            let event = as_object(event, ID, "ws trade event")?;
            let Some(trades_value) = event.get("trades") else {
                continue;
            };
            let rows = as_array(trades_value, ID, "ws trade rows")?;
            if rows.len() > MAX_TRADE_BATCH {
                return Err(err(format!(
                    "trade batch of {} entries exceeds the {MAX_TRADE_BATCH} entry limit",
                    rows.len()
                )));
            }
            for row in rows {
                let Some(parsed) = Self::parse_trade(row, expected_product, &canonical)? else {
                    continue;
                };
                let id = if parsed.trade_id.is_empty() {
                    None
                } else {
                    Some(parsed.trade_id)
                };
                trades.push(trade_from_values(
                    ID,
                    parsed.time,
                    parsed.price,
                    parsed.size,
                    parsed.side,
                    id,
                )?);
            }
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
                "requested {limit} trades but the Coinbase public market ticker returns at most {TRADE_PAGE_MAX} trades per request"
            )));
        }
        if end_time.is_some() {
            return Err(err(
                "OChart uses the Coinbase public market ticker as a recent-trades snapshot and does not page older history",
            ));
        }
        let url = format!(
            "{}/api/v3/brokerage/market/products/{}/ticker?limit={limit}",
            self.rest_base,
            canonical.venue_symbol()
        );
        let url: Url = endpoint_url(url, ID, "trades")?;
        Ok(history_get(url, ID))
    }

    fn parse_trade_history(
        &self,
        series: &SeriesKey,
        body: &[u8],
    ) -> Result<Vec<Trade>, AdapterError> {
        let canonical = plan_trade_series(self, series)?;
        let value = parse_json_value(body, ID, "trades")?;
        let object = as_object(&value, ID, "trades")?;
        if let Some(detail) = object.get("error").and_then(Value::as_str)
            && !detail.is_empty()
        {
            return Err(err(format!("Coinbase returned an error: {detail}")));
        }
        let rows = as_array(field(object, "trades", ID, "trades")?, ID, "trades")?;
        let mut trades = Vec::with_capacity(rows.len());
        for row in rows {
            let Some(parsed) = Self::parse_trade(row, canonical.venue_symbol(), &canonical)? else {
                continue;
            };
            let id = if parsed.trade_id.is_empty() {
                None
            } else {
                Some(parsed.trade_id)
            };
            trades.push(trade_from_values(
                ID,
                parsed.time,
                parsed.price,
                parsed.size,
                parsed.side,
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
        let plan = plan_series(self, series)?;
        let canonical = self.ensure_instrument_metadata(client, cancel, &plan.canonical)?;
        self.cache_instrument(&canonical);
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
        let canonical = plan_trade_series(self, series)?;
        let canonical = self.ensure_instrument_metadata(client, cancel, &canonical)?;
        self.cache_instrument(&canonical);
        fetch_trade_history_shared(self, client, series, limit, end_time, cancel)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parse::MAX_HISTORY_BODY_BYTES;

    const T0: i64 = 1_767_225_600_000;
    const MINUTE: i64 = 60_000;
    const DAY: i64 = 86_400_000;
    const PERP: &str = "BIP-20DEC30-CDE";
    const DATED: &str = "BIT-29JAN27-CDE";

    fn adapter() -> CoinbaseAdapter {
        CoinbaseAdapter::new().expect("coinbase adapter")
    }

    fn key(timeframe: Timeframe) -> SeriesKey {
        SeriesKey::new("COINBASE", "BTC-USD", timeframe).expect("series")
    }

    fn history_fixture() -> &'static str {
        include_str!("../../../fixtures/providers/coinbase/history.json")
    }

    fn ws_kline_fixture() -> &'static str {
        include_str!("../../../fixtures/providers/coinbase/ws_kline.json")
    }

    fn ws_trade_fixture() -> &'static str {
        include_str!("../../../fixtures/providers/coinbase/ws_trade.json")
    }

    fn trade_message(time: &str, price: &str, size: &str) -> String {
        serde_json::json!({
            "channel": "market_trades",
            "timestamp": "2026-01-01T00:10:05Z",
            "sequence_num": 3,
            "events": [{
                "type": "update",
                "trades": [{
                    "product_id": "BTC-USD",
                    "trade_id": "200",
                    "price": price,
                    "size": size,
                    "time": time,
                    "side": "BUY"
                }]
            }]
        })
        .to_string()
    }

    #[test]
    fn history_fixture_parses_advanced_trade_candles() {
        let updates = adapter()
            .parse_history(&key(Timeframe::M1), history_fixture().as_bytes())
            .expect("parse");
        assert_eq!(updates.len(), 10);
        for (index, update) in updates.iter().enumerate() {
            match update {
                BarUpdate::Closed(series, bar) => {
                    assert_eq!(series.venue(), "COINBASE");
                    assert_eq!(series.symbol(), "BTC-USD");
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
    fn ws_trades_build_and_update_one_minute_bars() {
        let adapter = adapter();
        let series = key(Timeframe::M1);
        let first = adapter
            .handle_ws_message(&series, ws_kline_fixture())
            .expect("first trades");
        assert_eq!(first.len(), 1);
        match &first[0] {
            BarUpdate::Forming(_, bar) => {
                assert_eq!(bar.time(), T0 + 9 * MINUTE);
                assert_eq!(bar.open(), 109.0);
                assert_eq!(bar.high(), 109.75);
                assert_eq!(bar.low(), 107.5);
                assert_eq!(bar.close(), 107.5);
                assert!((bar.volume() - 11.0).abs() < 1e-9);
            }
            other => panic!("expected forming, got {other:?}"),
        }
        let second = adapter
            .handle_ws_message(&series, ws_trade_fixture())
            .expect("second trade");
        assert_eq!(second.len(), 1);
        match &second[0] {
            BarUpdate::Forming(_, bar) => {
                assert_eq!(bar.time(), T0 + 9 * MINUTE);
                assert_eq!(bar.open(), 109.0);
                assert_eq!(bar.high(), 110.0);
                assert_eq!(bar.low(), 107.5);
                assert_eq!(bar.close(), 110.0);
                assert!((bar.volume() - 12.0).abs() < 1e-9);
            }
            other => panic!("expected forming, got {other:?}"),
        }
        let rollover = adapter
            .handle_ws_message(
                &series,
                &trade_message("2026-01-01T00:10:05Z", "111.0", "2.0"),
            )
            .expect("rollover");
        assert_eq!(rollover.len(), 2);
        match &rollover[0] {
            BarUpdate::Closed(_, bar) => {
                assert_eq!(bar.time(), T0 + 9 * MINUTE);
                assert_eq!(bar.open(), 109.0);
                assert_eq!(bar.high(), 110.0);
                assert_eq!(bar.low(), 107.5);
                assert_eq!(bar.close(), 110.0);
                assert!((bar.volume() - 12.0).abs() < 1e-9);
            }
            other => panic!("expected closed, got {other:?}"),
        }
        match &rollover[1] {
            BarUpdate::Forming(_, bar) => {
                assert_eq!(bar.time(), T0 + 10 * MINUTE);
                assert_eq!(bar.open(), 111.0);
                assert_eq!(bar.volume(), 2.0);
            }
            other => panic!("expected forming, got {other:?}"),
        }
        // Stale trade in an older bucket is ignored.
        let stale = adapter
            .handle_ws_message(
                &series,
                &trade_message("2026-01-01T00:08:30Z", "90.0", "1.0"),
            )
            .expect("stale");
        assert!(stale.is_empty());
    }

    #[test]
    fn snapshot_only_uses_newest_bucket_and_other_channels_are_ignored() {
        let adapter = adapter();
        let series = key(Timeframe::M1);
        let snapshot = serde_json::json!({
            "channel": "market_trades",
            "events": [{
                "type": "snapshot",
                "trades": [
                    {"product_id": "BTC-USD", "trade_id": "2", "price": "105.0", "size": "1.0", "time": "2026-01-01T00:09:20Z"},
                    {"product_id": "BTC-USD", "trade_id": "1", "price": "99.0", "size": "9.0", "time": "2026-01-01T00:08:59Z"},
                    {"product_id": "ETH-USD", "trade_id": "3", "price": "999.0", "size": "1.0", "time": "2026-01-01T00:09:21Z"}
                ]
            }]
        })
        .to_string();
        let updates = adapter
            .handle_ws_message(&series, &snapshot)
            .expect("snapshot");
        assert_eq!(updates.len(), 1);
        match &updates[0] {
            BarUpdate::Forming(_, bar) => {
                assert_eq!(bar.time(), T0 + 9 * MINUTE);
                assert_eq!(bar.open(), 105.0);
                assert_eq!(bar.volume(), 1.0);
            }
            other => panic!("expected forming, got {other:?}"),
        }
        assert!(adapter
            .handle_ws_message(&series, r#"{"channel":"subscriptions","events":[{"subscriptions":{"market_trades":["BTC-USD"]}}]}"#)
            .expect("ack")
            .is_empty());
        assert!(
            adapter
                .handle_ws_message(&series, r#"{"channel":"heartbeats","events":[]}"#)
                .expect("heartbeat")
                .is_empty()
        );
    }

    #[test]
    fn weekly_history_aggregates_daily_candles() {
        let w0 = T0 - 3 * DAY;
        let mut candles = Vec::new();
        for day in (0..15).rev() {
            let time = (w0 / 1000) + day as i64 * 86_400;
            let open = 100.0 + day as f64;
            candles.push(serde_json::json!({
                "start": time.to_string(),
                "low": format!("{}", open - 1.0),
                "high": format!("{}", open + 2.0),
                "open": format!("{open}"),
                "close": format!("{}", open + 0.5),
                "volume": "1.0"
            }));
        }
        let body = serde_json::to_vec(&serde_json::json!({"candles": candles})).expect("json");
        let updates = adapter()
            .parse_history(&key(Timeframe::W1), &body)
            .expect("weekly");
        // 14 closed complete days produce two closed Monday-start weeks; the 15th incomplete
        // day is not emitted because Advanced Trade candles carry no closed flag.
        assert_eq!(updates.len(), 2);
        match &updates[0] {
            BarUpdate::Closed(_, bar) => {
                assert_eq!(bar.time(), w0);
                assert_eq!(bar.open(), 100.0);
                assert_eq!(bar.close(), 106.5);
                assert_eq!(bar.volume(), 7.0);
            }
            other => panic!("expected closed, got {other:?}"),
        }
        assert!(matches!(&updates[1], BarUpdate::Closed(_, bar) if bar.time() == w0 + 7 * DAY));
    }

    #[test]
    fn snapshot_and_subscription_ack_reset_reconnect_state_without_double_counting() {
        let adapter = adapter();
        let series = key(Timeframe::M1);
        let first = adapter
            .handle_ws_message(&series, ws_kline_fixture())
            .expect("first");
        match &first[0] {
            BarUpdate::Forming(_, bar) => {
                assert_eq!(bar.time(), T0 + 9 * MINUTE);
                assert!((bar.volume() - 11.0).abs() < 1e-9);
                assert_eq!(bar.close(), 107.5);
            }
            other => panic!("expected forming, got {other:?}"),
        }

        // A reconnect snapshot arriving in the same bucket replaces the tracked state
        // instead of adding overlapping trade sizes to it.
        let snapshot_text =
            ws_kline_fixture().replace("\"type\": \"update\"", "\"type\": \"snapshot\"");
        assert_ne!(snapshot_text, ws_kline_fixture());
        let snapshot = adapter
            .handle_ws_message(&series, &snapshot_text)
            .expect("reconnect snapshot");
        assert_eq!(snapshot.len(), 1);
        match &snapshot[0] {
            BarUpdate::Forming(_, bar) => {
                assert_eq!(bar.time(), T0 + 9 * MINUTE);
                assert!((bar.volume() - 11.0).abs() < 1e-9);
                assert_eq!(bar.open(), 109.0);
                assert_eq!(bar.low(), 107.5);
                assert_eq!(bar.high(), 109.75);
                assert_eq!(bar.close(), 107.5);
            }
            other => panic!("expected forming, got {other:?}"),
        }

        // An acknowledgement for a different product must not reset this series.
        assert!(adapter
            .handle_ws_message(
                &series,
                r#"{"channel":"subscriptions","events":[{"subscriptions":{"market_trades":["ETH-USD"]}}]}"#
            )
            .expect("other product ack")
            .is_empty());
        let next_trade = serde_json::json!({
            "channel": "market_trades",
            "events": [{
                "type": "update",
                "trades": [{
                    "product_id": "BTC-USD",
                    "trade_id": "104",
                    "price": "111.0",
                    "size": "3.0",
                    "time": "2026-01-01T00:09:40Z"
                }]
            }]
        })
        .to_string();
        let after_ack = adapter
            .handle_ws_message(&series, &next_trade)
            .expect("trade after other product ack");
        match &after_ack[0] {
            BarUpdate::Forming(_, bar) => {
                assert_eq!(bar.close(), 111.0);
                assert!((bar.volume() - 14.0).abs() < 1e-9);
            }
            other => panic!("expected forming, got {other:?}"),
        }

        // A subscriptions acknowledgement for BTC-USD resets the series state (reconnect).
        assert!(adapter
            .handle_ws_message(
                &series,
                r#"{"channel":"subscriptions","events":[{"subscriptions":{"market_trades":["BTC-USD"]}}]}"#
            )
            .expect("product ack")
            .is_empty());
        let fresh = adapter
            .handle_ws_message(&series, ws_trade_fixture())
            .expect("fresh trade after reset");
        assert_eq!(fresh.len(), 1);
        match &fresh[0] {
            BarUpdate::Forming(_, bar) => {
                assert_eq!(bar.time(), T0 + 9 * MINUTE);
                assert_eq!(bar.open(), 110.0);
                assert_eq!(bar.high(), 110.0);
                assert_eq!(bar.low(), 110.0);
                assert_eq!(bar.close(), 110.0);
                assert!((bar.volume() - 1.0).abs() < 1e-9);
            }
            other => panic!("expected fresh forming, got {other:?}"),
        }
    }

    #[test]
    fn malformed_payloads_are_rejected() {
        let adapter = adapter();
        let series = key(Timeframe::M1);
        for body in [
            &b""[..],
            b"not json",
            b"{}",
            br#"{"error":"bad request"}"#,
            br#"{"candles":{}}"#,
            br#"{"candles":[{"start":"1767225600"}]}"#,
            br#"{"candles":[{"start":"abc","open":"1","high":"2","low":"0.5","close":"1","volume":"1"}]}"#,
            br#"{"candles":[{"start":"1767225600","open":"1","high":"0.5","low":"2","close":"1","volume":"1"}]}"#,
        ] {
            assert!(adapter.parse_history(&series, body).is_err(), "{body:?}");
        }
        let huge = vec![b' '; MAX_HISTORY_BODY_BYTES + 1];
        assert!(adapter.parse_history(&series, &huge).is_err());
        for message in [
            "",
            "not json",
            "{}",
            r#"{"channel":"market_trades"}"#,
            r#"{"channel":"subscriptions"}"#,
            r#"{"channel":"subscriptions","events":[{"subscriptions":{"market_trades":"BTC-USD"}}]}"#,
            r#"{"type":"error","message":"bad subscription"}"#,
            r#"{"channel":"market_trades","events":[{"type":"update","trades":[{"product_id":"BTC-USD","price":"x","size":"1","time":"2026-01-01T00:09:10Z"}]}]}"#,
            r#"{"channel":"market_trades","events":[{"type":"update","trades":[{"product_id":"BTC-USD","price":"1","size":"-1","time":"2026-01-01T00:09:10Z"}]}]}"#,
            r#"{"channel":"market_trades","events":[{"type":"update","trades":[{"product_id":"BTC-USD","price":"1","size":"1","time":"bad"}]}]}"#,
        ] {
            assert!(
                adapter.handle_ws_message(&series, message).is_err(),
                "{message}"
            );
        }
    }

    #[test]
    fn symbol_mapping_and_requests() {
        let adapter = adapter();
        let btc = adapter.canonical_symbol("btcusd").expect("default");
        assert_eq!(btc.symbol(), "BTC-USD");
        assert_eq!(btc.venue(), "COINBASE");
        assert_eq!(btc.display_name(), "BTC/USD");
        let generic = adapter.canonical_symbol("pepe/usd").expect("generic");
        assert_eq!(generic.symbol(), "PEPE-USD");
        assert!(adapter.canonical_symbol("BTC-USD-X").is_none());
        assert!(adapter.canonical_symbol("BTC").is_none());

        let custom = CoinbaseAdapter::with_endpoints("http://127.0.0.1:9", "ws://127.0.0.1:9")
            .expect("endpoints");
        let request = custom
            .history_request(&key(Timeframe::M1), 5, Some(1_767_226_170_000))
            .expect("request");
        assert_eq!(
            request.url().to_string(),
            "http://127.0.0.1:9/api/v3/brokerage/market/products/BTC-USD/candles?granularity=ONE_MINUTE&limit=6&start=1767225870&end=1767226170"
        );
        let weekly = custom
            .history_request(&key(Timeframe::W1), 1, Some(1_767_226_170_000))
            .expect("weekly");
        assert!(weekly.url().to_string().contains("granularity=ONE_DAY"));
        assert!(weekly.url().to_string().contains("limit=15"));
        let h4 = custom
            .history_request(&key(Timeframe::H4), 2, None)
            .expect("h4");
        assert!(h4.url().to_string().contains("granularity=FOUR_HOUR"));
        assert!(h4.url().to_string().contains("limit=3"));
        assert!(!h4.url().to_string().contains("start="));
        assert!(
            custom
                .history_request(&key(Timeframe::M1), 10_001, None)
                .is_err()
        );
        assert!(
            custom
                .history_request(&key(Timeframe::M1), 0, None)
                .is_err()
        );
        assert_eq!(custom.max_history_bars(Timeframe::H4), 10_000);
        assert_eq!(custom.max_history_bars(Timeframe::W1), 1_428);

        let subscription = custom.live_subscription(&key(Timeframe::M1)).expect("ws");
        assert_eq!(subscription.ws_url.to_string(), "ws://127.0.0.1:9/");
        assert_eq!(
            subscription.subscribe_messages,
            vec![r#"{"type":"subscribe","product_ids":["BTC-USD"],"channel":"market_trades"}"#]
        );
        assert_eq!(subscription.keepalive_interval_ms, None);
    }

    #[test]
    fn trade_feed_subscription_parsers_and_recent_snapshot_request() {
        let adapter = CoinbaseAdapter::with_endpoints("http://127.0.0.1:9", "ws://127.0.0.1:9")
            .expect("endpoints");
        let series = key(Timeframe::Ticks(10));
        adapter.validate_series(&series).expect("tick series");
        let sub = adapter.trade_subscription(&series).expect("trade sub");
        assert_eq!(sub.ws_url.to_string(), "ws://127.0.0.1:9/");
        assert_eq!(
            sub.subscribe_messages,
            vec![r#"{"type":"subscribe","product_ids":["BTC-USD"],"channel":"market_trades"}"#]
        );
        let trades = adapter
            .parse_ws_trades(&series, ws_trade_fixture())
            .expect("ws trade fixture");
        assert_eq!(trades.len(), 1);
        assert_eq!(trades[0].time(), T0 + 9 * MINUTE + 30_000);
        assert_eq!(trades[0].price(), 110.0);
        assert_eq!(trades[0].quantity(), 1.0);
        assert_eq!(trades[0].side(), Some(TradeSide::Buy));
        assert_eq!(trades[0].id(), Some("103"));
        let batch = adapter
            .parse_ws_trades(&series, ws_kline_fixture())
            .expect("ws trade batch");
        assert_eq!(batch.len(), 3);
        assert_eq!(batch[0].id(), Some("102"));
        assert_eq!(batch[0].side(), Some(TradeSide::Sell));
        assert_eq!(batch[0].time(), T0 + 9 * MINUTE + 25_000);
        assert_eq!(batch[2].id(), Some("100"));
        assert!(
            adapter
                .parse_ws_trades(&series, r#"{"channel":"subscriptions","events":[]}"#)
                .expect("subscriptions ack")
                .is_empty()
        );
        let history = adapter
            .parse_trade_history(
                &series,
                include_str!("../../../fixtures/providers/coinbase/trade_history.json").as_bytes(),
            )
            .expect("trade history");
        assert_eq!(history.len(), 4);
        assert_eq!(history[0].id(), Some("4"));
        assert_eq!(history[0].side(), Some(TradeSide::Sell));
        assert_eq!(history[3].time(), T0 + 9 * MINUTE + 1_000);
        let request = adapter
            .trade_history_request(&series, 100, None)
            .expect("request");
        assert_eq!(
            request.url().to_string(),
            "http://127.0.0.1:9/api/v3/brokerage/market/products/BTC-USD/ticker?limit=100"
        );
        assert!(
            adapter
                .trade_history_request(&series, 100, Some(1))
                .is_err()
        );
        assert!(adapter.trade_history_request(&series, 101, None).is_err());
        assert_eq!(
            adapter.descriptor().trade_history(),
            TradeHistorySupport::Recent { max_trades: 100 }
        );
    }
    #[test]
    fn cfm_product_id_fallback_resolves_perp_and_dated_identities() {
        let adapter = adapter();
        let perp = adapter
            .canonical_instrument(PERP, MarketType::Perpetual, None)
            .expect("perp fallback");
        assert_eq!(perp.market_type(), MarketType::Perpetual);
        assert_eq!(perp.expiry(), None);
        assert_eq!(perp.contract_style(), ContractStyle::Linear);
        assert_eq!(perp.volume_unit(), VolumeUnit::Contracts);
        assert_eq!(perp.contract_size(), None);
        assert_eq!(adapter.canonical_symbol(PERP), Some(perp.clone()));

        let expiry = Expiry::parse("2027-01-29").expect("expiry");
        let dated = adapter
            .canonical_instrument(DATED, MarketType::Future, Some(expiry))
            .expect("dated fallback");
        assert_eq!(dated.market_type(), MarketType::Future);
        assert_eq!(dated.expiry(), Some(expiry));
        assert_eq!(dated.volume_unit(), VolumeUnit::Contracts);
        assert_eq!(adapter.canonical_symbol(DATED), Some(dated.clone()));
        assert!(
            adapter
                .canonical_instrument(
                    DATED,
                    MarketType::Future,
                    Some(Expiry::parse("2027-02-26").expect("expiry"))
                )
                .is_none()
        );
        assert!(parse_cfm_product_id("BTC-USD").is_none());
        assert!(parse_cfm_product_id("BIP-20DEC30").is_none());
        assert!(parse_cfm_product_id("BIP-32FOO30-CDE").is_none());
    }

    #[test]
    fn ws_candles_channel_rolls_over_and_rejects_malformed_frames() {
        let adapter = adapter();
        let series = SeriesKey::for_market(
            "COINBASE",
            MarketType::Perpetual,
            "BIP-20DEC30-CDE",
            None,
            Timeframe::M5,
        )
        .expect("series");
        let start = 1_767_225_600;
        let frame = |event_type: &str, start_secs: i64, volume: &str| {
            serde_json::json!({
                "channel": "candles",
                "events": [{
                    "type": event_type,
                    "candles": [{
                        "start": start_secs.to_string(),
                        "open": "100.0",
                        "high": "102.0",
                        "low": "99.0",
                        "close": "101.0",
                        "volume": volume,
                        "product_id": "BIP-20DEC30-CDE"
                    }]
                }]
            })
            .to_string()
        };
        let subscription = adapter.live_subscription(&series).expect("subscription");
        assert_eq!(
            subscription.subscribe_messages,
            vec![r#"{"type":"subscribe","product_ids":["BIP-20DEC30-CDE"],"channel":"candles"}"#]
        );
        let error = adapter
            .handle_ws_message(&series, &frame("update", start, "500.0"))
            .expect_err("contract size missing before discovery or history enrichment");
        assert!(error.message().contains("contract_size"));
        assert!(
            adapter
                .handle_ws_message(&series, &frame("update", start, "-1.0"))
                .is_err()
        );
        assert!(
            adapter
                .handle_ws_message(
                    &series,
                    r#"{"channel":"candles","events":[{"type":"update","candles":"bad"}]}"#
                )
                .is_err()
        );
        assert!(adapter
            .handle_ws_message(
                &series,
                r#"{"channel":"subscriptions","events":[{"subscriptions":{"candles":["BIP-20DEC30-CDE"]}}]}"#
            )
            .expect("ack")
            .is_empty());
    }
}
